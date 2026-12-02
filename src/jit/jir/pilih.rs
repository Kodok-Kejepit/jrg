//! Cabang kecil yang murni jadi pilihan tanpa cabang (if-conversion): kedua jalur yang cuma konstanta/aritmetika
//! tanpa jaga dan bertemu di satu blok dijalankan dua-duanya, argumen titik temunya dipilih `Inst::Pilih` (rantai
//! `match` atas data acak dulu salah tebak cabang tiap putaran; Cranelift tidak melakukannya sendiri).

use std::collections::{HashMap, HashSet};

use super::{Akhir, Blok, Fungsi, Inst, Nilai, Tipe};

/// Batas instruksi kedua jalur per konversi: keduanya selalu dijalankan.
const MAKS: usize = 40;

/// Tanpa efek dan tidak bisa berhenti di tengah, jadi boleh dijalankan di jalur yang tidak diambil. Bagi/sisa
/// dikecualikan: pembaginya mungkin cuma terbukti bukan nol di jalurnya sendiri.
fn murni(i: &Inst) -> bool {
    match i {
        Inst::Biner { op, jaga: None, .. } => !matches!(op, super::Biner::IBagi | super::Biner::ISisa),
        Inst::KonstI { .. } | Inst::KonstF { .. } | Inst::Unar { jaga: None, .. } | Inst::Pilih { .. } => true,
        _ => false,
    }
}

/// Salinan instruksi murni `i` dengan operand menurut `peta` dan hasil bernomor baru (dicatat di `peta`).
fn salin(f: &mut Fungsi, i: &Inst, peta: &mut HashMap<Nilai, Nilai>) -> Inst {
    let g = |v: Nilai, peta: &HashMap<Nilai, Nilai>| *peta.get(&v).unwrap_or(&v);
    let mut baru = |h: Nilai, peta: &mut HashMap<Nilai, Nilai>| { let n = f.nilai_baru(f.tipe(h)); peta.insert(h, n); n };
    match i {
        Inst::KonstI { hasil, nilai } => Inst::KonstI { hasil: baru(*hasil, peta), nilai: *nilai },
        Inst::KonstF { hasil, nilai } => Inst::KonstF { hasil: baru(*hasil, peta), nilai: *nilai },
        Inst::Biner { hasil, op, a, b, .. } => {
            let (a, b) = (g(*a, peta), g(*b, peta));
            Inst::Biner { hasil: baru(*hasil, peta), op: *op, a, b, jaga: None }
        }
        Inst::Unar { hasil, op, a, .. } => { let a = g(*a, peta); Inst::Unar { hasil: baru(*hasil, peta), op: *op, a, jaga: None } }
        Inst::Pilih { hasil, jika, ya, tidak } => {
            let (j, y, t) = (g(*jika, peta), g(*ya, peta), g(*tidak, peta));
            Inst::Pilih { hasil: baru(*hasil, peta), jika: j, ya: y, tidak: t }
        }
        _ => unreachable!("cuma instruksi murni"),
    }
}

fn penerus(a: &Option<Akhir>) -> Vec<usize> {
    match a {
        Some(Akhir::Lompat { ke, .. }) => vec![ke.0 as usize],
        Some(Akhir::Cabang { ya, tidak, .. }) => vec![ya.0 as usize, tidak.0 as usize],
        Some(Akhir::CabangVm { tujuan, .. }) => tujuan.iter().map(|t| t.0 .0 as usize).collect(),
        _ => Vec::new(),
    }
}

/// Nilai yang disebut blok `b` (parameter, instruksi, keadaan deopt, akhir), dibaca dari bentuk `Debug`-nya supaya
/// tidak ada varian instruksi yang terlewat.
fn disebut(d: &super::DataBlok) -> HashSet<u32> {
    let t = format!("{:?} {:?} {:?}", d.params, d.inst, d.akhir);
    t.match_indices("Nilai(").filter_map(|(i, _)| {
        let s = &t[i + 6..];
        s[..s.find(')')?].parse().ok()
    }).collect()
}

