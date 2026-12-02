// runtime/src/lib.rs — jrgrt — JawaRustGo++ native runtime

// `no_std` for the real (staticlib) build only.
#![cfg_attr(all(not(test), not(jrg_gabung)), no_std)]
// Pustaka gabungan wasm: alokator bump dan kalimat-kalimatnya tidak dipakai (std yang memegang).
#![cfg_attr(jrg_gabung, allow(unused, dead_code, unreachable_code))]

extern crate alloc;

use alloc::borrow::ToOwned;
use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;
use core::alloc::{GlobalAlloc, Layout};
use core::ffi::c_void;
use core::fmt::{self, Write as FmtWrite};
use core::sync::atomic::{AtomicBool, AtomicU8, Ordering};

// ─────────────────────────────────────────────────────────────────────────
// libc bindings (the only external surface this crate needs)
// ─────────────────────────────────────────────────────────────────────────

extern "C" {
    fn write(fd: i32, buf: *const u8, count: usize) -> isize;
    fn read(fd: i32, buf: *mut u8, count: usize) -> isize;
    fn exit(code: i32) -> !;
    fn getenv(nama: *const u8) -> *const u8;
    fn atexit(cb: extern "C" fn()) -> i32;
    fn malloc(size: usize) -> *mut u8;
    fn realloc(ptr: *mut u8, size: usize) -> *mut u8;
    fn free(ptr: *mut u8);
    fn posix_memalign(out: *mut *mut c_void, align: usize, size: usize) -> i32;
}

const FD_STDIN: i32 = 0;
const FD_STDOUT: i32 = 1;
const FD_STDERR: i32 = 2;

/// `malloc` already returns memory aligned for any scalar (16 bytes on
/// x86-64 / aarch64); only an over-aligned request needs `posix_memalign`.
const MALLOC_GUARANTEED_ALIGN: usize = 16;

// ── Alokator ───────────────────────────────────────────────────────────

/// Ukuran chunk yang diminta ke `malloc` sekaligus. Cukup besar supaya
/// `malloc` jarang dipanggil, cukup kecil supaya program mungil tidak
/// membayar megabyte yang tak dipakai.
const UKURAN_CHUNK: usize = 1 << 20; // 1 MiB
/// Batas ruang lebih di belakang alokasi raksasa.
const RUANG_LEBIH_MAKS: usize = 64 << 20;

/// `repr(C)` dan diekspor sebagai `jrg_arena`: IR membaca `kursor` (field 0) dan `chunk` (field 3) langsung di titik
/// simpan loop (`codegen_arena::simpan_putaran`), jadi putaran yang tidak mengalokasi tidak memanggil runtime.
#[repr(C)]
struct Arena {
    kursor: usize,
    ujung: usize,
    /// Awal alokasi terakhir — dipakai `dealloc`/`realloc` untuk memundurkan
    /// kursor kalau yang dilepas memang yang paling baru.
    terakhir: usize,
    /// Awal chunk yang sedang dipakai; tiap chunk menyimpan awal chunk sebelumnya di kepalanya (`chunk_baru`),
    /// jadi `jrg_arena_pulih` bisa melepas chunk yang lahir sesudah titik simpannya.
    chunk: usize,
}

#[export_name = "jrg_arena"]
static mut ARENA: Arena = Arena { kursor: 0, ujung: 0, terakhir: 0, chunk: 0 };

/// Generasi arena: naik tiap `jrg_arena_pulih`, jadi catatan berkunci ALAMAT (tabel kapasitas di `primitif.c`) yang
/// lahir sebelum pemulihan tidak berlaku untuk penyangga baru yang kebetulan beralamat sama.
#[no_mangle]
pub static mut jrg_arena_gen: u64 = 0;

struct TitikArena { kursor: usize, chunk: usize }

/// Ujung putaran loop yang MENGALOKASI (IR sudah membandingkan kursor dan chunk-nya dengan titik simpan): semua yang
/// dialokasi sesudah `(kursor, chunk)` sampah. Dipancarkan di badan yang terbukti tidak meloloskan nilai berpenyangga
/// (`codegen_arena.rs`).
#[no_mangle]
pub unsafe extern "C" fn jrg_arena_pulih_ke(kursor: usize, chunk: usize) {
    let t = TitikArena { kursor, chunk };
    // Arena cadangan (memori sudah habis) tidak pernah dipulihkan: programnya sedang melapor lalu berhenti.
    if CADANGAN_TERPAKAI { return; }
    let a = &mut *core::ptr::addr_of_mut!(ARENA);
    if a.chunk == t.chunk && a.kursor == t.kursor { return; }
    let racun = racun_arena();
    if a.chunk == t.chunk {
        if racun && t.kursor < a.kursor { core::ptr::write_bytes(t.kursor as *mut u8, 0xDB, a.kursor - t.kursor); }
        a.kursor = t.kursor;
        a.terakhir = t.kursor;
    } else {
        // Chunk terbaru dipertahankan dan dipakai dari awal (kalau dilepas, putaran yang titik simpannya di ujung
        // chunk akan `malloc`/`free` satu chunk tiap putaran); chunk di antaranya dilepas.
        let terbaru = a.chunk;
        let mut c = *(terbaru as *const usize);
        while c != t.chunk && c != 0 {
            let lama = c;
            c = *(lama as *const usize);
            free(lama as *mut u8);
        }
        if c != t.chunk { return; }
        *(terbaru as *mut usize) = t.chunk;
        let awal = terbaru + 16;
        if racun {
            if awal < a.kursor { core::ptr::write_bytes(awal as *mut u8, 0xDB, a.kursor - awal); }
        }
        a.kursor = awal;
        a.terakhir = awal;
    }
    jrg_arena_gen += 1;
    jrg_teks_memo_p = core::ptr::null();
    jrg_teks_memo_l = 0;
    let c = &mut *core::ptr::addr_of_mut!(CHAR_AT_CURSOR);
    c.s = None;
    c.ptr = core::ptr::null();
}

/// `JRG_ARENA_RACUN=1`: memori yang dipulihkan diisi 0xDB, supaya nilai yang ternyata masih dipakai sesudah titik
/// pulih tampil sebagai sampah di tes, bukan kebetulan benar.
fn racun_arena() -> bool {
    static mut R: u8 = 0;
    unsafe {
        if R == 0 {
            let p = getenv(b"JRG_ARENA_RACUN\0".as_ptr());
            R = if !p.is_null() && *p == b'1' { 2 } else { 1 };
        }
        R == 2
    }
}

// ── dict ──────────────────────────────────────────────────────────────

#[repr(C)]
#[derive(Clone, Copy)]
struct KunciStr { p: *const u8, n: i64 }

unsafe fn kunci_di(ptr: *const u8, i: i64, stride: i64) -> &'static [u8] {
    let k = &*(ptr.offset((i * stride) as isize) as *const KunciStr);
    borrow_bytes(k.p, k.n)
}

/// Urutkan pasangan menurut kunci lalu buang kunci ganda — yang TERAKHIR
/// menang.
#[no_mangle]
pub extern "C" fn jrg_dict_build(ptr: *mut u8, len: i64, stride: i64) -> i64 {
    if ptr.is_null() || len <= 0 || stride <= 0 { return 0; }
    let n = len as usize;
    let st = stride as usize;

    // Urutkan indeks, bukan byte-nya: memindahkan pasangan berarti menyalin
    // `stride` byte, dan pengurutan langsung akan melakukannya berkali-kali.
    let mut urut: alloc::vec::Vec<usize> = (0..n).collect();
    urut.sort_by(|&a, &b| unsafe {
        kunci_di(ptr, a as i64, stride).cmp(kunci_di(ptr, b as i64, stride))
            .then(a.cmp(&b))          // stabil: urutan asli jadi penentu
    });

    let mut keluar: alloc::vec::Vec<u8> = alloc::vec::Vec::with_capacity(n * st);
    let mut i = 0usize;
    while i < n {
        // Lompati semua yang kuncinya sama kecuali yang TERAKHIR.
        let mut j = i;
        while j + 1 < n {
            let sama = unsafe {
                kunci_di(ptr, urut[j] as i64, stride) == kunci_di(ptr, urut[j + 1] as i64, stride)
            };
            if !sama { break; }
            j += 1;
        }
        let src = unsafe { core::slice::from_raw_parts(ptr.add(urut[j] * st), st) };
        keluar.extend_from_slice(src);
        i = j + 1;
    }
    let baru = keluar.len() / st;
    unsafe { core::ptr::copy_nonoverlapping(keluar.as_ptr(), ptr, keluar.len()) };
    baru as i64
}

// `jrg_dict_find`, `jrg_dict_tempat`, `jrg_dict_rapikan`, `jrg_dict_baru`: src/llvm/primitif.c

/// Urutkan sebuah larik `i64` di tempat.
#[no_mangle]
pub extern "C" fn jrg_sort_i64(ptr: *mut i64, len: i64) {
    if ptr.is_null() || len <= 1 { return; }
    let s = unsafe { core::slice::from_raw_parts_mut(ptr, len as usize) };
    s.sort_unstable();
}

/// Urutkan sebuah larik `u64` di tempat, tak bertanda.
#[no_mangle]
pub extern "C" fn jrg_sort_u64(ptr: *mut u64, len: i64) {
    if ptr.is_null() || len <= 1 { return; }
    let s = unsafe { core::slice::from_raw_parts_mut(ptr, len as usize) };
    s.sort_unstable();
}

/// Urutkan sebuah larik `f64` di tempat.
#[no_mangle]
pub extern "C" fn jrg_sort_f64(ptr: *mut f64, len: i64) {
    if ptr.is_null() || len <= 1 { return; }
    let s = unsafe { core::slice::from_raw_parts_mut(ptr, len as usize) };
    s.sort_unstable_by(|a, b| a.total_cmp(b));
}

/// Urutkan larik string (`{ptr, len}` berpasangan) di tempat.
#[no_mangle]
pub extern "C" fn jrg_sort_str(ptr: *mut u8, len: i64) {
    if ptr.is_null() || len <= 1 { return; }
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Ptrlen { p: *const u8, n: i64 }
    let s = unsafe {
        core::slice::from_raw_parts_mut(ptr as *mut Ptrlen, len as usize)
    };
    s.sort_unstable_by(|a, b| {
        let x = unsafe { borrow_bytes(a.p, a.n) };
        let y = unsafe { borrow_bytes(b.p, b.n) };
        x.cmp(y)
    });
}

/// Alokasi mentah untuk codegen — dipakai membuat buffer milik sendiri.
#[no_mangle]
pub extern "C" fn jrg_alloc(size: i64, align: i64) -> *mut u8 {
    if size <= 0 {
        // Penunjuk yang sah dan tidak nol, walau tidak pernah dibaca —
        // panjang nol menjaga setiap pembacanya.
        return core::ptr::NonNull::<u8>::dangling().as_ptr();
    }
    let align = if align <= 0 { 1 } else { align as usize };
    // `Layout` di atas isize::MAX adalah UB; perkalian ukuran yang jenuh di C berakhir di sini.
    if size as u64 > (isize::MAX as u64) - align as u64 { memori_habis() }
    unsafe {
        let l = core::alloc::Layout::from_size_align_unchecked(size as usize, align);
        let p = alloc::alloc::alloc(l);
        if p.is_null() { memori_habis() }
        p
    }
}

/// Alokasi gagal: dilaporkan, bukan dibiarkan jadi SIGSEGV saat penunjuk nolnya ditulisi.
/// Kalimatnya dirakit di arena cadangan, karena arena biasa sudah tidak bisa diisi.
#[cold]
#[inline(never)]
fn memori_habis() -> ! {
    unsafe { pakai_cadangan() };
    jrg_panic(PESAN_MEMORI_HABIS.as_ptr(), PESAN_MEMORI_HABIS.len() as i64)
}

/// Ruang untuk MELAPOR saat memori habis: kalimat galat dan lokasinya dirakit di memori juga.
static mut CADANGAN: [u8; 1 << 20] = [0; 1 << 20];
static mut CADANGAN_TERPAKAI: bool = false;

unsafe fn pakai_cadangan() {
    if CADANGAN_TERPAKAI { return; }
    CADANGAN_TERPAKAI = true;
    let a = &mut *core::ptr::addr_of_mut!(ARENA);
    let awal = core::ptr::addr_of_mut!(CADANGAN) as usize;
    a.kursor = awal;
    a.ujung = awal + (1 << 20);
    a.terakhir = awal;
    a.chunk = 0;
}

const PESAN_MEMORI_HABIS: &str = "memori habis — program ini meminta lebih banyak memori daripada yang tersedia\n  \
        bantuan: biner `--emit-llvm` tidak membebaskan salinan lama, jadi menyalin koleksi besar \
        berulang-ulang menghabiskan memori; pakai bentuk yang mengubah di tempat \
        (`a += [x]`, `q = q.push(x)`, `q = q.rest()`), atau jalankan tanpa `--emit-llvm`";
/// Padanan Inggris yang dicetak saat cadangan pun habis (tanpa alokasi); sama dengan tabel `jrgc` (dijaga tes).
const PESAN_MEMORI_HABIS_EN: &str = "out of memory — this program asks for more memory than is available\n  \
        help: an `--emit-llvm` binary does not free old copies, so copying a large collection over and over \
        uses up memory; use the forms that change in place \
        (`a += [x]`, `q = q.push(x)`, `q = q.rest()`), or run without `--emit-llvm`";

/// Kalau `ptr..ptr+len` berakhir PERSIS di kursor arena, perpanjang kursornya
/// sebanyak `tambahan` byte dan kembalikan `true`.
#[inline]
unsafe fn arena_perpanjang(ptr: *const u8, len: usize, tambahan: usize) -> bool {
    if len == 0 {
        return false;
    }
    let a = &mut *core::ptr::addr_of_mut!(ARENA);
    let ujung_str = ptr as usize + len;
    if ujung_str != a.kursor || ujung_str + tambahan > a.ujung {
        return false;
    }
    a.kursor = ujung_str + tambahan;
    true
}

struct BumpAllocator;

impl BumpAllocator {
    #[inline]
    unsafe fn ambil(&self, size: usize, align: usize) -> *mut u8 {
        let a = &mut *core::ptr::addr_of_mut!(ARENA);
        let mulai = (a.kursor + align - 1) & !(align - 1);
        if mulai + size <= a.ujung {
            a.kursor = mulai + size;
            a.terakhir = mulai;
            return mulai as *mut u8;
        }
        self.chunk_baru(size, align)
    }

    /// Jalur lambat: minta chunk baru ke `malloc`.
    #[inline(never)]
    unsafe fn chunk_baru(&self, size: usize, align: usize) -> *mut u8 {
        // Permintaan yang lebih besar dari satu chunk mendapat ruang lebih di belakangnya:
        // tanpa itu teks raksasa yang terus disambung disalin utuh tiap langkah.
        let perlu = size + align;
        let lebih = if perlu < RUANG_LEBIH_MAKS { perlu } else { RUANG_LEBIH_MAKS };
        let besar = if perlu > UKURAN_CHUNK { perlu + lebih } else { UKURAN_CHUNK };
        // 16 bita kepala: awal chunk sebelumnya (`Arena::chunk`).
        let besar = besar + 16;
        let blok = malloc(besar);
        if blok.is_null() {
            // Dilaporkan sekali; kalau melapor pun butuh memori, yang kedua menyerah diam.
            static mut SUDAH_LAPOR: bool = false;
            if !SUDAH_LAPOR { SUDAH_LAPOR = true; memori_habis() }
            return core::ptr::null_mut();
        }
        let a = &mut *core::ptr::addr_of_mut!(ARENA);
        *(blok as *mut usize) = a.chunk;
        a.chunk = blok as usize;
        let awal = blok as usize + 16;
        let mulai = (awal + align - 1) & !(align - 1);
        a.kursor = mulai + size;
        a.ujung = blok as usize + besar;
        a.terakhir = mulai;
        mulai as *mut u8
    }
}

unsafe impl GlobalAlloc for BumpAllocator {
    #[inline]
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let align = if layout.align() < 1 { 1 } else { layout.align() };
        self.ambil(layout.size(), align)
    }

    #[inline]
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        let a = &mut *core::ptr::addr_of_mut!(ARENA);
        // Hanya alokasi paling baru yang bisa dikembalikan. Selain itu
        // dibiarkan — memang itu harga yang dibayar untuk alokasi secepat
        // penambahan kursor.
        if ptr as usize == a.terakhir && a.terakhir + layout.size() == a.kursor {
            a.kursor = a.terakhir;
        }
    }

    #[inline]
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        let a = &mut *core::ptr::addr_of_mut!(ARENA);
        // `Vec` yang tumbuh hampir selalu memperbesar blok TERAKHIR; kalau
        // sisanya cukup, ia diperpanjang di tempat tanpa menyalin apa pun.
        if ptr as usize == a.terakhir
            && a.terakhir + layout.size() == a.kursor
            && a.terakhir + new_size <= a.ujung
        {
            a.kursor = a.terakhir + new_size;
            return ptr;
        }
        let align = if layout.align() < 1 { 1 } else { layout.align() };
        let fresh = self.ambil(new_size, align);
        if !fresh.is_null() {
            core::ptr::copy_nonoverlapping(ptr, fresh, core::cmp::min(layout.size(), new_size));
        }
        fresh
    }
}

// `jrg_gabung` (`wasm-rt/`): std memegang alokator dan panik di pustaka gabungan wasm.
#[cfg_attr(not(jrg_gabung), global_allocator)]
static ALLOCATOR: BumpAllocator = BumpAllocator;

