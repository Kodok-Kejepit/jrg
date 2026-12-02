// src/stdlib/xml.rs — `xml::`: pendaftaran VM atas `crate::xml_inti` (satu pengurai dan penulis untuk tiga mesin).

pub use crate::xml_inti::{escape, nama_sah, urai, Simpul, MAKS_SARANG};
use crate::interpreter::Value;
use crate::vm::vm::Vm;

pub fn register(vm: &mut Vm) {
    vm.def("xml::parse", |a| lewat("xml::parse", a));
    vm.def("xml::stringify", |a| lewat("xml::stringify", a));
    vm.def("xml::escape", |a| lewat("xml::escape", a));
}

fn lewat(nama: &str, a: &[crate::vm::value::VmValue]) -> Result<crate::vm::value::VmValue, String> {
    crate::stdlib::sistem::lewat_hasil(a, |a| {
        let a: Vec<Value> = if nama == "xml::stringify" { a.iter().map(|v| tampil_atribut(v, 0)).collect() } else { a.to_vec() };
        crate::dok::numeric::lewat_keluar(nama, &a, |n, x| Some(crate::xml_inti::panggil(n, x).expect("tampilan atribut dibawa")))
    })
}

/// Nilai atribut yang bukan teks ditulis lewat tampilannya (`Display`), jadi di sini sudah jadi teks; inti tidak
/// perlu tampilan wadah yang tidak disusun penerjemah `NilaiK`. Di bawah batas sarang inti sudah menolak.
fn tampil_atribut(v: &Value, dalam: usize) -> Value {
    match v {
        Value::Struct { name, fields } if name == "dict" && dalam <= MAKS_SARANG => {
            let mut f = fields.clone();
            if let Some(Value::Struct { name: d, fields: atr }) = fields.get("atribut") {
                if d == "dict" {
                    let atr2 = atr.iter().map(|(k, x)| (k.clone(), match x {
                        Value::Str(_) => x.clone(),
                        lain => Value::teks(format!("{}", lain)),
                    })).collect::<std::collections::HashMap<_, _>>();
                    f.insert("atribut".to_string(), Value::Struct { name: d.clone(), fields: atr2.into() });
                }
            }
            if let Some(Value::Array(anak)) = fields.get("anak") {
                f.insert("anak".to_string(), Value::Array(anak.iter().map(|x| tampil_atribut(x, dalam + 1)).collect::<Vec<_>>().into()));
            }
            Value::Struct { name: name.clone(), fields: f }
        }
        lain => lain.clone(),
    }
}

#[cfg(test)]
mod tes {
    /// AMAN-42: pemeriksaan atribut kembar dulu kuadrat (160 ribu atribut 34 dtk). 8x ukuran: linear ±8x, kuadrat
    /// ±64x; ambang 24x seperti tes biaya lain — 4x/10x dulu merah di runner CI karena efek cache saja.
    #[test]
    fn atribut_banyak_tetap_linear() {
        let waktu = |n: usize| {
            let teks = format!("<a{}/>", (0..n).map(|i| format!(" k{}=\"v\"", i)).collect::<String>());
            (0..3).map(|_| { let t = std::time::Instant::now(); assert!(urai(&teks).is_ok()); t.elapsed() }).min().unwrap()
        };
        let (kecil, besar) = (waktu(10_000), waktu(80_000));
        assert!(besar < kecil * 24, "8x atribut makan {:?} lawan {:?} — kuadrat lagi?", besar, kecil);
    }

    use super::*;

    fn ditolak(s: &str, kata: &str) {
        match urai(s) {
            Ok(x) => panic!("{:?} diterima: {:?}", s, x),
            Err(e) => assert!(e.contains(kata), "{:?} ditolak dengan kalimat lain: {}", s, e),
        }
    }

    #[test]
    fn dokumen_sah_terurai() {
        let s = urai("<?xml version=\"1.0\"?><!-- c --><a x='1' y=\"&lt;&#x41;&#66;\">t<b/><![CDATA[<i>]]>&amp;</a>").unwrap();
        assert_eq!(s, Simpul::Elemen("a".into(), vec![("x".into(), "1".into()), ("y".into(), "<AB".into())],
            vec![Simpul::Teks("t".into()), Simpul::Elemen("b".into(), vec![], vec![]), Simpul::Teks("<i>&".into())]));
    }

    #[test]
    fn serangan_klasik_ditolak() {
        // XXE dan ledakan entitas: DTD tidak pernah dibaca.
        ditolak("<!DOCTYPE r [<!ENTITY x SYSTEM \"file:///etc/passwd\">]><r>&x;</r>", "XXE");
        ditolak("<!DOCTYPE l [<!ENTITY a \"aaaa\"><!ENTITY b \"&a;&a;&a;\">]><l>&b;</l>", "ledakan entitas");
        ditolak("<r>&x;</r>", "tidak dikenal");
        ditolak(&format!("{}{}", "<a>".repeat(300), "</a>".repeat(300)), "bersarang lebih dari");
        ditolak("<a x='1' x='2'/>", "dua kali");
        ditolak("<a>&#0;</a>", "bukan karakter XML");
        ditolak("<a>&#xD800;</a>", "bukan karakter XML");
        ditolak("<a></b>", "menutup");
        ditolak("<a/><b/>", "satu akar");
        ditolak("<a x='<'/>", "`<` di dalam nilai atribut");
        ditolak("<a>]]></a>", "di luar CDATA");
        // AGI-20261119-27: isi CDATA/komentar/PI diperiksa `Char`, `<?>` bukan PI, rujukan angka tanpa `+`.
        ditolak("<a><![CDATA[\u{0}]]></a>", "U+0000");
        ditolak("<a><!-- \u{1} --></a>", "U+0001");
        ditolak("<?p \u{1}?><a/>", "U+0001");
        ditolak("<?><a/>", "instruksi pemrosesan");
        ditolak("<??><a/>", "nama target");
        ditolak("<a>&#+65;</a>", "bukan karakter XML");
        ditolak("<a>&#x+41;</a>", "bukan karakter XML");
        ditolak("<a>&#x;</a>", "bukan karakter XML");
        assert!(urai("<?xml version=\"1.0\"?><?gaya x?><a>&#x41;&#66;<![CDATA[ok]]></a>").is_ok());
    }

    #[test]
    fn penulis_tidak_bisa_disisipi() {
        assert!(!nama_sah("a onload=x") && !nama_sah("a><script") && !nama_sah("1a") && nama_sah("svg:rect"));
        assert_eq!(escape("\"<&>\n", true), "&quot;&lt;&amp;&gt;&#10;");
        // Bolak-balik: atribut berisi kutip dan baris baru kembali utuh.
        let s = urai(&format!("<a t=\"{}\"/>", escape("x\"y\nz", true))).unwrap();
        assert_eq!(s, Simpul::Elemen("a".into(), vec![("t".into(), "x\"y\nz".into())], vec![]));
    }
}
