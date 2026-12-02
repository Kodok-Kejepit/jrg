//! Pintu dari VM ke kode native: bingkai VM teratas dijalankan native mulai dari `ip`-nya — awal fungsi
//! sesudah `Vm::call_value` mendorong bingkai, atau kepala loop lewat OSR. Yang deopt dilanjutkan VM.

use std::sync::atomic::Ordering;
use std::sync::Arc;

use super::deopt;
use super::layak::{jenis_nilai, Jenis, KEMBALI_SKALAR, KEMBALI_TIDAK};
use super::turun::{BERHASIL, BERHASIL_BOOL, BERHASIL_NILAI, BERHASIL_PECAHAN, BERHASIL_UNIT, DEOPT, GAGAL, KEDALAMAN_MAKS, ULANG};
use super::{KodeJit, Masuk};
use crate::vm::value::{VmFunction, VmValue};
use crate::vm::vm::{Vm, VmError};

/// Titik masuk per chunk paling banyak (tiap susunan jenis berbeda dikompilasi sendiri).
const MAKS_MASUK: usize = 8;
/// Bingkai yang lebih tinggi dari ini tidak dimasuki.
const MAKS_POSISI: usize = 256;

fn kode_jenis(j: Jenis) -> u8 { j.kode() as u8 }

/// Panggilan baru: bingkainya baru didorong `call_value`. `Err` = instruksi yang dijalankan VM dari
/// dalam kode native gagal; bingkainya sudah dalam keadaan VM di titik galat itu.
pub(crate) fn coba(vm: &mut Vm) -> Result<(), VmError> {
    let Some(fr) = vm.frames.last() else { return Ok(()) };
    let Some(p) = fr.func.chunk.profil.as_ref() else { return Ok(()) };
    if p.panggilan.load(Ordering::Relaxed) < super::ambang().max(1) { return Ok(()); }
    if fr.func.chunk.kode_jit.panggilan_mati.load(Ordering::Relaxed) { return Ok(()); }
    // Kode yang lebih sering deopt daripada selesai cuma menambah ongkos masuk-keluar: VM saja.
    let (m, d) = (p.jit_masuk.load(Ordering::Relaxed), p.jit_deopt.load(Ordering::Relaxed));
    if d >= 64 && d * 2 > m { return Ok(()); }
    // Hitungan kasar (tanpa operasi atomik tulis-baca): cuma bahan perbandingan di atas.
    p.jit_masuk.store(m.wrapping_add(1), Ordering::Relaxed);
    // Sesudah deopt bingkainya masih di puncak (`deopt::pulihkan`), jadi profilnya masih hidup.
    if jalankan(vm, KEMBALI_SKALAR)? == DEOPT {
        if let Some(p) = vm.frames.last().and_then(|f| f.func.chunk.profil.as_ref()) { p.jit_deopt.fetch_add(1, Ordering::Relaxed); }
    }
    Ok(())
}

/// OSR: VM baru melompat mundur ke kepala loop di bingkai teratas.
pub(crate) fn coba_osr(vm: &mut Vm) -> Result<(), VmError> {
    // `defer` yang sudah terdaftar dijalankan `Return` VM; kode OSR tidak pernah kembali sendiri.
    if vm.frames.last().is_none_or(|f| !f.defers.is_empty()) { return Ok(()); }
    jalankan(vm, KEMBALI_TIDAK).map(|_| ())
}

/// Kode `Masuk` untuk bulat di luar 64 bit bertanda dan di luar 0..2^64: kode yang dikompilasi untuk `Lebar` 0..2^64
/// (6, dengan bit `sempit`) tidak pernah dipakai nilai seperti itu.
const LEBAR_LUAS: u8 = 70;

/// Kode jenis `layak::Jenis` nilai VM (`kode_jenis(jenis_nilai(v))`) tanpa melewati `Jenis`.
#[inline]
fn kode_nilai(v: &VmValue) -> u8 {
    match v {
        VmValue::Int(n) => if i64::try_from(*n).is_ok() { 1 } else if u64::try_from(*n).is_ok() { 6 } else { LEBAR_LUAS },
        VmValue::Bool(_) => 2,
        VmValue::Nil => 3,
        VmValue::Float(_) => 5,
        _ => 4,
    }
}