/// Reached only on allocation failure or an internal `unwrap` that JRG
/// codegen is not supposed to be able to trigger. Prints and exits with
/// the same code every other JRG panic uses, so behavior stays uniform.
#[cfg(all(not(test), not(jrg_gabung)))]
#[panic_handler]
fn panic_handler(_info: &core::panic::PanicInfo) -> ! {
    flush_stdout();
    // Cadangannya pun habis saat melapor: kalimatnya ditulis apa adanya, tanpa lokasi.
    if unsafe { CADANGAN_TERPAKAI } {
        write_all(FD_STDERR, b"error: ");
        let pesan = if bahasa::inggris() { PESAN_MEMORI_HABIS_EN } else { PESAN_MEMORI_HABIS };
        write_all(FD_STDERR, pesan.as_bytes());
        write_all(FD_STDERR, b"\n");
        unsafe { exit(PANIC_EXIT_CODE) }
    }
    write_all(FD_STDERR, bahasa::pilih("ada yang gagal saat program jalan\n", "something failed while the program was running\n").as_bytes());
    unsafe { exit(PANIC_EXIT_CODE) }
}

/// Never actually called: nothing here unwinds (`panic = "abort"`), but
/// rustc still emits a reference to the personality routine for a
/// `no_std` staticlib, and the link fails without a definition.
#[cfg(all(not(test), not(jrg_gabung)))]
#[no_mangle]
pub extern "C" fn rust_eh_personality() {}

// ─────────────────────────────────────────────────────────────────────────
// Internal helpers (not exported)
// ─────────────────────────────────────────────────────────────────────────

/// Borrow a `(ptr, len)` pair coming from JRG code as a `&str`.
unsafe fn borrow_bytes<'a>(ptr: *const u8, len: i64) -> &'a [u8] {
    if ptr.is_null() || len <= 0 {
        return &[];
    }
    core::slice::from_raw_parts(ptr, len as usize)
}

/// Cari `pola` di dalam `bak`, kembalikan offset byte pertamanya.
fn cari_byte(bak: &[u8], pola: &[u8]) -> Option<usize> {
    if pola.is_empty() { return Some(0); }
    if pola.len() > bak.len() { return None; }
    // Byte pertama dipindai dulu (jalur cepat pola satu byte), sisanya dibandingkan di kandidat saja.
    let (awal, sisa) = (pola[0], &pola[1..]);
    let akhir = bak.len() - pola.len();
    let mut i = 0;
    while i <= akhir {
        let j = i + bak[i..=akhir].iter().position(|&b| b == awal)?;
        if &bak[j + 1..j + pola.len()] == sisa { return Some(j); }
        i = j + 1;
    }
    None
}

unsafe fn borrow_str<'a>(ptr: *const u8, len: i64) -> &'a str {
    if ptr.is_null() || len <= 0 {
        return "";
    }
    let bytes = core::slice::from_raw_parts(ptr, len as usize);
    core::str::from_utf8(bytes).unwrap_or("")
}

/// Leak a `String` as a `(ptr, len)` pair written through the two
/// out-parameters every string-returning runtime function takes.
unsafe fn emit_bytes(v: Vec<u8>, out_ptr: *mut *const u8, out_len: *mut i64) {
    let len = v.len() as i64;
    let ptr = if len == 0 {
        core::ptr::NonNull::<u8>::dangling().as_ptr() as *const u8
    } else {
        let p = v.as_ptr();
        core::mem::forget(v); // bocor, sama seperti `emit_string`
        p
    };
    *out_ptr = ptr;
    *out_len = len;
}

unsafe fn emit_string(s: String, out_ptr: *mut *const u8, out_len: *mut i64) {
    let len = s.len() as i64;
    let ptr = if len == 0 {
        // Still a valid, non-null, well-aligned pointer even though it's
        // never read (len == 0 guards every consumer).
        core::ptr::NonNull::<u8>::dangling().as_ptr() as *const u8
    } else {
        let p = s.as_ptr();
        core::mem::forget(s); // leak: keeps `p` valid for the whole process
        p
    };
    *out_ptr = ptr;
    *out_len = len;
}

/// `write(2)` returns short on signals/pipes; loop until the whole slice
/// is out or the fd stops accepting bytes.
fn write_all(fd: i32, mut bytes: &[u8]) {
    while !bytes.is_empty() {
        let written = unsafe { write(fd, bytes.as_ptr(), bytes.len()) };
        if written <= 0 {
            return;
        }
        bytes = &bytes[written as usize..];
    }
}

fn format_f64_jrg(v: f64) -> String {
    // Mirrors jrgc's tree-walking interpreter's `Display for Value::Float`
    // exactly, so a program compiled with --vm/--emit-llvm/interpreter prints …
    if v.fract() == 0.0 && v.is_finite() {
        format!("{:.1}", v)
    } else {
        format!("{}", v)
    }
}

fn format_f32_jrg(v: f32) -> String {
    if v.fract() == 0.0 && v.is_finite() {
        format!("{:.1}", v)
    } else {
        format!("{}", v)
    }
}

// `f64::fract`/`is_finite` are `std` inherent methods; in `no_std` the
// same math has to be spelled out. Both are pure bit/arithmetic work, no
// libm call needed.
trait FloatExt: Copy {
    fn fract(self) -> Self;
    fn is_finite(self) -> bool;
}

impl FloatExt for f64 {
    fn fract(self) -> f64 {
        self - trunc_f64(self)
    }
    fn is_finite(self) -> bool {
        self.to_bits() & 0x7FF0_0000_0000_0000 != 0x7FF0_0000_0000_0000
    }
}

impl FloatExt for f32 {
    fn fract(self) -> f32 {
        self - (self as f64 as i64 as f32 * 0.0 + trunc_f64(self as f64) as f32)
    }
    fn is_finite(self) -> bool {
        self.to_bits() & 0x7F80_0000 != 0x7F80_0000
    }
}

/// Truncate toward zero without libm: values beyond 2^52 are already
/// integral for f64, so the round-trip through i64 is only taken in the
/// range where it is exact.
fn trunc_f64(v: f64) -> f64 {
    if !FloatExt::is_finite(v) {
        return v;
    }
    if v >= 9.007_199_254_740_992e15 || v <= -9.007_199_254_740_992e15 {
        return v;
    }
    v as i64 as f64
}

const STDOUT_BUFFER_CAPACITY: usize = 16 * 1024;
const STDOUT_BUFFERING_LINE: u8 = 0;
const STDOUT_BUFFERING_FULL: u8 = 1;

static STDOUT_BUFFERING: AtomicU8 = AtomicU8::new(STDOUT_BUFFERING_LINE);
static ATEXIT_REGISTERED: AtomicBool = AtomicBool::new(false);

fn stdout_is_line_buffered() -> bool {
    STDOUT_BUFFERING.load(Ordering::Relaxed) == STDOUT_BUFFERING_LINE
}

/// Penyangga stdout STATIS, bukan `Vec` di arena: `jrg_arena_pulih` tidak boleh bisa melepasnya.
struct StdoutBuffer {
    bytes: [u8; STDOUT_BUFFER_CAPACITY],
    n: usize,
}

impl StdoutBuffer {
    const fn new() -> Self {
        Self { bytes: [0; STDOUT_BUFFER_CAPACITY], n: 0 }
    }

    fn tambah(&mut self, bytes: &[u8]) {
        if self.n + bytes.len() > STDOUT_BUFFER_CAPACITY { self.flush(); }
        if bytes.len() >= STDOUT_BUFFER_CAPACITY { write_all(FD_STDOUT, bytes); return; }
        self.bytes[self.n..self.n + bytes.len()].copy_from_slice(bytes);
        self.n += bytes.len();
    }

    fn write_bytes(&mut self, bytes: &[u8]) {
        self.tambah(bytes);
        if self.n >= STDOUT_BUFFER_CAPACITY || (stdout_is_line_buffered() && bytes.contains(&b'\n')) {
            self.flush();
        }
    }

    fn write_fmt_args(&mut self, args: fmt::Arguments<'_>) {
        let mut ada_baris = false;
        let mut tulis = TulisStdout { buf: self, ada_baris: &mut ada_baris };
        let _ = fmt::Write::write_fmt(&mut tulis, args);
        if self.n >= STDOUT_BUFFER_CAPACITY || (stdout_is_line_buffered() && ada_baris) {
            self.flush();
        }
    }

    fn flush(&mut self) {
        if self.n == 0 {
            return;
        }
        write_all(FD_STDOUT, &self.bytes[..self.n]);
        self.n = 0;
    }
}

struct TulisStdout<'a> { buf: &'a mut StdoutBuffer, ada_baris: &'a mut bool }

impl fmt::Write for TulisStdout<'_> {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        if s.as_bytes().contains(&b'\n') { *self.ada_baris = true; }
        self.buf.tambah(s.as_bytes());
        Ok(())
    }
}

/// The buffered stdout of the running program.
static mut STDOUT_BUFFER: StdoutBuffer = StdoutBuffer::new();

fn with_stdout<R>(f: impl FnOnce(&mut StdoutBuffer) -> R) -> R {
    ensure_flush_at_exit();
    // SAFETY: single-threaded by construction, see STDOUT_BUFFER.
    unsafe { f(&mut *core::ptr::addr_of_mut!(STDOUT_BUFFER)) }
}

extern "C" fn flush_stdout_at_exit() {
    flush_stdout();
}

/// The std build flushed on `Drop` of the thread-local buffer.
fn ensure_flush_at_exit() {
    if ATEXIT_REGISTERED
        .compare_exchange(false, true, Ordering::Relaxed, Ordering::Relaxed)
        .is_ok()
    {
        unsafe { atexit(flush_stdout_at_exit) };
    }
}

fn flush_stdout() {
    // Deliberately does not go through `with_stdout`: this runs on the exit path
    // too, where registering another atexit hook would be pointless (and on the …
    unsafe { (*core::ptr::addr_of_mut!(STDOUT_BUFFER)).flush() };
}

fn write_out(s: &str, to_stderr: i32) {
    if to_stderr != 0 {
        write_all(FD_STDERR, s.as_bytes());
    } else {
        with_stdout(|buffer| buffer.write_bytes(s.as_bytes()));
    }
}

fn write_fmt_out(args: fmt::Arguments<'_>, to_stderr: i32) {
    if to_stderr != 0 {
        let mut s = String::new();
        let _ = s.write_fmt(args);
        write_all(FD_STDERR, s.as_bytes());
    } else {
        with_stdout(|buffer| buffer.write_fmt_args(args));
    }
}

/// Galat yang sedang membawa program keluar: kalimat pertamanya, lalu kalimat
/// tiap `defer` yang ikut gagal saat membereskan.
struct Panik {
    sedang: bool,
    pesan: Option<String>,
    ikut: Vec<String>,
    /// Situs (nomor dari `jrg_situs`) tempat kalimat pertamanya lahir; 0 = tidak diketahui.
    situs: i32,
}

/// Per korutin: badan `tangkap` di dalam `defer` yang sedang membereskan panik lain dulu mengambil pesan panik
/// pemanggilnya, karena keduanya berbagi satu status (AGI-20261120-08).
static mut PANIK_SEMUA: Vec<(usize, Panik)> = Vec::new();
/// Situs galat badan Future/Task, dititipkan `mati` ke pengambil hasilnya (yang jalan di korutin lain).
static mut SITUS_TITIP: i32 = 0;

extern "C" { fn jrg_ko_id() -> usize; }

fn panik_kini() -> &'static mut Panik {
    let id = unsafe { jrg_ko_id() };
    let semua = unsafe { &mut *core::ptr::addr_of_mut!(PANIK_SEMUA) };
    let i = match semua.iter().position(|(k, _)| *k == id) {
        Some(i) => i,
        None => { semua.push((id, Panik { sedang: false, pesan: None, ikut: Vec::new(), situs: 0 })); semua.len() - 1 }
    };
    &mut semua[i].1
}

fn ambil_situs() -> i32 {
    let t = unsafe { core::mem::replace(&mut *core::ptr::addr_of_mut!(SITUS_TITIP), 0) };
    if t != 0 { t } else { core::mem::replace(&mut panik_kini().situs, 0) }
}

/// Ditulis IR tepat sebelum panggilan panik di blok dingin; dibaca (lalu dinolkan) saat kalimatnya dicatat.
#[no_mangle]
pub static mut jrg_situs: i32 = 0;

/// Tabel lokasi dari IR: per situs `[awal, panjang, lebar gutter]` di dalam `teks` (blok `-->` yang sudah dirender).
static mut SITUS: (*const [u32; 3], i32, *const u8) = (core::ptr::null(), 0, core::ptr::null());

#[no_mangle]
pub unsafe extern "C" fn jrg_situs_pasang(isi: *const [u32; 3], n: *const i32, teks: *const u8) {
    SITUS = (isi, *n, teks);
}

/// Bentuk galat acuan: `error: kalimat`, blok lokasi kalau situsnya diketahui, lalu `= bantuan:`/`= catatan:`.
fn bentuk_galat(s: &str, situs: i32) -> String {
    let mut baris = s.lines();
    let mut out = String::from("error: ");
    out.push_str(&bahasa::t(baris.next().unwrap_or("")));
    let mut gutter = 2usize;
    let (isi, n, teks) = unsafe { SITUS };
    if situs > 0 && situs <= n && !isi.is_null() {
        let [awal, panjang, lebar] = unsafe { *isi.add((situs - 1) as usize) };
        if panjang > 0 {
            let b = unsafe { core::slice::from_raw_parts(teks.add(awal as usize), panjang as usize) };
            out.push_str(core::str::from_utf8(b).unwrap_or(""));
            gutter = lebar as usize + 1;
        }
    }
    for sisa in baris {
        let t = sisa.trim();
        let (jenis, isi) = if let Some(x) = t.strip_prefix("bantuan:") { ("bantuan", x.trim()) }
            else if let Some(x) = t.strip_prefix("catatan:") { ("catatan", x.trim()) }
            else { ("catatan", t) };
        if isi.is_empty() { continue; }
        out.push('\n');
        for _ in 0..gutter { out.push(' '); }
        out.push_str("= ");
        out.push_str(if jenis == "bantuan" { bahasa::pilih("bantuan", "help") } else { bahasa::pilih("catatan", "note") });
        out.push_str(": ");
        out.push_str(&bahasa::t(isi));
    }
    out
}

/// Kalimat galat dicatat dulu, tidak langsung dicetak: `defer` yang masih
/// terdaftar jalan lebih dulu (`mati`), dan keluarannya harus mendahuluinya.
fn eprint_line(args: fmt::Arguments<'_>) {
    let mut s = String::new();
    let _ = s.write_fmt(args);
    let p = panik_kini();
    if p.pesan.is_none() {
        p.pesan = Some(s);
        p.situs = unsafe { jrg_situs };
    } else { p.ikut.push(s); }
    unsafe { jrg_situs = 0 };
}

/// Ujung tiap panik: jalankan `defer` korutin ini, cetak galatnya, keluar.
/// Panik dari dalam sebuah `defer` masuk ke sini lagi dan meneruskan sisanya.
fn mati() -> ! {
    panik_kini().sedang = true;
    jrg_tunda_jalankan(0);
    flush_stdout();
    let p = panik_kini();
    let mut s = p.pesan.take().unwrap_or_default();
    for t in p.ikut.drain(..) {
        s.push_str("\n  catatan: sebuah `defer` juga gagal saat membereskan: ");
        s.push_str(&t);
    }
    // Badan Future/Task yang gagal menitipkan galatnya ke yang mengambil hasilnya.
    if unsafe { !TAK_GUGUR } {
        p.sedang = false;
        unsafe { SITUS_TITIP = p.situs };
        unsafe { jrg_masa_gagal(s.as_ptr(), s.len() as i64) };
        unsafe { SITUS_TITIP = 0 };
        p.sedang = true;
    }
    let situs = core::mem::replace(&mut p.situs, 0);
    // Goroutine `spawn` yang gagal cuma menghentikan dirinya; stack yang habis tidak bisa.
    if unsafe { !TAK_GUGUR && jrg_ko_gugur(1) != 0 } {
        let mut s = bahasa::t(&s);
        s.push('\n');
        write_all(FD_STDERR, b"goroutine error: ");
        write_all(FD_STDERR, s.as_bytes());
        p.sedang = false;
        unsafe { jrg_ko_gugur(0) };
    }
    let mut s = bentuk_galat(&s, situs);
    s.push_str("\n\n");
    write_all(FD_STDERR, s.as_bytes());
    unsafe { exit(PANIC_EXIT_CODE) }
}

/// Dipasang penjaga stack: galatnya dilaporkan dari stack cadangan, jadi tidak ada
/// goroutine yang bisa ditinggalkan dengan selamat.
static mut TAK_GUGUR: bool = false;

extern "C" {
    fn jrg_ko_gugur(tanya: i32) -> i32;
    fn jrg_masa_gagal(s: *const u8, n: i64) -> i32;
}

#[no_mangle]
pub extern "C" fn jrg_set_stdout_buffering(mode: i32) {
    flush_stdout();
    let mode = if mode == 0 {
        STDOUT_BUFFERING_LINE
    } else {
        STDOUT_BUFFERING_FULL
    };
    STDOUT_BUFFERING.store(mode, Ordering::Relaxed);
}

// ─────────────────────────────────────────────────────────────────────────
// Printing
// ─────────────────────────────────────────────────────────────────────────

#[no_mangle]
pub extern "C" fn jrg_print_i64(v: i64, to_stderr: i32) {
    write_fmt_out(format_args!("{}", v), to_stderr);
}

#[no_mangle]
pub extern "C" fn jrg_print_u64(v: u64, to_stderr: i32) {
    write_fmt_out(format_args!("{}", v), to_stderr);
}

#[no_mangle]
pub extern "C" fn jrg_print_i128(lo: u64, hi: u64, to_stderr: i32) {
    let v: i128 = (((hi as u128) << 64) | (lo as u128)) as i128;
    write_fmt_out(format_args!("{}", v), to_stderr);
}

