// src/stdlib/gzip.rs — `gzip::`: pendaftaran VM atas `crate::gzip_inti` (satu pembongkar untuk tiga mesin dan `tar::`).

pub use crate::gzip_inti::{bongkar, mampatkan, MAKS_HASIL};
use crate::vm::vm::Vm;

pub fn register(vm: &mut Vm) {
    vm.def("gzip::compress", |a| lewat("gzip::compress", a));
    vm.def("gzip::decompress", |a| lewat("gzip::decompress", a));
    vm.def("gzip::decompress_text", |a| lewat("gzip::decompress_text", a));
}

fn lewat(nama: &str, a: &[crate::vm::value::VmValue]) -> Result<crate::vm::value::VmValue, String> {
    crate::stdlib::sistem::lewat_hasil(a, |a| crate::dok::numeric::lewat_keluar(nama, a, crate::gzip_inti::panggil))
}

#[cfg(test)]
mod tes {
    use super::*;
    use crate::gzip_inti::{FEXTRA, FHCRC};

    /// `gzip -c halo.txt`: FNAME terpasang, MTIME bukan nol — keluaran program lain, bukan milik kita.
    const HALO: [u8; 39] = [
        0x1f, 0x8b, 0x08, 0x08, 0x85, 0x6f, 0xe5, 0x6a, 0x00, 0x03, 0x68, 0x61, 0x6c, 0x6f, 0x2e, 0x74, 0x78, 0x74,
        0x00, 0xcb, 0x48, 0xcc, 0xc9, 0x57, 0x48, 0xaf, 0xca, 0x2c, 0xe0, 0x02, 0x00, 0x39, 0xbe, 0xc8, 0x30, 0x0a,
        0x00, 0x00, 0x00,
    ];

    #[test]
    fn bolak_balik_dan_keluaran_gzip_lain() {
        assert_eq!(bongkar(&HALO, MAKS_HASIL).unwrap(), b"halo gzip\n");
        for isi in [&b""[..], b"a", &[7u8; 100_000][..], "teks ✓ panjang".repeat(500).as_bytes()] {
            assert_eq!(bongkar(&mampatkan(isi), MAKS_HASIL).unwrap(), isi);
        }
        // Anggota bersambung (`cat a.gz b.gz`) adalah satu berkas gzip yang sah.
        let mut dua = mampatkan(b"satu ");
        dua.extend_from_slice(&HALO);
        assert_eq!(bongkar(&dua, MAKS_HASIL).unwrap(), b"satu halo gzip\n");
    }

    #[test]
    fn data_jahat_ditolak() {
        let galat = |b: &[u8]| bongkar(b, MAKS_HASIL).unwrap_err();
        assert!(galat(&[]).contains("kosong"));
        assert!(galat(b"PK\x03\x04").contains("bukan gzip"));
        // Bom: hasilnya dibatasi SAAT dibongkar, bukan sesudah.
        assert!(bongkar(&mampatkan(&[0u8; 5000]), 4096).unwrap_err().contains("melewati batas"));
        let mut b = HALO; b[3] |= 0x20;
        assert!(galat(&b).contains("cadangan"));
        let mut b = HALO; b[2] = 9;
        assert!(galat(&b).contains("metode"));
        // Nama berkas tanpa NUL sampai akhir data, dan FEXTRA yang mengaku lebih panjang dari datanya.
        assert!(galat(&HALO[..18]).contains("terpotong") || galat(&HALO[..18]).contains("NUL"));
        let mut b = HALO.to_vec(); b[3] = FEXTRA; b[10] = 0xff; b[11] = 0xff;
        assert!(galat(&b).contains("terpotong"));
        let mut b = HALO; b[31] ^= 1;
        assert!(galat(&b).contains("CRC32"));
        let mut b = HALO; b[35] = 11;
        assert!(galat(&b).contains("ukuran"));
        assert!(galat(&HALO[..33]).contains("terpotong"));
        let mut ekor = HALO.to_vec(); ekor.extend_from_slice(&[0, 0]);
        assert!(galat(&ekor).contains("sesudah anggota gzip ke-1"));
        // FHCRC: CRC16 kepala diperiksa.
        let mut h = vec![0x1f, 0x8b, 8, FHCRC, 0, 0, 0, 0, 0, 255];
        let c = crate::kompres::crc32(&h) as u16;
        h.extend_from_slice(&c.to_le_bytes());
        h.extend_from_slice(&mampatkan(b"x")[10..]);
        assert_eq!(bongkar(&h, MAKS_HASIL).unwrap(), b"x");
        h[10] ^= 1;
        assert!(galat(&h).contains("CRC kepala"));
    }
}
