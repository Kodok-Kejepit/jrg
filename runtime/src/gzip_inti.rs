// src/gzip_inti.rs — `gzip::` (RFC 1952) di atas DEFLATE `kompres` dan nilai netral `NilaiK`, tanpa `std`.
// SALINAN PERSISNYA di `runtime/src/gzip_inti.rs`, dijaga tes: interpreter, VM, `tar::` dan jembatan mini runtime LLVM
// (kernel `--bebas`) memakai satu pembongkar. Bom, kepala meluber, CRC/ISIZE bohong, ekor liar ditolak sejak lahir.
use alloc::format;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;
use crate::nilai_k::{byte_dari, larik_byte, Keluar, NilaiK};

/// Hasil bongkaran paling besar, seluruh anggota dijumlah — di atasnya dianggap bom gzip.
pub const MAKS_HASIL: usize = 256 << 20;

pub const FHCRC: u8 = 0x02;
pub const FEXTRA: u8 = 0x04;
pub const FNAME: u8 = 0x08;
pub const FCOMMENT: u8 = 0x10;

/// Satu anggota gzip; MTIME nol dan tanpa nama berkas, jadi isi yang sama selalu jadi byte yang sama.
pub fn mampatkan(data: &[u8]) -> Vec<u8> {
    let mut o = vec![0x1f, 0x8b, 8, 0, 0, 0, 0, 0, 0, 255];
    o.extend_from_slice(&crate::kompres::deflate(data));
    o.extend_from_slice(&crate::kompres::crc32(data).to_le_bytes());
    o.extend_from_slice(&(data.len() as u32).to_le_bytes());
    o
}

fn u16_le(b: &[u8], i: usize) -> u16 { b[i] as u16 | (b[i + 1] as u16) << 8 }
fn u32_le(b: &[u8], i: usize) -> u32 { u16_le(b, i) as u32 | (u16_le(b, i + 2) as u32) << 16 }

/// Bongkar semua anggota berurutan (RFC 1952 §2.2); hasil di atas `batas` byte ditolak.
pub fn bongkar(data: &[u8], batas: usize) -> Result<Vec<u8>, String> {
    if data.is_empty() { return Err("data kosong, bukan gzip".into()); }
    let mut hasil = Vec::new();
    let mut pos = 0;
    let mut ke = 1;
    while pos < data.len() {
        let b = &data[pos..];
        if b.len() < 2 || b[0] != 0x1f || b[1] != 0x8b {
            return Err(if ke == 1 { "bukan gzip: dua byte pertamanya bukan 1f 8b".into() } else {
                format!("ada {} byte sesudah anggota gzip ke-{} yang bukan anggota gzip — ditolak, bukan dibuang \
                         diam-diam", b.len(), ke - 1)
            });
        }
        if b.len() < 18 { return Err(format!("anggota gzip ke-{} terpotong", ke)); }
        if b[2] != 8 { return Err(format!("metode pemampatan {} tidak dikenal, gzip cuma punya DEFLATE (8)", b[2])); }
        let flg = b[3];
        if flg & 0xe0 != 0 {
            return Err(format!("bit cadangan kepala gzip terpasang (FLG {:#04x}) — RFC 1952 mewajibkan ditolak", flg));
        }
        let terpotong = || format!("kepala anggota gzip ke-{} terpotong", ke);
        let mut i = 10;
        if flg & FEXTRA != 0 {
            if i + 2 > b.len() { return Err(terpotong()); }
            let xlen = u16_le(b, i) as usize;
            i += 2;
            if i + xlen > b.len() { return Err(terpotong()); }
            i += xlen;
        }
        for (bit, apa) in [(FNAME, "nama berkas"), (FCOMMENT, "komentar")] {
            if flg & bit == 0 { continue; }
            match b[i.min(b.len())..].iter().position(|&c| c == 0) {
                Some(n) => i += n + 1,
                None => return Err(format!("{} di kepala anggota gzip ke-{} tidak diakhiri NUL", apa, ke)),
            }
        }
        if flg & FHCRC != 0 {
            if i + 2 > b.len() { return Err(terpotong()); }
            if crate::kompres::crc32(&b[..i]) as u16 != u16_le(b, i) {
                return Err(format!("CRC kepala anggota gzip ke-{} tidak cocok", ke));
            }
            i += 2;
        }
        let (isi, dipakai) = crate::kompres::inflate_sisa(&b[i..], batas - hasil.len())
            .map_err(|e| format!("anggota gzip ke-{}: {}", ke, e))?;
        i += dipakai;
        if i + 8 > b.len() { return Err(format!("ekor anggota gzip ke-{} (CRC32 dan ukuran) terpotong", ke)); }
        if crate::kompres::crc32(&isi) != u32_le(b, i) {
            return Err(format!("CRC32 anggota gzip ke-{} tidak cocok — isinya rusak atau diubah", ke));
        }
        if isi.len() as u32 != u32_le(b, i + 4) {
            return Err(format!("ukuran anggota gzip ke-{} tercatat {} byte, isinya {}", ke, u32_le(b, i + 4), isi.len()));
        }
        hasil.extend_from_slice(&isi);
        pos += i + 8;
        ke += 1;
    }
    Ok(hasil)
}

/// Nama yang dilayani inti ini, untuk jembatan mini dan codegen.
pub const NAMA: &[&str] = &["gzip::compress", "gzip::decompress", "gzip::decompress_text"];

/// Argumen ke-1 sebagai byte: array bilangan 0 sampai 255, atau teks (UTF-8) kalau `teks_boleh`.
fn byte_arg(a: &[NilaiK], nama: &str, teks_boleh: bool) -> Result<Vec<u8>, String> {
    match a.first() {
        Some(NilaiK::Str(s)) if teks_boleh => Ok(s.as_bytes().to_vec()),
        Some(NilaiK::Larik { isi, .. }) => byte_dari(isi, nama),
        Some(lain) => Err(format!("{}: argumen ke-1 harus {}array byte, dapat `{}`", nama,
                                  if teks_boleh { "string atau " } else { "" }, lain.nama_tipe())),
        None => Err(format!("{}: argumen ke-1 wajib diisi", nama)),
    }
}

/// `gzip::compress(isi)` → array byte; `gzip::decompress(byte)` → `Result<array>`; `decompress_text` → `Result<string>`.
pub fn panggil(nama: &str, a: &[NilaiK]) -> Option<Result<Keluar, String>> {
    let gagal = |e: String| Keluar::Err(NilaiK::Str(e));
    Some(match nama {
        "gzip::compress" => byte_arg(a, nama, true).map(|b| Keluar::Nilai(larik_byte(mampatkan(&b)))),
        "gzip::decompress" | "gzip::decompress_text" => byte_arg(a, nama, false).map(|data| match bongkar(&data, MAKS_HASIL) {
            Err(e) if e.contains("melewati batas") =>
                gagal(format!("{}: hasil bongkaran melewati {} MiB — dianggap bom gzip", nama, MAKS_HASIL >> 20)),
            Err(e) => gagal(format!("{}: {}", nama, e)),
            Ok(isi) if nama == "gzip::decompress_text" => match String::from_utf8(isi) {
                Ok(s) => Keluar::Ok(NilaiK::Str(s)),
                Err(_) => gagal(format!("{}: isinya bukan teks UTF-8 — baca byte-nya dengan `gzip::decompress`", nama)),
            },
            Ok(isi) => Keluar::Ok(larik_byte(isi)),
        }),
        _ => return None,
    })
}