#[no_mangle]
pub extern "C" fn jrg_print_u128(lo: u64, hi: u64, to_stderr: i32) {
    let v: u128 = ((hi as u128) << 64) | (lo as u128);
    write_fmt_out(format_args!("{}", v), to_stderr);
}

#[no_mangle]
pub extern "C" fn jrg_print_f64(v: f64, to_stderr: i32) {
    write_out(&format_f64_jrg(v), to_stderr);
}

#[no_mangle]
pub extern "C" fn jrg_print_f32(v: f32, to_stderr: i32) {
    write_out(&format_f32_jrg(v), to_stderr);
}

#[no_mangle]
pub extern "C" fn jrg_print_bool(v: i32, to_stderr: i32) {
    write_out(if v != 0 { "true" } else { "false" }, to_stderr);
}

#[no_mangle]
pub extern "C" fn jrg_print_str(ptr: *const u8, len: i64, to_stderr: i32) {
    let s = unsafe { borrow_str(ptr, len) };
    write_out(s, to_stderr);
}

#[no_mangle]
pub extern "C" fn jrg_print_char(cp: u32, to_stderr: i32) {
    if let Some(c) = char::from_u32(cp) {
        let mut buf = [0u8; 4];
        write_out(c.encode_utf8(&mut buf), to_stderr);
    }
}

#[no_mangle]
pub extern "C" fn jrg_print_space(to_stderr: i32) {
    write_out(" ", to_stderr);
}

#[no_mangle]
pub extern "C" fn jrg_print_newline(to_stderr: i32) {
    write_out("\n", to_stderr);
}

#[no_mangle]
pub extern "C" fn jrg_flush(to_stderr: i32) {
    if to_stderr != 0 {
        // stderr is written unbuffered; nothing can be pending.
    } else {
        flush_stdout();
    }
}

// ─────────────────────────────────────────────────────────────────────────
// to-string conversions (out-param pair)
// ─────────────────────────────────────────────────────────────────────────

#[no_mangle]
pub extern "C" fn jrg_i64_to_str(v: i64, out_ptr: *mut *const u8, out_len: *mut i64) {
    unsafe { emit_string(v.to_string(), out_ptr, out_len) };
}

#[no_mangle]
pub extern "C" fn jrg_u64_to_str(v: u64, out_ptr: *mut *const u8, out_len: *mut i64) {
    unsafe { emit_string(v.to_string(), out_ptr, out_len) };
}

#[no_mangle]
pub extern "C" fn jrg_i128_to_str(lo: u64, hi: u64, out_ptr: *mut *const u8, out_len: *mut i64) {
    let v: i128 = (((hi as u128) << 64) | (lo as u128)) as i128;
    unsafe { emit_string(v.to_string(), out_ptr, out_len) };
}

#[no_mangle]
pub extern "C" fn jrg_u128_to_str(lo: u64, hi: u64, out_ptr: *mut *const u8, out_len: *mut i64) {
    let v: u128 = ((hi as u128) << 64) | (lo as u128);
    unsafe { emit_string(v.to_string(), out_ptr, out_len) };
}

#[no_mangle]
pub extern "C" fn jrg_f64_to_str(v: f64, out_ptr: *mut *const u8, out_len: *mut i64) {
    unsafe { emit_string(format_f64_jrg(v), out_ptr, out_len) };
}

/// `{:.N}` untuk `float`. Aturannya sama dengan `Interpreter::desimal_tetap`:
/// nilai yang tidak berhingga tidak punya desimal, jadi ia dirender lewat
/// jalur tampil yang biasa — supaya satu nilai tidak punya dua nama.
#[no_mangle]
pub extern "C" fn jrg_f64_to_str_desimal(
    v: f64, n: i64, out_ptr: *mut *const u8, out_len: *mut i64,
) {
    let teks = if v.is_finite() {
        format!("{:.*}", n.max(0) as usize, v)
    } else {
        format_f64_jrg(v)
    };
    unsafe { emit_string(teks, out_ptr, out_len) };
}

/// `{:.N}` untuk `int`. Nol ditempel, bukan dilewatkan `f64`:
/// `9007199254740993` melebihi apa yang `f64` bisa wakili persis.
#[no_mangle]
pub extern "C" fn jrg_i128_to_str_desimal(
    v: i128, tak_bertanda: i32, n: i64, out_ptr: *mut *const u8, out_len: *mut i64,
) {
    let n = n.max(0) as usize;
    let angka = if tak_bertanda != 0 { (v as u128).to_string() } else { v.to_string() };
    let teks = if n == 0 { angka } else { format!("{}.{}", angka, "0".repeat(n)) };
    unsafe { emit_string(teks, out_ptr, out_len) };
}

#[no_mangle]
pub extern "C" fn jrg_i64_to_str_desimal(
    v: i64, n: i64, out_ptr: *mut *const u8, out_len: *mut i64,
) {
    let n = n.max(0) as usize;
    let teks = if n == 0 { v.to_string() } else { format!("{}.{}", v, "0".repeat(n)) };
    unsafe { emit_string(teks, out_ptr, out_len) };
}

#[no_mangle]
pub extern "C" fn jrg_f32_to_str(v: f32, out_ptr: *mut *const u8, out_len: *mut i64) {
    unsafe { emit_string(format_f32_jrg(v), out_ptr, out_len) };
}

#[no_mangle]
pub extern "C" fn jrg_bool_to_str(v: i32, out_ptr: *mut *const u8, out_len: *mut i64) {
    unsafe { emit_string((if v != 0 { "true" } else { "false" }).to_string(), out_ptr, out_len) };
}

#[no_mangle]
pub extern "C" fn jrg_char_to_str(cp: u32, out_ptr: *mut *const u8, out_len: *mut i64) {
    let s = char::from_u32(cp).map(|c| c.to_string()).unwrap_or_default();
    unsafe { emit_string(s, out_ptr, out_len) };
}

// ─────────────────────────────────────────────────────────────────────────
// String operations
// ─────────────────────────────────────────────────────────────────────────

/// Satu bagian `jrg_str_concat_n`: `jenis` 0 = teks (`p`, `n` panjang), 1 = bilangan bulat `n` (desimal).
#[repr(C)]
pub struct BagianTeks { jenis: i64, p: *const u8, n: i64 }

/// `a + b + c + ..` atas teks dalam SATU alokasi: panjang dihitung dulu, bulat ditulis langsung (tanpa teks
/// sementara `str(x)`). Kalau bagian pertama alokasi arena terakhir, sisanya ditempel di belakangnya.
#[no_mangle]
pub unsafe extern "C" fn jrg_str_concat_n(bagian: *const BagianTeks, jumlah: i64, out_ptr: *mut *const u8, out_len: *mut i64) {
    let bs = core::slice::from_raw_parts(bagian, jumlah.max(0) as usize);
    // Digit sebuah bulat ditulis dari belakang ke penyangga tumpukan; tanpa alokasi sementara.
    let digit = |x: i64, buf: &mut [u8; 20]| -> usize {
        let mut i = buf.len();
        let mut u = x.unsigned_abs();
        loop { i -= 1; buf[i] = b'0' + (u % 10) as u8; u /= 10; if u == 0 { break; } }
        i
    };
    let mut total = 0usize;
    for b in bs {
        total += if b.jenis == 1 { let mut buf = [0u8; 20]; 20 - digit(b.n, &mut buf) + (b.n < 0) as usize } else { b.n.max(0) as usize };
    }
    let tulis = |mut dst: *mut u8, dari: usize| {
        for b in &bs[dari..] {
            if b.jenis == 1 {
                let mut buf = [0u8; 20];
                let i = digit(b.n, &mut buf);
                if b.n < 0 { *dst = b'-'; dst = dst.add(1); }
                core::ptr::copy_nonoverlapping(buf.as_ptr().add(i), dst, 20 - i);
                dst = dst.add(20 - i);
            } else if b.n > 0 {
                core::ptr::copy_nonoverlapping(b.p, dst, b.n as usize);
                dst = dst.add(b.n as usize);
            }
        }
    };
    if let Some(p0) = bs.first().filter(|b| b.jenis == 0 && b.n > 0) {
        let a = p0.n as usize;
        if arena_perpanjang(p0.p, a, total - a) {
            tulis((p0.p as *mut u8).add(a), 1);
            *out_ptr = p0.p;
            *out_len = total as i64;
            return;
        }
    }
    let mut v: Vec<u8> = Vec::with_capacity(total);
    tulis(v.as_mut_ptr(), 0);
    v.set_len(total);
    emit_bytes(v, out_ptr, out_len);
}

#[no_mangle]
pub extern "C" fn jrg_str_concat(
    aptr: *const u8, alen: i64,
    bptr: *const u8, blen: i64,
    out_ptr: *mut *const u8, out_len: *mut i64,
) {
    // Level byte: menyambung dua UTF-8 sah selalu menghasilkan UTF-8 sah,
    // jadi tidak ada yang perlu divalidasi di sini.
    let a = unsafe { borrow_bytes(aptr, alen) };
    let b = unsafe { borrow_bytes(bptr, blen) };
    if b.is_empty() {
        unsafe { *out_ptr = if a.is_empty() { core::ptr::NonNull::<u8>::dangling().as_ptr() } else { aptr as *mut u8 } as *const u8; *out_len = a.len() as i64; }
        return;
    }
    // Jalur cepat: kalau `a` adalah alokasi arena paling baru, `b` ditempel
    // langsung sesudahnya — satu alokasi untuk seluruh rantai `x + y + z`,
    // bukan satu per langkah. Lihat `arena_perpanjang`.
    unsafe {
        if arena_perpanjang(aptr, a.len(), b.len()) {
            core::ptr::copy_nonoverlapping(b.as_ptr(), (aptr as *mut u8).add(a.len()), b.len());
            *out_ptr = aptr;
            *out_len = (a.len() + b.len()) as i64;
            return;
        }
    }
    let mut v = Vec::with_capacity(a.len() + b.len());
    v.extend_from_slice(a);
    v.extend_from_slice(b);
    unsafe { emit_bytes(v, out_ptr, out_len) };
}

#[no_mangle]
pub extern "C" fn jrg_str_eq(aptr: *const u8, alen: i64, bptr: *const u8, blen: i64) -> i32 {
    let a = unsafe { borrow_str(aptr, alen) };
    let b = unsafe { borrow_str(bptr, blen) };
    (a == b) as i32
}

#[no_mangle]
pub extern "C" fn jrg_str_lt(aptr: *const u8, alen: i64, bptr: *const u8, blen: i64) -> i32 {
    let a = unsafe { borrow_str(aptr, alen) };
    let b = unsafe { borrow_str(bptr, blen) };
    (a < b) as i32
}

/// `len()` on a string counts Unicode scalar values (chars), not bytes —
/// matching the tree-walking interpreter's `s.chars().count()`.
#[no_mangle]
pub extern "C" fn jrg_str_char_count(ptr: *const u8, len: i64) -> i64 {
    // Bita yang bukan lanjutan (10xxxxxx) dihitung langsung: teks JRG selalu UTF-8 sah (tiap pintu byte → teks
    // memvalidasinya). Hasilnya diingat per (ptr, len) — kunci yang sama dengan memo `jrg_str_char_at`.
    unsafe {
        if jrg_teks_memo_p == ptr && jrg_teks_memo_l == len && !ptr.is_null() { return jrg_teks_memo_n; }
    }
    let b = unsafe { borrow_bytes(ptr, len) };
    let n = b.iter().filter(|&&x| (x as i8) >= -64).count() as i64;
    unsafe { jrg_teks_memo_p = ptr; jrg_teks_memo_l = len; jrg_teks_memo_n = n; }
    n
}

// (ptr, len, jumlah karakter) teks terakhir yang dihitung: `for i in 0..len(s) { s[i] }` menghitung sekali. Dibaca
// juga oleh IR (`jumlah_karakter`), jadi memo yang kena tidak memanggil runtime; isi teks di arena tidak berubah.
#[no_mangle]
pub static mut jrg_teks_memo_p: *const u8 = core::ptr::null();
#[no_mangle]
pub static mut jrg_teks_memo_l: i64 = 0;
#[no_mangle]
pub static mut jrg_teks_memo_n: i64 = 0;

#[no_mangle]
pub extern "C" fn jrg_str_to_upper(ptr: *const u8, len: i64, out_ptr: *mut *const u8, out_len: *mut i64) {
    // Jalur cepat ASCII: kalau seluruh isinya ASCII — kasus yang paling sering —
    // pengubahan huruf adalah pemetaan per byte dengan panjang hasil yang sama …
    let b = unsafe { borrow_bytes(ptr, len) };
    if b.is_ascii() {
        let mut v = b.to_vec();
        v.make_ascii_uppercase();
        unsafe { emit_bytes(v, out_ptr, out_len) };
        return;
    }
    let s = unsafe { borrow_str(ptr, len) };
    unsafe { emit_string(s.to_uppercase(), out_ptr, out_len) };
}

#[no_mangle]
pub extern "C" fn jrg_str_to_lower(ptr: *const u8, len: i64, out_ptr: *mut *const u8, out_len: *mut i64) {
    let b = unsafe { borrow_bytes(ptr, len) };
    if b.is_ascii() {
        let mut v = b.to_vec();
        v.make_ascii_lowercase();
        unsafe { emit_bytes(v, out_ptr, out_len) };
        return;
    }
    let s = unsafe { borrow_str(ptr, len) };
    unsafe { emit_string(s.to_lowercase(), out_ptr, out_len) };
}

#[no_mangle]
pub extern "C" fn jrg_str_trim(ptr: *const u8, len: i64, out_ptr: *mut *const u8, out_len: *mut i64) {
    // NOL alokasi: hasil `trim` selalu sebuah SUBSLICE dari masukannya, jadi
    // yang dikembalikan cukup penunjuk ke dalam buffer yang sama.
    let s = unsafe { borrow_str(ptr, len) };
    let t = s.trim();
    unsafe {
        *out_ptr = if t.is_empty() {
            core::ptr::NonNull::<u8>::dangling().as_ptr() as *const u8
        } else {
            t.as_ptr()
        };
        *out_len = t.len() as i64;
    }
}

#[no_mangle]
pub extern "C" fn jrg_str_starts_with(aptr: *const u8, alen: i64, bptr: *const u8, blen: i64) -> i32 {
    let a = unsafe { borrow_bytes(aptr, alen) };
    let b = unsafe { borrow_bytes(bptr, blen) };
    a.starts_with(b) as i32
}

#[no_mangle]
pub extern "C" fn jrg_str_ends_with(aptr: *const u8, alen: i64, bptr: *const u8, blen: i64) -> i32 {
    let a = unsafe { borrow_bytes(aptr, alen) };
    let b = unsafe { borrow_bytes(bptr, blen) };
    a.ends_with(b) as i32
}

/// Posisi `b` di dalam `a`, dihitung per KARAKTER — atau `-1`.
#[no_mangle]
pub extern "C" fn jrg_str_find(aptr: *const u8, alen: i64, bptr: *const u8, blen: i64) -> i64 {
    let a = unsafe { borrow_bytes(aptr, alen) };
    let b = unsafe { borrow_bytes(bptr, blen) };
    match cari_byte(a, b) {
        Some(i) => match core::str::from_utf8(&a[..i]) {
            Ok(depan) => depan.chars().count() as i64,
            // Bukan UTF-8 valid: tidak bisa dihitung per karakter, dan
            // mengarang angka lebih buruk daripada mengaku tidak ketemu.
            Err(_) => -1,
        },
        None => -1,
    }
}

#[no_mangle]
pub extern "C" fn jrg_str_contains(aptr: *const u8, alen: i64, bptr: *const u8, blen: i64) -> i32 {
    // UTF-8 self-synchronizing: pencarian per byte tidak bisa "menemukan"
    // pola di tengah sebuah karakter, jadi jawabannya sama dengan per
    // karakter.
    let a = unsafe { borrow_bytes(aptr, alen) };
    let b = unsafe { borrow_bytes(bptr, blen) };
    cari_byte(a, b).is_some() as i32
}

#[no_mangle]
pub extern "C" fn jrg_str_reverse(ptr: *const u8, len: i64, out_ptr: *mut *const u8, out_len: *mut i64) {
    // Panjang byte hasilnya PERSIS sama dengan masukannya — membalik urutan
    // karakter tidak mengubah berapa byte yang dipakai masing-masing.
    // ASCII: tiap byte satu karakter, dibalik langsung tanpa mendekode.
    let b = unsafe { borrow_bytes(ptr, len) };
    if b.is_ascii() {
        let v: Vec<u8> = b.iter().rev().copied().collect();
        unsafe { emit_bytes(v, out_ptr, out_len) };
        return;
    }
    let s = unsafe { borrow_str(ptr, len) };
    let mut v: Vec<u8> = Vec::with_capacity(s.len());
    for c in s.chars().rev() {
        let mut buf = [0u8; 4];
        v.extend_from_slice(c.encode_utf8(&mut buf).as_bytes());
    }
    unsafe { emit_bytes(v, out_ptr, out_len) };
}

#[no_mangle]
pub extern "C" fn jrg_str_repeat(ptr: *const u8, len: i64, n: i64, out_ptr: *mut *const u8, out_len: *mut i64) {
    // Aturan dan kalimatnya `interpreter::ulang_string`: negatif dan hasil di atas 256 MiB ditolak.
    let s = unsafe { borrow_bytes(ptr, len) };
    let total = s.len() as i128 * n as i128;
    if n < 0 || total > 256 * 1024 * 1024 {
        let pesan = if n < 0 {
            format!("tidak bisa mengulang string sebanyak {} kali — jumlah pengulangan tidak boleh negatif", n)
        } else {
            let karakter = s.iter().filter(|b| *b & 0xC0 != 0x80).count();
            format!("hasil pengulangan kegedean: {} karakter x {} kali = sekitar {} byte \
                     (batasnya 256 MiB). Cek lagi angka pengulangannya", karakter, n, total)
        };
        jrg_panic(pesan.as_ptr(), pesan.len() as i64);
    }
    unsafe { emit_bytes(s.repeat(n as usize), out_ptr, out_len) };
}

