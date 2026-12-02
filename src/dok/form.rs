// src/dok/form.rs — `dok::safe_redirect`; badan formulir, nama berkas unggahan, jalur lokal dan `Host` tinggal di
// `crate::form_inti` (satu definisi untuk tiga mesin dan jembatan mini runtime LLVM).

pub use crate::form_inti::{jalur_lokal, MAKS_BAGIAN, MAKS_KEPALA_BAGIAN};
use crate::interpreter::Value;

/// `dok::form`/`dok::multipart`/`dok::berkas_aman`/`dok::host_check` lewat inti bersama.
pub fn lewat(nama: &str, a: &[Value]) -> Result<Value, String> { crate::dok::numeric::lewat_keluar(nama, a, crate::form_inti::panggil) }
pub fn form(a: &[Value]) -> Result<Value, String> { lewat("dok::form", a) }
pub fn multipart(a: &[Value]) -> Result<Value, String> { lewat("dok::multipart", a) }
pub fn berkas_aman(a: &[Value]) -> Result<Value, String> { lewat("dok::berkas_aman", a) }
pub fn host_check(a: &[Value]) -> Result<Value, String> { lewat("dok::host_check", a) }

/// `dok::safe_redirect(tujuan, cadangan, kode?)`: ke `tujuan` kalau jalur lokal, ke `cadangan` kalau bukan.
pub fn safe_redirect(a: &[Value]) -> Result<Value, String> {
    let nama = "dok::safe_redirect";
    let teks = |i: usize, peran: &str| match a.get(i) {
        Some(Value::Str(s)) => Ok(s.to_string()),
        Some(lain) => Err(crate::interpreter::pesan_arg_harus_teks(nama, peran, &lain.type_name())),
        None => Err(format!("{}: argumen ke-{} wajib diisi", nama, i + 1)),
    };
    let tujuan = teks(0, "tujuannya")?;
    let cadangan = teks(1, "tujuan cadangannya")?;
    if !crate::form_inti::jalur_lokal(&cadangan) {
        return Err(format!("{}: cadangan `{}` bukan jalur lokal (diawali satu `/`, mis. `/`) — cadangan ditulis \
                            programnya, jadi harus selalu aman", nama, cadangan));
    }
    let ke = if crate::form_inti::jalur_lokal(&tujuan) { tujuan } else { cadangan };
    let mut arg = vec![Value::Str(std::sync::Arc::new(ke))];
    if let Some(k) = a.get(2) { arg.push(k.clone()); }
    super::http::redirect(&arg).map_err(|e| e.replace("dok::redirect", nama))
}

#[cfg(test)]
mod tes {
    use super::*;
    use crate::form_inti::{boundary_sah, nama_berkas_aman, urai_multipart};

    fn dict(isi: Vec<(&str, Value)>) -> Value {
        let m: std::collections::HashMap<String, Value> = isi.into_iter().map(|(k, v)| (k.to_string(), v)).collect();
        Value::Struct { name: "dict".to_string(), fields: m.into() }
    }

    #[test]
    fn kalimat_teks_inti_sama_dengan_interpreter() {
        assert_eq!(crate::form_inti::pesan_arg_harus_teks("dok::x", "isinya", "int"),
                   crate::interpreter::pesan_arg_harus_teks("dok::x", "isinya", "int"));
    }

    #[test]
    fn host_dicocokkan_dengan_daftar_izin() {
        let req = |h: &[&str]| dict(vec![("headers", Value::Array(h.iter()
            .map(|v| Value::Tuple(vec![Value::teks("Host"), Value::Str(std::sync::Arc::new(v.to_string()))].into())).collect::<Vec<_>>().into()))]);
        let izin = |ps: &[&str]| Value::Array(ps.iter().map(|p| Value::Str(std::sync::Arc::new(p.to_string()))).collect::<Vec<_>>().into());
        let tanya = |h: &[&str], ps: &[&str]| -> Result<String, String> {
            match host_check(&[req(h), izin(ps)])? {
                Value::Enum { variant, payload: Some(p), .. } => match *p {
                    Value::Str(s) if variant == "Ok" => Ok(s.to_string()),
                    lain => Err(format!("{}", lain)),
                },
                lain => panic!("{:?}", lain),
            }
        };
        assert_eq!(tanya(&["Contoh.ID."], &["contoh.id"]), Ok("contoh.id".into()));
        assert_eq!(tanya(&["a.b.contoh.id:8080"], &[".contoh.id"]), Ok("a.b.contoh.id:8080".into()));
        assert_eq!(tanya(&["[0::1]:80"], &["[::1]:80"]), Ok("[::1]:80".into()));
        for (h, ps) in [(&["jahatcontoh.id"][..], &[".contoh.id"][..]), (&["contoh.id.evil"], &["contoh.id"]),
                        (&["contoh.id:81"], &["contoh.id:80"]), (&["contoh.id"], &["contoh.id:80"]),
                        (&["contoh.id", "evil"], &["contoh.id"]), (&[], &["contoh.id"]),
                        (&["contoh.id@evil"], &["contoh.id"]), (&["0x7f.1"], &["127.0.0.1"])] {
            assert!(tanya(h, ps).is_err(), "{:?} {:?}", h, ps);
        }
        for ps in [&["*"][..], &[], &["a/b"], &[".[::1]"], &["*.contoh.id"]] {
            assert!(host_check(&[req(&["a"]), izin(ps)]).is_err(), "{:?}", ps);
        }
    }