fn kode_untuk(vm: &Vm, func: &Arc<VmFunction>, ip: usize, kembali: u8, basis: usize) -> Option<KodeJit> {
    let isi = &vm.stack[basis..];
    let pj = &func.chunk.kode_jit;
    let versi = pj.versi.load(Ordering::Relaxed);
    let epoch = super::EPOCH_SPEK.load(Ordering::Relaxed);
    let cocok = |m: &Masuk| m.ip as usize == ip && m.kembali == kembali && m.versi == versi
        && (m.epoch == epoch || !m.kode.is_some_and(|k| k.langsung))
        && m.jenis.len() == isi.len() && m.jenis.iter().zip(isi).all(|(k, v)| *k == kode_nilai(v));
    // Jalur cepat tanpa kunci: entri yang terakhir cocok (entri tidak pernah dibebaskan).
    let c = pj.cepat.load(Ordering::Acquire);
    if let Some(m) = unsafe { c.as_ref() } { if cocok(m) { return m.kode; } }
    let mut pintu = pj.masuk.lock().unwrap_or_else(|p| p.into_inner());
    if let Some(m) = pintu.iter().find(|m| cocok(m)) {
        pj.cepat.store(*m as *const Masuk as *mut Masuk, Ordering::Release);
        return m.kode;
    }
    // Kode berpanggilan langsung dari epoch spekulasi lama tidak akan cocok lagi.
    pintu.retain(|m| m.epoch == epoch || !m.kode.is_some_and(|k| k.langsung));
    if pintu.len() >= MAKS_MASUK { return None; }
    let jenis: Vec<Jenis> = isi.iter().map(jenis_nilai).collect();
    let globals = &vm.globals;
    let cari = |nama: &str| match globals.get(nama) {
        Some(VmValue::Function(g)) => Some(Arc::clone(g)),
        _ => None,
    };
    // `Lebar` 0..2^64 di posisi masuk: kodenya boleh menganggap 64 bit atasnya nol (`jir::turun`, parameter sempit).
    let sempit = isi.iter().enumerate().take(64)
        .filter(|(_, v)| kode_nilai(v) == 6).fold(0u64, |m, (i, _)| m | 1 << i);
    let kode = super::modul::kompilasi(func, ip, &jenis, kembali, sempit, &cari);
    // Bentuk lain jarang menolong fungsi yang sudah gagal sekali (J6 memakai umpan tipe untuk itu).
    if kode.is_none() && kembali == KEMBALI_SKALAR {
        pj.panggilan_mati.store(true, Ordering::Relaxed);
    }
    let m: &'static Masuk = Box::leak(Box::new(Masuk {
        ip: ip as u32, kembali, versi, epoch, kode,
        jenis: jenis.iter().zip(isi).map(|(j, v)| if *j == Jenis::Lebar { kode_nilai(v) } else { kode_jenis(*j) }).collect(),
    }));
    pintu.push(m);
    pj.cepat.store(m as *const Masuk as *mut Masuk, Ordering::Release);
    kode
}

/// Status kode native (`ULANG` juga untuk "tidak dijalankan").
fn jalankan(vm: &mut Vm, kembali: u8) -> Result<i64, VmError> {
    // Tiap tingkat native → langkah VM → native memakai stack Rust; rekursi sedalam itu diteruskan VM,
    // yang bingkainya di heap, sebelum batas `stack_menipis` tercapai.
    let ukuran = crate::interpreter::Interpreter::INTERPRETER_STACK_SIZE;
    let terpakai = crate::interpreter::stack_terpakai();
    if terpakai.is_some_and(|t| t > ukuran / 2) { return Ok(ULANG); }
    let Some(fr) = vm.frames.last() else { return Ok(ULANG) };
    let basis = fr.slot + 1;
    if vm.stack.len() < basis || vm.stack.len() - basis > MAKS_POSISI { return Ok(ULANG); }
    let Some(kode) = kode_untuk(vm, &fr.func, fr.ip, kembali, basis) else { return Ok(ULANG) };
    jalankan_kode(vm, kode, basis, terpakai)
}

