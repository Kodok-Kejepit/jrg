// src/stdlib/toml.rs — `toml::`: pendaftaran VM atas `crate::toml_inti` (satu pengurai untuk tiga mesin dan `jrgm`).

pub use crate::toml_inti::{tulis_kunci, tulis_teks, urai, Peta, Simpul, Tabel, MAKS_SARANG};
use crate::vm::vm::Vm;

pub fn register(vm: &mut Vm) {
    vm.def("toml::parse", |a| lewat("toml::parse", a));
    vm.def("toml::stringify", |a| lewat("toml::stringify", a));
}

fn lewat(nama: &str, a: &[crate::vm::value::VmValue]) -> Result<crate::vm::value::VmValue, String> {
    crate::stdlib::sistem::lewat_hasil(a, |a| crate::dok::numeric::lewat_keluar(nama, a, crate::toml_inti::panggil))
}

#[cfg(test)]
mod tes {
    use super::*;
    use crate::nilai_k::NilaiK;
    use crate::toml_inti::{ke_nilai, tulis_sebaris};

    fn ditolak(s: &str, kata: &str) {
        match urai(s) {
            Ok(x) => panic!("{:?} diterima: {:?}", s, x),
            Err(e) => assert!(e.contains(kata), "{:?} ditolak dengan kalimat lain: {}", s, e),
        }
    }

    fn nilai(s: &str) -> String { format!("{}", crate::dok::numeric::dari_nilai(ke_nilai(urai(s).unwrap()))) }

    #[test]
    fn dokumen_sah_terurai() {
        let d = "\u{FEFF}# c\r\njudul = \"a\\tb\\u00E9\"\nx.y = 1_000\n[t]\nf = -1.5e3\nh = 0xff\nw = 1979-05-27 07:32:00Z\n\
                 s = '''\nx''y'''''\nm = \"\"\"\\\n   a \\\n  b\"\"\"\n[[l]]\nn = 1\n[[l]]\n[a.b]\n[a]\nc = [1, \"x\", [true], {k = 2},]\n";
        let v = nilai(d);
        for bag in ["judul: a\tbé", "y: 1000", "f: -1500.0", "h: 255", "w: 1979-05-27 07:32:00Z", "s: x''y''",
                    "m: a b", "l: [dict {n: 1}, dict {}]", "c: [1, x, [true], dict {k: 2}]"] {
            assert!(v.contains(bag), "{} tidak ada di {}", bag, v);
        }
    }

    #[test]
    fn bentuk_ambigu_ditolak() {
        ditolak("a = 1\na = 2", "dua kali");
        ditolak("[t]\n[t]", "dua kali");
        ditolak("a.b = 1\n[a]", "lewat kunci bertitik");
        ditolak("[a.b]\n[a]\nb.c = 1", "lewat header");
        ditolak("a = {b = 1}\na.c = 2", "sebaris");
        ditolak("a = {b = 1}\n[a.c]", "sebaris");
        ditolak("a = [1]\n[[a]]", "ditulis sebagai nilai");
        ditolak("[[a]]\n[a]", "array tabel");
        ditolak("a = 9223372036854775808", "64 bit");
        ditolak("a = 0x8000000000000000", "64 bit");
        ditolak("a = 1e400", "64 bit");
        ditolak("a = 012", "berawalan nol");
        ditolak("a = 1__0", "di antara dua digit");
        ditolak("a = _1", "bukan nilai TOML");
        ditolak("a = 1.", "pecahan butuh digit");
        ditolak("a = +0x1", "tidak boleh bertanda");
        ditolak("a = \"\\x41\"", "tidak dikenal");
        ditolak("a = \"\\uD800\"", "surrogate");
        ditolak("a = \"x\u{1}\"", "kendali");
        ditolak("a = 1 # \u{7f}", "kendali");
        ditolak("a = 1\rb = 2", "CR tanpa LF");
        ditolak("a = 2023-02-29", "tidak ada");
        ditolak("a = 2024-01-01T25:00:00", "tidak ada");
        ditolak("a = 07:32", "detik wajib");
        ditolak("a = {b = 1,}", "koma penutup");
        ditolak("a = {b = 1,\nc = 2}", "antar-baris");
        ditolak("a = 1 b = 2", "baris baru");
        ditolak("a =", "nilai hilang");
        ditolak("\"\"\"k\"\"\" = 1", "multi-baris");
        ditolak("a = \"\"\"x\"\"\"\"\"\"", "dua tanda kutip");
        ditolak(&format!("a = {}{}", "[".repeat(300), "]".repeat(300)), "bersarang lebih dari");
        ditolak(&format!("[{}]", vec!["a"; 300].join(".")), "bersarang lebih dari");
        // Kunci bertitik di dalam tabel sebaris: sah, dan ikut beku.
        assert!(nilai("a = {b.c = 1, b.d = 2}").contains("dict {b: dict {c: 1, d: 2}}"));
        ditolak("a = {b.c = 1}\n[a.b]", "sebaris");
        // Sub-tabel di bawah tabel bertitik lewat header: sah (contoh di spesifikasi).
        assert!(nilai("[f]\napel.warna = 1\n[f.apel.rasa]\nmanis = true").contains("rasa: dict {manis: true}"));
    }

    #[test]
    fn penulis_bolak_balik() {
        let asal = "a = \"x\\\"\\n\\u0001\"\nb = [1, 2.5, nan, -inf]\n\n[\"c d\"]\ne = true\n\n[[l]]\nn = 1\n\n[[l]]\nn = 2\n\n[t]\nk = -0.0\n";
        let v = ke_nilai(urai(asal).unwrap());
        let teks = match crate::toml_inti::panggil("toml::stringify", &[v]).unwrap().unwrap() {
            crate::nilai_k::Keluar::Ok(NilaiK::Str(s)) => s,
            x => panic!("{:?}", x),
        };
        assert_eq!(teks.as_str(), asal);
        assert_eq!(tulis_kunci("a.b"), "\"a.b\"");
        assert!(tulis_sebaris(&NilaiK::Int(1i128 << 70), 0).is_err() && tulis_sebaris(&NilaiK::Nil, 0).is_err());
    }
}
