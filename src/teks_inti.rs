// src/teks_inti.rs — `dok::url_encode`/`url_decode` dan kembarannya `http::` atas nilai netral `NilaiK`, tanpa `std`.
// SALINAN PERSISNYA di `runtime/src/teks_inti.rs`, dijaga tes: interpreter, VM dan jembatan mini runtime LLVM
// (kernel `--bebas`) memakai satu definisi.
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use crate::nilai_k::NilaiK;

/// Nama yang dilayani inti ini, untuk jembatan mini dan codegen.
pub const NAMA: &[&str] = &["dok::url_encode", "dok::url_decode", "http::url_encode", "http::url_decode"];

/// Jalankan builtin bernama `nama`; `None` kalau bukan milik inti ini.
pub fn panggil(nama: &str, a: &[NilaiK]) -> Option<Result<NilaiK, String>> {
    if !NAMA.contains(&nama) { return None; }
    let s = match a.first() {
        Some(NilaiK::Str(s)) => s.as_str(),
        lain => {
            let dapat = lain.map(|v| v.nama_tipe()).unwrap_or_else(|| String::from("tidak ada argumen"));
            return Some(Err(match nama.strip_prefix("dok::") {
                Some(f) => format!("dok::{}(s): butuh string, dapat `{}`", f, dapat),
                None => format!("{}(&s)", nama),
            }));
        }
    };
    Some(match nama {
        "dok::url_encode" | "http::url_encode" => Ok(NilaiK::Str(url_encode(s))),
        "dok::url_decode" | "http::url_decode" => url_decode_teks(s).map(NilaiK::Str)
            .ok_or_else(|| format!("{}: byte hasil `%XX` di `{}` bukan teks UTF-8 yang sah", nama, s)),
        _ => return None,
    })
}

/// Byte tak bercadangan apa adanya, spasi jadi `+`, sisanya `%XX` huruf besar.
pub fn url_encode(s: &str) -> String {
    const HEKS: &[u8; 16] = b"0123456789ABCDEF";
    let mut out = String::new();
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(b as char),
            b' ' => out.push('+'),
            _ => { out.push('%'); out.push(HEKS[(b >> 4) as usize] as char); out.push(HEKS[(b & 15) as usize] as char); }
        }
    }
    out
}

/// `%XX` dan `+` sebagai teks; `None` kalau byte hasilnya bukan UTF-8 sah.
pub fn url_decode_teks(s: &str) -> Option<String> { String::from_utf8(url_decode_byte(s)).ok() }

/// `%XX` yang sah jadi byte-nya, `+` jadi spasi, sisanya (juga `%` yang tak diikuti dua digit heks) apa adanya.
pub fn url_decode_byte(s: &str) -> Vec<u8> {
    let bytes = s.as_bytes();
    let heks = |c: u8| (c as char).to_digit(16).map(|d| d as u8);
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'%' if i + 2 < bytes.len() => match (heks(bytes[i + 1]), heks(bytes[i + 2])) {
                (Some(a), Some(b)) => { out.push(a * 16 + b); i += 3; }
                _ => { out.push(b'%'); i += 1; }
            },
            b'+' => { out.push(b' '); i += 1; }
            b => { out.push(b); i += 1; }
        }
    }
    out
}