/// `jrg_str_join` (C) yang hasilnya melewati 256 MiB — salinan `interpreter::value::pesan_gabung_kegedean`.
#[no_mangle]
pub extern "C" fn jrg_gabung_kegedean(n: i64, sp: *const u8, sl: i64, total: i64) -> ! {
    let k = unsafe { borrow_bytes(sp, sl) }.iter().filter(|b| *b & 0xC0 != 0x80).count();
    let pesan = format!("str::join: hasil penggabungan kegedean: {} elemen dengan pemisah {} karakter = sekitar {} byte \
        (batasnya 256 MiB). Cek lagi pemisah atau jumlah elemennya", n, k, total);
    jrg_panic(pesan.as_ptr(), pesan.len() as i64)
}

#[no_mangle]
pub extern "C" fn jrg_str_replace(
    sptr: *const u8, slen: i64, fptr: *const u8, flen: i64, tptr: *const u8, tlen: i64,
    out_ptr: *mut *const u8, out_len: *mut i64,
) {
    // Level byte.
    let s = unsafe { borrow_bytes(sptr, slen) };
    let from = unsafe { borrow_bytes(fptr, flen) };
    let to = unsafe { borrow_bytes(tptr, tlen) };
    // Hasil diukur sebelum dibangun, kalimatnya salinan `interpreter::value::pesan_ganti_kegedean`.
    if to.len() > from.len() {
        let n = if from.is_empty() { s.iter().filter(|b| *b & 0xC0 != 0x80).count() + 1 } else {
            let (mut n, mut i) = (0usize, 0usize);
            while let Some(k) = cari_byte(&s[i..], from) { n += 1; i += k + from.len(); }
            n
        } as i128;
        let total = (s.len() as i128).saturating_add(n.saturating_mul((to.len() - from.len()) as i128));
        if total > 256 * 1024 * 1024 {
            let k = to.iter().filter(|b| *b & 0xC0 != 0x80).count();
            let pesan = format!("str::replace: hasil penggantian kegedean: {} kemunculan x {} karakter pengganti = \
                sekitar {} byte (batasnya 256 MiB). Cek lagi pengganti atau polanya", n, k, total);
            jrg_panic(pesan.as_ptr(), pesan.len() as i64);
        }
    }
    if from.is_empty() {
        // Pola kosong menyisipkan penggantinya di setiap BATAS KARAKTER, termasuk di
        // awal dan di akhir — `replace("aé漢", "", "-")` menghasilkan `-a-é-漢-`.
        let mut out: Vec<u8> = Vec::with_capacity(s.len() + to.len());
        for (i, b) in s.iter().enumerate() {
            if b & 0xC0 != 0x80 {
                out.extend_from_slice(to);
            }
            let _ = i;
            out.push(*b);
        }
        out.extend_from_slice(to);
        unsafe { emit_bytes(out, out_ptr, out_len) };
        return;
    }
    let mut out: Vec<u8> = Vec::with_capacity(s.len());
    let mut i = 0usize;
    while i < s.len() {
        match cari_byte(&s[i..], from) {
            Some(k) => {
                out.extend_from_slice(&s[i..i + k]);
                out.extend_from_slice(to);
                i += k + from.len();
            }
            None => {
                out.extend_from_slice(&s[i..]);
                break;
            }
        }
    }
    unsafe { emit_bytes(out, out_ptr, out_len) };
}

/// One-entry memo for `jrg_str_char_at`: the last string it looked at
/// (already UTF-8-validated) plus the `(char index, byte offset)` its scan …
struct CharAtCursor {
    s: Option<&'static str>,
    ptr: *const u8,
    len: i64,
    char_idx: i64,
    byte_off: usize,
}
static mut CHAR_AT_CURSOR: CharAtCursor = CharAtCursor {
    s: None,
    ptr: core::ptr::null(),
    len: 0,
    char_idx: 0,
    byte_off: 0,
};

/// Returns the Unicode scalar at char index `idx` (0-based), or 0 if out of
/// range (callers are expected to bounds-check against `jrg_str_char_count` …
#[no_mangle]
pub extern "C" fn jrg_str_slice(
    ptr: *const u8,
    len: i64,
    lo: i64,
    hi: i64,
    out_ptr: *mut *const u8,
    out_len: *mut i64,
) {
    let s = unsafe { borrow_str(ptr, len) };
    let lo = lo.max(0) as usize;
    let hi = hi.max(0) as usize;

    let mut byte_lo = s.len();
    let mut byte_hi = s.len();
    let mut i = 0usize;
    for (off, _) in s.char_indices() {
        if i == lo { byte_lo = off; }
        if i == hi { byte_hi = off; break; }
        i += 1;
    }
    if lo >= hi || byte_lo > byte_hi {
        unsafe {
            *out_ptr = s.as_ptr();
            *out_len = 0;
        }
        return;
    }
    let potongan = &s[byte_lo..byte_hi];
    unsafe {
        *out_ptr = potongan.as_ptr();
        *out_len = potongan.len() as i64;
    }
}

#[no_mangle]
pub extern "C" fn jrg_str_char_at(ptr: *const u8, len: i64, idx: i64) -> u32 {
    if idx < 0 { return 0; }
    unsafe {
        if jrg_teks_memo_p == ptr && jrg_teks_memo_l == len && jrg_teks_memo_n == len && !ptr.is_null() {
            return if idx < len { *ptr.add(idx as usize) as u32 } else { 0 };
        }
    }
    let target = idx;

    // Reuse the memo when this is the same string as last time; otherwise
    // validate it once and start a fresh memo.
    let (s, mut char_idx, mut byte_off) = unsafe {
        let cursor = &*core::ptr::addr_of!(CHAR_AT_CURSOR);
        match cursor.s {
            Some(cached) if cursor.ptr == ptr && cursor.len == len => {
                if cursor.char_idx <= target {
                    (cached, cursor.char_idx, cursor.byte_off)
                } else {
                    (cached, 0i64, 0usize) // backward seek: rescan from the start
                }
            }
            _ => (borrow_str(ptr, len), 0i64, 0usize),
        }
    };

    let found = loop {
        if byte_off >= s.len() {
            break None;
        }
        // `s` is validated UTF-8 and `byte_off` only ever advances by whole
        // `len_utf8()` steps from 0, so it always sits on a char boundary
        // and this decode cannot fail.
        let c = match s[byte_off..].chars().next() {
            Some(c) => c,
            None => break None,
        };
        if char_idx == target {
            break Some((c as u32, char_idx, byte_off));
        }
        byte_off += c.len_utf8();
        char_idx += 1;
    };

    unsafe {
        let cursor = &mut *core::ptr::addr_of_mut!(CHAR_AT_CURSOR);
        cursor.s = Some(s);
        cursor.ptr = ptr;
        cursor.len = len;
        match found {
            // Park the memo exactly on the char just returned, so the next
            // index in a forward scan is one decode away.
            Some((_, ci, bo)) => { cursor.char_idx = ci; cursor.byte_off = bo; }
            // Ran off the end: keep the string cached (still validated) but
            // reset the position so a later in-range index is found.
            None => { cursor.char_idx = 0; cursor.byte_off = 0; }
        }
    }
    found.map(|(c, _, _)| c).unwrap_or(0)
}

/// UTF-8 decode-one-char-and-advance, used to lower `for i, c in some_str`.
#[no_mangle]
pub extern "C" fn jrg_str_next_char(
    ptr: *const u8, len: i64, offset: i64,
    out_cp: *mut u32, out_next_offset: *mut i64,
) -> i32 {
    // Cuma jendela 4 bita di `offset` yang dibaca: `borrow_str` memvalidasi SELURUH teks, jadi tiap langkah
    // `for c in s` dulu O(panjang) — perulangan atas teks di biner LLVM kuadrat.
    if ptr.is_null() || len <= 0 { return 0; }
    let bita = unsafe { core::slice::from_raw_parts(ptr, len as usize) };
    let off = if offset < 0 { 0usize } else { offset as usize };
    if off >= bita.len() {
        return 0;
    }
    let jendela = &bita[off..bita.len().min(off + 4)];
    let sah = match core::str::from_utf8(jendela) {
        Ok(t) => t,
        Err(e) => unsafe { core::str::from_utf8_unchecked(&jendela[..e.valid_up_to()]) },
    };
    match sah.chars().next() {
        Some(c) => {
            unsafe {
                *out_cp = c as u32;
                *out_next_offset = (off + c.len_utf8()) as i64;
            }
            1
        }
        None => 0,
    }
}

// ─────────────────────────────────────────────────────────────────────────
// Panics — every one prints to stderr and terminates the process with exit …

/// Sama dengan interpreter dan `--vm`: galat saat jalan keluar dengan 1 (dulu 101, konvensi panik Rust).
const PANIC_EXIT_CODE: i32 = 1;

#[no_mangle]
pub extern "C" fn jrg_panic(ptr: *const u8, len: i64) -> ! {
    let s = unsafe { borrow_str(ptr, len) };
    flush_stdout();
    eprint_line(format_args!("{}", s));
    mati()
}

// ── Mode `--uji` (`llvm::uji`): templat kalimatnya dirakit `jrgc` dari `crate::uji` ──

static mut UJI: (i64, i64) = (0, 0);

/// Laporan satu tes. `rc` 0 = lulus; selain itu `pesan` kalimat galatnya, dan situsnya masih di `PANIK`
/// (`mati` menitipkan galat badan tugas tanpa mengosongkannya). `baris[situs - 1]` 0 = tanpa baris.
#[no_mangle]
pub unsafe extern "C" fn jrg_uji_lapor(rc: i32, pp: *const u8, pl: i64, okp: *const u8, okl: i64,
    gp: *const u8, gl: i64, gbp: *const u8, gbl: i64, baris: *const i32, n: *const i32) {
    let situs = ambil_situs();
    let uji = &mut *core::ptr::addr_of_mut!(UJI);
    if rc == 0 {
        uji.0 += 1;
        write_out(&format!("{}\n", bahasa::t(borrow_str(okp, okl))), 0);
        return;
    }
    uji.1 += 1;
    // Sebabnya baris pertama yang tidak kosong, dirapikan — aturan `uji::baris_hasil`.
    let pesan = borrow_str(pp, pl);
    let sebab = pesan.lines().find(|l| !l.trim().is_empty()).unwrap_or("").trim();
    let b = if situs > 0 && situs <= *n { *baris.add((situs - 1) as usize) } else { 0 };
    let t = if b > 0 { borrow_str(gbp, gbl).replacen('\u{2}', &b.to_string(), 1) } else { borrow_str(gp, gl).to_string() };
    write_out(&format!("{}\n", bahasa::t(&t.replacen('\u{1}', sebab, 1))), 0);
}

/// `Galat` milik `tangkap` di IR (`codegen_korutin::daftar_galat`): field urut abjad.
#[repr(C)]
pub struct TeksMentah { p: *const u8, n: i64 }
#[repr(C)]
pub struct GalatTangkap { baris: i64, berkas: TeksMentah, kolom: i64, pesan: TeksMentah }

/// Isi `Galat` dari galat badan `tangkap`: kalimat pertamanya dalam bahasa pesan, lokasinya dari blok situs yang
/// dirender `jrgc` (`--> berkas:baris:kolom`), `""`/0/0 kalau tidak ada — aturan `interpreter::tangkap::rekam`.
#[no_mangle]
pub unsafe extern "C" fn jrg_tangkap_rekam(p: *const u8, n: i64, out: *mut GalatTangkap) {
    let situs = ambil_situs();
    let pesan = borrow_str(p, n);
    let kalimat = pesan.lines().find(|l| !l.trim().is_empty()).unwrap_or("").trim();
    let (mut berkas, mut baris, mut kolom) = (String::new(), 0i64, 0i64);
    let (isi, jml, teks) = SITUS;
    if situs > 0 && situs <= jml && !isi.is_null() {
        let [awal, panjang, _] = *isi.add((situs - 1) as usize);
        let b = core::slice::from_raw_parts(teks.add(awal as usize), panjang as usize);
        let blok = core::str::from_utf8(b).unwrap_or("");
        if let Some(i) = blok.find("--> ") {
            let lok = blok[i + 4..].split(|c: char| c == '\n' || c.is_whitespace()).next().unwrap_or("");
            let mut bagian = lok.rsplitn(3, ':');
            if let (Some(k), Some(l), Some(f)) = (bagian.next(), bagian.next(), bagian.next()) {
                if let (Ok(k), Ok(l)) = (k.parse::<i64>(), l.parse::<i64>()) { berkas = f.to_string(); baris = l; kolom = k; }
            }
        }
    }
    let o = &mut *out;
    o.baris = baris;
    o.kolom = kolom;
    emit_string(bahasa::t(kalimat), &mut o.pesan.p, &mut o.pesan.n);
    emit_string(berkas, &mut o.berkas.p, &mut o.berkas.n);
}

/// Rangkuman (`\u{3}` total, `\u{4}` lulus, `\u{5}` gagal); jawabannya kode keluar `main` buatan.
#[no_mangle]
pub unsafe extern "C" fn jrg_uji_akhir(tp: *const u8, tl: i64) -> i64 {
    let (l, g) = *core::ptr::addr_of!(UJI);
    let t = borrow_str(tp, tl).replacen('\u{3}', &(l + g).to_string(), 1)
        .replacen('\u{4}', &l.to_string(), 1).replacen('\u{5}', &g.to_string(), 1);
    write_out(&format!("{}\n", bahasa::t(&t)), 0);
    if g > 0 { 1 } else { 0 }
}

// ── Pesan panik ────────────────────────────────────────────────────────

#[no_mangle]
pub extern "C" fn jrg_panic_index_oob(idx: i64, len: i64) -> ! {
    jrg_panic_index_oob_jenis(idx, len, b"koleksi".as_ptr(), 7, b"elemen".as_ptr(), 6)
}

/// Versi yang menyebut JENIS koleksinya (`array`, `string`, `tuple`) dan
/// satuan isinya (`elemen`, `karakter`).
#[no_mangle]
pub extern "C" fn jrg_panic_index_oob_jenis(
    idx: i64, len: i64,
    jenis_ptr: *const u8, jenis_len: i64,
    satuan_ptr: *const u8, satuan_len: i64,
) -> ! {
    let jenis = unsafe { borrow_str(jenis_ptr, jenis_len) };
    let satuan = unsafe { borrow_str(satuan_ptr, satuan_len) };
    flush_stdout();
    if len == 0 {
        eprint_line(format_args!(
            "index [{}] di luar batas — {} ini kosong (0 {}), jadi belum ada index yang valid",
            idx, jenis, satuan
        ));
    } else {
        eprint_line(format_args!(
            "index [{}] di luar batas — {} ini isinya {} {} (index valid: 0..{}, atau -1..-{} kalau mau hitung dari belakang)",
            idx, jenis, len, satuan, len - 1, len
        ));
    }
    mati()
}

#[no_mangle]
pub extern "C" fn jrg_panic_slice_oob(lo: i64, hi: i64, len: i64) -> ! {
    flush_stdout();
    // Urutan dan kalimatnya sama dengan `Interpreter::slice_bound`/`slice_bounds`: awal, akhir, lalu urutan.
    let pos = |b: i64| if b < 0 { b + len } else { b };
    let (s, e) = (pos(lo), pos(hi));
    for (sisi, mentah, p) in [("awal", lo, s), ("akhir", hi, e)] {
        if p < 0 || p > len {
            eprint_line(format_args!(
                "batas {} potongan [{}] di luar jangkauan — panjangnya {}, jadi batas yang sah 0..{} (atau -1..{} kalau dihitung dari belakang)",
                sisi, mentah, len, len, -len));
            mati()
        }
    }
    eprint_line(format_args!(
        "potongan [{}:{}] terbalik — batas awal ({}) lebih besar dari batas akhir ({}); tulis yang kecil dulu, mis. [{}:{}]",
        s, e, s, e, e, s));
    mati()
}

/// Kunci yang tidak ada di `d[k]`: kalimatnya sama dengan `galat_index::key_hilang` (urut, paling banyak 12 nama).
#[no_mangle]
pub unsafe extern "C" fn jrg_panic_kunci_hilang(ptr: *const u8, len: i64, stride: i64, kp: *const u8, kl: i64) -> ! {
    flush_stdout();
    let mut ada: Vec<&[u8]> = (0..len.max(0)).map(|i| kunci_di(ptr, i, stride)).collect();
    ada.sort_unstable();
    let kunci = String::from_utf8_lossy(borrow_bytes(kp, kl));
    let nama: Vec<String> = ada.iter().take(12).map(|k| String::from_utf8_lossy(k).into_owned()).collect();
    let ekor = if ada.is_empty() { " — belum ada key sama sekali di sini".to_string() }
        else if ada.len() <= 12 { format!(" — key yang ada: {}", nama.join(", ")) }
        else { format!(" — key yang ada: {}, dan {} lagi", nama.join(", "), ada.len() - 12) };
    eprint_line(format_args!("key `{}` tidak ada di dict ini{}", kunci, ekor));
    mati()
}

/// `d.k` atas dict tanpa kunci itu: `depan` + daftar kunci (urut) + `belakang`, seperti acuannya.
#[no_mangle]
pub unsafe extern "C" fn jrg_panic_field_dict(ptr: *const u8, len: i64, stride: i64,
    ap: *const u8, al: i64, bp: *const u8, bl: i64) -> ! {
    flush_stdout();
    let mut ada: Vec<&[u8]> = (0..len.max(0)).map(|i| kunci_di(ptr, i, stride)).collect();
    ada.sort_unstable();
    let nama: Vec<String> = ada.iter().map(|k| String::from_utf8_lossy(k).into_owned()).collect();
    let tengah = if nama.is_empty() { String::new() } else { format!(" (kalau maksudnya field/key, yang ada: {})", nama.join(", ")) };
    eprint_line(format_args!("{}{}{}", String::from_utf8_lossy(borrow_bytes(ap, al)), tengah, String::from_utf8_lossy(borrow_bytes(bp, bl))));
    mati()
}