    #[test]
    fn multipart_diurai_dan_yang_ambigu_ditolak() {
        let bd = "XyZ";
        let b = b"preamble\r\n--XyZ\r\nContent-Disposition: form-data; name=\"a\"\r\n\r\nsatu\r\n--XyZ\r\n\
Content-Disposition: form-data; name=\"f\"; filename=\"../../x.txt\"\r\nContent-Type: application/octet-stream\r\n\r\n\
\xff\x00\r\n--XyZ--\r\nepilog";
        let bs = urai_multipart(b, bd).unwrap();
        assert_eq!(bs.len(), 2);
        assert_eq!((bs[0].nama.as_str(), bs[0].isi.as_slice(), bs[0].tipe.as_str()), ("a", &b"satu"[..], "text/plain"));
        assert_eq!(bs[1].berkas.as_deref(), Some("../../x.txt"));
        assert_eq!(bs[1].isi, vec![0xff, 0]);
        // AGI-20261201-07: `CRLF--XyZ` yang tidak diikuti `--`/CRLF adalah isi, bukan pembatas.
        let awalan = urai_multipart(b"--XyZ\r\nContent-Disposition: form-data; name=\"t\"\r\n\r\nhalo\r\n--XyZ_ekstra\r\nx\r\n--XyZ \r\n\
Content-Disposition: form-data; name=\"u\"\r\n\r\ny\r\n--XyZ--", bd).unwrap();
        assert_eq!(awalan.len(), 2);
        assert_eq!(awalan[0].isi, b"halo\r\n--XyZ_ekstra\r\nx");
        let galat = |b: &[u8]| urai_multipart(b, bd).err().unwrap();
        assert!(galat(b"--XyZ\r\nContent-Disposition: form-data; name=\"a\"\r\n\r\nx").contains("terpotong"));
        assert!(galat(b"--XyZ\r\nContent-Disposition: form-data; name=\"a\"; name=\"b\"\r\n\r\nx\r\n--XyZ--").contains("dua kali"));
        assert!(galat(b"--XyZ\r\nContent-Disposition: form-data; name=\"a\"; filename*=UTF-8''x\r\n\r\nx\r\n--XyZ--")
            .contains("filename*"));
        assert!(galat(b"--XyZ\r\nContent-Disposition: form-data; name=\"a\\\"\r\n\r\nx\r\n--XyZ--").contains("ambigu"));
        assert!(galat(b"--XyZ\r\nContent-Type: a\r\nContent-Type: b\r\nContent-Disposition: form-data; name=a\r\n\r\nx\r\n--XyZ--")
            .contains("dua kali"));
        assert!(galat(b"--XyZ\r\nContent-Disposition: form-data;\r\n name=a\r\n\r\nx\r\n--XyZ--").contains("lipatan"));
        assert!(galat(b"--XyZ\nContent-Disposition: form-data; name=a\n\nx\n--XyZ--").contains("CRLF"));
        let mut banyak = Vec::new();
        for _ in 0..=MAKS_BAGIAN { banyak.extend_from_slice(b"--XyZ\r\nContent-Disposition: form-data; name=a\r\n\r\n\r\n"); }
        banyak.extend_from_slice(b"--XyZ--");
        assert!(galat(&banyak).contains("lebih dari"));
        assert!(!boundary_sah("") && !boundary_sah(&"a".repeat(71)) && !boundary_sah("a\"b") && boundary_sah("--abc'()"));
    }

    #[test]
    fn kode_pengalihan_dan_kendali_ditolak() {
        let r = |u: &str, k: i128| super::super::http::redirect(&[Value::teks(u), Value::Int(k)]);
        assert!(r("/x", 303).is_ok() && r("/x", 308).is_ok());
        assert!(r("/x", 200).unwrap_err().contains("bukan kode pengalihan"));
        assert!(r("/x\r\nSet-Cookie: a=1", 302).unwrap_err().contains("kendali"));
        assert!(safe_redirect(&[Value::teks("/a"), Value::teks("//evil")]).unwrap_err().contains("cadangan"));
    }

    #[test]
    fn nama_berkas_dan_jalur_lokal() {
        assert_eq!(nama_berkas_aman("../../etc/passwd").as_deref(), Some("passwd"));
        assert_eq!(nama_berkas_aman("C:\\Users\\a\\foto saya.JPG").as_deref(), Some("foto_saya.JPG"));
        assert_eq!(nama_berkas_aman(".bashrc").as_deref(), Some("bashrc"));
        assert_eq!(nama_berkas_aman("CON.txt").as_deref(), Some("_CON.txt"));
        assert_eq!(nama_berkas_aman("com1").as_deref(), Some("_com1"));
        assert_eq!(nama_berkas_aman("ü.png").as_deref(), Some("png"));
        assert_eq!(nama_berkas_aman(".."), None);
        assert_eq!(nama_berkas_aman("a/"), None);
        for ok in ["/", "/a/b?x=1#f", "/a/../b", "/%2F%2Fx"] { assert!(jalur_lokal(ok), "{}", ok); }
        for buruk in ["//evil.com", "/\\evil.com", "\\\\evil", "https://evil.com", "evil.com", "/\tx", "javascript:x",
                      "", "/a b", "/\u{3000}x", "/..//evil"] {
            assert!(!jalur_lokal(buruk), "{}", buruk);
        }
    }
}