/// Blok yang nilainya (parameter dan hasil) cuma disebut dirinya sendiri: boleh dilewati jalur yang disalin.
fn tertutup(f: &Fungsi) -> Vec<bool> {
    // Blok yang menyebut tiap nilai: satu blok, atau `usize::MAX` = lebih dari satu.
    let mut oleh: HashMap<u32, usize> = HashMap::new();
    for (b, d) in f.blok.iter().enumerate() {
        for v in disebut(d) {
            let e = oleh.entry(v).or_insert(b);
            if *e != b { *e = usize::MAX; }
        }
    }
    f.blok.iter().enumerate().map(|(b, d)| {
        let milik: Vec<u32> = d.params.iter().map(|p| p.0).chain(d.inst.iter().filter_map(|i| match i {
            Inst::KonstI { hasil, .. } | Inst::KonstF { hasil, .. } | Inst::Biner { hasil, .. } | Inst::Unar { hasil, .. }
            | Inst::Pilih { hasil, .. } => Some(hasil.0),
            _ => None,
        })).collect();
        milik.iter().all(|v| oleh.get(v).is_none_or(|c| *c == b))
    }).collect()
}

/// Operand untuk mencocokkan hitungan: nilai, atau konstanta bulat menurut isinya.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Op { N(Nilai), K(i64) }

/// Hitungan bulat yang sudah ada di blok cabang `a` (berjaga atau tidak), menurut operasi dan operandnya.
struct Ada { hitung: HashMap<(super::Biner, Op, Op), Nilai>, konst: HashMap<Nilai, i64> }

fn op(v: Nilai, konst: &HashMap<Nilai, i64>) -> Op { konst.get(&v).map_or(Op::N(v), |k| Op::K(*k)) }

fn ada_di(f: &Fungsi, a: usize) -> Ada {
    let mut x = Ada { hitung: HashMap::new(), konst: HashMap::new() };
    for i in &f.blok[a].inst {
        match i {
            Inst::KonstI { hasil, nilai } => { x.konst.insert(*hasil, *nilai); }
            Inst::Biner { hasil, op: o, a, b, .. } => { let k = (*o, op(*a, &x.konst), op(*b, &x.konst)); x.hitung.insert(k, *hasil); }
            _ => {}
        }
    }
    x
}

/// Instruksi berjaga yang hasil identiknya sudah dihitung di blok cabang: tidak perlu dijalankan lagi (dan jaganya
/// tidak pernah gagal di sini, karena hitungan yang sama sudah lolos di sana).
fn sudah_ada(i: &Inst, peta: &HashMap<Nilai, Nilai>, konst: &HashMap<Nilai, i64>, ada: &Ada) -> Option<(Nilai, Nilai)> {
    let Inst::Biner { hasil, op: o, a, b, jaga: Some(_) } = i else { return None };
    let g = |v: &Nilai| { let v = *peta.get(v).unwrap_or(v); konst.get(&v).or(ada.konst.get(&v)).map_or(Op::N(v), |k| Op::K(*k)) };
    ada.hitung.get(&(*o, g(a), g(b))).map(|h| (*hasil, *h))
}

