// src/llvm/codegen_asli.rs — `asli::`, akses perangkat keras untuk kernel `--bebas`: port I/O, memori volatil,
// register kendali dan MSR. Semuanya IR sebaris (asm/`load volatile`), bukan panggilan runtime.

use crate::lexer::Span;
use crate::parser::*;

use super::codegen::{Codegen, Val};
use super::types::*;

/// `(nama, jumlah argumen)` — satu daftar untuk codegen, pesan penolakan dan dokumentasi.
pub const NAMA_ASLI: &[(&str, usize)] = &[
    ("outb", 2), ("outw", 2), ("outl", 2), ("inb", 1), ("inw", 1), ("inl", 1),
    ("baca8", 1), ("baca16", 1), ("baca32", 1), ("baca64", 1),
    ("tulis8", 2), ("tulis16", 2), ("tulis32", 2), ("tulis64", 2),
    ("hlt", 0), ("cli", 0), ("sti", 0), ("pause", 0), ("rdtsc", 0),
    ("rdmsr", 1), ("wrmsr", 2), ("cpuid", 2), ("cr0", 0), ("cr2", 0), ("cr3", 0), ("cr4", 0),
    ("tulis_cr3", 1), ("invlpg", 1), ("interupsi", 2),
    ("memori_n", 0), ("memori", 1), ("bingkai_baru", 0), ("bingkai_lepas", 1), ("petakan", 3), ("lepas_peta", 1),
    ("layar", 0), ("konsol_layar", 1), ("teks_layar", 4),
];

/// Kalimat untuk `asli::` di luar kernel `--bebas` — dipakai juga interpreter dan VM.
pub fn pesan_bukan_bebas(nama: &str) -> String {
    format!("`asli::{}` menyentuh perangkat keras langsung, jadi cuma ada di kernel `jrgc --bebas`; program ini \
             jalan di atas sistem operasi", nama)
}

const PEMBERSIH: &str = "~{dirflag},~{fpsr},~{flags}";

impl Codegen {
    fn asli_bulat(&mut self, nama: &str, e: &Expr) -> Result<Val, String> {
        let v = self.codegen_expr(e, Some(&JrgType::I64))?;
        if !v.ty.is_int() {
            return Err(super::galat::tandai(e.span(), format!(
                "`asli::{}` butuh bilangan bulat, dapat `{}`", nama, v.ty.nama_typeof())));
        }
        Ok(self.ke_i64_terperiksa(&v, &format!("asli::{}", nama)))
    }

    /// `v` di luar `0..=maks` gagal saat jalan menyebut nilainya — tidak pernah dipotong diam-diam.
    fn asli_rentang(&mut self, nama: &str, apa: &str, v: &Val, maks: u64) {
        let c = self.fresh("asr.");
        self.emit(format!("{} = icmp ugt i64 {}, {}", c, v.text, maks));
        let pesan = format!("`asli::{}`: {} {} di luar rentang 0..={}, tidak dipotong", nama, apa, super::codegen_konversi::PENANDA, maks);
        let vv = v.clone();
        self.gagal_bila(&c, |cg| cg.panik_sisip(&pesan, &super::codegen_konversi::Cetak::Bulat(vv)));
    }

    fn asli_potong(&mut self, v: &Val, lebar: u32) -> String {
        if lebar == 64 { return v.text.clone(); }
        let t = self.fresh("asp.");
        self.emit(format!("{} = trunc i64 {} to i{}", t, v.text, lebar));
        t
    }

    fn asli_lebar(&mut self, s: &str, lebar: u32) -> Val {
        if lebar == 64 { return Val { text: s.to_string(), ty: JrgType::I64 }; }
        let t = self.fresh("asz.");
        self.emit(format!("{} = zext i{} {} to i64", t, lebar, s));
        Val { text: t, ty: JrgType::I64 }
    }

