// src/stdlib/url.rs — `url::`: pendaftaran VM atas `crate::url_inti` (satu pengurai untuk tiga mesin dan klien `http::`).

pub use crate::url_inti::{gabung, port_bawaan, samarkan_userinfo, tulis, urai, urai_kepala_host, urai_query, Urai, MAKS_PASANGAN};
use crate::vm::vm::Vm;

pub fn register(vm: &mut Vm) {
    vm.def("url::parse", |a| lewat("url::parse", a));
    vm.def("url::build", |a| lewat("url::build", a));
    vm.def("url::join", |a| lewat("url::join", a));
    vm.def("url::query_parse", |a| lewat("url::query_parse", a));
    vm.def("url::query_build", |a| lewat("url::query_build", a));
}

fn lewat(nama: &str, a: &[crate::vm::value::VmValue]) -> Result<crate::vm::value::VmValue, String> {
    crate::stdlib::sistem::lewat_hasil(a, |a| crate::dok::numeric::lewat_keluar(nama, a, crate::url_inti::panggil))
}

#[cfg(test)]
mod tes {
    use super::*;
    use crate::url_inti::{bongkar_persen, sandikan};

    #[test]
    fn diurai_dibakukan_dan_digabung() {
        let u = urai("HTTPS://Pak:rahasia@Contoh.ID:443/a/./b/../c?x=1&y#f").unwrap();
        assert_eq!((u.skema.as_str(), u.host.as_deref(), u.port, u.jalur.as_str()), ("https", Some("contoh.id"), None, "/a/c"));
        assert_eq!((u.pengguna.as_deref(), u.sandi.as_deref(), u.query.as_deref(), u.fragmen.as_deref()),
                   (Some("Pak"), Some("rahasia"), Some("x=1&y"), Some("f")));
        assert_eq!(tulis(&urai("http://h:8080").unwrap()), "http://h:8080/");
        assert_eq!(tulis(&urai("http://[0:0::1]:81/%2e%2E/x").unwrap()), "http://[::1]:81/x");
        assert_eq!(tulis(&urai("mailto:a@b.c").unwrap()), "mailto:a@b.c");
        assert_eq!(tulis(&urai("file:///etc/x").unwrap()), "file:///etc/x");
        let d = "http://a/b/c/d;p?q";
        for (r, harap) in [("g", "http://a/b/c/g"), ("./g", "http://a/b/c/g"), ("g/", "http://a/b/c/g/"),
                           ("/g", "http://a/g"), ("//g", "http://g/"), ("?y", "http://a/b/c/d;p?y"),
                           ("g?y", "http://a/b/c/g?y"), ("#s", "http://a/b/c/d;p?q#s"), ("", "http://a/b/c/d;p?q"),
                           (".", "http://a/b/c/"), ("..", "http://a/b/"), ("../..", "http://a/"),
                           ("../../../g", "http://a/g"), ("/./g", "http://a/g"), ("g;x=1/../y", "http://a/b/c/y"),
                           ("HTTPS://X/", "https://x/")] {
            assert_eq!(gabung(d, r).unwrap(), harap, "rujukan {:?}", r);
        }
    }

    #[test]
    fn userinfo_tidak_sampai_ke_pesan() {
        for (t, harap) in [("http://a:rahasia@h:1/x?y@z", "http://***@h:1/x?y@z"), ("a:rahasia@@h", "***@h"),
                           ("http://h/x@y", "http://h/x@y"), ("http://u@h", "http://***@h"), ("h", "h")] {
            assert_eq!(samarkan_userinfo(t), harap);
        }
        assert!(!urai("http://a:rahasia@@h/").unwrap_err().contains("rahasia"));
        assert!(!crate::dok::klien::urai_url("http://a:rahasia@h/").unwrap_err().contains("rahasia"));
    }

    #[test]
    fn url_ambigu_ditolak() {
        let galat = |s: &str| urai(s).unwrap_err();
        assert!(galat(" http://a/").contains("spasi"));
        assert!(galat("http://a/\tb").contains("kendali"));
        assert!(galat("http://a\\@b/").contains("terbalik"));
        assert!(galat("http://a@b@c/").contains("ambigu"));
        assert!(galat("http:a/").contains("`//`"));
        assert!(galat("//a/b").contains("berskema"));
        for h in ["0x7f.1", "2130706433", "0177.0.0.1", "127.1", "1.2.3.256", "1.2.3.4.", "0x", "127.0.0.0x", "169.254.169.0X"] {
            assert!(galat(&format!("http://{}/", h)).contains("tak baku"), "{}", h);
        }
        assert!(galat("http://%31%32%37.0.0.1/").contains("%XX"));
        assert!(galat("http://ä.id/").contains("non-ASCII"));
        assert!(galat("http://a:b:c/").contains("`[ ]`"));
        assert!(galat("http://[fe80::1%25eth0]/").contains("zone"));
        assert!(galat("http://a:0/").contains("port"));
        assert!(galat("http://a:99999/").contains("port"));
        assert!(galat("http://a/%zz").contains("heksa"));
        assert!(galat("http:///x").contains("tanpa nama host"));
        assert!(urai("http://1.2.3.4/").is_ok() && urai("http://a1.b2/").is_ok());
    }

    #[test]
    fn query_urut_dan_berbatas() {
        let p = urai_query("?a=1&a=2;b=3&&c&d=x+y%2B%C3%A9").unwrap();
        let p: Vec<(&str, &str)> = p.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
        assert_eq!(p, [("a", "1"), ("a", "2;b=3"), ("c", ""), ("d", "x y+é")]);
        assert!(urai_query("a=%ff").unwrap_err().contains("UTF-8"));
        assert!(urai_query("a=%2").unwrap_err().contains("heksa"));
        assert!(urai_query(&"a&".repeat(MAKS_PASANGAN + 1)).unwrap_err().contains("pasangan"));
        let mut o = String::new();
        sandikan("x y+é&=", &mut o);
        assert_eq!(o, "x+y%2B%C3%A9%26%3D");
        assert_eq!(bongkar_persen(&o).unwrap(), "x y+é&=");
    }
}