#[no_mangle]
pub extern "C" fn jrg_panic_div_by_zero(kiri: i64, sisa: i32) -> ! {
    flush_stdout();
    // Kalimatnya sama dengan `interpreter::pesan_bagi_nol` — `%` punya kalimatnya sendiri.
    if sisa != 0 {
        eprint_line(format_args!(
            "`{} % 0` — nggak bisa cari sisa bagi dengan nol. Cek lagi angka pembaginya sebelum dipakai `%`", kiri));
    } else {
        eprint_line(format_args!(
            "`{} / 0` — nggak bisa bagi dengan nol, hasilnya nggak pernah terdefinisi. Cek lagi angka pembaginya sebelum dipakai bagi", kiri));
    }
    mati()
}

/// Geseran yang tidak sah. Dua kalimat pertama sama dengan `Interpreter::geser_terperiksa`;
/// yang ketiga milik backend ini: hasilnya ada di 128 bit acuan, tidak di lebar di sini.
#[no_mangle]
pub extern "C" fn jrg_panic_geser(x: i64, y: i64, bendera: i32, bit: i32) -> ! {
    flush_stdout();
    // Bit 0: ke kiri; bit 1: jumlah geserannya tak bertanda (dicetak sebagai `u64`).
    let ke_kiri = bendera & 1;
    let y: i128 = if bendera & 2 != 0 { y as u64 as i128 } else { y as i128 };
    let (op, balik) = if ke_kiri != 0 { ("<<", ">>") } else { (">>", "<<") };
    // `bit` negatif berarti tipe tak bertanda; hasilnya dihitung seperti acuan, di 128 bit.
    let (lebar, ekor) = if bit < 0 {
        (-bit, " bit tak bertanda backend LLVM (dua mesin lain menghitung di 128 bit) — jalankan tanpa `--emit-llvm`, atau pakai float")
    } else {
        (bit, " bit bertanda backend LLVM (dua mesin lain menghitung di 128 bit) — jalankan tanpa `--emit-llvm`, atau pakai float")
    };
    let xs = if bit < 0 { x as u64 as i128 } else { x as i128 };
    if y < 0 {
        eprint_line(format_args!(
            "`{} {} {}` — jumlah geseran tidak boleh negatif; kalau maksudnya menggeser ke arah sebaliknya, pakai `{}` dengan jumlah positif",
            xs, op, y, balik));
    } else if y >= 128 {
        eprint_line(format_args!(
            "`{} {} {}` — integer JRG cuma 128 bit, jadi menggeser {} kali tidak punya arti (semua bitnya sudah keluar jauh sebelum itu)",
            xs, op, y, y));
    } else {
        let h = if ke_kiri != 0 { xs.wrapping_shl(y as u32) } else { xs >> y };
        eprint_line(format_args!(
            "hasil `{} {} {}` = {} tidak muat di bilangan bulat {}{}", xs, op, y, h, lebar, ekor));
    }
    mati()
}

/// `+`/`-`/`*` yang hasilnya tidak muat di lebar tipenya. Hasil sebenarnya dihitung ulang
/// di 128 bit supaya pesannya menyebut angka yang dimaksud penulisnya.
#[no_mangle]
pub extern "C" fn jrg_panic_luber(a: i64, b: i64, op: i32, bit: i32, bertanda: i32) -> ! {
    luber("", a, b, op, bit, bertanda)
}

/// Sama dengan `jrg_panic_luber`, berawalan nama builtin yang menghitungnya (`atomic::add: `).
#[no_mangle]
pub extern "C" fn jrg_panic_luber_awal(p: *const u8, n: i64, a: i64, b: i64, op: i32, bit: i32, bertanda: i32) -> ! {
    let awal = unsafe { core::str::from_utf8_unchecked(core::slice::from_raw_parts(p, n as usize)) };
    luber(awal, a, b, op, bit, bertanda)
}

fn luber(awal: &str, a: i64, b: i64, op: i32, bit: i32, bertanda: i32) -> ! {
    let (x, y) = if bertanda != 0 { (a as i128, b as i128) } else { (a as u64 as i128, b as u64 as i128) };
    let (simbol, hasil) = match op {
        0 => ("+", x.checked_add(y)),
        1 => ("-", x.checked_sub(y)),
        3 => ("/", x.checked_div(y)),
        _ => ("*", x.checked_mul(y)),
    };
    // Ekor kalimat ditulis utuh per jenis: tabel terjemahan biner cuma memuat potongan yang ada sebagai literal.
    let (ekor_bagi, ekor_bungkus, ekor_besar) = if bertanda != 0 {
        (" bit bertanda backend LLVM (dua mesin lain menghitung di 128 bit) — jalankan tanpa `--emit-llvm`, atau pakai float",
         " bit bertanda backend LLVM (dua mesin lain menghitung di 128 bit) — jalankan tanpa `--emit-llvm`, pakai float, \
          atau tulis `math::wrap_add`/`wrap_sub`/`wrap_mul` kalau memang ingin membungkus di 64 bit",
         " bit bertanda backend LLVM")
    } else {
        (" bit tak bertanda backend LLVM (dua mesin lain menghitung di 128 bit) — jalankan tanpa `--emit-llvm`, atau pakai float",
         " bit tak bertanda backend LLVM (dua mesin lain menghitung di 128 bit) — jalankan tanpa `--emit-llvm`, pakai float, \
          atau tulis `math::wrap_add`/`wrap_sub`/`wrap_mul` kalau memang ingin membungkus di 64 bit",
         " bit tak bertanda backend LLVM")
    };
    flush_stdout();
    match hasil {
        Some(h) if bit <= 64 && op == 3 => eprint_line(format_args!(
            "{}hasil `{} {} {}` = {} tidak muat di bilangan bulat {}{}", awal, x, simbol, y, h, bit, ekor_bagi)),
        Some(h) if bit <= 64 => eprint_line(format_args!(
            "{}hasil `{} {} {}` = {} tidak muat di bilangan bulat {}{}", awal, x, simbol, y, h, bit, ekor_bungkus)),
        _ => eprint_line(format_args!(
            "{}hasil `{} {} {}` kelewat besar buat bilangan bulat {}{}", awal, x, simbol, y, bit, ekor_besar)),
    }
    mati()
}

#[no_mangle]
pub extern "C" fn jrg_panic_unwrap_none() -> ! {
    flush_stdout();
    eprint_line(format_args!("unwrap() pada Option::None"));
    mati()
}

#[no_mangle]
pub extern "C" fn jrg_panic_unwrap_err(ptr: *const u8, len: i64) -> ! {
    let s = unsafe { borrow_str(ptr, len) };
    flush_stdout();
    eprint_line(format_args!("unwrap() pada Result::Err: {}", s));
    mati()
}

/// Nilai panjang dipotong seperti acuan (`galat_index::potong_nilai`): 60 karakter, lalu jumlah aslinya.
fn potong_nilai(v: &str) -> String {
    let n = v.chars().count();
    if n <= 60 { return v.to_string(); }
    let mut s: String = v.chars().take(60).collect();
    s.push_str(&format!("… ({} karakter)", n));
    s
}

/// `match` tanpa lengan yang cocok: templat acuan (`pesan_match_tak_cocok`) dengan `\u{1}` di tempat nilainya.
#[no_mangle]
pub extern "C" fn jrg_panic_match(tp: *const u8, tl: i64, vp: *const u8, vl: i64) -> ! {
    let (t, v) = unsafe { (borrow_str(tp, tl), borrow_str(vp, vl)) };
    flush_stdout();
    eprint_line(format_args!("{}", t.replacen('\u{1}', &potong_nilai(v), 1)));
    mati()
}

/// `assert_eq` gagal, kalimat acuan (`interpreter::pesan_assert_eq`); `tl < 0`: tanpa argumen ketiga.
#[no_mangle]
pub extern "C" fn jrg_panic_assert_eq(
    kp: *const u8, kl: i64, ktp: *const u8, ktl: i64,
    np: *const u8, nl: i64, ntp: *const u8, ntl: i64, tp: *const u8, tl: i64,
) -> ! {
    let t = |p, l| unsafe { borrow_str(p, l) };
    let ekor = if tl < 0 { String::new() } else { format!(" — {}", t(tp, tl)) };
    flush_stdout();
    eprint_line(format_args!("assert_eq gagal — kiri `{}` ({}), kanan `{}` ({}){}",
        potong_nilai(t(kp, kl)), t(ktp, ktl), potong_nilai(t(np, nl)), t(ntp, ntl), ekor));
    mati()
}

#[no_mangle]
pub extern "C" fn jrg_assert_fail(ptr: *const u8, len: i64) -> ! {
    let s = unsafe { borrow_str(ptr, len) };
    flush_stdout();
    eprint_line(format_args!("assert gagal: {}", s));
    mati()
}

// ─────────────────────────────────────────────────────────────────────────
// Misc builtins
// ─────────────────────────────────────────────────────────────────────────

#[no_mangle]
pub extern "C" fn jrg_exit(code: i32) -> ! {
    flush_stdout();
    unsafe { exit(code) }
}

// ─── konversi ────────────────────────────────────────────────────────────
// Kalimatnya dibangun jrgc saat kompilasi dari `interpreter::konversi`; di sini
// cuma NILAINYA yang disisipkan, dicetak dengan cara acuan.

fn panik_sisip(pre: (*const u8, i64), nilai: &dyn fmt::Display, suf: (*const u8, i64)) -> ! {
    let pre = unsafe { borrow_str(pre.0, pre.1) };
    let suf = unsafe { borrow_str(suf.0, suf.1) };
    flush_stdout();
    eprint_line(format_args!("{}{}{}", pre, nilai, suf));
    mati()
}

#[no_mangle]
pub extern "C" fn jrg_panic_sisip_bulat(
    pre_ptr: *const u8, pre_len: i64, lo: u64, hi: u64, tak_bertanda: i32,
    suf_ptr: *const u8, suf_len: i64,
) -> ! {
    let u = ((hi as u128) << 64) | (lo as u128);
    if tak_bertanda != 0 {
        panik_sisip((pre_ptr, pre_len), &u, (suf_ptr, suf_len))
    } else {
        panik_sisip((pre_ptr, pre_len), &(u as i128), (suf_ptr, suf_len))
    }
}

#[no_mangle]
pub extern "C" fn jrg_panic_sisip_f64(
    pre_ptr: *const u8, pre_len: i64, v: f64, suf_ptr: *const u8, suf_len: i64,
) -> ! {
    panik_sisip((pre_ptr, pre_len), &format_f64_jrg(v), (suf_ptr, suf_len))
}

#[no_mangle]
pub extern "C" fn jrg_panic_sisip_rune(
    pre_ptr: *const u8, pre_len: i64, cp: u32, suf_ptr: *const u8, suf_len: i64,
) -> ! {
    let c = char::from_u32(cp).unwrap_or('\u{FFFD}');
    panik_sisip((pre_ptr, pre_len), &c, (suf_ptr, suf_len))
}

/// Teksnya dicetak sesudah di-trim, sama dengan yang disebut acuannya.
#[no_mangle]
pub extern "C" fn jrg_panic_sisip_teks(
    pre_ptr: *const u8, pre_len: i64, s_ptr: *const u8, s_len: i64,
    suf_ptr: *const u8, suf_len: i64,
) -> ! {
    let t = kutip_inti::kutip(unsafe { borrow_str(s_ptr, s_len) }.trim());
    panik_sisip((pre_ptr, pre_len), &t, (suf_ptr, suf_len))
}

/// Teks → bilangan bulat 128 bit. Kodenya urutan `GagalTeksBulat` milik acuan:
/// 0 berhasil, 1 kosong, 2 di luar 128 bit, 3 bukan bilangan bulat, 4 bukan
/// bilangan bulat tapi terbaca sebagai pecahan.
#[no_mangle]
pub extern "C" fn jrg_urai_bulat(ptr: *const u8, len: i64, out_lo: *mut u64, out_hi: *mut u64) -> i32 {
    use core::num::IntErrorKind;
    let t = unsafe { borrow_str(ptr, len) }.trim();
    match t.parse::<i128>() {
        Ok(v) => {
            let u = v as u128;
            unsafe { *out_lo = u as u64; *out_hi = (u >> 64) as u64; }
            0
        }
        Err(e) => match e.kind() {
            IntErrorKind::Empty => 1,
            // Sama dengan acuan: luapan cuma kalau semuanya digit (`777…7x` bukan bilangan).
            IntErrorKind::PosOverflow | IntErrorKind::NegOverflow
                if t.strip_prefix(['+', '-']).unwrap_or(t).bytes().all(|b| b.is_ascii_digit()) => 2,
            _ if t.parse::<f64>().is_ok() => 4,
            _ => 3,
        },
    }
}

/// Teks → pecahan: 0 berhasil, 1 kosong, 2 bukan angka (`GagalTeksPecahan`).
#[no_mangle]
pub extern "C" fn jrg_urai_pecahan(ptr: *const u8, len: i64, out: *mut f64) -> i32 {
    let t = unsafe { borrow_str(ptr, len) }.trim();
    if t.is_empty() { return 1; }
    match t.parse::<f64>() {
        Ok(v) => { unsafe { *out = v }; 0 }
        Err(_) => 2,
    }
}

/// Read one byte from stdin.
fn read_byte() -> Option<u8> {
    let mut b = 0u8;
    loop {
        let n = unsafe { read(FD_STDIN, &mut b as *mut u8, 1) };
        if n == 1 {
            return Some(b);
        }
        if n == 0 {
            return None; // EOF
        }
        if n < 0 {
            return None; // error
        }
    }
}

/// Satu baris stdin tanpa `\n`/`\r\n`, seperti `tok()` acuan. 0 = EOF (keluaran tidak disentuh), 1 = berhasil,
/// 2 = bukan UTF-8, 3 = lebih dari 256 MiB tanpa baris baru; kalimat 2 dan 3 disisipkan codegen (Fase AMAN-68).
#[no_mangle]
pub extern "C" fn jrg_read_line(out_ptr: *mut *const u8, out_len: *mut i64) -> i32 {
    let mut bytes: Vec<u8> = Vec::new();
    let mut saw_any = false;
    while let Some(b) = read_byte() {
        saw_any = true;
        if b == b'\n' {
            break;
        }
        if bytes.len() >= 256 << 20 { return 3; }
        bytes.push(b);
    }
    if !saw_any {
        return 0; // EOF, nothing read
    }
    if bytes.last() == Some(&b'\r') {
        bytes.pop();
    }
    match String::from_utf8(bytes) {
        Ok(line) => {
            unsafe { emit_string(line, out_ptr, out_len) };
            1
        }
        Err(_) => 2,
    }
}

/// Reads all remaining stdin as one string (used by any future `read_all`
/// builtin); exposed now since it's a one-liner over the same plumbing.
#[no_mangle]
pub extern "C" fn jrg_read_all(out_ptr: *mut *const u8, out_len: *mut i64) -> i32 {
    let mut bytes: Vec<u8> = Vec::new();
    let mut chunk = [0u8; 8192];
    loop {
        let n = unsafe { read(FD_STDIN, chunk.as_mut_ptr(), chunk.len()) };
        if n <= 0 {
            break;
        }
        bytes.extend_from_slice(&chunk[..n as usize]);
    }
    match String::from_utf8(bytes) {
        Ok(buf) => { unsafe { emit_string(buf, out_ptr, out_len) }; 1 }
        Err(_) => 0,
    }
}

#[no_mangle]
pub extern "C" fn jrg_ipow_i64(base: i64, exp: i64) -> i64 {
    if exp < 0 {
        flush_stdout();
        eprint_line(format_args!(
            "`{} ** {}`: pangkat negatif menjawab pecahan, sedangkan di backend LLVM `int ** int` \
             bertipe `int` kecuali eksponennya ditulis negatif langsung (`2 ** -1`) — tulis \
             `(x as float) ** n` (dua mesin lain menjawab pecahan di sini)", base, exp));
        mati()
    }
    // Dulu `exp as u32` memotong (2 ** 4294967296 → 1) dan hasilnya membungkus 64 bit.
    match base {
        0 => return if exp == 0 { 1 } else { 0 },
        1 => return 1,
        -1 => return if exp % 2 == 0 { 1 } else { -1 },
        _ => {}
    }
    let mut acc: i128 = 1;
    for _ in 0..exp {
        acc = match acc.checked_mul(base as i128) {
            Some(v) => v,
            None => {
                flush_stdout();
                eprint_line(format_args!(
                    "hasil `{} ** {}` kelewat besar buat integer — integer JRG maksimal 128 bit \
                     (kira-kira 1.7e38). Kalau memang butuh angka sebesar itu, pakai float \
                     (mis. `{}.0 ** {}.0`), tapi ingat float tidak eksak untuk bilangan bulat besar",
                    base, exp, base, exp));
                mati()
            }
        };
    }
    match i64::try_from(acc) {
        Ok(v) => v,
        Err(_) => {
            flush_stdout();
            eprint_line(format_args!(
                "hasil `{} ** {}` = {} tidak muat di `int` 64 bit backend LLVM (acuannya 128 bit) \
                 — jalankan tanpa `--emit-llvm`, atau pakai float", base, exp, acc));
            mati()
        }
    }
}

