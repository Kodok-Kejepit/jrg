// src/nilai_k.rs — nilai netral yang dibaca inti `no_std` bersama (`Canvas::`, `dok::` numerik).
// SALINAN PERSISNYA di `runtime/src/nilai_k.rs`, dijaga tes; tiap mesin menerjemahkan nilainya sendiri ke sini.
use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;
#[allow(unused_imports)]
use crate::canvas::matek::*;

/// Nilai JRG sejauh yang dibaca inti bersama (kanvas, numerik). `tampil` di `Struktur`/`Larik`/`Lain` cuma diisi untuk tempat teks
/// yang DIRENDER (`tempat_teks`); di tempat lain kosong, karena tak pernah dibaca.
#[derive(Debug, Clone)]
pub enum NilaiK {
    Nil,
    Unit,
    Bool(bool),
    Int(i128),
    Float(f64),
    Str(String),
    /// Struct milik program (`nama` tanpa awalan) atau dict (`nama` = `"dict"`).
    Struktur { nama: String, field: Vec<(String, NilaiK)>, tampil: String },
    Larik { isi: Vec<NilaiK>, tampil: String },
    /// Tuple (kepala permintaan `dok::` berbentuk `[(nama, isi)]`).
    Tupel { isi: Vec<NilaiK>, tampil: String },
    /// Kanvas lain; nomornya dimengerti `Tuan::sumber`.
    Kanvas(usize),
    Lain { tipe: String, tampil: String },
}

/// Jawaban inti bersama yang bisa berbentuk `Result`/`Option` (`semver_inti`, ..): jembatan mini menulisnya dengan kode
/// hasil `jrg_jembatan` yang sama (0 nilai, 1 `Ok`/`Some`, 2 `None`, 3 `Err`).
#[derive(Debug, Clone)]
pub enum Keluar { Nilai(NilaiK), Ok(NilaiK), Err(NilaiK), Some(NilaiK), None }

/// Array bilangan 0 sampai 255 sebagai byte; kalimatnya sama dengan `dok::crypto::array_ke_byte`.
pub fn byte_dari(isi: &[NilaiK], nama: &str) -> Result<Vec<u8>, String> {
    isi.iter().enumerate().map(|(i, e)| match e {
        NilaiK::Int(n) if (0..=255).contains(n) => Ok(*n as u8),
        NilaiK::Int(n) => Err(format!("{}: elemen ke-{} array byte harus 0 sampai 255, dapat {}", nama, i, n)),
        lain => Err(format!("{}: elemen ke-{} array byte harus bilangan 0 sampai 255, dapat `{}`", nama, i, lain.nama_tipe())),
    }).collect()
}

/// Byte sebagai array bilangan, bentuk `dok::crypto::byte_ke_array`.
pub fn larik_byte(b: Vec<u8>) -> NilaiK { NilaiK::Larik { isi: b.into_iter().map(|x| NilaiK::Int(x as i128)).collect(), tampil: String::new() } }

impl NilaiK {
    /// Sama dengan `Value::type_name` mesin acuan.
    pub fn nama_tipe(&self) -> String {
        match self {
            NilaiK::Nil => "nil".to_string(),
            NilaiK::Unit => "unit".to_string(),
            NilaiK::Bool(_) => "bool".to_string(),
            NilaiK::Int(_) => "int".to_string(),
            NilaiK::Float(_) => "float".to_string(),
            NilaiK::Str(_) => "string".to_string(),
            NilaiK::Struktur { nama, .. } if nama == "dict" => "dict".to_string(),
            NilaiK::Struktur { nama, .. } => format!("struct:{}", nama),
            NilaiK::Larik { .. } => "array".to_string(),
            NilaiK::Tupel { .. } => "tuple".to_string(),
            NilaiK::Kanvas(_) => "canvas".to_string(),
            NilaiK::Lain { tipe, .. } => tipe.clone(),
        }
    }

    /// Sama dengan `Display` nilai acuan.
    pub fn tampil(&self) -> String {
        match self {
            NilaiK::Nil => "nil".to_string(),
            NilaiK::Unit => "()".to_string(),
            NilaiK::Bool(b) => b.to_string(),
            NilaiK::Int(n) => n.to_string(),
            NilaiK::Float(f) => tampil_pecahan(*f),
            NilaiK::Str(s) => s.clone(),
            NilaiK::Struktur { tampil, .. } | NilaiK::Larik { tampil, .. } | NilaiK::Tupel { tampil, .. }
            | NilaiK::Lain { tampil, .. } => tampil.clone(),
            NilaiK::Kanvas(_) => "<canvas>".to_string(),
        }
    }

    pub fn field(&self, k: &str) -> Option<&NilaiK> {
        match self {
            NilaiK::Struktur { field, .. } => field.iter().find(|(n, _)| n == k).map(|(_, v)| v),
            _ => None,
        }
    }
}

/// Pecahan seperti `Display` acuan: bulat ditulis `.0`, sisanya cara Rust.
pub fn tampil_pecahan(n: f64) -> String {
    if n.fract() == 0.0 && n.is_finite() { format!("{:.1}", n) } else { format!("{}", n) }
}