/// Jalur lurus murni dari `awal` (berargumen `args`): blok yang isinya murni, berakhir `Lompat` dan `tertutup` disalin
/// (nilai baru), sampai blok pertama yang bukan begitu. Hasilnya salinan instruksinya, blok ujung, dan argumennya.
fn jalur(f: &mut Fungsi, tutup: &[bool], ada: &Ada, awal: usize, args: &[Nilai]) -> Option<(Vec<Inst>, usize, Vec<Nilai>)> {
    let (mut b, mut a) = (awal, args.to_vec());
    let (mut inst, mut peta, mut langkah) = (Vec::new(), HashMap::new(), 0);
    let mut konst: HashMap<Nilai, i64> = HashMap::new();
    loop {
        let d = &f.blok[b];
        let lurus = b != f.masuk.0 as usize && tutup[b] && matches!(d.akhir, Some(Akhir::Lompat { .. }));
        if !lurus { return Some((inst, b, a)); }
        if langkah > 16 || d.params.len() != a.len() { return None; }
        let (params, isi, akhir) = (d.params.clone(), d.inst.clone(), d.akhir.clone());
        // Dicoba atas salinan: blok yang ternyata memuat instruksi yang tidak bisa dijalankan di sini jadi ujung jalur.
        let (mut peta2, mut konst2, n0, mut tambah) = (peta.clone(), konst.clone(), f.tipe.len(), Vec::new());
        for (p, v) in params.iter().zip(&a) { peta2.insert(*p, *v); }
        let mut utuh = true;
        for i in &isi {
            if let Some((h, x)) = sudah_ada(i, &peta2, &konst2, ada) { peta2.insert(h, x); continue; }
            if !murni(i) { utuh = false; break; }
            let s = salin(f, i, &mut peta2);
            if let Inst::KonstI { hasil, nilai } = &s { konst2.insert(*hasil, *nilai); }
            tambah.push(s);
        }
        if !utuh { f.tipe.truncate(n0); return Some((inst, b, a)); }
        if inst.len() + tambah.len() > MAKS { return None; }
        inst.extend(tambah);
        (peta, konst) = (peta2, konst2);
        langkah += 1;
        let Some(Akhir::Lompat { ke, args }) = akhir else { unreachable!("baru diperiksa") };
        a = args.iter().map(|v| *peta.get(v).unwrap_or(v)).collect();
        b = ke.0 as usize;
    }
}

pub fn jalankan(f: &mut Fungsi) {
    let mut berubah_sekali = false;
    loop {
        let mut berubah = false;
        let tutup = tertutup(f);
        for a in 0..f.blok.len() {
            let Some(Akhir::Cabang { kondisi, ya, ya_args, tidak, tidak_args }) = f.blok[a].akhir.clone() else { continue };
            let n0 = f.tipe.len();
            let ada = ada_di(f, a);
            let (Some(sy), Some(st)) = (jalur(f, &tutup, &ada, ya.0 as usize, &ya_args), jalur(f, &tutup, &ada, tidak.0 as usize, &tidak_args)) else {
                f.tipe.truncate(n0);
                continue;
            };
            // `select` atas 128 bit dibiarkan bercabang.
            let l = sy.2.iter().zip(&st.2).any(|(x, y)| x != y && f.tipe(*x) == Tipe::L);
            if sy.1 != st.1 || sy.1 == a || sy.0.len() + st.0.len() > MAKS || l { f.tipe.truncate(n0); continue; }
            let mut inst = sy.0;
            inst.extend(st.0);
            let mut args = Vec::new();
            for (x, y) in sy.2.iter().zip(&st.2) {
                if x == y { args.push(*x); continue; }
                let h = f.nilai_baru(f.tipe(*x));
                inst.push(Inst::Pilih { hasil: h, jika: kondisi, ya: *x, tidak: *y });
                args.push(h);
            }
            f.blok[a].inst.extend(inst);
            f.blok[a].akhir = Some(Akhir::Lompat { ke: Blok(sy.1 as u32), args });
            berubah = true;
            berubah_sekali = true;
            // Blok `a` sekarang menyebut nilai lain: `tertutup` dihitung ulang sebelum konversi berikutnya.
            break;
        }
        if !berubah { break; }
    }
    if berubah_sekali { netralkan(f); }
}

/// Blok yang tak terjangkau lagi dikosongkan dan lompat ke dirinya sendiri: tidak memakai nilai blok lain (pemeriksa
/// menuntutnya untuk blok tak terjangkau) dan tidak membuat callee-nya ditolak penyisip (`bisa_sisip`).
fn netralkan(f: &mut Fungsi) {
    let mut lihat = vec![false; f.blok.len()];
    let mut tumpuk = vec![f.masuk.0 as usize];
    while let Some(b) = tumpuk.pop() {
        if std::mem::replace(&mut lihat[b], true) { continue; }
        tumpuk.extend(penerus(&f.blok[b].akhir));
    }
    for (b, d) in f.blok.iter_mut().enumerate() {
        if lihat[b] { continue; }
        d.inst.clear();
        d.akhir = Some(Akhir::Lompat { ke: Blok(b as u32), args: d.params.clone() });
    }
}
