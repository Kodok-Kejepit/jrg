// runtime/src/mini.rs — jembatan mini: builtin murni yang intinya bersama `jrgc` (`numerik_inti`, `teks_inti`,
// `semver_inti`, `gzip_inti`, `xml_inti`, `url_inti`, `toml_inti`, `form_inti`) dilayani di runtime sendiri, dengan ABI `jrg_jembatan` yang sama; `primitif.c`
// mencobanya lebih dulu, dan yang bukan miliknya atau tak ia kenali utuh diserahkan ke jembatan `jrgc` (`TIDAK`).
use alloc::string::String;
use alloc::vec::Vec;

use crate::json_llvm::{bocorkan, seragamkan, Dua, KotakAny, KATA_ARRAY, KATA_DICT, LANGKAH};
use crate::nilai_k::{Keluar, NilaiK};
use crate::{borrow_str, jrg_alloc};

/// Bukan milik jembatan mini: `jrg_jembatan` meneruskannya ke pustaka jembatan.
const TIDAK: i32 = -100;

/// Dict bertanda (tag 12): struct/tuple/enum milik program yang sudah diterjemahkan untuk jembatan; kuncinya sama
/// dengan `TANDA_*` di `codegen_jembatan.rs` dan `Peta::jadi` di jembatan, yang aturannya diikuti di sini.
const TAG_BERTANDA: i32 = 12;
const TAG_BURAM: i32 = 10;
const TANDA_STRUCT: &str = "\u{1}struct";
const TANDA_PRIVAT: &str = "\u{1}privat";
const TANDA_TUPLE: &str = "\u{1}tuple";
const TANDA_ENUM: &str = "\u{1}enum";
const TANDA_VARIAN: &str = "\u{1}varian";

/// Pasangan kunci-nilai sebuah dict (tag 7 atau 12) sebagai kotak, urut penyimpanannya.
unsafe fn pasangan(a: &KotakAny) -> Vec<(String, KotakAny)> {
    let s = seragamkan(&KotakAny { tag: (a.tag & !255) | 7, ..*a }, KATA_DICT);
    let p = s.a as *const u8;
    (0..s.b as usize).map(|i| {
        let pas = p.add(i * LANGKAH as usize);
        let k = *(pas as *const [u64; 2]);
        (String::from(borrow_str(k[0] as *const u8, k[1] as i64)), *(pas.add(16) as *const KotakAny))
    }).collect()
}

/// Sarang paling dalam yang dibaca, sama dengan `dok::numeric::SARANG_NILAI`; di bawahnya diserahkan ke jembatan.
const SARANG_NILAI: usize = 512;

/// Kotak sebagai `NilaiK`, atau `None` kalau isinya butuh jembatan untuk dibaca utuh (struct, rune, titipan, ..).
unsafe fn ke_nilai(a: &KotakAny) -> Option<NilaiK> { ke_nilai_di(a, 0) }

