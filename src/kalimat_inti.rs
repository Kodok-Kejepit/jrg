// src/kalimat_inti.rs — kalimat galat bersama yang juga dipakai inti `no_std` (`numerik_inti`).
// SALINAN PERSISNYA di `runtime/src/kalimat_inti.rs`, dijaga tes; interpreter mengimpornya dari sini.
use alloc::format;
use alloc::string::String;

pub fn pesan_arg_harus_array(fname: &str, ke: usize, dapat: &str) -> String {
    format!("{}: argumen ke-{} harus array, dapat `{}`", fname, ke, dapat)
}

pub fn pesan_nan_tak_terurut(nama: &str) -> String {
    format!("{}: array mengandung NaN, urutannya tidak terdefinisi", nama)
}

/// Field privat dibaca dari luar tipenya (`vm::visibilitas`, juga jembatan mini `--emit-llvm`/`--bebas`).
pub fn pesan_field_privat(field: &str, pemilik: &str) -> String {
    format!("field `{}` di `{}` bersifat private — cuma bisa diakses dari dalam method tipe itu sendiri atau \
             turunannya. Tambahkan `pub` di depan field itu di deklarasi struct kalau memang harus publik.", field, pemilik)
}