/// HOF VM memanggil fungsi atau closure biasa (bukan method, tanpa variadic dan default) yang titik masuk terakhirnya
/// sudah dikompilasi untuk jenis argumen ini: kodenya dan kode jenis titik masuknya, tanpa kunci dan tanpa kompilasi.
/// `None` = lewat `call_value` umum (yang juga mengompilasi).
#[inline]
fn hof_masuk(vm: &Vm, f: &VmValue, args: &[VmValue]) -> Option<(KodeJit, &'static [u8])> {
    if vm.profiling { return None; }
    let func = match f { VmValue::Function(g) => g, VmValue::Closure(c) => &c.func, _ => return None };
    if func.arity as usize != args.len() || func.arity_min != func.arity || func.variadic || func.chunk.tipe_self.is_some() {
        return None;
    }
    let pj = &func.chunk.kode_jit;
    if pj.panggilan_mati.load(Ordering::Relaxed) { return None; }
    let m: &'static Masuk = unsafe { pj.cepat.load(Ordering::Acquire).as_ref() }?;
    let cocok = m.ip == 0 && m.kembali == KEMBALI_SKALAR && m.versi == pj.versi.load(Ordering::Relaxed)
        && (m.epoch == super::EPOCH_SPEK.load(Ordering::Relaxed) || !m.kode.is_some_and(|k| k.langsung))
        && m.jenis.len() == args.len() && m.jenis.iter().zip(args).all(|(k, v)| *k == kode_nilai(v));
    if cocok { m.kode.map(|k| (k, &m.jenis[..])) } else { None }
}

/// Kode native bingkai teratas (basis `basis`) dijalankan dari argumen di stack VM-nya; statusnya. Yang berhasil
/// melepas bingkainya dan mendorong hasilnya seperti `Return` VM.
fn jalankan_kode(vm: &mut Vm, kode: KodeJit, basis: usize, terpakai: Option<usize>) -> Result<i64, VmError> {
    let (st, hasil) = jalankan_mentah(vm, kode, basis, terpakai)?;
    if let Some(hasil) = hasil {
        // `Return` native: bingkainya tanpa `defer` (`DeferPush` selalu titik keluar).
        // Posisi skalar bingkainya dilepas tanpa `drop_glue` (`lambat::potong`).
        if let Some(fr) = vm.ambil_bingkai() { super::lambat::potong(&mut vm.stack, fr.slot); }
        vm.catat_hasil(&hasil);
        vm.stack.push(hasil);
    }
    Ok(st)
}

/// Inti `jalankan_kode`: status dan hasilnya kalau berhasil (bingkainya masih ada); deopt sudah dipulihkan.
fn jalankan_mentah(vm: &mut Vm, kode: KodeJit, basis: usize, terpakai: Option<usize>) -> Result<(i64, Option<VmValue>), VmError> {
    // Bingkai kecil (hampir semua panggilan) tidak membayar alokasi; penyangganya tidak dinolkan dulu, karena
    // tiap posisi yang dipakai ditulis di bawah.
    let isi = &vm.stack[basis..];
    let mut kecil = [std::mem::MaybeUninit::<i64>::uninit(); 32];
    let mut besar = Vec::new();
    let args: &mut [std::mem::MaybeUninit<i64>] = if isi.len() <= kecil.len() { &mut kecil[..isi.len()] } else {
        besar.resize(isi.len(), std::mem::MaybeUninit::new(0));
        &mut besar
    };
    for (a, v) in args.iter_mut().zip(isi) {
        a.write(match v {
            VmValue::Int(n) => *n as i64,
            VmValue::Bool(b) => *b as i64,
            VmValue::Float(f) => f.to_bits() as i64,
            _ => 0,
        });
    }
    // Panggilan native ke-k sama dengan bingkai VM ke-(F+k): yang akan ditolak `periksa_kedalaman`
    // tidak dijalankan native, tapi diserahkan ke VM lewat deopt di instruksi `Call`-nya.
    let batas = match terpakai {
        Some(_) => Vm::BINGKAI_MAKS,
        None => crate::interpreter::Interpreter::MAX_CALL_DEPTH,
    };
    let boleh = ((batas + 2).saturating_sub(vm.frames.len()) as i64).min(KEDALAMAN_MAKS);
    let mut keluar = 0i64;
    // Kode ini dibangkitkan `turun.rs` dengan tanda tangan `KodeJit::masuk` persis.
    let pvm: *mut Vm = vm;
    let st = super::lambat::dengan_konteks(pvm, basis, || unsafe {
        (kode.masuk)(args.as_ptr() as *const i64, (KEDALAMAN_MAKS - boleh) as i32, &mut keluar)
    }) as i64;
    let hasil = match st {
        BERHASIL => Some(VmValue::Int(keluar as i128)),
        BERHASIL_BOOL => Some(VmValue::Bool(keluar != 0)),
        BERHASIL_PECAHAN => Some(VmValue::Float(f64::from_bits(keluar as u64))),
        // Posisi `keluar` bingkai ini, di stack VM.
        BERHASIL_NILAI => Some(vm.stack.get_mut(basis + keluar as usize).map(|v| std::mem::replace(v, VmValue::Nil))
            .expect("bug di jrgc: hasil JIT di luar stack VM")),
        BERHASIL_UNIT => Some(VmValue::Unit),
        DEOPT => { deopt::pulihkan(vm, deopt::ambil()); None }
        GAGAL => return Err(super::lambat::ambil_galat()),
        // ULANG: belum ada yang dijalankan; VM melanjutkan bingkainya dari `ip` yang sama.
        _ => None,
    };
    Ok((st, hasil))
}