unsafe fn ke_nilai_di(a: &KotakAny, dalam: usize) -> Option<NilaiK> {
    if dalam >= SARANG_NILAI && matches!(a.tag & 255, 6 | 7 | TAG_BERTANDA | TAG_BURAM) { return None; }
    Some(match a.tag & 255 {
        0 => NilaiK::Nil,
        1 => NilaiK::Bool(a.a & 255 != 0),
        2 => NilaiK::Int(a.a as i64 as i128),
        3 => NilaiK::Float(f64::from_bits(a.a)),
        5 => NilaiK::Str(String::from(borrow_str(a.a as *const u8, a.b as i64))),
        8 => NilaiK::Unit,
        6 => {
            let s = seragamkan(a, KATA_ARRAY);
            let p = s.a as *const KotakAny;
            let isi = (0..s.b as usize).map(|i| ke_nilai_di(&*p.add(i), dalam + 1)).collect::<Option<Vec<_>>>()?;
            NilaiK::Larik { isi, tampil: String::new() }
        }
        7 => {
            let field = pasangan(a).iter().map(|(k, v)| Some((k.clone(), ke_nilai_di(v, dalam + 1)?))).collect::<Option<Vec<_>>>()?;
            NilaiK::Struktur { nama: String::from("dict"), field, tampil: String::new() }
        }
        // Enum dan struct cuma dilihat nama tipenya, tuple dengan isinya — sama dengan `dok::numeric::ke_nilai` di VM.
        TAG_BERTANDA => {
            let p = pasangan(a);
            let tanda = |t: &str| p.iter().find(|(k, _)| k == t).map(|(_, v)| *v);
            let teks = |v: KotakAny| if v.tag & 255 == 5 { Some(String::from(borrow_str(v.a as *const u8, v.b as i64))) } else { None };
            if let (Some(e), Some(_)) = (tanda(TANDA_ENUM).and_then(teks), tanda(TANDA_VARIAN).and_then(teks)) {
                return Some(NilaiK::Lain { tipe: alloc::format!("enum:{}", e), tampil: String::new() });
            }
            if tanda(TANDA_TUPLE).is_some() {
                let n = p.iter().filter(|(k, _)| !k.starts_with('\u{1}')).count();
                let isi = (0..n).map(|i| {
                    let k = alloc::format!("{}", i);
                    ke_nilai_di(&p.iter().find(|(t, _)| *t == k)?.1, dalam + 1)
                }).collect::<Option<Vec<_>>>()?;
                return Some(NilaiK::Tupel { isi, tampil: String::new() });
            }
            // Struct milik program juga cuma nama tipenya, seperti di VM; inti bersama hanya membuka dict.
            match tanda(TANDA_STRUCT).and_then(teks) {
                Some(t) => return Some(NilaiK::Lain { tipe: alloc::format!("struct:{}", t), tampil: String::new() }),
                None => {
                    let field = p.iter().map(|(k, v)| Some((k.clone(), ke_nilai_di(v, dalam + 1)?))).collect::<Option<Vec<_>>>()?;
                    NilaiK::Struktur { nama: String::from("dict"), field, tampil: String::new() }
                }
            }
        }
        TAG_BURAM => {
            let mut o = KotakAny { tag: 0, sela: 0, a: 0, b: 0 };
            if jrg_buram_ke_bertanda(a, &mut o) == 0 || o.tag & 255 == TAG_BURAM { return None; }
            return ke_nilai_di(&o, dalam);
        }
        _ => return None,
    })
}

extern "C" {
    fn jrg_dict_tempat(d: *mut Dua, langkah: i64, jajar: i64, kp: *const u8, kl: i64) -> *mut u8;
    fn jrg_dict_find(p: *const u8, len: i64, langkah: i64, kp: *const u8, kl: i64) -> i64;
    fn jrg_buram_ke_bertanda(a: *const KotakAny, out: *mut KotakAny) -> i32;
    fn jrg_panic_field_dict(p: *const u8, len: i64, langkah: i64, ap: *const u8, al: i64, bp: *const u8, bl: i64) -> !;
}

/// Nilai tanpa struct/tuple/enum/titipan di dalamnya: yang itu dikembalikan jembatan sebagai titipan, bukan apa adanya.
unsafe fn polos(v: &KotakAny) -> bool {
    fn bersih(n: &NilaiK) -> bool {
        match n {
            NilaiK::Lain { .. } | NilaiK::Kanvas(_) | NilaiK::Tupel { .. } => false,
            NilaiK::Larik { isi, .. } => isi.iter().all(bersih),
            NilaiK::Struktur { field, .. } => field.iter().all(|(_, x)| bersih(x)),
            _ => true,
        }
    }
    ke_nilai(v).is_some_and(|n| bersih(&n))
}

/// `::field` (`d.k` atas nilai bertag) yang isinya dict: kunci yang hilang dilaporkan dengan kalimat acuan yang
/// disusun saat kompilasi (`depan`, `belakang`); selain dict (tuple, titipan) milik jembatan.
unsafe fn field_dict(a: *const KotakAny, out: *mut KotakAny) -> i32 {
    let (d, k, depan, belakang, izin) = (&*a, &*a.add(1), &*a.add(2), &*a.add(3), &*a.add(4));
    if k.tag & 255 != 5 { return TIDAK; }
    // Struct/tuple milik program: field yang ada dijawab; enum, field hilang dan kalimatnya milik jembatan.
    if d.tag & 255 == TAG_BERTANDA {
        let kunci = borrow_str(k.a as *const u8, k.b as i64);
        let p = pasangan(d);
        if p.iter().any(|(t, _)| t == TANDA_ENUM || t == TANDA_VARIAN) { return TIDAK; }
        // Field privat (`field:Pemilik` di `TANDA_PRIVAT`): ditolak dengan kalimat acuan, juga di `--bebas` yang tanpa
        // jembatan penuh — dulu dijawab apa adanya (AGI-20261201-01).
        let nama_struct = p.iter().find(|(t, _)| t == TANDA_STRUCT)
            .filter(|(_, v)| v.tag & 255 == 5).map(|(_, v)| borrow_str(v.a as *const u8, v.b as i64));
        let boleh = izin.tag & 255 == 5 && nama_struct.is_some_and(|n|
            borrow_str(izin.a as *const u8, izin.b as i64).split(',').any(|x| x == n));
        if let Some((_, v)) = p.iter().find(|(t, _)| t == TANDA_PRIVAT).filter(|_| !boleh) {
            if v.tag & 255 == 5 {
                let daftar = borrow_str(v.a as *const u8, v.b as i64);
                if let Some(pemilik) = daftar.split(',').find_map(|e| {
                    let (f, pm) = e.split_once(':').unwrap_or((e, ""));
                    (f == kunci).then_some(pm)
                }) {
                    let pesan = crate::kalimat_inti::pesan_field_privat(kunci, pemilik);
                    crate::jrg_panic(pesan.as_ptr(), pesan.len() as i64);
                }
            }
        }
        return match p.iter().find(|(t, _)| t == kunci) {
            Some((_, v)) if polos(v) => { out.write(*v); 0 }
            _ => TIDAK,
        };
    }
    if d.tag != KATA_DICT { return TIDAK; }
    let i = jrg_dict_find(d.a as *const u8, d.b as i64, LANGKAH, k.a as *const u8, k.b as i64);
    if i < 0 {
        jrg_panic_field_dict(d.a as *const u8, d.b as i64, LANGKAH, depan.a as *const u8, depan.b as i64, belakang.a as *const u8, belakang.b as i64);
    }
    out.write(*((d.a as *const u8).add(i as usize * LANGKAH as usize + 16) as *const KotakAny));
    0
}