#[no_mangle]
pub extern "C" fn jrg_fact_i64(n: i64) -> i64 {
    if n < 0 {
        flush_stdout();
        eprint_line(format_args!(
            "math::factorial: n harus >= 0 (dapat {})",
            n
        ));
        mati()
    }
    // Dihitung 128 bit seperti acuan; dulu membungkus di 64 bit (`factorial(40)` → negatif).
    let mut acc: i128 = 1;
    let mut i: i64 = 2;
    while i <= n {
        acc = match acc.checked_mul(i as i128) {
            Some(v) => v,
            None => {
                flush_stdout();
                eprint_line(format_args!(
                    "math::factorial({}) kelewat besar buat integer 128 bit — mulai kelewat di \
                     sekitar {}!. Pakai float kalau cuma butuh perkiraan besarannya", n, i));
                mati()
            }
        };
        i += 1;
    }
    match i64::try_from(acc) {
        Ok(v) => v,
        Err(_) => {
            flush_stdout();
            eprint_line(format_args!(
                "math::factorial({}) = {} tidak muat di `int` 64 bit backend LLVM (acuannya 128 \
                 bit) — jalankan tanpa `--emit-llvm`, atau pakai float", n, acc));
            mati()
        }
    }
}

fn fpb_u64(a: i64, b: i64) -> u64 {
    let (mut a, mut b) = (a.unsigned_abs(), b.unsigned_abs());
    while b != 0 { let t = b; b = a % b; a = t; }
    a
}

/// Hasil `math::gcd`/`lcm` yang benar tapi di luar 64 bit: dua mesin lain menjawabnya (128 bit).
fn hasil_64_atau_mati(nama: &str, h: u128) -> i64 {
    if h <= i64::MAX as u128 { return h as i64; }
    flush_stdout();
    eprint_line(format_args!(
        "{}: hasilnya {} tidak muat di bilangan bulat 64 bit bertanda backend LLVM (dua mesin lain \
         menghitung di 128 bit) — jalankan tanpa `--emit-llvm`, atau pakai float", nama, h));
    mati()
}

#[no_mangle]
pub extern "C" fn jrg_gcd_i64(a: i64, b: i64) -> i64 {
    hasil_64_atau_mati("math::gcd", fpb_u64(a, b) as u128)
}

#[no_mangle]
pub extern "C" fn jrg_lcm_i64(a: i64, b: i64) -> i64 {
    if a == 0 || b == 0 { return 0; }
    let g = fpb_u64(a, b) as u128;
    hasil_64_atau_mati("math::lcm", a.unsigned_abs() as u128 / g * b.unsigned_abs() as u128)
}

#[no_mangle]
pub extern "C" fn jrg_sign_f64(v: f64) -> f64 {
    if v.is_nan() { v } else if v > 0.0 { 1.0 } else if v < 0.0 { -1.0 } else { 0.0 }
}

#[no_mangle]
pub extern "C" fn jrg_sign_i64(v: i64) -> i64 {
    if v > 0 { 1 } else if v < 0 { -1 } else { 0 }
}

// ─────────────────────────────────────────────────────────────────────────
// Tests

#[cfg(test)]
mod tests {
    use super::*;

    fn char_at(s: &str, idx: i64) -> u32 {
        jrg_str_char_at(s.as_ptr(), s.len() as i64, idx)
    }

    /// The optimized `char_at` keeps a one-entry memo of the last string and
    /// position it visited.
    fn assert_matches_naive(s: &str) {
        let n = s.chars().count() as i64;
        // forward scan — the fast path the memo exists for
        for i in 0..n {
            let want = s.chars().nth(i as usize).unwrap() as u32;
            assert_eq!(char_at(s, i), want, "maju: {:?} idx {}", s, i);
        }
        // backward scan — every call misses the memo's forward assumption
        for i in (0..n).rev() {
            let want = s.chars().nth(i as usize).unwrap() as u32;
            assert_eq!(char_at(s, i), want, "mundur: {:?} idx {}", s, i);
        }
        // out of range and negative both yield 0, as before
        assert_eq!(char_at(s, n), 0, "tepat di ujung: {:?}", s);
        assert_eq!(char_at(s, n + 50), 0, "jauh di luar: {:?}", s);
        assert_eq!(char_at(s, -1), 0, "index negatif: {:?}", s);
        // ...and an in-range index still works after an out-of-range one
        if n > 0 {
            let want = s.chars().next().unwrap() as u32;
            assert_eq!(char_at(s, 0), want, "setelah OOB: {:?}", s);
        }
    }

    #[test]
    fn char_at_matches_naive_for_ascii_and_unicode() {
        assert_matches_naive("");
        assert_matches_naive("a");
        assert_matches_naive("hello world");
        assert_matches_naive("héllo wörld");        // 2-byte
        assert_matches_naive("snowman ☃ here");     // 3-byte
        assert_matches_naive("math 𝔘 sym");         // 4-byte
        assert_matches_naive("mix é☃𝔘 aZ9");        // all widths together
    }

    /// Alternating between two strings makes every call a memo miss, which
    /// must fall back to a full rescan rather than reusing the other
    /// string's cached byte offset.
    #[test]
    fn char_at_interleaved_across_strings_is_correct() {
        let a = "abcdef";
        let b = "héllo☃";
        let an = a.chars().count() as i64;
        for i in 0..an {
            assert_eq!(char_at(a, i), a.chars().nth(i as usize).unwrap() as u32);
            assert_eq!(char_at(b, i), b.chars().nth(i as usize).unwrap() as u32);
        }
    }

    /// Reading the same index repeatedly must be stable — the memo parks on
    /// the char it returned, so an off-by-one would show up immediately.
    #[test]
    fn char_at_repeated_index_is_stable() {
        let s = "héllo☃𝔘";
        for _ in 0..5 {
            assert_eq!(char_at(s, 0), 'h' as u32);
            assert_eq!(char_at(s, 1), 'é' as u32);
            assert_eq!(char_at(s, 5), '☃' as u32);
            assert_eq!(char_at(s, 5), '☃' as u32);
            assert_eq!(char_at(s, 6), '𝔘' as u32);
        }
    }

    /// `emit_string` leaks the buffer without shrinking it; the caller only
    /// ever sees `(ptr, len)`, so spare capacity must not leak into `len`.
    #[test]
    fn emit_string_reports_exact_length_not_capacity() {
        let mut s = String::with_capacity(128);
        s.push_str("héllo");
        let expected = s.clone();
        let mut ptr: *const u8 = core::ptr::null();
        let mut len: i64 = 0;
        unsafe { emit_string(s, &mut ptr, &mut len) };
        assert_eq!(len, expected.len() as i64);
        let got = unsafe { borrow_str(ptr, len) };
        assert_eq!(got, expected);
    }

    #[test]
    fn emit_string_handles_empty_without_null_pointer() {
        let mut ptr: *const u8 = core::ptr::null();
        let mut len: i64 = -1;
        unsafe { emit_string(String::new(), &mut ptr, &mut len) };
        assert_eq!(len, 0);
        assert!(!ptr.is_null(), "pointer kosong harus tetap non-null");
        assert_eq!(unsafe { borrow_str(ptr, len) }, "");
    }
}

/// Pecah `s` menurut `sep`, hasilnya buffer `{ ptr, i64 }` sebanyak potongan.
#[no_mangle]
pub extern "C" fn jrg_str_split(
    sptr: *const u8, slen: i64,
    pptr: *const u8, plen: i64,
    out_ptr: *mut *const u8, out_len: *mut i64,
) {
    let s = unsafe { borrow_str(sptr, slen) };
    let sep = unsafe { borrow_str(pptr, plen) };
    let bagian: Vec<&str> = s.split(sep).collect();

    let n = bagian.len();
    let byte = n.saturating_mul(core::mem::size_of::<KunciStr>());
    let buf = jrg_alloc(byte as i64, 8) as *mut KunciStr;
    for (i, b) in bagian.iter().enumerate() {
        unsafe {
            core::ptr::write(buf.add(i), KunciStr { p: b.as_ptr(), n: b.len() as i64 });
        }
    }
    unsafe {
        *out_ptr = buf as *const u8;
        *out_len = n as i64;
    }
}

// ── `defer` ─────────────────────────────────────────────────────────────

#[repr(C)]
#[derive(Clone, Copy)]
pub struct EntriTunda {
    pub jalan: extern "C" fn(*mut u8),
    pub arg: *mut u8,
}

#[repr(C)]
pub struct DaftarTunda {
    pub ptr: *mut EntriTunda,
    pub len: i64,
    pub kap: i64,
}

/// Tumpukan `defer` korutin yang sedang jalan; `korutin.c` menukarnya tiap pindah.
#[no_mangle]
pub static mut jrg_tunda_kini: DaftarTunda =
    DaftarTunda { ptr: core::ptr::null_mut(), len: 0, kap: 0 };

/// Tinggi tumpukan saat sebuah fungsi masuk; ia menjalankan sampai ke sini saat pulang.
#[no_mangle]
pub extern "C" fn jrg_tunda_tinggi() -> i64 {
    unsafe { (*core::ptr::addr_of!(jrg_tunda_kini)).len }
}

#[no_mangle]
pub extern "C" fn jrg_tunda_push(jalan: extern "C" fn(*mut u8), arg: *mut u8) {
    let d = unsafe { &mut *core::ptr::addr_of_mut!(jrg_tunda_kini) };
    if d.len == d.kap {
        let kap_baru = if d.kap == 0 { 8 } else { d.kap * 2 };
        let byte = (kap_baru as usize) * core::mem::size_of::<EntriTunda>();
        let baru = jrg_alloc(byte as i64, 8) as *mut EntriTunda;
        if d.len > 0 {
            unsafe { core::ptr::copy_nonoverlapping(d.ptr, baru, d.len as usize) };
        }
        d.ptr = baru;
        d.kap = kap_baru;
    }
    unsafe { core::ptr::write(d.ptr.offset(d.len as isize), EntriTunda { jalan, arg }) };
    d.len += 1;
}

/// Jalankan entri dari yang terakhir sampai tumpukannya setinggi `dasar`. Entrinya
/// dilepas SEBELUM dipanggil, jadi yang panik di tengah tidak dijalankan dua kali.
#[no_mangle]
pub extern "C" fn jrg_tunda_jalankan(dasar: i64) {
    loop {
        let e = unsafe {
            let d = &mut *core::ptr::addr_of_mut!(jrg_tunda_kini);
            if d.len <= dasar || d.len <= 0 { return; }
            d.len -= 1;
            *d.ptr.offset(d.len as isize)
        };
        (e.jalan)(e.arg);
    }
}

/// Lupakan semua `defer` korutin ini: stack yang habis tidak bisa menjalankannya.
#[no_mangle]
pub extern "C" fn jrg_tunda_buang() {
    unsafe { TAK_GUGUR = true };
    unsafe { (*core::ptr::addr_of_mut!(jrg_tunda_kini)).len = 0 };
}

// ── `jawa::` / `jawir::` — alokasi manual ────────────────────────────────

const JAWA_TUNGGAL: i32 = 0;
const JAWA_ARRAY: i32 = 1;
const JAWA_BUFFER: i32 = 2;

struct SlotJawa {
    jenis: i32,
    sah: bool,
    nilai: i64,
    larik: Vec<i64>,
    /// Sejajar `larik`: elemen yang sudah pernah ditulis.
    terisi: Vec<bool>,
    buf: Vec<u8>,
}

// Indeks 0 tidak dipakai, supaya id 0 selalu berarti "bukan handle".
static mut REGISTRI: Vec<SlotJawa> = Vec::new();

#[allow(static_mut_refs)]
unsafe fn registri() -> &'static mut Vec<SlotJawa> {
    if REGISTRI.is_empty() {
        REGISTRI.push(SlotJawa { jenis: -1, sah: false, nilai: 0, larik: Vec::new(), terisi: Vec::new(), buf: Vec::new() });
    }
    &mut REGISTRI
}

unsafe fn slot(id: i64, jenis: i32, nama: &str) -> &'static mut SlotJawa {
    let r = registri();
    if id <= 0 || id as usize >= r.len() {
        jrg_panic_str(&alloc::format!("{}: handle tidak dikenal", nama));
    }
    let s = &mut r[id as usize];
    if !s.sah {
        // Kata demi kata sama dengan interpreter: pesan yang MIRIP tapi tidak
        // sama membuat pembaca mengira ia menemui masalah yang lain.
        let apa = match s.jenis {
            JAWA_ARRAY => "array",
            JAWA_BUFFER => "buffer",
            _ => "pointer",
        };
        jrg_panic_str(&alloc::format!(
            "{}: use-after-free — {} ini sudah di-`jawir::free`", nama, apa));
    }
    if jenis >= 0 && s.jenis != jenis {
        let asal = |j: i32| match j { JAWA_ARRAY => "array", JAWA_BUFFER => "buffer", _ => "alloc" };
        jrg_panic_str(&alloc::format!(
            "{}: handle ini hasil `jawa::{}(...)`, bukan `jawa::{}(...)` — pakai fungsi yang sesuai buat jenis ini",
            nama, asal(s.jenis), asal(jenis)));
    }
    s
}

fn jrg_panic_str(pesan: &str) -> ! {
    jrg_panic(pesan.as_ptr(), pesan.len() as i64);
    unreachable!()
}

unsafe fn slot_baru(s: SlotJawa) -> i64 {
    let r = registri();
    r.push(s);
    (r.len() - 1) as i64
}

/// `jawa::stats`: hidup per jenis (tunggal, array, buffer), total dialokasi, total dilepas.
#[no_mangle]
pub unsafe extern "C" fn jrg_jawa_stats(out: *mut i64) {
    let r = registri();
    let hidup = |j: i32| r.iter().skip(1).filter(|s| s.sah && s.jenis == j).count() as i64;
    let total = (r.len() - 1) as i64;
    let lepas = r.iter().skip(1).filter(|s| !s.sah).count() as i64;
    for (i, x) in [hidup(JAWA_TUNGGAL), hidup(JAWA_ARRAY), hidup(JAWA_BUFFER), total, lepas].into_iter().enumerate() {
        *out.add(i) = x;
    }
}

#[no_mangle]
pub extern "C" fn jrg_jawa_alloc(v: i64) -> i64 {
    unsafe { slot_baru(SlotJawa { jenis: JAWA_TUNGGAL, sah: true, nilai: v, larik: Vec::new(), terisi: Vec::new(), buf: Vec::new() }) }
}

#[no_mangle]
pub extern "C" fn jrg_jawa_get(id: i64) -> i64 {
    unsafe { slot(id, JAWA_TUNGGAL, "jawa::get").nilai }
}

#[no_mangle]
pub extern "C" fn jrg_jawa_set(id: i64, v: i64) {
    unsafe { slot(id, JAWA_TUNGGAL, "jawa::set").nilai = v };
}

/// `is_valid` TIDAK boleh panik pada handle yang sudah dibebaskan — justru
/// itu pertanyaannya. Jadi ia tidak lewat `slot`.
#[no_mangle]
pub extern "C" fn jrg_jawa_valid(id: i64) -> i32 {
    unsafe {
        let r = registri();
        if id <= 0 || id as usize >= r.len() { return 0; }
        if r[id as usize].sah { 1 } else { 0 }
    }
}

#[no_mangle]
pub extern "C" fn jrg_jawa_free(id: i64) {
    unsafe {
        let r = registri();
        if id <= 0 || id as usize >= r.len() {
            jrg_panic_str("jawir::free: handle tidak dikenal");
        }
        let s = &mut r[id as usize];
        if !s.sah {
            jrg_panic_str(
                "jawir::free: double free — pointer ini sudah pernah di-`jawir::free` sebelumnya");
        }
        s.sah = false;
        s.larik = Vec::new();
        s.buf = Vec::new();
    }
}

/// Panjang alokasi `jawa::`, kalimatnya sama dengan acuan (`heap::cek_panjang`): negatif dan di atas 256 MiB ditolak
/// SEBELUM dialokasikan. Dulu negatif jadi 0 diam-diam dan tanpa batas atas (AGI-20261118-07).
fn jawa_panjang(f: &str, n: i64) -> usize {
    const MAKS: i64 = 256 * 1024 * 1024;
    if n < 0 { jrg_panic_str(&alloc::format!("{}: panjang tidak boleh negatif, dapat {}", f, n)); }
    if n > MAKS { jrg_panic_str(&alloc::format!("{}: n={} kelewat besar (maks {})", f, n, MAKS)); }
    n as usize
}

#[no_mangle]
pub extern "C" fn jrg_jawa_array(n: i64) -> i64 {
    let n = jawa_panjang("jawa::array", n);
    let mut v = Vec::new();
    v.resize(n, 0i64);
    let mut terisi = Vec::new();
    terisi.resize(n, false);
    unsafe { slot_baru(SlotJawa { jenis: JAWA_ARRAY, sah: true, nilai: 0, larik: v, terisi, buf: Vec::new() }) }
}

/// `jawa::array(n, isi)`: semua elemen terisi `isi`, seperti acuannya.
#[no_mangle]
pub extern "C" fn jrg_jawa_array_isi(n: i64, isi: i64) -> i64 {
    let n = jawa_panjang("jawa::array", n);
    let mut v = Vec::new();
    v.resize(n, isi);
    let mut terisi = Vec::new();
    terisi.resize(n, true);
    unsafe { slot_baru(SlotJawa { jenis: JAWA_ARRAY, sah: true, nilai: 0, larik: v, terisi, buf: Vec::new() }) }
}

#[no_mangle]
pub extern "C" fn jrg_jawa_array_len(id: i64) -> i64 {
    unsafe { slot(id, JAWA_ARRAY, "jawa::array_len").larik.len() as i64 }
}