/// Sesi panggilan berulang dari HOF VM (`Vm::Panggil`): bingkai callback didorong sekali, tiap panggilan cuma
/// menulis argumennya dan menjalankan kodenya. Bingkainya hidup cuma di antara panggilan sesi itu.
pub(crate) struct SesiHof {
    kode: KodeJit,
    jenis: &'static [u8],
    slot: usize,
    pub(crate) terbuka: bool,
}

/// Sesi untuk `f` atas argumen sejenis `args` (`hof_siap`), atau `None` (belum ada yang berubah).
pub(crate) fn sesi_buka(vm: &mut Vm, f: &VmValue, args: &[VmValue]) -> Option<SesiHof> {
    let (kode, jenis) = hof_masuk(vm, f, args)?;
    let (func, closure) = match f {
        VmValue::Function(g) => (Arc::clone(g), None),
        VmValue::Closure(c) => (Arc::clone(&c.func), Some(Arc::clone(c))),
        _ => return None,
    };
    vm.periksa_kedalaman(&func.name, None).ok()?;
    let slot = vm.stack.len();
    vm.stack.push(f.clone());
    for _ in 0..args.len() { vm.stack.push(VmValue::Nil); }
    let argc = func.arity as u8;
    vm.dorong_bingkai(crate::vm::vm::CallFrame { func, ip: 0, slot, defers: Vec::new(), argc, closure });
    Some(SesiHof { kode, jenis, slot, terbuka: true })
}

/// Satu panggilan sesi. `Err(args)` = argumen berjenis lain dari sesinya (belum ada yang berubah); selain itu
/// hasilnya — kalau kodenya tidak selesai (deopt, galat), VM menyelesaikan bingkainya dan sesinya tertutup.
pub(crate) fn sesi_panggil<const N: usize>(vm: &mut Vm, s: &mut SesiHof, args: [VmValue; N]) -> Result<Result<VmValue, VmError>, [VmValue; N]> {
    let terpakai = crate::interpreter::stack_terpakai();
    if s.jenis.len() != N || !s.jenis.iter().zip(&args).all(|(k, v)| *k == kode_nilai(v))
        || terpakai.is_some_and(|t| t > crate::interpreter::Interpreter::INTERPRETER_STACK_SIZE / 2) {
        return Err(args);
    }
    let basis = s.slot + 1;
    for (i, a) in args.into_iter().enumerate() { super::lambat::timpa(&mut vm.stack[basis + i], a); }
    let fr = vm.frames.last().expect("bingkai sesi");
    if let Some(p) = &fr.func.chunk.profil {
        p.catat_panggilan();
        p.jit_masuk.store(p.jit_masuk.load(Ordering::Relaxed).wrapping_add(1), Ordering::Relaxed);
    }
    let dasar = vm.frames.len() - 1;
    match jalankan_mentah(vm, s.kode, basis, terpakai) {
        Ok((_, Some(v))) => {
            // Sisa posisi yang dipakai kodenya dilepas; argumen ditimpa panggilan berikutnya.
            super::lambat::potong(&mut vm.stack, basis + N);
            Ok(Ok(v))
        }
        Ok((st, None)) => {
            if st == DEOPT {
                if let Some(p) = vm.frames.last().and_then(|f| f.func.chunk.profil.as_ref()) { p.jit_deopt.fetch_add(1, Ordering::Relaxed); }
            }
            s.terbuka = false;
            Ok(vm.selesaikan_dari(Ok(()), dasar, s.slot))
        }
        Err(e) => { s.terbuka = false; Ok(vm.selesaikan_dari(Err(e), dasar, s.slot)) }
    }
}

/// Bingkai sesi dilepas seperti `Return`.
pub(crate) fn sesi_tutup(vm: &mut Vm, s: SesiHof) {
    if !s.terbuka { return; }
    vm.ambil_bingkai();
    super::lambat::potong(&mut vm.stack, s.slot);
}