/// `NilaiK` sebagai kotak, bentuk yang sama dengan `ke_any` jembatan; `None` untuk yang di sana jadi titipan.
fn ke_kotak(n: &NilaiK) -> Option<KotakAny> {
    let k = |tag: i32, a: u64, b: u64| KotakAny { tag, sela: 0, a, b };
    Some(match n {
        NilaiK::Nil => k(0, 0, 0),
        NilaiK::Unit => k(8, 0, 0),
        NilaiK::Bool(b) => k(1, *b as u64, 0),
        NilaiK::Int(i) => k(2, i64::try_from(*i).ok()? as u64, 0),
        NilaiK::Float(f) => k(3, f.to_bits(), 0),
        NilaiK::Str(s) => { let (p, l) = bocorkan(s.clone()); k(5, p, l) }
        NilaiK::Larik { isi, .. } => {
            let kotak = isi.iter().map(ke_kotak).collect::<Option<Vec<_>>>()?;
            let buf = jrg_alloc((kotak.len().max(1) * 24) as i64, 8) as *mut KotakAny;
            for (i, x) in kotak.iter().enumerate() { unsafe { buf.add(i).write(*x); } }
            k(KATA_ARRAY, buf as u64, kotak.len() as u64)
        }
        // Dict dari inti bersama (`semver::parse`): kunci urut seperti dict mana pun di runtime.
        NilaiK::Struktur { nama, field, .. } if nama == "dict" => {
            let mut d = Dua { ptr: core::ptr::null_mut(), len: 0 };
            for (kunci, v) in field {
                let x = ke_kotak(v)?;
                let (kp, kl) = bocorkan(kunci.clone());
                unsafe { (jrg_dict_tempat(&mut d, LANGKAH, 8, kp as *const u8, kl as i64).add(16) as *mut KotakAny).write(x); }
            }
            k(KATA_DICT, d.ptr as u64, d.len as u64)
        }
        NilaiK::Struktur { .. } | NilaiK::Tupel { .. } | NilaiK::Kanvas(_) | NilaiK::Lain { .. } => return None,
    })
}

/// `dok::json_decode(s)` lewat pengurai bersama `json_inti` (yang sama dengan `dok::json::decode`): `Err` dan hasil
/// tanpa objek dijawab di sini; objek jadi struct `JsonObject` milik `jrgc`, jadi diserahkan ke jembatan.
fn json_decode(a: &[NilaiK]) -> Option<Result<Keluar, String>> {
    use crate::json_inti::{self, Json};
    fn ke(j: &Json) -> Option<NilaiK> {
        Some(match j {
            Json::Null => NilaiK::Nil,
            Json::Bool(b) => NilaiK::Bool(*b),
            Json::Int(n) => NilaiK::Int(*n),
            Json::Float(f) => NilaiK::Float(*f),
            Json::Str(t) => NilaiK::Str(t.clone()),
            Json::Arr(x) => NilaiK::Larik { isi: x.iter().map(ke).collect::<Option<Vec<_>>>()?, tampil: String::new() },
            Json::Obj(_) => return None,
        })
    }
    let s = match a.first() {
        Some(NilaiK::Str(s)) => s,
        lain => return Some(Err(alloc::format!("dok::json_decode: butuh string, dapat `{}`",
            lain.map(|v| v.nama_tipe()).unwrap_or_else(|| String::from("tidak ada argumen"))))),
    };
    match json_inti::urai(s) {
        Err(e) => Some(Ok(Keluar::Err(NilaiK::Str(alloc::format!("dok::json_decode: {}", e))))),
        Ok(j) => { let n = ke(&j); json_inti::lepas(j); n.map(|n| Ok(Keluar::Ok(n))) }
    }
}