#[no_mangle]
pub extern "C" fn jrg_jawa_array_get(id: i64, i: i64) -> i64 {
    unsafe {
        let s = slot(id, JAWA_ARRAY, "jawa::array_get");
        if i < 0 || i as usize >= s.larik.len() {
            jrg_panic_str(&alloc::format!(
                "jawa::array_get: index {} di luar jangkauan — panjangnya {}", i, s.larik.len()));
        }
        // Acuan menjawab `nil` untuk elemen yang belum diisi; di sini tidak ada `nil` di larik.
        if !s.terisi[i as usize] {
            jrg_panic_str(&alloc::format!(
                "jawa::array_get: elemen ke-{} belum pernah diisi — di backend LLVM larik `jawa::` \
                 cuma menyimpan bilangan bulat, jadi tidak ada `nil` untuk dijawab; isi dulu \
                 dengan `jawa::array_set`", i));
        }
        s.larik[i as usize]
    }
}

#[no_mangle]
pub extern "C" fn jrg_jawa_array_set(id: i64, i: i64, v: i64) {
    unsafe {
        let s = slot(id, JAWA_ARRAY, "jawa::array_set");
        if i < 0 || i as usize >= s.larik.len() {
            jrg_panic_str(&alloc::format!(
                "jawa::array_set: index {} di luar jangkauan — panjangnya {}", i, s.larik.len()));
        }
        s.larik[i as usize] = v;
        s.terisi[i as usize] = true;
    }
}

/// Menumbuhkan larik YANG SAMA lalu mengembalikan handle yang sama.
#[no_mangle]
pub extern "C" fn jrg_jawa_array_push(id: i64, v: i64) -> i64 {
    unsafe {
        let s = slot(id, JAWA_ARRAY, "jawa::array_push");
        s.larik.push(v);
        s.terisi.push(true);
        id
    }
}

#[no_mangle]
pub extern "C" fn jrg_jawa_array_pop(id: i64) -> i64 {
    unsafe {
        let s = slot(id, JAWA_ARRAY, "jawa::array_pop");
        let (Some(v), Some(isi)) = (s.larik.pop(), s.terisi.pop()) else {
            jrg_panic_str("jawa::array_pop: array kosong")
        };
        if !isi {
            jrg_panic_str("jawa::array_pop: elemen terakhirnya belum pernah diisi — di backend LLVM larik \
                `jawa::` cuma menyimpan bilangan bulat, jadi tidak ada `nil` untuk dijawab");
        }
        v
    }
}

/// Isi larik sebagai penyangga `i64` baru; panjangnya dibaca lewat `jrg_jawa_array_len`.
#[no_mangle]
pub extern "C" fn jrg_jawa_array_salin(id: i64) -> *const i64 {
    unsafe {
        let s = slot(id, JAWA_ARRAY, "jawa::array_to_list");
        if let Some(i) = s.terisi.iter().position(|t| !*t) {
            jrg_panic_str(&alloc::format!(
                "jawa::array_to_list: elemen ke-{} belum pernah diisi — di backend LLVM larik `jawa::` \
                 cuma menyimpan bilangan bulat, jadi tidak ada `nil` untuk dijawab", i));
        }
        let buf = jrg_alloc((s.larik.len().max(1) * 8) as i64, 8) as *mut i64;
        for (i, x) in s.larik.iter().enumerate() { core::ptr::write(buf.add(i), *x); }
        buf
    }
}

#[no_mangle]
pub extern "C" fn jrg_jawa_buffer_fill(id: i64, v: i64) {
    unsafe {
        let s = slot(id, JAWA_BUFFER, "jawa::buffer_fill");
        if !(0..=255).contains(&v) {
            jrg_panic_str(&alloc::format!("jawa::buffer_fill: nilai {} di luar jangkauan byte (0..255)", v));
        }
        for b in s.buf.iter_mut() { *b = v as u8; }
    }
}

#[no_mangle]
pub extern "C" fn jrg_jawa_buffer_to_hex(id: i64, out_ptr: *mut *const u8, out_len: *mut i64) {
    unsafe {
        let s = slot(id, JAWA_BUFFER, "jawa::buffer_to_hex");
        let mut t = String::with_capacity(s.buf.len() * 2);
        for b in s.buf.iter() { let _ = write!(t, "{:02x}", b); }
        emit_string(t, out_ptr, out_len);
    }
}

/// Ukuran isi sebuah alokasi, dengan taksiran acuan: bilangan bulat 16 byte, byte buffer 1.
#[no_mangle]
pub extern "C" fn jrg_jawa_sizeof(id: i64) -> i64 {
    unsafe {
        let s = slot(id, -1, "jawa::sizeof");
        match s.jenis {
            JAWA_ARRAY => s.terisi.iter().filter(|t| **t).count() as i64 * 16,
            JAWA_BUFFER => s.buf.len() as i64,
            _ => 16,
        }
    }
}

#[no_mangle]
pub extern "C" fn jrg_jawa_buffer(n: i64) -> i64 {
    let n = jawa_panjang("jawa::buffer", n);
    let mut v = Vec::new();
    v.resize(n, 0u8);
    unsafe { slot_baru(SlotJawa { jenis: JAWA_BUFFER, sah: true, nilai: 0, larik: Vec::new(), terisi: Vec::new(), buf: v }) }
}

#[no_mangle]
pub extern "C" fn jrg_jawa_buffer_len(id: i64) -> i64 {
    unsafe { slot(id, JAWA_BUFFER, "jawa::buffer_len").buf.len() as i64 }
}

#[no_mangle]
pub extern "C" fn jrg_jawa_buffer_get(id: i64, i: i64) -> i64 {
    unsafe {
        let s = slot(id, JAWA_BUFFER, "jawa::buffer_get");
        if i < 0 || i as usize >= s.buf.len() {
            jrg_panic_str(&alloc::format!(
                "jawa::buffer_get: index {} di luar jangkauan — panjangnya {}", i, s.buf.len()));
        }
        s.buf[i as usize] as i64
    }
}

#[no_mangle]
pub extern "C" fn jrg_jawa_buffer_set(id: i64, i: i64, v: i64) {
    unsafe {
        let s = slot(id, JAWA_BUFFER, "jawa::buffer_set");
        if i < 0 || i as usize >= s.buf.len() {
            jrg_panic_str(&alloc::format!(
                "jawa::buffer_set: index {} di luar jangkauan — panjangnya {}", i, s.buf.len()));
        }
        if !(0..=255).contains(&v) {
            jrg_panic_str(&alloc::format!(
                "jawa::buffer_set: nilai {} di luar 0..255 — buffer isinya byte", v));
        }
        s.buf[i as usize] = v as u8;
    }
}

// ── `str::` yang butuh golongan karakter Unicode ────────────────────────
// Tiap badan di bawah SAMA dengan milik interpreter (`builtin/str_ops.rs`), ekspresi demi
// ekspresi; `tests/llvm_parity.rs` membandingkan keduanya.

#[no_mangle]
pub extern "C" fn jrg_str_capitalize(ptr: *const u8, len: i64, out_ptr: *mut *const u8, out_len: *mut i64) {
    let s = unsafe { borrow_str(ptr, len) };
    let mut c = s.chars();
    let r = match c.next() {
        Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
        None => String::new(),
    };
    unsafe { emit_string(r, out_ptr, out_len) };
}

#[no_mangle]
pub extern "C" fn jrg_str_title(ptr: *const u8, len: i64, out_ptr: *mut *const u8, out_len: *mut i64) {
    let s = unsafe { borrow_str(ptr, len) };
    let r: String = s.split_whitespace().map(|w| {
        let mut ch = w.chars();
        match ch.next() { None => String::new(), Some(c) => c.to_uppercase().to_string() + ch.as_str() }
    }).collect::<Vec<_>>().join(" ");
    unsafe { emit_string(r, out_ptr, out_len) };
}

#[no_mangle]
pub extern "C" fn jrg_str_snake_case(ptr: *const u8, len: i64, out_ptr: *mut *const u8, out_len: *mut i64) {
    let s = unsafe { borrow_str(ptr, len) };
    let mut r = String::new();
    for (i, c) in s.chars().enumerate() {
        if c.is_uppercase() && i > 0 { r.push('_'); }
        r.push(c.to_lowercase().next().unwrap_or(c));
    }
    unsafe { emit_string(r.replace(' ', "_"), out_ptr, out_len) };
}

#[no_mangle]
pub extern "C" fn jrg_str_camel_case(ptr: *const u8, len: i64, out_ptr: *mut *const u8, out_len: *mut i64) {
    let s = unsafe { borrow_str(ptr, len) };
    let words: Vec<&str> = s.split(|c: char| c == '_' || c == ' ').collect();
    let r: String = words.iter().enumerate().map(|(i, w)| {
        if i == 0 { w.to_lowercase() } else {
            let mut ch = w.chars();
            match ch.next() { None => String::new(), Some(c) => c.to_uppercase().to_string() + &ch.as_str().to_lowercase() }
        }
    }).collect();
    unsafe { emit_string(r, out_ptr, out_len) };
}

#[no_mangle]
pub extern "C" fn jrg_str_swap_case(ptr: *const u8, len: i64, out_ptr: *mut *const u8, out_len: *mut i64) {
    let s = unsafe { borrow_str(ptr, len) };
    let r: String = s.chars().map(|c| {
        if c.is_uppercase() { c.to_lowercase().next().unwrap_or(c) }
        else if c.is_lowercase() { c.to_uppercase().next().unwrap_or(c) }
        else { c }
    }).collect();
    unsafe { emit_string(r, out_ptr, out_len) };
}

/// Potongan dari masukannya sendiri: nol alokasi, seperti `jrg_str_trim`.
unsafe fn emit_potongan(t: &str, out_ptr: *mut *const u8, out_len: *mut i64) {
    *out_ptr = if t.is_empty() { core::ptr::NonNull::<u8>::dangling().as_ptr() as *const u8 } else { t.as_ptr() };
    *out_len = t.len() as i64;
}

#[no_mangle]
pub extern "C" fn jrg_str_trim_start(ptr: *const u8, len: i64, out_ptr: *mut *const u8, out_len: *mut i64) {
    let s = unsafe { borrow_str(ptr, len) };
    unsafe { emit_potongan(s.trim_start(), out_ptr, out_len) };
}

#[no_mangle]
pub extern "C" fn jrg_str_trim_end(ptr: *const u8, len: i64, out_ptr: *mut *const u8, out_len: *mut i64) {
    let s = unsafe { borrow_str(ptr, len) };
    unsafe { emit_potongan(s.trim_end(), out_ptr, out_len) };
}

/// Predikat atas seluruh teks: 0 alpha, 1 alphanumeric, 2 lower, 3 upper, 4 numeric.
#[no_mangle]
pub extern "C" fn jrg_str_adalah(kode: i32, ptr: *const u8, len: i64) -> i32 {
    let s = unsafe { borrow_str(ptr, len) };
    let r = match kode {
        0 => !s.is_empty() && s.chars().all(|c| c.is_alphabetic()),
        1 => !s.is_empty() && s.chars().all(|c| c.is_alphanumeric()),
        2 => !s.is_empty() && s.chars().all(|c| !c.is_alphabetic() || c.is_lowercase()) && s.chars().any(|c| c.is_alphabetic()),
        3 => !s.is_empty() && s.chars().all(|c| !c.is_alphabetic() || c.is_uppercase()) && s.chars().any(|c| c.is_alphabetic()),
        _ => {
            let t = s.trim();
            let t = t.strip_prefix('-').unwrap_or(t);
            let (bulat, pecahan) = t.split_once('.').unwrap_or((t, ""));
            let digit = |x: &str| x.chars().all(|c| c.is_ascii_digit());
            digit(bulat) && digit(pecahan) && !(bulat.is_empty() && pecahan.is_empty())
        }
    };
    r as i32
}

/// `str::words`: potongan antar-spasi, sebagai buffer `{ ptr, i64 }` seperti `jrg_str_split`.
#[no_mangle]
pub extern "C" fn jrg_str_words(sptr: *const u8, slen: i64, out_ptr: *mut *const u8, out_len: *mut i64) {
    let s = unsafe { borrow_str(sptr, slen) };
    let bagian: Vec<&str> = s.split_whitespace().collect();
    let n = bagian.len();
    let buf = jrg_alloc(n.saturating_mul(core::mem::size_of::<KunciStr>()) as i64, 8) as *mut KunciStr;
    for (i, b) in bagian.iter().enumerate() {
        unsafe { core::ptr::write(buf.add(i), KunciStr { p: b.as_ptr(), n: b.len() as i64 }); }
    }
    unsafe {
        *out_ptr = buf as *const u8;
        *out_len = n as i64;
    }
}

/// `str::bytes`: tiap bita sebagai `i64`.
#[no_mangle]
pub extern "C" fn jrg_str_bytes(sptr: *const u8, slen: i64, out_ptr: *mut *const u8, out_len: *mut i64) {
    let b = unsafe { borrow_bytes(sptr, slen) };
    let buf = jrg_alloc((b.len() * 8) as i64, 8) as *mut i64;
    for (i, x) in b.iter().enumerate() {
        unsafe { core::ptr::write(buf.add(i), *x as i64); }
    }
    unsafe {
        *out_ptr = buf as *const u8;
        *out_len = b.len() as i64;
    }
}

// ── sumber acak untuk `rand::` (dipakai lapis ketiga lewat `lapis::acak`) ──

static BENIH_ACAK: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(0);

/// 63 bit acak tak negatif: xorshift64*, benihnya dari `getentropy`.
#[no_mangle]
pub extern "C" fn jrg_acak63() -> i64 {
    use core::sync::atomic::Ordering;
    let mut x = BENIH_ACAK.load(Ordering::Relaxed);
    if x == 0 {
        extern "C" { fn getentropy(buf: *mut u8, len: usize) -> i32; }
        let mut b = [0u8; 8];
        let dari_os = unsafe { getentropy(b.as_mut_ptr(), 8) } == 0;
        // Tanpa sumber OS: alamat sebuah lokal (ASLR) — lemah, tapi tetap beda tiap jalan.
        x = if dari_os { u64::from_le_bytes(b) } else { (&b as *const _ as u64) ^ 0x9E3779B97F4A7C15 };
        if x == 0 { x = 0x9E3779B97F4A7C15; }
    }
    x ^= x >> 12;
    x ^= x << 25;
    x ^= x >> 27;
    BENIH_ACAK.store(x, Ordering::Relaxed);
    (x.wrapping_mul(0x2545F4914F6CDD1D) >> 1) as i64
}

// ── `json::` untuk backend LLVM: pengurai/penyandi bersama atas nilai bertag ──
// `Canvas::` tanpa jembatan: `kompres.rs`, `saran_inti.rs` dan `canvas/` selain `mod.rs`/`matek.rs` SALINAN PERSIS milik `jrgc`.
#[allow(dead_code)]
mod kompres;
#[allow(dead_code)]
mod saran_inti;
mod canvas;
// Jembatan mini: builtin murni (`numerik_inti`, `teks_inti`, `semver_inti`, `gzip_inti`, `xml_inti`, `url_inti`, `toml_inti`, `form_inti`) atas `NilaiK` tanpa pustaka jembatan, juga di kernel `--bebas`.
mod nilai_k;
mod kalimat_inti;
#[allow(dead_code)]
mod numerik_inti;
#[allow(dead_code)]
mod teks_inti;
#[allow(dead_code)]
mod semver_inti;
#[allow(dead_code)]
mod gzip_inti;
#[allow(dead_code)]
mod xml_inti;
#[allow(dead_code)]
mod url_inti;
#[allow(dead_code)]
mod toml_inti;
#[allow(dead_code)]
mod form_inti;
mod mini;
// `json_inti.rs` di sini SALINAN PERSIS `src/json_inti.rs` (dijaga tes di `tests/llvm_parity.rs`).
mod json_inti;
// `kutip_inti.rs` juga SALINAN PERSIS `src/kutip_inti.rs`.
mod kutip_inti;
// `kripto_inti.rs` SALINAN PERSIS `src/kripto_inti.rs`; di sini tanpa jalur perangkat keras.
#[allow(dead_code)]
mod kripto_inti;
mod kripto_cepat {
    pub fn sha256(_: &mut [u32; 8], _: &[u8]) -> bool { false }
    pub fn aes_ada() -> bool { false }
    pub fn aes_sandi(_: &[u8; 16], _: &[[u8; 16]; 15]) -> [u8; 16] { unreachable!() }
    pub fn aes_buka(_: &[u8; 16], _: &[[u8; 16]; 15]) -> [u8; 16] { unreachable!() }
}

