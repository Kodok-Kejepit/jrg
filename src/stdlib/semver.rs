// src/stdlib/semver.rs — `semver::`: pendaftaran VM atas `crate::semver_inti` (satu pengurai untuk tiga mesin dan `jrgm`).

pub use crate::semver_inti::{cocok, urai, Id, Versi, MAKS_RENTANG, MAKS_VERSI};
use crate::vm::vm::Vm;

pub fn register(vm: &mut Vm) {
    vm.def("semver::parse", |a| lewat("semver::parse", a));
    vm.def("semver::compare", |a| lewat("semver::compare", a));
    vm.def("semver::satisfies", |a| lewat("semver::satisfies", a));
}

fn lewat(nama: &str, a: &[crate::vm::value::VmValue]) -> Result<crate::vm::value::VmValue, String> {
    crate::stdlib::sistem::lewat_hasil(a, |a| crate::dok::numeric::lewat_keluar(nama, a, crate::semver_inti::panggil))
}

#[cfg(test)]
mod tes {
    use super::*;
    use std::cmp::Ordering;

    fn c(v: &str, r: &str) -> bool { cocok(&urai(v).unwrap(), r).unwrap() }

    #[test]
    fn urutan_dan_bentuk_ketat() {
        let urut = ["1.0.0-alpha", "1.0.0-alpha.1", "1.0.0-alpha.beta", "1.0.0-beta", "1.0.0-beta.2",
                    "1.0.0-beta.11", "1.0.0-rc.1", "1.0.0", "1.0.1", "1.10.0", "2.0.0"];
        for w in urut.windows(2) { assert!(urai(w[0]).unwrap() < urai(w[1]).unwrap(), "{} < {}", w[0], w[1]); }
        assert_eq!(urai("1.0.0+a").unwrap().cmp(&urai("1.0.0+b").unwrap()), Ordering::Equal);
        for s in ["v1.2.3", "=1.2.3", " 1.2.3", "1.2", "1.2.3.4", "01.2.3", "1.02.3", "1.2.3-01", "1.2.3-",
                  "1.2.3-a..b", "1.2.3+", "1.2.3-a_b", "9223372036854775808.0.0", "+1.2.3", "1.2.3-é"] {
            assert!(urai(s).is_err(), "{:?} diterima", s);
        }
        assert!(urai(&format!("1.2.3-{}", "a".repeat(300))).unwrap_err().contains("256"));
        assert_eq!(urai("1.2.3-x.7+b.01").unwrap().pra, vec![Id::Teks("x".into()), Id::Angka(7)]);
    }

    #[test]
    fn rentang_caret_tilde_dan_pra_rilis() {
        assert!(c("1.9.9", "^1.2.3") && !c("2.0.0", "^1.2.3") && !c("1.2.2", "^1.2.3"));
        assert!(c("0.2.9", "^0.2.3") && !c("0.3.0", "^0.2.3"));
        assert!(c("0.0.3", "^0.0.3") && !c("0.0.4", "^0.0.3"));
        assert!(c("0.9.0", "^0") && !c("1.0.0", "^0") && c("0.0.9", "^0.0") && !c("0.1.0", "^0.0"));
        assert!(c("1.2.9", "~1.2.3") && !c("1.3.0", "~1.2.3") && c("1.9.0", "~1"));
        assert!(c("1.2.7", "=1.2") && !c("1.3.0", "=1.2") && c("1.3.0", ">1.2") && !c("1.2.9", ">1.2"));
        assert!(c("1.5.0", ">=1.2, <2") && !c("2.0.0", ">=1.2, <2") && c("3.0.0", "<1 || >=3"));
        // Pra-rilis tidak menyusup lewat batas atas atau pembanding yang tidak menulisnya.
        assert!(!c("2.0.0-rc.1", "<2.0.0") && !c("1.3.0-beta", "^1.2.3") && !c("1.0.0-a", "*"));
        assert!(c("1.2.3-beta.2", "^1.2.3-beta.1") && !c("1.2.4-beta", "^1.2.3-beta.1") && c("1.2.4", "^1.2.3-beta.1"));
        // AGI-20261201-11: `<1.2.3` membiarkan pra-rilis 1.2.3 yang dibuka pembanding lain di kelompoknya.
        assert!(c("1.2.3-alpha", ">=1.2.3-alpha, <1.2.3") && c("1.2.3-0", ">=1.2.3-0, <1.2.3") && c("1.2.3-beta", "^1.2.3-alpha, <1.2.3"));
        assert!(!c("1.2.3-alpha", "<1.2.3") && !c("1.2.0-alpha", ">=1.1.0-a, <1.2"));
        for r in ["1.2.3", ">= 1.2 <2", "1.2.3 - 2.0.0", "1.x", "^1.*", ">=v1.0.0", "", ">=1,", "|| ^1", "^1.2.3.4", "~01.2"] {
            assert!(cocok(&urai("1.2.3").unwrap(), r).is_err(), "{:?} diterima", r);
        }
        assert!(cocok(&urai("1.2.3").unwrap(), &"^1, ".repeat(400)).unwrap_err().contains("1024"));
    }
}