/// Apakah `nama` dilayani jembatan mini (dipakai `jrgc` lewat salinan daftar yang sama).
fn milik(nama: &str) -> bool {
    nama == "dok::json_decode" || [crate::numerik_inti::NAMA, crate::teks_inti::NAMA, crate::semver_inti::NAMA, crate::gzip_inti::NAMA, crate::xml_inti::NAMA, crate::url_inti::NAMA, crate::toml_inti::NAMA, crate::form_inti::NAMA].iter().any(|d| d.contains(&nama))
}

/// Pola tuple atas nilai bertag: 1 kalau kotaknya tuple berelemen `n`, elemennya ditulis ke `keluar` sebagai kotak.
/// # Safety
/// `a` kotak yang sah; `keluar` muat `n` kotak.
#[no_mangle]
pub unsafe extern "C" fn jrg_tupel_bertag(a: *const KotakAny, n: i64, keluar: *mut KotakAny) -> i32 {
    if (*a).tag & 255 != TAG_BURAM { return 0; }
    let mut o = KotakAny { tag: 0, sela: 0, a: 0, b: 0 };
    if jrg_buram_ke_bertanda(a, &mut o) == 0 || o.tag & 255 != TAG_BERTANDA { return 0; }
    let p = pasangan(&o);
    if !p.iter().any(|(k, _)| k == TANDA_TUPLE) || p.iter().filter(|(k, _)| !k.starts_with('\u{1}')).count() as i64 != n {
        return 0;
    }
    for i in 0..n as usize {
        let k = alloc::format!("{}", i);
        match p.iter().find(|(t, _)| *t == k) { Some((_, v)) => *keluar.add(i) = *v, None => return 0 }
    }
    1
}

/// ABI `jrg_jembatan_panggil` tanpa kait: 0 nilai biasa, 1 `Ok`, 3 `Err`, -1 galat (kalimatnya di `out`), `TIDAK` bukan milik ini.
/// # Safety
/// `nama`/`args` menunjuk `nl` bita dan `n` kotak yang sah; `out` boleh ditulis.
#[no_mangle]
pub unsafe extern "C" fn jrg_jembatan_mini(nama: *const u8, nl: i64, args: *const KotakAny, n: i64, out: *mut KotakAny) -> i32 {
    let nama = borrow_str(nama, nl);
    if nama == "::field" && n == 5 { return field_dict(args, out); }
    if !milik(nama) { return TIDAK; }
    let Some(masuk) = (0..n as usize).map(|i| ke_nilai(&*args.add(i))).collect::<Option<Vec<_>>>() else { return TIDAK };
    let jawab = crate::numerik_inti::panggil(nama, &masuk).or_else(|| crate::teks_inti::panggil(nama, &masuk))
        .map(|r| r.map(Keluar::Nilai)).or_else(|| crate::semver_inti::panggil(nama, &masuk))
        .or_else(|| crate::gzip_inti::panggil(nama, &masuk))
        .or_else(|| crate::xml_inti::panggil(nama, &masuk))
        .or_else(|| crate::url_inti::panggil(nama, &masuk))
        .or_else(|| crate::toml_inti::panggil(nama, &masuk))
        .or_else(|| crate::form_inti::panggil(nama, &masuk))
        .or_else(|| if nama == "dok::json_decode" { json_decode(&masuk) } else { None });
    let (kode, v) = match jawab {
        None => return TIDAK,
        Some(Err(e)) => { let (p, l) = bocorkan(e); out.write(KotakAny { tag: 5, sela: 0, a: p, b: l }); return -1; }
        Some(Ok(Keluar::Nilai(v))) => (0, v),
        Some(Ok(Keluar::Ok(v))) => (1, v),
        Some(Ok(Keluar::Err(v))) => (3, v),
        Some(Ok(Keluar::Some(v))) => (1, v),
        Some(Ok(Keluar::None)) => { out.write(KotakAny { tag: 0, sela: 0, a: 0, b: 0 }); return 2; }
    };
    match ke_kotak(&v) { Some(x) => { out.write(x); kode } None => TIDAK }
}