/// `lapis::os(31, a, b, (n << 5) | op)` untuk `crypto::` (tabel op di `crypto_os` lapis): byte masuk dan keluar
/// sebagai heksadesimal, `b` = dua teks bersambung dengan `n` byte pertama milik yang pertama. Galat = -1 + kalimat.
#[cfg(not(test))]
#[no_mangle]
pub extern "C" fn jrg_kripto_os(ap: *const u8, an: i64, bp: *const u8, bn: i64, i: i64,
                                out_ptr: *mut *const u8, out_len: *mut i64) -> i64 {
    use kripto_inti as k;
    let a = unsafe { borrow_str(ap, an) };
    let b = unsafe { borrow_str(bp, bn) };
    let n = ((i >> 5) as usize).min(b.len());
    let (b1, b2) = (&b[..n], &b[n..]);
    let jawab = |t: String, kode: i64| { unsafe { emit_string(t, out_ptr, out_len) }; kode };
    let byt = |h: &str| k::hex_decode_str(h).unwrap_or_default();
    let teks = |r: Result<Vec<u8>, String>, nama: &str, jalan: &str| -> i64 {
        match r {
            Ok(v) => { let m = v.len(); match String::from_utf8(v) {
                Ok(t) => jawab(t, 0),
                Err(_) => jawab(format!("{}: hasilnya ({} byte) bukan teks UTF-8 yang sah; {}", nama, m, jalan), -1),
            } }
            Err(e) => jawab(e, -1),
        }
    };
    let heks = |r: Result<Vec<u8>, String>| match r { Ok(v) => jawab(k::hex_encode(&v), 0), Err(e) => jawab(e, -1) };
    let aes_buka = |nama: &str| -> Result<Vec<u8>, String> {
        let key = k::parse_key32(b1, nama)?;
        let iv = k::parse_iv16(b2, nama)?;
        k::aes256_cbc_decrypt(&k::base64_decode_str(a)?, &key, &iv)
    };
    let buka_kotak = |nama: &str| -> Result<Vec<u8>, String> {
        let (ke, km) = k::kunci_kotak(b, nama)?;
        let kotak = k::base64_decode_str(a).map_err(|e| format!("{}: {}", nama, e))?;
        if kotak.len() < 16 + 16 + 32 {
            return Err(format!("{}: kotaknya terlalu pendek ({} byte) — bukan hasil `crypto::seal`", nama, kotak.len()));
        }
        let (isi, tanda) = kotak.split_at(kotak.len() - 32);
        if !k::sama_waktu_tetap(&k::hmac_sha256(&km, isi), tanda) {
            return Err(format!("{}: tanda tangan tidak cocok — kuncinya lain, atau kotaknya diubah", nama));
        }
        let mut iv = [0u8; 16];
        iv.copy_from_slice(&isi[..16]);
        k::aes256_cbc_decrypt(&isi[16..], &ke, &iv).map_err(|e| format!("{}: {}", nama, e))
    };
    match i & 31 {
        0 => jawab(k::hex_encode(&k::sha512(&byt(a))), 0),
        1 => jawab(k::hex_encode(&k::hmac_sha256(&byt(a), &byt(b))), 0),
        2 => k::sama_waktu_tetap(&byt(a), &byt(b)) as i64,
        3 => teks(k::base64_decode_str(a), "crypto::base64_decode", "pakai `crypto::base64_decode_bytes` untuk mengambil byte-nya"),
        4 => heks(k::base64_decode_str(a)),
        5 => teks(k::base64url_decode_str(a), "crypto::base64url_decode", "pakai `crypto::base64url_decode_bytes` untuk mengambil byte-nya"),
        6 => heks(k::base64url_decode_str(a)),
        7 => teks(k::hex_decode_str(a), "crypto::hex_decode", "pakai `crypto::hex_decode_bytes` untuk mengambil byte-nya"),
        8 => heks(k::hex_decode_str(a)),
        9 | 12 => {
            let nama = if i & 31 == 9 { "crypto::aes_encrypt" } else { "crypto::seal" };
            let r: Result<String, String> = (|| {
                if i & 31 == 9 {
                    let key = k::parse_key32(b1, nama)?;
                    let iv = k::parse_iv16(b2, nama)?;
                    return Ok(k::base64_encode_bytes(&k::aes256_cbc_encrypt(&byt(a), &key, &iv)));
                }
                let (ke, km) = k::kunci_kotak(b1, nama)?;
                let mut iv = [0u8; 16];
                iv.copy_from_slice(&byt(b2));
                let mut kotak = iv.to_vec();
                kotak.extend(k::aes256_cbc_encrypt(&byt(a), &ke, &iv));
                let tanda = k::hmac_sha256(&km, &kotak);
                kotak.extend_from_slice(&tanda);
                Ok(k::base64_encode_bytes(&kotak))
            })();
            match r { Ok(t) => jawab(t, 0), Err(e) => jawab(e, -1) }
        }
        10 => teks(aes_buka("crypto::aes_decrypt"), "crypto::aes_decrypt",
            "kunci atau IV-nya mungkin bukan yang dipakai menyandikan; isi biner diambil `crypto::aes_decrypt_bytes`"),
        11 => heks(aes_buka("crypto::aes_decrypt_bytes")),
        13 => teks(buka_kotak("crypto::unseal"), "crypto::unseal", "isi biner diambil `crypto::unseal_bytes`"),
        14 => heks(buka_kotak("crypto::unseal_bytes")),
        // `random_int(a, b)`: 16 byte OS ditarik ulang di atas kelipatan rentang (tanpa bias modulo), seperti acuan.
        15 => {
            extern "C" { fn getentropy(buf: *mut u8, n: usize) -> i32; }
            let (lo, hi) = (a.parse::<i128>().unwrap_or(0), b.parse::<i128>().unwrap_or(0));
            let m = (hi.wrapping_sub(lo) as u128).wrapping_add(1);
            let ambang = if m == 0 { 0 } else { m.wrapping_neg() % m };
            loop {
                let mut buf = [0u8; 16];
                if unsafe { getentropy(buf.as_mut_ptr(), 16) } != 0 {
                    return jawab(String::from("crypto::random_int: sumber acak yang aman tidak bisa dibaca — angka dari jam \
                        bisa ditebak, jadi tidak dipakai untuk kripto"), -1);
                }
                let n = u128::from_be_bytes(buf);
                if n >= ambang {
                    let lebar = hi.wrapping_sub(lo) as u128;
                    let geser = if lebar == u128::MAX { n } else { n % (lebar + 1) };
                    return jawab(format!("{}", lo.wrapping_add(geser as i128)), 0);
                }
            }
        }
        _ => jawab(String::from("crypto: op tidak dikenal"), -1),
    }
}

// `regex_inti.rs` SALINAN PERSIS `src/stdlib/regex_inti.rs`: mesin `re::` tanpa jembatan.
mod regex_inti;

/// `lapis::os(30, pola, teks+pengganti, (byte teks << 3) | mode)`: 0/1 cocok pertama/semua ("kar kar byte byte"),
/// 2 periksa pola, 3/4 ganti pertama/semua, 5 `split` (indeks karakter). Galat = -1 dan kalimat `regex.rs`.
#[cfg(not(test))]
#[no_mangle]
pub extern "C" fn jrg_re_os(ap: *const u8, an: i64, bp: *const u8, bn: i64, i: i64,
                            out_ptr: *mut *const u8, out_len: *mut i64) -> i64 {
    use core::fmt::Write;
    let pola = unsafe { borrow_str(ap, an) };
    let gab = unsafe { borrow_str(bp, bn) };
    let n = ((i >> 3) as usize).min(gab.len());
    let (s, repl) = (&gab[..n], &gab[n..]);
    let jawab = |t: String, k: i64| { unsafe { emit_string(t, out_ptr, out_len) }; k };
    if i & 7 == 2 {
        return match regex_inti::Regex::baru(pola) {
            Ok(_) => jawab(String::new(), 0),
            Err(e) => jawab(format!("re::compile '{}': {}", kutip_inti::kutip(pola), e), -1),
        };
    }
    let semua = matches!(i & 7, 1 | 4 | 5);
    let cocok = match regex_inti::cocok_di(pola, s, semua) { Ok(c) => c, Err(e) => return jawab(e, -1) };
    match i & 7 {
        3 | 4 => {
            let k = cocok.len() as i128;
            let total = (s.len() as i128) - cocok.iter().map(|m| (m[3] - m[2]) as i128).sum::<i128>()
                + k.saturating_mul(repl.len() as i128);
            if total > 256 * 1024 * 1024 {
                let nama = if i & 7 == 4 { "re::replace_all" } else { "re::replace" };
                return jawab(format!("{}: hasil penggantian kegedean: {} kemunculan x {} karakter pengganti = \
                    sekitar {} byte (batasnya 256 MiB). Cek lagi pengganti atau polanya", nama, k, repl.chars().count(), total), -1);
            }
            let mut out = String::with_capacity(s.len());
            let mut akhir = 0;
            for m in &cocok { out.push_str(&s[akhir..m[2]]); out.push_str(repl); akhir = m[3]; }
            out.push_str(&s[akhir..]);
            jawab(out, 0)
        }
        5 => {
            let mut t = String::new();
            let (mut kar, mut bagian) = (0usize, 0i64);
            for m in &cocok { let _ = write!(t, "{} {} ", kar, m[0]); kar = m[1]; bagian += 1; }
            let _ = write!(t, "{} {}", kar, s.chars().count());
            jawab(t, bagian + 1)
        }
        _ => {
            let mut t = String::new();
            for m in &cocok { let _ = write!(t, "{} {} {} {} ", m[0], m[1], m[2], m[3]); }
            jawab(t, cocok.len() as i64)
        }
    }
}

// `terjemah_inti.rs` SALINAN PERSIS `src/terjemah/inti.rs`; bahasa galat saat jalan di `bahasa.rs`.
mod terjemah_inti;
mod bahasa;

#[cfg(not(test))]
pub(crate) mod json_llvm {
    use super::json_inti::{self, Json};
    use super::{borrow_str, emit_string, jrg_alloc, jrg_panic};
    use alloc::format;
    use alloc::string::{String, ToString};
    use alloc::vec::Vec;

    /// `%JrgAny`: tag (8 bit bawah) + lukisan isi (24 bit atas), lalu dua kata muatan.
    #[repr(C)]
    #[derive(Clone, Copy)]
    pub struct KotakAny { pub(crate) tag: i32, pub(crate) sela: i32, pub(crate) a: u64, pub(crate) b: u64 }

    #[repr(C)]
    pub(crate) struct Dua { pub(crate) ptr: *mut u8, pub(crate) len: i64 }

    extern "C" {
        fn jrg_dict_tempat(d: *mut Dua, langkah: i64, jajar: i64, kp: *const u8, kl: i64) -> *mut u8;
        fn jrg_dict_rapikan(p: *mut u8, len: i64, langkah: i64);
        fn jrg_any_ubah(a: *const KotakAny, kata: i32, hasil: *mut KotakAny, pola: *const u8, pl: i64);
    }

    pub(crate) const LANGKAH: i64 = 40;                 // pasangan `{kunci 16 bita, nilai bertag 24 bita}`
    pub(crate) const KATA_ARRAY: i32 = 6 | 1 << 8;      // array ber-elemen bertag
    pub(crate) const KATA_DICT: i32 = 7 | 1 << 8;       // dict bernilai bertag

    pub(crate) fn gagal(pesan: String) -> ! { jrg_panic(pesan.as_ptr(), pesan.len() as i64) }

    pub(crate) fn bocorkan(s: String) -> (u64, u64) {
        let (mut p, mut n) = (core::ptr::null(), 0i64);
        unsafe { emit_string(s, &mut p, &mut n) };
        (p as u64, n as u64)
    }

    fn ke_any(j: Json) -> KotakAny {
        let k = |tag: i32, a: u64, b: u64| KotakAny { tag, sela: 0, a, b };
        match j {
            Json::Null => k(0, 0, 0),
            Json::Bool(b) => k(1, b as u64, 0),
            Json::Int(n) => match i64::try_from(n) {
                Ok(x) => k(2, x as u64, 0),
                Err(_) => gagal(format!(
                    "json::parse: bilangan bulat `{}` tidak muat di 64 bit backend `--emit-llvm` \
                     (dua mesin lain menyimpannya di 128 bit)", n)),
            },
            Json::Float(f) => k(3, f.to_bits(), 0),
            Json::Str(s) => { let (p, n) = bocorkan(s); k(5, p, n) }
            Json::Arr(a) => {
                let n = a.len();
                let buf = jrg_alloc((n.max(1) * 24) as i64, 8) as *mut KotakAny;
                for (i, x) in a.into_iter().enumerate() { unsafe { buf.add(i).write(ke_any(x)); } }
                k(KATA_ARRAY, buf as u64, n as u64)
            }
            Json::Obj(o) => {
                let mut d = Dua { ptr: core::ptr::null_mut(), len: 0 };
                for (kunci, v) in o {
                    let (kp, kl) = bocorkan(kunci);
                    let nilai = ke_any(v);
                    unsafe {
                        let pas = jrg_dict_tempat(&mut d, LANGKAH, 8, kp as *const u8, kl as i64);
                        (pas.add(16) as *mut KotakAny).write(nilai);
                    }
                }
                k(KATA_DICT, d.ptr as u64, d.len as u64)
            }
        }
    }

    /// Isi kotak sebagai array/dict ber-elemen bertag; isi yang tak terlukis gagal menyebut tipenya.
    pub(crate) unsafe fn seragamkan(a: &KotakAny, kata: i32) -> KotakAny {
        if a.tag == kata { return *a; }
        let pola = "nilai bertipe `\u{1}` tidak punya padanan JSON di backend `--emit-llvm`";
        let mut hasil = KotakAny { tag: 0, sela: 0, a: 0, b: 0 };
        jrg_any_ubah(a, kata, &mut hasil, pola.as_ptr(), pola.len() as i64);
        hasil
    }

    enum Bingkai { Arr(Vec<Json>, *const KotakAny, usize, usize), Obj(Vec<(String, Json)>, *mut u8, usize, usize, String) }

    /// Kait codegen (`@jrg_buram_ke_json`): nilai buram milik program (struct/enum/tuple) jadi kotak berbentuk JSON.
    pub(crate) type KaitBuram = Option<unsafe extern "C" fn(*const KotakAny, *mut KotakAny)>;

    /// Daun langsung jadi `Json`; array/dict mendorong bingkainya dan menjawab `None`.
    unsafe fn turun(a: &KotakAny, tumpuk: &mut Vec<Bingkai>, kait: KaitBuram) -> Option<Json> {
        if a.tag & 255 == 10 {
            if let Some(f) = kait {
                let mut o = KotakAny { tag: 0, sela: 0, a: 0, b: 0 };
                f(a, &mut o);
                if o.tag & 255 != 10 { return turun(&o, tumpuk, kait); }
            }
        }
        Some(match a.tag & 255 {
            1 => Json::Bool(a.a & 255 != 0),
            2 => Json::Int(a.a as i64 as i128),
            3 => Json::Float(f64::from_bits(a.a)),
            4 => Json::Str(char::from_u32(a.a as u32).map(|c| c.to_string()).unwrap_or_default()),
            5 => Json::Str(borrow_str(a.a as *const u8, a.b as i64).to_string()),
            6 => {
                let s = seragamkan(a, KATA_ARRAY);
                tumpuk.push(Bingkai::Arr(Vec::with_capacity(s.b as usize), s.a as *const KotakAny, s.b as usize, 0));
                return None;
            }
            7 => {
                let s = seragamkan(a, KATA_DICT);
                jrg_dict_rapikan(s.a as *mut u8, s.b as i64, LANGKAH);
                tumpuk.push(Bingkai::Obj(Vec::with_capacity(s.b as usize), s.a as *mut u8, s.b as usize, 0, String::new()));
                return None;
            }
            0 | 8 => Json::Null,
            _ => gagal("nilai ini (struct, tuple, enum, fungsi, atau handle) tidak punya padanan JSON di backend `--emit-llvm`".to_string()),
        })
    }

    /// Iteratif (AGI-20261118-04): nilai bersarang berapa pun dalam tidak menghabiskan stack korutin.
    unsafe fn dari_any(akar: &KotakAny, kait: KaitBuram) -> Json {
        let mut tumpuk: Vec<Bingkai> = Vec::new();
        let mut naik = turun(akar, &mut tumpuk, kait);
        loop {
            if let Some(j) = naik.take() {
                match tumpuk.last_mut() {
                    None => return j,
                    Some(Bingkai::Arr(v, ..)) => v.push(j),
                    Some(Bingkai::Obj(v, _, _, _, kunci)) => v.push((core::mem::take(kunci), j)),
                }
            }
            let anak: Option<*const KotakAny> = match tumpuk.last_mut() {
                Some(Bingkai::Arr(_, p, n, i)) if *i < *n => { *i += 1; Some(p.add(*i - 1)) }
                Some(Bingkai::Obj(_, p, n, i, kunci)) if *i < *n => {
                    let pas = p.add(*i * LANGKAH as usize);
                    *i += 1;
                    let d = &*(pas as *const Dua);
                    *kunci = borrow_str(d.ptr, d.len).to_string();
                    Some(pas.add(16) as *const KotakAny)
                }
                _ => None,
            };
            naik = match anak {
                Some(c) => turun(&*c, &mut tumpuk, kait),
                None => match tumpuk.pop() {
                    Some(Bingkai::Arr(v, ..)) => Some(Json::Arr(v)),
                    Some(Bingkai::Obj(v, ..)) => Some(Json::Obj(v)),
                    None => unreachable!(),
                },
            };
        }
    }

    #[no_mangle]
    pub extern "C" fn jrg_json_parse(ptr: *const u8, len: i64, out: *mut KotakAny) {
        let s = unsafe { borrow_str(ptr, len) };
        match json_inti::urai(s) {
            Ok(j) => unsafe { out.write(ke_any(j)) },
            Err(e) => gagal(format!("json::parse: {}", e)),
        }
    }

    /// `rapi == 0`: rapat (`json::stringify`); selain itu rapi selebar `indent` (`json::pretty`).
    #[no_mangle]
    pub extern "C" fn jrg_json_tulis(a: *const KotakAny, rapi: i32, indent: i64, out_ptr: *mut *const u8, out_len: *mut i64,
                                     kait: KaitBuram) {
        if rapi != 0 && !(0..=16).contains(&indent) {
            gagal(format!("json::pretty: lebar indentasi {} di luar jangkauan 0 sampai 16", indent));
        }
        let j = unsafe { dari_any(&*a, kait) };
        let lebar = if rapi == 0 { None } else { Some(indent as usize) };
        let hasil = json_inti::tulis(&j, lebar, 0);
        json_inti::lepas(j);
        match hasil {
            Ok(t) => unsafe { emit_string(t, out_ptr, out_len) },
            Err(e) => gagal(e),
        }
    }
}

// Pustaka gabungan wasm (`wasm-rt/`, `jrg_gabung`): jembatan builtin `jrgc` ikut di crate ini, std memegang alokator.
#[cfg(jrg_gabung)]
#[path = "../../jembatan/src/lib.rs"]
#[allow(dead_code, unused_imports, clippy::all)]
mod jembatan;
