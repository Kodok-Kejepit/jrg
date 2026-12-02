// src/lib.rs
// Library crate root — mengekspos semua modul publik untuk dipakai

extern crate alloc;
pub mod antrean;
pub mod sinkron;
pub mod opsi;
pub mod ruang_tipe;
pub mod hash_cepat;
pub mod json_inti;
pub mod kutip_inti;
pub mod kripto_inti;
pub mod kripto_cepat;
pub mod kompres;
pub mod saran_inti;
pub mod nilai_k;
pub mod kalimat_inti;
pub mod numerik_inti;
pub mod teks_inti;
pub mod semver_inti;
pub mod gzip_inti;
pub mod xml_inti;
pub mod url_inti;
pub mod toml_inti;
pub mod form_inti;
pub mod diag;
pub mod host;
pub mod pipa;
pub mod lexer;
pub mod parser;
pub mod interpreter;

#[allow(dead_code, unused_imports)]
pub mod ffi;

pub mod canvas;
pub mod profiler;
pub mod module;
pub mod editor_src;
pub mod vm;
pub mod jit;

/// Backend ketiga: lowering AST ke LLVM IR, lalu native lewat `clang`.
pub mod llvm;
pub mod wasm;
pub mod bebas;

/// Bahasa pesan JRG (Indonesia/Inggris) dan penerjemah pesan di pintu keluar.
pub mod terjemah;

/// `println!` dalam bahasa pesan yang berlaku (lihat `terjemah`).
#[macro_export]
macro_rules! cetak_t { ($($a:tt)*) => { println!("{}", $crate::terjemah::t(&format!($($a)*))) } }
/// `eprintln!` dalam bahasa pesan yang berlaku.
#[macro_export]
macro_rules! ecetak_t { ($($a:tt)*) => { eprintln!("{}", $crate::terjemah::t(&format!($($a)*))) } }

pub mod fmt;
pub mod uji;
pub mod bantu;
pub mod argumen;
pub mod lebar;
pub mod term;
pub mod putar;
pub mod baris;
pub mod repl;
pub mod hotreload;
pub mod lsp;
#[cfg(not(target_arch = "wasm32"))]
pub mod jrgm;
pub mod stdlib;
pub mod wokwok;
pub mod suara;

/// Library "full power" all-in-one: networking, HTTP server/client, JSON,
/// numerik tajam, dan logging — lihat `dok::mod` untuk ringkasan API.
pub mod dok;