    pub(crate) fn codegen_asli(&mut self, item: &str, args: &[Expr], span: Span) -> Result<Val, String> {
        let Some(&(_, n)) = NAMA_ASLI.iter().find(|(m, _)| *m == item) else {
            return Err(super::galat::tandai(span, format!("`asli::{}` tidak ada — yang ada: {}.", item,
                NAMA_ASLI.iter().map(|(m, _)| format!("`{}`", m)).collect::<Vec<_>>().join(", "))));
        };
        if args.len() != n {
            return Err(super::galat::tandai(span, format!("`asli::{}` butuh {} argumen, dapat {} argumen", item, n, args.len())));
        }
        if !self.options.bebas {
            return Err(super::galat::tandai(span, pesan_bukan_bebas(item)));
        }
        // `asli::interupsi(vektor, f)`: `f(vektor)` dipanggil di stack IST tiap interupsi itu datang.
        if item == "interupsi" {
            let v = self.asli_bulat(item, &args[0])?;
            self.asli_rentang(item, "vektor", &v, 255);
            let ty = JrgType::Fn(vec![JrgType::I64], Box::new(JrgType::Unit));
            let f = self.codegen_expr(&args[1], Some(&ty))?;
            if !matches!(f.ty, JrgType::Fn(..)) {
                return Err(super::galat::tandai(args[1].span(), format!(
                    "`asli::interupsi` butuh fungsi `fn(int)` sebagai penangan, dapat `{}`", f.ty.nama_typeof())));
            }
            let f = self.coerce(&f, &ty);
            let (k, e) = (self.fresh("asi."), self.fresh("asi."));
            self.emit(format!("{} = extractvalue %JrgFn {}, 0", k, f.text));
            self.emit(format!("{} = extractvalue %JrgFn {}, 1", e, f.text));
            self.ensure_extern("declare void @jrg_bebas_pasang_penangan(i64, ptr, ptr)", "jrg_bebas_pasang_penangan");
            self.emit(format!("call void @jrg_bebas_pasang_penangan(i64 {}, ptr {}, ptr {})", v.text, k, e));
            return Ok(Val::unit());
        }
        if item == "teks_layar" {
            let x = self.asli_bulat(item, &args[0])?;
            let y = self.asli_bulat(item, &args[1])?;
            let t = self.codegen_expr(&args[2], Some(&JrgType::Str))?;
            if t.ty != JrgType::Str {
                return Err(super::galat::tandai(args[2].span(), format!(
                    "`asli::teks_layar` butuh teks sebagai argumen ke-3, dapat `{}`", t.ty.nama_typeof())));
            }
            let w = self.asli_bulat(item, &args[3])?;
            self.asli_rentang(item, "warna", &w, 0xFFFFFF);
            let (p, l) = self.split_str(&t);
            self.ensure_extern("declare void @jrg_bebas_teks_layar(i64, i64, ptr, i64, i64)", "jrg_bebas_teks_layar");
            self.emit(format!("call void @jrg_bebas_teks_layar(i64 {}, i64 {}, ptr {}, i64 {}, i64 {})", x.text, y.text, p, l, w.text));
            return Ok(Val::unit());
        }
        if item == "konsol_layar" {
            let v = self.codegen_expr(&args[0], Some(&JrgType::Bool))?;
            if v.ty != JrgType::Bool {
                return Err(super::galat::tandai(args[0].span(), format!(
                    "`asli::konsol_layar` butuh `bool`, dapat `{}`", v.ty.nama_typeof())));
            }
            let z = self.fresh("asl.");
            // `bool` di backend ini `i8` (AGI-20261202-15: dulu `zext i1` atas `i8`, IR tidak sah).
            self.emit(format!("{} = zext i8 {} to i64", z, v.text));
            self.ensure_extern("declare void @jrg_bebas_konsol_layar(i64)", "jrg_bebas_konsol_layar");
            self.emit(format!("call void @jrg_bebas_konsol_layar(i64 {})", z));
            return Ok(Val::unit());
        }
        let mut a = Vec::new();
        for e in args { a.push(self.asli_bulat(item, e)?); }
        let lebar_port = |m: &str| match &m[m.len() - 1..] { "b" => 8u32, "w" => 16, _ => 32 };
        let unit = Val::unit();
        match item {
            "outb" | "outw" | "outl" => {
                let w = lebar_port(item);
                self.asli_rentang(item, "port", &a[0], 0xFFFF);
                self.asli_rentang(item, "nilai", &a[1], (1u64 << w) - 1);
                let (p, v) = (self.asli_potong(&a[0], 16), self.asli_potong(&a[1], w));
                let r = match w { 8 => "al", 16 => "ax", _ => "eax" };
                self.emit(format!("call void asm sideeffect \"out{} $0, $1\", \"{{{}}},{{dx}},{}\"(i{} {}, i16 {})",
                    &item[3..], r, PEMBERSIH, w, v, p));
                Ok(unit)
            }
            "inb" | "inw" | "inl" => {
                let w = lebar_port(item);
                self.asli_rentang(item, "port", &a[0], 0xFFFF);
                let p = self.asli_potong(&a[0], 16);
                let r = match w { 8 => "al", 16 => "ax", _ => "eax" };
                let t = self.fresh("asin.");
                self.emit(format!("{} = call i{} asm sideeffect \"in{} $1, $0\", \"={{{}}},{{dx}},{}\"(i16 {})",
                    t, w, &item[2..], r, PEMBERSIH, p));
                Ok(self.asli_lebar(&t, w))
            }
            _ if item.starts_with("baca") => {
                let w: u32 = item[4..].parse().unwrap_or(64);
                let (p, t) = (self.fresh("asa."), self.fresh("asb."));
                self.emit(format!("{} = inttoptr i64 {} to ptr", p, a[0].text));
                self.emit(format!("{} = load volatile i{}, ptr {}, align 1", t, w, p));
                Ok(self.asli_lebar(&t, w))
            }
            _ if item.starts_with("tulis") && item != "tulis_cr3" => {
                let w: u32 = item[5..].parse().unwrap_or(64);
                if w < 64 { self.asli_rentang(item, "nilai", &a[1], (1u64 << w) - 1); }
                let v = self.asli_potong(&a[1], w);
                let p = self.fresh("asa.");
                self.emit(format!("{} = inttoptr i64 {} to ptr", p, a[0].text));
                self.emit(format!("store volatile i{} {}, ptr {}, align 1", w, v, p));
                Ok(unit)
            }
            "hlt" | "cli" | "sti" | "pause" => {
                self.emit(format!("call void asm sideeffect \"{}\", \"~{{memory}},{}\"()", item, PEMBERSIH));
                Ok(unit)
            }
            "rdtsc" => {
                let t = self.fresh("ast.");
                self.emit(format!("{} = call i64 @llvm.readcyclecounter()", t));
                self.ensure_extern("declare i64 @llvm.readcyclecounter()", "llvm.readcyclecounter");
                Ok(Val { text: t, ty: JrgType::I64 })
            }
            "rdmsr" => {
                self.asli_rentang(item, "MSR", &a[0], 0xFFFF_FFFF);
                let m = self.asli_potong(&a[0], 32);
                let lo = self.fresh("asm.");
                self.emit(format!("{} = call {{ i32, i32 }} asm sideeffect \"rdmsr\", \"={{eax}},={{edx}},{{ecx}},{}\"(i32 {})",
                    lo, PEMBERSIH, m));
                let (a0, d0) = (self.fresh("asm."), self.fresh("asm."));
                self.emit(format!("{} = extractvalue {{ i32, i32 }} {}, 0", a0, lo));
                self.emit(format!("{} = extractvalue {{ i32, i32 }} {}, 1", d0, lo));
                let (az, dz, ds, g) = (self.fresh("asm."), self.fresh("asm."), self.fresh("asm."), self.fresh("asm."));
                self.emit(format!("{} = zext i32 {} to i64", az, a0));
                self.emit(format!("{} = zext i32 {} to i64", dz, d0));
                self.emit(format!("{} = shl i64 {}, 32", ds, dz));
                self.emit(format!("{} = or i64 {}, {}", g, ds, az));
                Ok(Val { text: g, ty: JrgType::I64 })
            }
            "wrmsr" => {
                self.asli_rentang(item, "MSR", &a[0], 0xFFFF_FFFF);
                let m = self.asli_potong(&a[0], 32);
                let (lo, hs, hi) = (self.fresh("asw."), self.fresh("asw."), self.fresh("asw."));
                self.emit(format!("{} = trunc i64 {} to i32", lo, a[1].text));
                self.emit(format!("{} = lshr i64 {}, 32", hs, a[1].text));
                self.emit(format!("{} = trunc i64 {} to i32", hi, hs));
                self.emit(format!("call void asm sideeffect \"wrmsr\", \"{{ecx}},{{eax}},{{edx}},{}\"(i32 {}, i32 {}, i32 {})",
                    PEMBERSIH, m, lo, hi));
                Ok(unit)
            }
            "cpuid" => {
                self.asli_rentang(item, "leaf", &a[0], 0xFFFF_FFFF);
                self.asli_rentang(item, "subleaf", &a[1], 0xFFFF_FFFF);
                let (l, s) = (self.asli_potong(&a[0], 32), self.asli_potong(&a[1], 32));
                let r = self.fresh("asc.");
                self.emit(format!("{} = call {{ i32, i32, i32, i32 }} asm sideeffect \"cpuid\", \
                    \"={{eax}},={{ebx}},={{ecx}},={{edx}},{{eax}},{{ecx}},{}\"(i32 {}, i32 {})", r, PEMBERSIH, l, s));
                let ty = JrgType::Tuple(vec![JrgType::I64; 4]);
                let mut kini = "undef".to_string();
                for i in 0..4 {
                    let e = self.fresh("asc.");
                    self.emit(format!("{} = extractvalue {{ i32, i32, i32, i32 }} {}, {}", e, r, i));
                    let z = self.asli_lebar(&e, 32);
                    let n = self.fresh("asc.");
                    self.emit(format!("{} = insertvalue {} {}, i64 {}, {}", n, ty.llvm_ty(), kini, z.text, i));
                    kini = n;
                }
                Ok(Val { text: kini, ty })
            }
            "cr0" | "cr2" | "cr3" | "cr4" => {
                let t = self.fresh("asr.");
                self.emit(format!("{} = call i64 asm sideeffect \"mov %{}, $0\", \"=r,{}\"()", t, item, PEMBERSIH));
                Ok(Val { text: t, ty: JrgType::I64 })
            }
            "tulis_cr3" => {
                self.emit(format!("call void asm sideeffect \"mov $0, %cr3\", \"r,~{{memory}},{}\"(i64 {})", PEMBERSIH, a[0].text));
                Ok(unit)
            }
            "invlpg" => {
                let p = self.fresh("asa.");
                self.emit(format!("{} = inttoptr i64 {} to ptr", p, a[0].text));
                self.emit(format!("call void asm sideeffect \"invlpg ($0)\", \"r,~{{memory}},{}\"(ptr {})", PEMBERSIH, p));
                Ok(unit)
            }
            "memori_n" => {
                self.ensure_extern("declare i64 @jrg_bebas_memori_n()", "jrg_bebas_memori_n");
                let t = self.fresh("asm.");
                self.emit(format!("{} = call i64 @jrg_bebas_memori_n()", t));
                Ok(Val { text: t, ty: JrgType::I64 })
            }
            "memori" => {
                self.ensure_extern("declare i64 @jrg_bebas_memori(i64, ptr, ptr)", "jrg_bebas_memori");
                let (pa, pp) = (self.alloca_raw("asma.", "i64", Some(8)), self.alloca_raw("asmp.", "i64", Some(8)));
                let j = self.fresh("asm.");
                self.emit(format!("{} = call i64 @jrg_bebas_memori(i64 {}, ptr {}, ptr {})", j, a[0].text, pa, pp));
                let c = self.fresh("asm.");
                self.emit(format!("{} = icmp slt i64 {}, 0", c, j));
                let pesan = format!("`asli::memori`: entri {} tidak ada (lihat `asli::memori_n()`)", super::codegen_konversi::PENANDA);
                let vv = a[0].clone();
                self.gagal_bila(&c, |cg| cg.panik_sisip(&pesan, &super::codegen_konversi::Cetak::Bulat(vv)));
                let ty = JrgType::Tuple(vec![JrgType::I64; 3]);
                let (la, lp) = (self.fresh("asm."), self.fresh("asm."));
                self.emit(format!("{} = load i64, ptr {}", la, pa));
                self.emit(format!("{} = load i64, ptr {}", lp, pp));
                let mut kini = "undef".to_string();
                for (i, x) in [la, lp, j].iter().enumerate() {
                    let n = self.fresh("asm.");
                    self.emit(format!("{} = insertvalue {} {}, i64 {}, {}", n, ty.llvm_ty(), kini, x, i));
                    kini = n;
                }
                Ok(Val { text: kini, ty })
            }
            "layar" => {
                self.ensure_extern("declare void @jrg_bebas_layar(ptr, ptr, ptr, ptr)", "jrg_bebas_layar");
                let p: Vec<String> = (0..4).map(|_| self.alloca_raw("asly.", "i64", Some(8))).collect();
                self.emit(format!("call void @jrg_bebas_layar(ptr {}, ptr {}, ptr {}, ptr {})", p[0], p[1], p[2], p[3]));
                let ty = JrgType::Tuple(vec![JrgType::I64; 4]);
                let mut kini = "undef".to_string();
                for (i, x) in p.iter().enumerate() {
                    let (l, n) = (self.fresh("asly."), self.fresh("asly."));
                    self.emit(format!("{} = load i64, ptr {}", l, x));
                    self.emit(format!("{} = insertvalue {} {}, i64 {}, {}", n, ty.llvm_ty(), kini, l, i));
                    kini = n;
                }
                Ok(Val { text: kini, ty })
            }
            "bingkai_baru" | "bingkai_lepas" | "petakan" | "lepas_peta" => {
                let (sig, pesan) = match item {
                    "bingkai_baru" => ("()", "`asli::bingkai_baru`: memori fisik habis"),
                    "bingkai_lepas" => ("(i64)", "`asli::bingkai_lepas`: alamat bingkai harus kelipatan 4096 dan \
                        bingkai dari `asli::bingkai_baru` yang belum dilepas dan tidak sedang dipetakan `asli::petakan`"),
                    "petakan" => ("(i64, i64, i64)", "`asli::petakan`: alamat virtual dan fisik harus kelipatan 4096, \
                        alamat virtualnya di wilayah halaman 4 KiB (0x100000000 sampai 512 GiB), dan bukan halaman \
                        yang sedang dipakai kernel (`mmap`)"),
                    _ => ("(i64)", "`asli::lepas_peta`: alamat virtual harus kelipatan 4096, di wilayah halaman 4 KiB \
                        (0x100000000 sampai 512 GiB), dan halaman yang dipetakan `asli::petakan`"),
                };
                let nama = format!("jrg_bebas_{}", item);
                let tipe_arg: Vec<String> = a.iter().map(|v| format!("i64 {}", v.text)).collect();
                self.ensure_extern(&format!("declare i64 @{}{}", nama, sig.replace("i64", "i64")), &nama);
                let t = self.fresh("asm.");
                self.emit(format!("{} = call i64 @{}({})", t, nama, tipe_arg.join(", ")));
                let c = self.fresh("asm.");
                self.emit(format!("{} = icmp slt i64 {}, 0", c, t));
                let p = pesan.to_string();
                self.gagal_bila(&c, |cg| cg.panik(&p));
                Ok(if item == "bingkai_baru" { Val { text: t, ty: JrgType::I64 } } else { unit })
            }
            _ => unreachable!("NAMA_ASLI dan codegen_asli tidak sepakat soal `{}`", item),
        }
    }
}
