// src/llvm/codegen_panggil.rs — pemanggilan fungsi dan metode

#![allow(dead_code)]

use crate::parser::*;
use crate::lexer::Span;

use super::codegen::{Codegen, Val};
use super::mangle::*;
use super::sema::*;
use super::types::*;
use super::codegen_access::*;

impl Codegen {
    // ── calls ────────────────────────────────────────────────────────────

    /// Tipe tiap argumen, dibaca TANPA menurunkan satu pun dari mereka.
    pub(crate) fn tipe_argumen_di_tempat(&self, args: &[Expr]) -> Option<Vec<JrgType>> {
        args.iter()
            .map(|a| self.peek_expr_type(a)
                .or_else(|| super::codegen_expr::tipe_bawaan_ekspresi(a)))
            .collect()
    }

    pub fn codegen_call(&mut self, func: &Expr, args: &[Expr], expected: Option<&JrgType>, span: Span) -> Result<Val, String> {
        match func {
            Expr::Ident(name, _) => {
                // Sebuah VARIABEL yang memegang fungsi menang atas fungsi
                // bernama yang kebetulan sama namanya — bayangannya sama
                // dengan variabel lain, dan acuannya juga begitu.
                if let Some((ptr, ty)) = self.lookup_local(name) {
                    if matches!(ty, JrgType::Fn(..)) {
                        // `var f: fn` yang belum diisi diperiksa seperti bacaan nama biasa (AGI-20261202-09).
                        self.periksa_isi(&ptr);
                        let f = self.load_place(&ptr, &ty);
                        return self.panggil_nilai_fungsi(&f, args, span);
                    }
                    if ty == JrgType::Any {
                        return Err(super::galat::tandai(span, super::codegen_hof::PESAN_FUNGSI_BERTAG.to_string()));
                    }
                    // Lokal bukan fungsi membayangi fungsi bernama sama: memanggilnya gagal, seperti acuan (AGI-20261202-17).
                    return self.gagal_sesudah_argumen(&crate::interpreter::pesan_bukan_fungsi(&ty.nama_typeof()), args);
                }
                // Fungsi milik PROGRAM menang atas bawaan bernama sama, seperti di dua mesin
                // acuan — dulu `fn len(a, b, c)` dijawab "`len` butuh 1 argumen", dan `fn abs`
                // milik pemakai tidak pernah terpanggil.
                if self.cari_fn_bersarang(name).is_some() || self.tables.functions.contains_key(&self.k(name))
                    || self.tables.extern_desk.contains_key(name) {
                    return self.call_named_function(name, args, expected, span);
                }
                // `var` modul berisi fungsi membayangi bawaan bernama sama (`var len = kustom`), seperti lokal.
                if let Some((sym, ty)) = self.var_global.get(&self.k(name)).cloned() {
                    if matches!(ty, JrgType::Fn(..)) {
                        let f = self.load_place(&sym, &ty);
                        return self.panggil_nilai_fungsi(&f, args, span);
                    }
                }
                if let Some(r) = self.terap_statis(name, args, expected, span) { return r; }
                if let Some(g) = Self::aritas_bawaan(name, args.len(), span) { return Err(g); }
                if let Some(r) = self.try_builtin_call(name, args, expected, span) { return r; }
                if matches!(name.as_str(), "Some" | "None" | "Ok" | "Err") {
                    return self.construct_option_result(name, args, expected, span);
                }
                // `A(3)` — varian BERPAYLOAD yang disebut tanpa kualifikasi.
                // Interpreter dan VM sama-sama menerimanya.
                if !self.tables.functions.contains_key(&self.k(name)) {
                    let cocok = self.enum_punya_varian(name, false);
                    if cocok.len() == 1 {
                        self.harapan_ktor = expected.cloned();
                        return self.construct_user_enum_variant(&cocok[0], name, args, span);
                    }
                    if cocok.len() > 1 {
                        return Err(super::galat::tandai(span, format!(
                            "`{}` ambigu — varian dengan nama itu ada di {}\n\
                             bantuan: tulis lengkap, mis. `{}::{}`",
                            name, cocok.join(" dan "), cocok[0], name)));
                    }
                }
                if !self.tables.functions.contains_key(&self.k(name)) {
                    if let Some((sym, ty)) = self.var_global.get(&self.k(name)).cloned() {
                        if matches!(ty, JrgType::Fn(..)) {
                            let f = self.load_place(&sym, &ty);
                            return self.panggil_nilai_fungsi(&f, args, span);
                        }
                    }
                }
                self.call_named_function(name, args, expected, span)
            }
            // `::nama(...)`: bawaan bahasa, tanpa peduli fungsi milik program.
            Expr::PathExpr { segments, span: pspan } if segments.first().is_some_and(|s| s.is_empty()) => {
                if segments.len() > 2 {
                    return self.codegen_path_call(&segments[1..], args, expected, *pspan);
                }
                let name = segments.get(1).map(|s| s.as_str()).unwrap_or("");
                if let Some(r) = self.terap_statis(name, args, expected, span) { return r; }
                if name == "terap_bernama" {
                    if let Some(r) = self.terap_bernama_dinamis(args, span) { return r; }
                }
                if name == "terap" {
                    if let Some(r) = self.terap_sebar_dinamis(args, span) { return r; }
                }
                if let Some(galat) = Self::celah_turunan(name, span) { return Err(galat); }
                if let Some(g) = Self::aritas_bawaan(name, args.len(), span) { return Err(g); }
                if let Some(r) = self.try_builtin_call(name, args, expected, span) { return r; }
                if matches!(name, "Some" | "None" | "Ok" | "Err") {
                    return self.construct_option_result(name, args, expected, span);
                }
                Err(crate::llvm::galat::tandai(*pspan, crate::interpreter::pesan_bukan_bawaan(name, None)))
            }
            Expr::PathExpr { segments, span: pspan } => self.codegen_path_call(segments, args, expected, *pspan),
            // Closure yang LANGSUNG dipanggil di tempat: `(|x| x * 2)(4)`.
            Expr::Closure { params, body, is_move, span: cspan, .. }
                if params.len() == args.len()
                    && self.tipe_argumen_di_tempat(args).is_some() =>
            {
                let ptys = self.tipe_argumen_di_tempat(args).expect("baru saja diperiksa");
                let f = self.closure_dgn_params(params, body, &ptys, *is_move, *cspan)?;
                self.panggil_nilai_fungsi(&f, args, span)
            }
            lain => {
                // Ekspresi apa pun yang menghasilkan nilai fungsi bisa
                // dipanggil: `(bikin())(3)`, `daftar[0](3)`, `t.0(3)`.
                let f = self.codegen_expr(lain, None)?;
                if matches!(f.ty, JrgType::Fn(..)) {
                    return self.panggil_nilai_fungsi(&f, args, span);
                }
                Err(super::galat::tandai(span, format!(
                    "`{}` bukan sesuatu yang bisa dipanggil", f.ty.display_name())))
            }
        }
    }

    /// Jumlah argumen builtin diperiksa dengan batas dan kalimat dua mesin acuan
    /// (`interpreter::arity`); nama tanpa entri di sana dibiarkan ke penurunnya.
    fn aritas_bawaan(nama: &str, n: usize, span: Span) -> Option<String> {
        use crate::interpreter::arity;
        let maks = arity::maks(nama);
        if let Some(m) = maks.filter(|m| n > *m) {
            return Some(super::galat::tandai(span, arity::pesan_kebanyakan(nama, m, n)));
        }
        let min = arity::minimal(nama).filter(|m| n < *m)?;
        Some(super::galat::tandai(span, arity::pesan_kurang(nama, min, maks, n, arity::tanda_tangan(nama))))
    }

    /// Nomor unit di balik alias `ns`, dilihat dari unit yang sedang diturunkan.
    /// Nilai yang SUDAH dievaluasi, sebagai ekspresi: lokal bernama mustahil (`$` tak bisa ditulis).
    pub(crate) fn lokal_sementara(&mut self, ptr: String, ty: JrgType, span: Span) -> Expr {
        self.penerima_lapis += 1;
        let nama = format!("$penerima{}", self.penerima_lapis);
        self.define_local(&nama, ptr, ty);
        Expr::Ident(nama, span)
    }

    /// `{ let isi = <lapis>(s); let b = jawa::buffer(len(isi)); for i, x in isi { jawa::buffer_set(b, i, x) }; b }`
    /// dengan nama yang tidak bisa ditulis pemakai (`$`).
    fn buffer_dari_hex(&self, teks: &Expr, sp: Span) -> Option<Expr> {
        let isi_fn = super::modul::kunci(self.unit_lapis?, "_isi_buffer_hex");
        if !self.tables.functions.contains_key(&isi_fn) { return None; }
        let id = |n: &str| Expr::Ident(n.to_string(), sp);
        let jawa = |item: &str, args: Vec<Expr>| Expr::Call {
            func: Box::new(Expr::PathExpr { segments: vec!["jawa".into(), item.into()], span: sp }), args, span: sp };
        let ikat = |nama: &str, init: Expr| Stmt::Let(LetStmt {
            is_mut: false, ownership: None, pattern: Pattern::Ident { name: nama.into(), is_mut: false, span: sp },
            ty: None, init: Box::new(init), lifetime: None, span: sp });
        let isi = Expr::Call { func: Box::new(id(&isi_fn)), args: vec![teks.clone()], span: sp };
        let panjang = Expr::Call { func: Box::new(id("len")), args: vec![id("$isi_hex")], span: sp };
        let isi_ulang = Stmt::For(ForStmt::Range {
            vars: vec!["$i_hex".into(), "$x_hex".into()], is_decl: true, iter: Box::new(id("$isi_hex")),
            body: Block { stmts: vec![Stmt::Expr(Box::new(jawa("buffer_set", vec![id("$buf_hex"), id("$i_hex"), id("$x_hex")])))],
                          tail: None, span: sp },
            label: None, span: sp });
        Some(Expr::Block(Block {
            stmts: vec![ikat("$isi_hex", isi), ikat("$buf_hex", jawa("buffer", vec![panjang])), isi_ulang],
            tail: Some(Box::new(id("$buf_hex"))), span: sp }))
    }

    /// Kunci fungsi lapis ketiga yang melayani `ns::item`, kalau ada.
    pub(crate) fn kunci_lapis(&self, ns: &str, item: &str) -> Option<String> {
        // `__` menandai varian internal lapis; nama yang ditulis program tidak bisa mencapainya.
        if item.contains("__") { return None; }
        let k = super::modul::kunci(self.unit_lapis?, &format!("{}_{}", ns, item));
        if self.tables.functions.contains_key(&k) { Some(k) } else { None }
    }

    /// Lapis yang dipilih menurut tipe argumen pertamanya: `arr::flatten` atas elemen yang
    /// bukan array menyimpannya apa adanya, seperti acuan.
    pub(crate) fn kunci_lapis_menurut(&self, ns: &str, item: &str, pertama: Option<&JrgType>) -> Option<String> {
        if ns == "arr" && item == "flatten" {
            if let Some(JrgType::Array(e, _) | JrgType::Slice(e)) = pertama {
                let varian = match &**e {
                    JrgType::Array(..) | JrgType::Slice(_) => None,
                    JrgType::Any => Some("arr_flatten__campur"),
                    _ => Some("arr_flatten__datar"),
                };
                if let Some(v) = varian {
                    let k = super::modul::kunci(self.unit_lapis?, v);
                    return self.tables.functions.contains_key(&k).then_some(k);
                }
            }
        }
        self.kunci_lapis(ns, item)
    }

    pub(crate) fn unit_alias(&self, ns: &str) -> Option<usize> {
        self.tables.alias_unit.get(self.unit_kini).and_then(|m| m.get(ns)).copied()
    }

    /// Kunci tabel `ns::item` milik unit `u`, sesudah aturan ekspor: nama ber-`_` privat dan
    /// `var` tidak diekspor — kalimatnya milik dua mesin lain.
    pub(crate) fn kunci_anggota_modul(&self, u: usize, ns: &str, item: &str, span: Span) -> Result<String, String> {
        let kunci = super::modul::kunci(u, item);
        if item.starts_with('_') {
            return Err(super::galat::tandai(span, crate::interpreter::pesan_privat_modul(item, ns)));
        }
        if self.tables.vars.iter().any(|v| v.name == kunci) {
            return Err(super::galat::tandai(span, crate::interpreter::pesan_var_modul(item, ns)));
        }
        Ok(kunci)
    }

    /// `ns::item` sebagai NILAI: `const`/`let` milik modul, diturunkan di dalam unitnya.
    pub(crate) fn nilai_anggota_modul(&mut self, u: usize, ns: &str, item: &str,
                                      expected: Option<&JrgType>, span: Span) -> Result<Val, String> {
        let kunci = self.kunci_anggota_modul(u, ns, item, span)?;
        if let Some(c) = self.tables.consts.get(&kunci).cloned() {
            let lama = std::mem::replace(&mut self.unit_kini, u);
            let hasil = (|| {
                let want = match &c.ty {
                    Some(te) => Some(self.resolve_type_pub(te)?),
                    None => expected.cloned(),
                };
                self.codegen_expr(&c.value, want.as_ref())
            })();
            self.unit_kini = lama;
            return hasil;
        }
        if self.tables.functions.contains_key(&kunci) {
            if let Some(r) = self.nilai_fungsi_bernama(&kunci, expected, span) { return r; }
        }
        Err(super::galat::tandai(span, crate::interpreter::pesan_path_tak_dikenal(&format!("{}::{}", ns, item), None)))
    }

    pub(crate) fn codegen_path_call(&mut self, segments: &[String], args: &[Expr], expected: Option<&JrgType>, span: Span) -> Result<Val, String> {
        if segments.len() == 2 {
            let (ns, item) = (segments[0].as_str(), segments[1].as_str());
            // Alias yang di-`import` UNIT INI menang atas namespace bawaan bernama sama.
            if let Some(u) = self.unit_alias(ns) {
                let kunci = self.kunci_anggota_modul(u, ns, item, span)?;
                if self.tables.functions.contains_key(&kunci) {
                    return self.call_named_function(&kunci, args, expected, span);
                }
                // `const`/`let` modul yang memegang fungsi.
                let f = self.nilai_anggota_modul(u, ns, item, None, span)?;
                return self.panggil_nilai_fungsi(&f, args, span);
            }
            if ns == "asli" { return self.codegen_asli(item, args, span); }
            let qualified = format!("{}::{}", ns, item);
            if let Some(g) = Self::aritas_bawaan(&qualified, args.len(), span) { return Err(g); }
            if let Some(r) = self.try_builtin_call(&qualified, args, expected, span) { return r; }

            // `Status::Err(..)` milik program bukan `Result::Err` (AGI-20261120-09): cuma kalau `ns` bukan enum program.
            let enum_program = self.tables.enums.get(ns).is_some_and(|en| en.variants.iter().any(|v| v.name == item));
            if matches!(item, "Some" | "None" | "Ok" | "Err") && !enum_program {
                return self.construct_option_result(item, args, expected, span);
            }
            // `Option::unwrap(o)` adalah `o.unwrap()`: satu badan, dua pintu.
            if matches!(ns, "Option" | "Result") && !args.is_empty() && self.unit_alias(ns).is_none() {
                return self.codegen_method(&args[0], item, &args[1..], expected, span);
            }
            if let Some(en) = self.tables.enums.get(ns).cloned() {
                if en.variants.iter().any(|v| v.name == item) {
                    self.harapan_ktor = expected.cloned();
                    return self.construct_user_enum_variant(ns, item, args, span);
                }
            }
            if let Some(decl) = self.tables.find_method(ns, item).cloned() {
                let takes_self = decl.params.first().map(|p| pattern_simple_name_pub(&p.pattern).as_deref() == Some("self")).unwrap_or(false);
                if takes_self {
                    let Some(penerima) = args.first() else {
                        return Err(crate::llvm::galat::tandai(span, format!(
                            concat!("`{}::{}` adalah method ber-`self`, jadi ia butuh ",
                                    "penerimanya sebagai argumen pertama: `{}::{}(x, …)` ",
                                    "— atau tulis bentuk method-nya, `x.{}( … )`"),
                            ns, item, ns, item, item)));
                    };
                    let (optr, oty) = self.get_place(penerima)?;
                    let cocok = matches!(&oty,
                        JrgType::Struct(n) | JrgType::Enum(n) if n.as_str() == ns);
                    // Instans generik (`Kotak$i64`) dan struct turunan yang tidak menimpa method ini: badannya sama
                    // dengan `x.m()` (AGI-20261120-22).
                    if let (false, JrgType::Struct(n) | JrgType::Enum(n)) = (cocok, &oty) {
                        let n = n.clone();
                        if super::generik::dasar(&n) == ns {
                            return self.call_method_impl(&n, &decl, &optr, &oty, &args[1..], span);
                        }
                        if self.turunan_dari(&oty, &JrgType::Struct(ns.to_string())) {
                            if self.tables.find_method(&n, item).is_some_and(|d| d.span == decl.span) {
                                return self.call_method_impl(&n, &decl, &optr, &oty, &args[1..], span);
                            }
                            // Turunan MENIMPA method ini: versi induknya, sebagai salinan untuk tipe penerima ini
                            // (`$pada` di simbolnya, `pancarkan_panggilan_metode_ar`).
                            return self.call_method_impl(ns, &decl, &optr, &oty, &args[1..], span);
                        }
                    }
                    if !cocok {
                        return Err(crate::llvm::galat::tandai(span,
                            crate::interpreter::pesan_penerima_salah(
                                &qualified, ns, &oty.display_name())));
                    }
                    return self.call_method_impl(ns, &decl, &optr, &oty, &args[1..], span);
                }
                return self.call_static_method(ns, &decl, args, span);
            }
            // `fs::join(a, b, c, ..)` adalah `fs::join(fs::join(a, b), c)`: lapis cuma punya bentuk dua.
            if ns == "fs" && item == "join" && args.len() > 2 {
                let (awal, akhir) = args.split_at(args.len() - 1);
                let dalam = Expr::Call {
                    func: Box::new(Expr::PathExpr { segments: segments.to_vec(), span }),
                    args: awal.to_vec(), span,
                };
                return self.codegen_path_call(segments, &[dalam, akhir[0].clone()], expected, span);
            }
            // `jawa::buffer_from_hex(s)`: buffer milik runtime, isinya dari lapis (`_isi_buffer_hex`).
            if ns == "jawa" && item == "buffer_from_hex" && args.len() == 1 {
                if let Some(blok) = self.buffer_dari_hex(&args[0], span) { return self.codegen_expr(&blok, expected); }
            }
            // Lapis ketiga: builtin yang ditulis dalam JRG, dicari sesudah semua penurun asli.
            // `flat_map(a, f)` adalah `flatten(map(a, f))`: hasil `f` yang bukan array ikut apa adanya.
            if ns == "arr" && item == "flat_map" && args.len() == 2 {
                let jalur = |n: &str| Expr::PathExpr { segments: vec!["arr".to_string(), n.to_string()], span };
                let map = Expr::Call { func: Box::new(jalur("map")), args: args.to_vec(), span };
                let datar = Expr::Call { func: Box::new(jalur("flatten")), args: vec![map], span };
                return self.codegen_expr(&datar, expected);
            }
            // `arr::flatten` dipilih dari tipe argumen yang SUDAH dievaluasi, bukan tebakan.
            if ns == "arr" && item == "flatten" && args.len() == 1 && self.unit_lapis.is_some() {
                let v = self.codegen_expr(&args[0], None)?;
                let ptr = self.spill_to_place(&v);
                let kunci = self.kunci_lapis_menurut(ns, item, Some(&v.ty));
                let isi = self.lokal_sementara(ptr, v.ty, span);
                if let Some(kunci) = kunci { return self.call_named_function(&kunci, &[isi], expected, span); }
            }
            // Acuan menjawab STRUCT yang boleh membawa field tambahan dari dict; tata letak struct di sini
            // tetap, jadi ditolak di situs panggil pemakai, bukan dari dalam lapis dengan tipe yang salah.
            if ns == "json" && item == "merge" && args.len() == 2 {
                for a in args {
                    let n = match (a, self.peek_expr_type(a)) {
                        (_, Some(JrgType::Struct(n))) => Some(n),
                        (Expr::Struct { ty: crate::parser::TypeExpr::Named(nt), .. }, _)
                            if nt.package.is_none() && self.tables.structs.contains_key(&nt.name) => Some(nt.name.clone()),
                        _ => None,
                    };
                    if let Some(n) = n {
                        if let Some(r) = self.gabung_json_struct(args, span) { return r; }
                        return Err(crate::llvm::galat::tandai(span, format!(
                            "`json::merge` atas struct `{0}` belum bisa di backend LLVM: hasilnya struct `{0}` yang bisa \
                             membawa field tambahan, dan tata letak struct di sini tetap — ubah dulu jadi dict, \
                             mis. `dict {{ ...p }}`", crate::ruang_tipe::bersih(&n))));
                    }
                }
            }
            // `str::char_at(teks, int)` diturunkan di tempat: lewat lapis, memo jumlah karakternya milik fungsi lapis
            // yang lahir kosong tiap panggilan, jadi loop `char_at(s, i)` membaca memo global per karakter.
            if ns == "str" && item == "char_at" && args.len() == 2
                && self.peek_expr_type(&args[0]) == Some(JrgType::Str) && self.peek_expr_type(&args[1]) == Some(JrgType::I64) {
                let s = self.codegen_expr(&args[0], Some(&JrgType::Str))?;
                let i = self.codegen_expr(&args[1], Some(&JrgType::I64))?;
                return self.char_at_langsung(&s, &i);
            }
            let pertama = args.first().and_then(|a| self.peek_expr_type(a));
            if let Some(kunci) = self.kunci_lapis_menurut(ns, item, pertama.as_ref()) {
                // `rune` di `str::` adalah teks satu karakter, seperti acuan: `::str(r)` sebelum masuk lapis.
                let args: Vec<Expr> = args.iter().map(|a| match (ns, self.peek_expr_type(a)) {
                    ("str", Some(JrgType::Rune)) => Expr::Call { func: Box::new(Expr::PathExpr {
                        segments: vec![String::new(), "str".into()], span }), args: vec![a.clone()], span },
                    _ => a.clone(),
                }).collect();
                // `arr::insert(a, i, v)` dengan `v` berjenis lain dari isinya: larik campur bertag, seperti `push` —
                // dulu `v` dipaksa ke tipe elemen dan ditolak. Argumen dihitung urut tulis ke lokal sementara; tipenya
                // dari nilainya (`peek_expr_type` tidak mengenal literal larik). `[]` mengambil tipe dari `v`.
                if ns == "arr" && item == "insert" && args.len() == 3
                    && !matches!(&args[0], Expr::Array { elems, .. } if elems.is_empty()) {
                    let a = self.codegen_expr(&args[0], None)?;
                    if let JrgType::Array(e, _) | JrgType::Slice(e) = a.ty.clone() {
                        let i = self.codegen_expr(&args[1], Some(&JrgType::I64))?;
                        let v = self.codegen_expr(&args[2], Some(&e))?;
                        let (a, v) = if super::codegen_any::ganti_jenis_isi(&e, &v.ty) {
                            (self.coerce(&a, &JrgType::Slice(Box::new(JrgType::Any))), self.coerce(&v, &JrgType::Any))
                        } else { (a, v) };
                        let mut baru = Vec::new();
                        for x in [a, i, v] {
                            let ty = x.ty.clone();
                            let ptr = self.spill_to_place(&x);
                            baru.push(self.lokal_sementara(ptr, ty, span));
                        }
                        let t0 = self.lookup_local(match &baru[0] { Expr::Ident(n, _) => n, _ => unreachable!() }).map(|(_, t)| t);
                        let kunci = self.kunci_lapis_menurut(ns, item, t0.as_ref()).unwrap_or(kunci);
                        return self.call_named_function(&kunci, &baru, expected, span);
                    }
                    return Err(crate::llvm::galat::tandai(span, crate::interpreter::pesan_arg_harus_array("arr::insert", 1, &a.ty.display_name())));
                }
                return self.call_named_function(&kunci, &args, expected, span);
            }
            // Builtin yang implementasinya milik `jrgc`: lewat jembatan pustaka dinamis.
            if let Some(r) = self.coba_jembatan(ns, item, args, span) { return r; }
            let di_import = self.tables.imports.iter().any(|n| n == ns);
            return Err(crate::llvm::galat::tandai(
                span,
                crate::llvm::galat::jelaskan_path_hilang(ns, item, di_import, self.program_punya_nama(item)),
            ));
        }
        // `modul::Enum::Varian(..)`: tipe satu ruang sesudah `import`, jadi segmen modulnya dibuang.
        if segments.len() == 3 && self.unit_alias(&segments[0]).is_some() {
            return self.codegen_path_call(&segments[1..], args, expected, span);
        }
        Err(format!("[{}:{}] path pemanggilan fungsi dengan lebih dari 2 segmen belum didukung", span.lo.0, span.hi.0))
    }

    /// Tipe `Result`/`Option` lengkap untuk sebuah argumen konstruktor, kalau
    /// kedua paruhnya terbaca dari situs-situs panggilan fungsi ini.
    pub(crate) fn petunjuk_paruh(&mut self, name: &str, i: usize, arg: &Expr) -> Option<JrgType> {
        let konstruktor = match arg {
            Expr::Call { func, args, .. } if args.len() == 1 => match &**func {
                Expr::Ident(n, _) if matches!(n.as_str(), "Ok" | "Err" | "Some") => n.clone(),
                _ => return None,
            },
            _ => return None,
        };
        let (t, e) = self.paruh_result.get(&(name.to_string(), i)).cloned()?;
        match konstruktor.as_str() {
            "Some" => Some(JrgType::Enum(self.instantiate_option(&t?))),
            _ => Some(JrgType::Enum(self.instantiate_result(&t?, &e?))),
        }
    }

    /// `f(...v)` dan `f(a: 1)` atas fungsi bernama milik program: urutan argumennya disusun
    /// saat kompilasi. `None` = bentuk lain, yang tetap ditolak `celah_turunan`.
    fn terap_statis(&mut self, name: &str, args: &[Expr], expected: Option<&JrgType>, span: Span)
                    -> Option<Result<Val, String>> {
        if !matches!(name, "terap" | "terap_bernama") { return None; }
        // `terap(arr::fold, [..])` (bawaan bernamespace sebagai nilai) dengan daftar literal: panggilan langsung.
        if name == "terap" {
            if let (Some(f @ Expr::PathExpr { segments, .. }), Some(Expr::Array { elems, .. })) = (args.first(), args.get(1)) {
                if segments.len() == 2 && crate::vm::ada_builtin(&segments.join("::")) {
                    return Some(self.codegen_call(f, elems, expected, span));
                }
            }
        }
        let Some(Expr::Ident(fnama, fspan)) = args.first() else { return None };
        // Lokal: cuma closure literal yang diikat `let` (daftar parameternya pasti); kalimat galatnya `<closure>`.
        let lokal = match self.lookup_local(fnama) {
            Some((ptr, _)) => Some(self.param_closure.get(&ptr).cloned()?),
            None => None,
        };
        // Builtin dengan daftar argumen literal (`terap(abs, [-5])`): panggilan langsung, seperti acuan.
        if name == "terap" && !self.tables.functions.contains_key(&self.k(fnama)) && crate::vm::ada_builtin(fnama) {
            if let Some(Expr::Array { elems, .. }) = args.get(1) {
                return Some(self.codegen_call(&Expr::Ident(fnama.clone(), *fspan), elems, expected, span));
            }
        }
        let params = match lokal {
            Some(p) => p,
            None => self.tables.functions.get(&self.k(fnama))?.params.clone(),
        };
        let disebut = if self.lookup_local(fnama).is_some() { "<closure>".to_string() } else { fnama.clone() };
        let variadic = params.last().is_some_and(|p| p.is_variadic);
        if variadic && name == "terap_bernama" { return None; }
        let param: Vec<String> = params.iter().map(|p| match &p.pattern {
            Pattern::Ident { name, .. } => name.clone(),
            _ => String::new(),
        }).collect();
        let fungsi = Expr::Ident(fnama.clone(), *fspan);
        if name == "terap_bernama" {
            let [_, Expr::Array { elems: pos, .. }, Expr::Array { elems: nama, .. }, Expr::Array { elems: nilai, .. }] = args
                else { return None };
            let nama: Option<Vec<String>> = nama.iter().map(|n| match n {
                Expr::Literal(LitKind::Str(s), _) => Some(s.clone()),
                _ => None,
            }).collect();
            let nama = nama?;
            let (posisi, panjang) = match crate::interpreter::susun_argumen_bernama(&param, pos.len(), &nama) {
                Ok(x) => x,
                // Ditolak saat kompilasi (programnya pasti gagal) dengan kalimat acuan — dulu berawalan nama turunan
                // `terap_bernama` yang tidak pernah ditulis pemakai.
                Err(e) => return Some(Err(super::galat::tandai(span, e))),
            };
            // Urutan evaluasinya urutan TULIS: yang bisa berefek dihitung dulu ke lokal sementara.
            let mut akhir: Vec<Option<Expr>> = vec![None; panjang];
            let urut = pos.iter().enumerate().chain(nilai.iter().enumerate().map(|(k, e)| (posisi[k], e)));
            for (slot, e) in urut {
                let e = if matches!(e, Expr::Literal(..) | Expr::Ident(..)) { e.clone() } else {
                    let want = params.get(slot).and_then(|p| self.resolve_type_pub(&p.ty).ok());
                    let v = match self.codegen_expr(e, want.as_ref()) { Ok(v) => v, Err(g) => return Some(Err(g)) };
                    let ptr = self.spill_to_place(&v);
                    self.lokal_sementara(ptr, v.ty, span)
                };
                akhir[slot] = Some(e);
            }
            let akhir: Vec<Expr> = akhir.into_iter().flatten().collect();
            return Some(self.codegen_call(&fungsi, &akhir, expected, span));
        }
        let daftar = args.get(1)?;
        if let Expr::Array { elems, .. } = daftar {
            return Some(self.codegen_call(&fungsi, elems, expected, span));
        }
        // Panjangnya baru diketahui saat jalan: satu lengan `match` per jumlah yang sah.
        let v = match self.codegen_expr(daftar, None) { Ok(v) => v, Err(g) => return Some(Err(g)) };
        if !matches!(v.ty, JrgType::Array(..) | JrgType::Slice(_)) { return None; }
        let ptr = self.spill_to_place(&v);
        let tetap = if let JrgType::Array(_, n) = v.ty { Some(n as usize) } else { None };
        let isi = self.lokal_sementara(ptr, v.ty, span);
        let lit = |n: usize| Expr::Literal(LitKind::Int(n as u128), span);
        // Pengumpul: parameter TETAP-nya saja yang dihitung; sisanya (`arr::skip`) diserahkan sudah terkemas.
        let maks = if variadic { param.len() - 1 } else { param.len() };
        let wajib = params.iter().take_while(|p| p.default.is_none() && !p.is_variadic).count();
        if variadic && tetap.is_some_and(|n| n >= wajib) {
            let n = tetap.unwrap_or(0);
            let a: Vec<Expr> = (0..n).map(|i| Expr::Index { obj: Box::new(isi.clone()), idx: Box::new(lit(i)), span }).collect();
            return Some(self.codegen_call(&fungsi, &a, expected, span));
        }
        let ekor = if variadic {
            let skip = Expr::Call { func: Box::new(Expr::PathExpr {
                segments: vec![String::new(), "arr".into(), "skip".into()], span }),
                args: vec![isi.clone(), lit(maks)], span };
            let v = match self.codegen_expr(&skip, None) { Ok(v) => v, Err(g) => return Some(Err(g)) };
            let p = self.spill_to_place(&v);
            let e = self.lokal_sementara(p, v.ty, span);
            if let Expr::Ident(n, _) = &e { self.sudah_dikemas.insert(n.clone()); }
            Some(e)
        } else { None };
        // Panjang tetap yang muat dipanggil langsung; yang tidak muat lewat `match` di bawah, jadi gagalnya SAAT
        // JALAN dengan kalimat acuan (dulu ditolak saat kompilasi: "butuh 2 argumen, diberi 1").
        if let Some(n) = tetap.filter(|n| (wajib..=maks).contains(n)) {
            let a: Vec<Expr> = (0..n).map(|i| Expr::Index { obj: Box::new(isi.clone()), idx: Box::new(lit(i)), span }).collect();
            return Some(self.codegen_call(&fungsi, &a, expected, span));
        }
        let teks = |t: String| Expr::Literal(LitKind::Str(t), span);
        let bawaan = |n: &str, a: Vec<Expr>| Expr::Call {
            func: Box::new(Expr::PathExpr { segments: vec![String::new(), n.to_string()], span }), args: a, span };
        let lengan = |pola: Pattern, isi: Expr| MatchArm { patterns: vec![pola], guard: None,
            body: MatchBody::Expr(Box::new(isi)), span };
        let mut arms = Vec::new();
        for n in 0..=maks {
            let isi_lengan = if n < wajib {
                bawaan("panik", vec![teks(crate::interpreter::pesan_parameter_wajib(&disebut, &param[n], n + 1))])
            } else {
                let a = (0..n).map(|i| Expr::Index { obj: Box::new(isi.clone()), idx: Box::new(lit(i)), span }).collect();
                Expr::Call { func: Box::new(fungsi.clone()), args: a, span }
            };
            arms.push(lengan(Pattern::Literal { lit: LitKind::Int(n as u128), span }, isi_lengan));
        }
        if let Some(ekor) = ekor {
            let mut a: Vec<Expr> = (0..maks).map(|i| Expr::Index { obj: Box::new(isi.clone()), idx: Box::new(lit(i)), span }).collect();
            a.push(ekor);
            arms.push(lengan(Pattern::Wildcard(span), Expr::Call { func: Box::new(fungsi.clone()), args: a, span }));
            let m = Expr::Match { scrutinee: Box::new(bawaan("len", vec![isi])), arms, span };
            return Some(self.codegen_expr(&m, expected));
        }
        // Kalimat "kebanyakan" milik acuan, dengan jumlahnya disisipkan saat jalan.
        const PENANDA: usize = 3_987_654_321;
        let kalimat = crate::interpreter::pesan_fungsi_kebanyakan(&disebut, maks, PENANDA, &param);
        let (awal, akhir) = kalimat.split_once(&PENANDA.to_string()).unwrap_or((&kalimat, ""));
        let n_nama = format!("$sebar{}", self.penerima_lapis);
        let n_expr = Expr::Ident(n_nama.clone(), span);
        let gabung = |a: Expr, b: Expr| Expr::Binary { op: BinaryOp::Add, lhs: Box::new(a), rhs: Box::new(b), span };
        let pesan = gabung(gabung(teks(awal.to_string()), bawaan("str", vec![n_expr])), teks(akhir.to_string()));
        arms.push(lengan(Pattern::Ident { name: n_nama, is_mut: false, span }, bawaan("panik", vec![pesan])));
        let m = Expr::Match { scrutinee: Box::new(bawaan("len", vec![isi])), arms, span };
        Some(self.codegen_expr(&m, expected))
    }

    /// `terap`/`terap_bernama` adalah nama TURUNAN: muncul karena gula `f(...v)` dan
    /// `f(a: 1)`, dan pemakainya tidak pernah menulisnya — jadi yang disebut gulanya.
    pub(crate) fn celah_turunan(name: &str, span: Span) -> Option<String> {
        match name {
            "terap" => Some(format!(
                "[{}:{}] spread di pemanggilan (`f(...v)`) atas nilai fungsi belum \
                 didukung backend LLVM: fungsinya baru diketahui saat program jalan, \
                 sementara backend ini menyusun argumennya saat kompilasi (ke fungsi \
                 bernama milik program sudah bisa). Interpreter dan `--vm` mendukungnya",
                span.lo.0, span.hi.0)),
            "terap_bernama" => Some(format!(
                "[{}:{}] argumen bernama (`f(a: 1)`) ke nilai fungsi belum didukung \
                 backend LLVM: urutannya ditentukan dari nama parameter fungsinya SAAT \
                 JALAN, sementara backend ini menyusun daftar argumen saat kompilasi \
                 (ke fungsi bernama milik program sudah bisa). Interpreter dan `--vm` \
                 mendukungnya",
                span.lo.0, span.hi.0)),
            _ => None,
        }
    }

    /// Tipe argumen yang diberikan badan `decl` kepada parameter ke-`i`-nya (sebuah fungsi),
    /// dengan tipe parameter lain diambil dari argumen situs panggilan ini — tanpa menurunkan
    /// apa pun. `None` kalau badannya tidak memanggil parameter itu dengan tipe yang terbaca.
    fn tipe_param_closure_dari_callee(&mut self, simbol: &str, decl: &FnDecl, args: &[Expr],
                                      i: usize, jumlah: usize, diketahui: &[Option<JrgType>]) -> Option<Vec<JrgType>> {
        // Lokal PEMANGGIL, untuk membaca tipe argumen lain tanpa menurunkannya.
        let mut di_sini = super::infer::Lokal::new();
        for lapis in &self.locals {
            for (n, (_, t)) in lapis { di_sini.insert(n.clone(), t.clone()); }
        }
        let generik = self.cur_fn_generics.clone();
        let tipe: Vec<Option<JrgType>> = args.iter().enumerate().map(|(j, a)| {
            // Argumen yang SUDAH diturunkan memberi tipe aslinya (`Ok(4)` tanpa anotasi).
            if j == i { None } else {
                diketahui.get(j).cloned().flatten().or_else(|| self.tipe_ekspresi(a, &di_sini, &generik, ""))
            }
        }).collect();
        self.tipe_param_fn_dari_badan(simbol, decl, &tipe, i, jumlah, 0)
    }

    /// Inti `tipe_param_closure_dari_callee`, atas TIPE argumen. Kalau badannya tidak memanggil
    /// parameter itu sendiri melainkan MENERUSKANNYA (`fold` ke `reduce`), yang dibaca badan
    /// fungsi yang menerimanya — paling dalam empat lapis.
    fn tipe_param_fn_dari_badan(&mut self, simbol: &str, decl: &FnDecl, tipe: &[Option<JrgType>],
                                i: usize, jumlah: usize, dalam: u8) -> Option<Vec<JrgType>> {
        let FnBody::Block(b) = &*decl.body else { return None };
        let mut lokal = super::infer::Lokal::new();
        let mut subst = TypeSubst::new();
        for (j, p) in decl.params.iter().enumerate() {
            if j == i { continue; }
            let Some(n) = pattern_simple_name_pub(&p.pattern) else { continue };
            let t = if matches!(p.ty, TypeExpr::Inferred) || is_bare_array_type(&p.ty) {
                tipe.get(j).cloned().flatten()
                    .map(|t| match t { JrgType::Array(e, _) => JrgType::Slice(e), lain => lain })
            } else {
                self.resolve_type_with_subst(&p.ty, &subst).ok()
            };
            if let Some(t) = t {
                if matches!(p.ty, TypeExpr::Inferred) { subst.insert(format!("$param{}", j), t.clone()); }
                lokal.insert(n, t);
            }
        }
        let nama = pattern_simple_name_pub(&decl.params.get(i)?.pattern)?;
        // Badannya milik unit fungsi itu: nama tingkat atas di dalamnya dicari di sana.
        let unit = self.unit_simbol_dari(simbol);
        let lama = std::mem::replace(&mut self.unit_kini, unit);
        let (peta, _) = super::infer::tipe_argumen_dan_paruh(self, b, &lokal, &subst);
        let mut hasil = peta.get(&nama).filter(|ts| ts.len() == jumlah).cloned();
        if hasil.is_none() && dalam < 4 {
            let mut terusan = Vec::new();
            super::infer::cari_penerusan(b, &nama, &mut terusan);
            for (g, args_g, k) in terusan {
                let kunci = self.k(&g);
                let Some(dg) = self.tables.functions.get(&kunci).cloned() else { continue };
                let tipe_g: Vec<Option<JrgType>> = args_g.iter().enumerate().map(|(j, a)| {
                    if j == k { None } else { self.tipe_ekspresi(a, &lokal, &subst, "") }
                }).collect();
                hasil = self.tipe_param_fn_dari_badan(&kunci, &dg, &tipe_g, k, jumlah, dalam + 1);
                if hasil.is_some() { break; }
            }
        }
        self.unit_kini = lama;
        hasil
    }

    pub(crate) fn call_named_function(&mut self, name: &str, args: &[Expr], harap: Option<&JrgType>, span: Span) -> Result<Val, String> {
        // Fungsi BERSARANG menang atas yang tingkat atas dengan nama sama —
        // aturan bayangan yang sama dengan variabel. Simbolnya berbeda,
        // jadi nama itu ikut dibawa ke pemanggilan dan pemancarannya.
        if self.cari_fn_bersarang(name).is_none() && !self.tables.functions.contains_key(&self.k(name)) {
            // `extern fn`: lewat jembatan ke `ffi::native`.
            if let Some(d) = self.tables.extern_desk.get(name).cloned() {
                return self.panggil_extern(name, &d, args, span);
            }
        }
        let (nama_simbol, decl, bersarang) = match self.cari_fn_bersarang(name) {
            Some((unik, d)) => (unik, d, true),
            None => (self.k(name), self.tables.functions.get(&self.k(name)).cloned()
                .ok_or_else(|| {
                    if let Some(galat) = Self::celah_turunan(name, span) { return galat; }
                    // Sebuah nama yang dideklarasikan di blok `extern` BUKAN nama yang tidak
                    // ada: backend ini tidak memancarkan `extern "C"` sama sekali.
                    if self.tables.extern_fns.iter().any(|n| n == name) {
                        return crate::llvm::galat::tandai(span, format!(
                            "`{}` dideklarasikan di blok `extern`, dan backend `--emit-llvm` \
                             tidak memancarkan `extern \"C\"` sama sekali — jadi ia tidak bisa \
                             dipanggil dari sini\nbantuan: jalankan tanpa `--emit-llvm` \
                             (interpreter) atau dengan `--vm`; keduanya mendukung FFI penuh",
                            name));
                    }
                    // `println("x")` bukan fungsi yang salah ketik melainkan kata dari
                    // bahasa lain; lihat catatan di `codegen_expr`.
                    if crate::interpreter::padanan_bahasa_lain(name).is_some() {
                        return crate::llvm::galat::tandai(
                            span, crate::interpreter::pesan_nama_tak_dikenal(name, None));
                    }
                    format!("[{}:{}] fungsi `{}` tidak ditemukan", span.lo.0, span.hi.0, name)
                })?,
                false),
        };
        let name = nama_simbol.as_str();
        // Parameter yang dihilangkan boleh, asal SEMUA yang dihilangkan punya
        // default.
        let variadic = decl.params.last().map_or(false, |p| p.is_variadic);
        let args_kemas: Vec<Expr>;
        // Argumen TETAP yang belum lengkap tidak dikemas: sisanya dihitung di dalam
        // fungsinya (default, dan array kosong untuk pengumpulnya) seperti acuan.
        let kemas_siap = variadic && args.len() == decl.params.len()
            && matches!(args.last(), Some(Expr::Ident(n, _)) if self.sudah_dikemas.contains(n));
        let args: &[Expr] = if variadic && !kemas_siap && args.len() >= decl.params.len() - 1 {
            let tetap = decl.params.len() - 1;
            let mut v: Vec<Expr> = args[..tetap].to_vec();
            v.push(Expr::Array { elems: args[tetap..].to_vec(), span });
            args_kemas = v;
            &args_kemas
        } else {
            args
        };

        if args.len() > decl.params.len()
            || decl.params[args.len()..].iter().any(|p| p.default.is_none() && !p.is_variadic)
        {
            let wajib = decl.params.iter().filter(|p| p.default.is_none()).count();
            let pesan = if wajib == decl.params.len() {
                format!("`{}` butuh {} argumen, diberi {}", name, decl.params.len(), args.len())
            } else {
                format!("`{}` butuh {}..{} argumen, diberi {}",
                    name, wajib, decl.params.len(), args.len())
            };
            return Err(super::galat::tandai(span, pesan));
        }
        let terpakai = args.len();
        // Diambil SEKARANG: panggilan lain di dalam argumen tidak boleh ikut memakainya.
        let pindah = self.arg_pindah.take()
            .filter(|n| matches!(args.first(), Some(Expr::Ident(m, _)) if m == n));
        let mut subst = TypeSubst::new();
        let generik: Vec<String> = decl.generics.params.iter().map(|p| p.name.clone()).collect();
        let mut concrete_tys: Vec<Option<JrgType>> = vec![None; args.len()];
        for (i, p) in decl.params.iter().take(terpakai).enumerate() {
            // Dua bentuk yang tipenya baru diketahui dari argumennya:
            // `array` telanjang, dan parameter tanpa anotasi sama sekali.
            if is_bare_array_type(&p.ty) || matches!(p.ty, TypeExpr::Inferred) { continue; }
            // Parameter tipe yang belum terikat bukan tipe konkret — juga kalau program punya
            // struct bernama sama (`struct T` lawan `fn f<T>`): parameter tipenya yang menang.
            let bebas: Vec<String> = generik.iter().filter(|g| !subst.contains_key(*g)).cloned().collect();
            if Self::menyebut_param(&p.ty, &bebas) { continue; }
            if let Ok(t) = self.resolve_type_with_subst(&p.ty, &subst) {
                // Struct turunan ke parameter bertipe induknya: fungsinya diturunkan untuk tipe aslinya (AGI-20261120-22).
                if let Some(at) = self.peek_expr_type(&args[i]).filter(|at| self.turunan_dari(at, &t)) {
                    subst.insert(format!("$turunan{}", i), at.clone());
                    concrete_tys[i] = Some(at);
                    continue;
                }
                concrete_tys[i] = Some(t);
            }
        }
        let mut arg_vals: Vec<Option<Val>> = vec![None; args.len()];
        for (i, p) in decl.params.iter().take(terpakai).enumerate() {
            if concrete_tys[i].is_none() {
                // `Ok(21)` sendirian cuma memberi `T`; `E` ada di situs panggilan LAIN atas
                // fungsi yang sama.
                let petunjuk = self.petunjuk_paruh(name, i, &args[i]);
                // Closure tanpa anotasi di parameter tanpa anotasi: tipenya dibaca dari cara
                // BADAN fungsi yang dipanggil memakai parameter itu (`f(x)` di `iterator::map`).
                let dari_callee = match &args[i] {
                    Expr::Closure { params, .. } if matches!(p.ty, TypeExpr::Inferred)
                        && params.iter().any(|q| matches!(q.ty, TypeExpr::Inferred)) =>
                    {
                        let diketahui: Vec<Option<JrgType>> = (0..args.len()).map(|j|
                            arg_vals[j].as_ref().map(|v| v.ty.clone()).or_else(|| concrete_tys[j].clone())).collect();
                        self.tipe_param_closure_dari_callee(name, &decl, args, i, params.len(), &diketahui)
                    }
                    // Parameter bertipe `fn(T) -> K` yang `K`-nya belum terikat: parameter closure-nya
                    // sudah bisa diketik dari ikatan sejauh ini, dan hasilnya lalu mengikat `K`.
                    Expr::Closure { params, .. } if params.iter().any(|q| matches!(q.ty, TypeExpr::Inferred)) => {
                        match &p.ty {
                            TypeExpr::Fn(f) if f.params.len() == params.len() => {
                                let mut ts = Vec::with_capacity(f.params.len());
                                for t in &f.params {
                                    match self.resolve_type_with_subst(t, &subst) { Ok(x) => ts.push(x), Err(_) => break }
                                }
                                if ts.len() == f.params.len() { Some(ts) } else { None }
                            }
                            _ => None,
                        }
                    }
                    _ => None,
                };
                let hasil_slice = matches!(&p.ty, TypeExpr::Fn(f)
                    if matches!(f.ret.as_deref(), Some(TypeExpr::Slice(_))));
                let v = match (&args[i], dari_callee) {
                    (Expr::Closure { params, body, is_move, span: sc, .. }, Some(ts)) if hasil_slice =>
                        self.closure_dgn_params_luruh(params, body, &ts, *is_move, *sc)?,
                    (Expr::Closure { params, body, is_move, span: sc, .. }, Some(ts)) =>
                        self.closure_dgn_params(params, body, &ts, *is_move, *sc)?,
                    // Fungsi BERNAMA di parameter `fn(K, ..)` yang parameternya sudah terikat: tipe
                    // parameternya jadi tempat yang dituju, seperti closure di atas.
                    (Expr::Ident(..), _) if petunjuk.is_none() => {
                        let harap_fn = match &p.ty {
                            TypeExpr::Fn(f) => {
                                let ts: Vec<JrgType> = f.params.iter()
                                    .filter_map(|t| self.resolve_type_with_subst(t, &subst).ok()).collect();
                                (ts.len() == f.params.len()).then(|| JrgType::Fn(ts, Box::new(JrgType::Any)))
                            }
                            _ => None,
                        };
                        self.codegen_expr(&args[i], harap_fn.as_ref())?
                    }
                    _ => self.codegen_expr(&args[i], petunjuk.as_ref())?,
                };
                if is_bare_array_type(&p.ty) {
                    let elem = match &v.ty {
                        JrgType::Array(e, _) => (**e).clone(),
                        JrgType::Slice(e) => (**e).clone(),
                        other => return Err(format!("[{}:{}] parameter `array` butuh nilai array/slice, dapat `{}`", span.lo.0, span.hi.0, other.display_name())),
                    };
                    subst.insert(format!("$arrparam{}", i), elem);
                } else if matches!(p.ty, TypeExpr::Inferred) {
                    // Tipe argumen APA ADANYA jadi tipe parameternya.
                    subst.insert(format!("$param{}", i), v.ty.clone());
                } else if let TypeExpr::Named(nt) = &p.ty {
                    if nt.args.is_empty() && !matches!(nt.name.as_str(), "Option" | "Result") {
                        subst.insert(nt.name.clone(), v.ty.clone());
                    } else {
                        self.satukan(&p.ty, &v.ty, &generik, &mut subst);
                    }
                } else {
                    self.satukan(&p.ty, &v.ty, &generik, &mut subst);
                }
                arg_vals[i] = Some(v);
            } else {
                // Argumen parameter bertipe juga diturunkan di posisinya: dulu sesudah semua yang tak bertipe, jadi
                // `f(tick(1), tick(2))` atas `fn f(a: int, b)` menjalankan `tick(2)` lebih dulu (AGI-20261120-07).
                arg_vals[i] = Some(self.codegen_expr(&args[i], concrete_tys[i].as_ref())?);
            }
        }
        // Parameter tipe yang cuma muncul di tipe KEMBALIAN (`fn baru<T>() -> Kotak<T>`) diikat
        // dari tipe yang diharapkan situs pemanggilnya.
        if let (Some(rt), Some(h)) = (&decl.ret_type, harap) {
            if generik.iter().any(|g| !subst.contains_key(g)) { self.satukan(rt, h, &generik, &mut subst); }
        }
        // Yang tetap tidak terlihat dari mana pun jadi NILAI BERTAG (lapis B): programnya jalan
        // dengan isi apa saja, dan anotasi (`let q: Queue<int> = …`) memberi tipe yang cepat.
        for g in &generik {
            subst.entry(g.clone()).or_insert(JrgType::Any);
        }
        let mut final_args = Vec::with_capacity(args.len());
        for (i, p) in decl.params.iter().take(terpakai).enumerate() {
            let pty = if is_bare_array_type(&p.ty) {
                let elem = subst.get(&format!("$arrparam{}", i)).cloned()
                    .ok_or_else(|| format!("[{}:{}] tidak bisa menyimpulkan tipe elemen `array` untuk parameter ke-{}", span.lo.0, span.hi.0, i))?;
                JrgType::Slice(Box::new(elem))
            } else {
                self.tipe_param(p, i, &subst)?
            };
            let v = match arg_vals[i].take() {
                Some(v) => self.coerce(&v, &pty),
                None => { let v = self.codegen_expr(&args[i], Some(&pty))?; self.coerce(&v, &pty) }
            };
            // Parameter callee adalah pengikatan baru, jadi ia harus punya
            // salinannya sendiri — tanpa ini `f(s)` yang menulis `s[0]`
            // merusak milik pemanggil.
            let v = if (i == 0 && pindah.is_some()) || self.boleh_pinjam(&decl, i, &args[i], &v.ty) { v }
                    else { self.ambil_milik(&args[i], v)? };
            final_args.push((pty, v));
        }
        // Arity yang berbeda berarti FUNGSI yang berbeda: `a(5)` menghitung `y` dari
        // defaultnya, `a(5, 1)` tidak.
        let is_generic = !subst.is_empty();
        let sebagian = terpakai != decl.params.len();
        let mangled = if is_generic || sebagian {
            let type_args: Vec<JrgType> = final_args.iter().map(|(t, _)| t.clone()).collect();
            let mut dasar = if sebagian { format!("{}$ar{}", name, terpakai) } else { name.to_string() };
            // Ikatan parameter tipe ikut di nama: `baru<int>("a")` dan `baru<string>("a")`
            // berargumen sama tapi dua fungsi berbeda.
            for g in &generik {
                if let Some(t) = subst.get(g) { dasar.push_str(&format!("$g{}", t.mangle_frag())); }
            }
            mangle_fn(&dasar, &type_args)
        } else {
            name.to_string()
        };
        // Dicatat pada nama TERMANGEL, bukan nama dasarnya: sebuah `fn`
        // bersarang berparameter tanpa anotasi dimonomorfisasi per tipe, dan
        // yang dicari `codegen_function` adalah nama akhirnya.
        if bersarang { self.catat_sarang(&mangled); }
        let ret_ty = self.tipe_return_duga(&decl, &subst, &mangled, None, terpakai)?;
        self.enqueue_fn_arity(name, &decl, subst, mangled.clone(), None, terpakai);
        let hasil = self.emit_call(&mangled, &final_args, &ret_ty, None);
        // Argumen pertama dipindahkan dan callee cuma mengembalikan parameter itu: hasilnya milik
        // pemanggil sepenuhnya, jadi penugasannya tidak menyalin lagi (dulu struct berisi dict tersalin tiap kali).
        if pindah.is_some() {
            let p0 = decl.params.first().and_then(|p| super::codegen_access::pattern_simple_name_pub(&p.pattern));
            self.hasil_pindah_milik = match (&*decl.body, p0) {
                (FnBody::Block(b), Some(n)) => crate::interpreter::capture::blok_hanya_kembali(b, &n),
                _ => false,
            };
        }
        hasil
    }

    pub(crate) fn call_static_method(&mut self, self_ty_name: &str, decl: &FnDecl, args: &[Expr], span: Span) -> Result<Val, String> {
        // Pengumpul dan default seperti fungsi bebas (AGI-20261120-07).
        let args_kemas: Vec<Expr>;
        let args: &[Expr] = if decl.params.last().is_some_and(|p| p.is_variadic) && args.len() + 1 >= decl.params.len() {
            let tetap = decl.params.len() - 1;
            let mut v: Vec<Expr> = args[..tetap].to_vec();
            v.push(Expr::Array { elems: args[tetap..].to_vec(), span });
            args_kemas = v;
            &args_kemas
        } else { args };
        if args.len() > decl.params.len()
            || decl.params[args.len()..].iter().any(|p| p.default.is_none() && !p.is_variadic) {
            return Err(format!("[{}:{}] `{}::{}` butuh {} argumen, diberi {}", span.lo.0, span.hi.0, self_ty_name, decl.name, decl.params.len(), args.len()));
        }
        let terpakai = args.len();
        let mut subst = TypeSubst::new();
        self.ikat_diri(self_ty_name, &mut subst);
        // Satu lintasan, urut tulis: argumen parameter tanpa anotasi dulu diturunkan DUA kali (efek sampingnya
        // jalan dua kali) dan sebelum argumen yang bertipe (AGI-20261120-07).
        let mut final_args = Vec::with_capacity(args.len());
        for (i, (p, a)) in decl.params.iter().zip(args.iter()).enumerate() {
            let v = if matches!(p.ty, TypeExpr::Inferred) {
                let v = self.codegen_expr(a, None)?;
                subst.insert(format!("$param{}", i), v.ty.clone());
                Some(v)
            } else { None };
            let pty = self.tipe_param(p, i, &subst)?;
            let v = match v { Some(v) => v, None => self.codegen_expr(a, Some(&pty))? };
            let v = self.coerce(&v, &pty);
            let v = if self.boleh_pinjam(decl, i, a, &v.ty) { v } else { self.ambil_milik(a, v)? };
            final_args.push((pty.clone(), v));
        }
        let dasar = if terpakai == decl.params.len() { mangle_method(self_ty_name, &decl.name) }
            else { format!("{}$ar{}", mangle_method(self_ty_name, &decl.name), terpakai) };
        let mangled = if subst.is_empty() {
            dasar
        } else {
            let tys: Vec<JrgType> = final_args.iter().map(|(t, _)| t.clone()).collect();
            mangle_fn(&dasar, &tys)
        };
        let u = self.tables.unit_tipe.get(super::generik::dasar(self_ty_name)).copied().unwrap_or(0);
        self.unit_simbol.entry(mangled.clone()).or_insert(u);
        let ret_ty = self.tipe_return_duga(decl, &subst, &mangled, None, terpakai)?;
        self.enqueue_fn_arity(&decl.name, decl, subst, mangled.clone(), None, terpakai);
        self.emit_call(&mangled, &final_args, &ret_ty, None)
    }

    /// Method yang bukan method acuan atas teks/array/dict: gagal SAAT JALAN sesudah argumennya
    /// dievaluasi, dengan kalimat acuan; untuk dict kalimatnya menyebut kunci yang ada.
    fn metode_tak_ada_saat_jalan(&mut self, ns: &str, optr: &str, oty: &JrgType, method: &str,
                                 args: &[Expr], _span: Span) -> Result<Val, String> {
        for a in args { self.codegen_expr(a, None)?; }
        if ns == "dict" {
            let d = self.load_place(optr, oty);
            let vty = match oty { JrgType::Dict(v) => (**v).clone(), _ => JrgType::Any };
            let (p, n) = self.bagian_dict_mentah(&d);
            let uk = self.ukuran_pasangan(&vty);
            let calon = crate::interpreter::calon_method("dict");
            let saran = crate::diag::saran_nama_terdekat(method, calon.iter().map(|s| s.as_str()));
            let utuh = crate::interpreter::pesan_method_tak_ada("dict", method, "\u{0}", saran.as_deref());
            let (a, b) = utuh.split_once('\u{0}').expect("penanda kunci");
            let (a, b) = (self.intern_string(a), self.intern_string(b));
            let ((ap, al), (bp, bl)) = (self.split_str(&a), self.split_str(&b));
            self.ensure_extern("declare void @jrg_panic_field_dict(ptr, i64, i64, ptr, i64, ptr, i64) cold nounwind noreturn",
                               "jrg_panic_field_dict");
            self.emit(format!("call void @jrg_panic_field_dict(ptr {}, i64 {}, i64 {}, ptr {}, i64 {}, ptr {}, i64 {})",
                              p, n, uk, ap, al, bp, bl));
        } else {
            let calon = crate::interpreter::calon_method(ns);
            let saran = crate::diag::saran_nama_terdekat(method, calon.iter().map(|s| s.as_str()));
            return self.gagal_sesudah_argumen(&crate::interpreter::pesan_method_tak_ada(&oty.nama_typeof(), method, "", saran.as_deref()), &[]);
        }
        self.terminate("unreachable".to_string());
        let lanjut = self.fresh_label("sesudah_panik.");
        self.start_block(lanjut);
        Ok(Val::unit())
    }

    /// Evaluasi `args`, lalu gagal SAAT JALAN dengan `pesan` — bentuk acuan untuk method yang tidak ada.
    pub(crate) fn gagal_sesudah_argumen(&mut self, pesan: &str, args: &[Expr]) -> Result<Val, String> {
        for a in args { self.codegen_expr(a, None)?; }
        let m = self.intern_string(pesan);
        let (mp, ml) = self.split_str(&m);
        self.ensure_extern("declare void @jrg_panic(ptr, i64) cold nounwind noreturn", "jrg_panic");
        self.emit(format!("call void @jrg_panic(ptr {}, i64 {})", mp, ml));
        self.terminate("unreachable".to_string());
        let lanjut = self.fresh_label("sesudah_panik.");
        self.start_block(lanjut);
        Ok(Val::unit())
    }

    /// Kalimat acuan untuk skalar dan tuple yang tidak punya method `method`.
    fn pesan_skalar_tak_punya(oty: &JrgType, method: &str) -> Option<String> {
        let tipe = oty.nama_typeof();
        if matches!(oty, JrgType::Tuple(_)) {
            return Some(crate::interpreter::pesan_method_tak_ada("tuple", method,
                " (yang ada untuk tuple cuma indeks numerik: `t.0`, `t.1`, ...)", None));
        }
        if !matches!(tipe.as_str(), "int" | "float" | "bool" | "rune") { return None; }
        if let Some(jalan) = crate::interpreter::padanan_math(&tipe, method) {
            return Some(crate::interpreter::pesan_method_tak_ada_dgn_jalan(&tipe, method, &jalan));
        }
        let calon = crate::interpreter::calon_method_skalar(&tipe);
        if calon.contains(&method) { return None; }
        let saran = crate::diag::saran_nama_terdekat(method, calon.iter().copied());
        Some(crate::interpreter::pesan_method_tak_ada(&tipe, method, "", saran.as_deref()))
    }

    pub fn codegen_method(&mut self, obj: &Expr, method: &str, args: &[Expr], _expected: Option<&JrgType>, span: Span) -> Result<Val, String> {
        if let Some(r) = self.slot_bulat_metode(obj, method, args, _expected, span) { return r; }
        if let Some(r) = self.jumlah_arg_metode_salah(obj, method, args, _expected, span) { return r; }
        // `r.keluaran.trim()` atas nilai bertag: field-nya dibaca sebagai NILAI, seperti di
        // `codegen_index` — `self` sebuah method memang salinan, jadi tidak ada tulisan yang hilang.
        let field_bertag = matches!(obj, Expr::Field { obj: o, .. } if self.field_dibaca_nilai(o));
        // Nama yang bukan variabel (`None`, varian telanjang, `const`) dibaca sebagai nilai.
        let bukan_variabel = matches!(obj, Expr::Ident(n, _)
            if self.lookup_local(n).is_none() && !self.var_global.contains_key(&self.k(n)));
        let (optr, oty) = if field_bertag || bukan_variabel {
            // `None.m(..)` di penduga: `Option<any>` seperti di penurunan sebenarnya, bukan nilai belum-tahu.
            let none_duga = self.mode_duga && matches!(obj, Expr::Ident(n, _) if n == "None");
            let v = if none_duga {
                let en = self.instantiate_option(&JrgType::Any);
                self.build_enum_unit_variant(&en, "None")?
            } else { self.codegen_expr(obj, None)? };
            (self.spill_to_place(&v), v.ty)
        } else { self.get_place(obj)? };
        // Penerima milik `var` modul dibaca lewat penunjuk: kalau method-nya atau argumennya bisa
        // menulis `var` modul, `self` disalin dulu — dulu tulisan itu ikut terlihat dari `self`.
        let (optr, oty) = if self.akar_var_modul(obj)
            && (self.metode_menulis_modul(method) || args.iter().any(|a| self.bisa_menulis_modul(a))) {
            let v = self.fresh("pen.");
            self.emit(format!("{} = load {}, ptr {}", v, oty.llvm_ty(), optr));
            let salinan = self.salin_dalam(&Val { text: v, ty: oty.clone() });
            let slot = self.alloca_typed("pen.", &oty);
            self.emit(format!("store {} {}, ptr {}", oty.llvm_ty(), salinan.text, slot));
            (slot, oty)
        } else { (optr, oty) };
        // Pegangan `Canvas::`: method-nya milik `canvas::layan` di runtime (`codegen_kanvas`).
        if oty == self.tipe_kanvas() {
            let penerima = self.load_place(&optr, &oty);
            return self.metode_kanvas(&penerima, method, args, span);
        }
        // Channel: method-nya adalah `chan::nama` dengan penerimanya di depan.
        if let JrgType::Chan(_) = &oty {
            let mut semua = Vec::with_capacity(args.len() + 1);
            semua.push(self.lokal_sementara(optr.clone(), oty.clone(), span));
            semua.extend(args.iter().cloned());
            if let Some(r) = self.coba_builtin_chan(method, &semua, span) { return r; }
        }
        // `Atomic`/`Mutex`: sama, lewat `atomic::nama`/`mutex::nama`.
        if let JrgType::Sinkron(kunci) = &oty {
            let ns = if *kunci { "mutex" } else { "atomic" };
            if let Some(p) = crate::interpreter::pesan_jumlah_arg_metode(ns, method, args.len()) {
                return Err(crate::llvm::galat::tandai(span, p));
            }
            if method == "to_string" && args.is_empty() {
                let penerima = self.lokal_sementara(optr.clone(), oty.clone(), span);
                if let Some(r) = self.try_builtin_call("str", &[penerima], _expected, span) { return r; }
            }
            if crate::sinkron::metode_ada(ns, method) {
                let mut semua = Vec::with_capacity(args.len() + 1);
                semua.push(self.lokal_sementara(optr.clone(), oty.clone(), span));
                semua.extend(args.iter().cloned());
                return self.panggil_sinkron(&format!("{}::{}", ns, method), &semua, span);
            }
        }

        if let JrgType::Enum(ename) = &oty {
            // Method yang tidak dimiliki penurun asli `Option`/`Result`: prelude JRG (`src/opsi.jrg`).
            let tipe = if self.option_args.contains_key(ename) { Some("Option") }
                       else if self.result_args.contains_key(ename) { Some("Result") } else { None };
            if let Some(tipe) = tipe.filter(|t| !crate::interpreter::calon_method_enum(t).contains(&method)) {
                if let Some(kunci) = self.kunci_lapis(tipe, method) {
                    let param: Vec<String> = self.tables.functions.get(&kunci)
                        .map(|f| f.params.iter().skip(1).map(|p| match &p.pattern {
                            crate::parser::Pattern::Ident { name, .. } => name.clone(), _ => "_".to_string() }).collect())
                        .unwrap_or_default();
                    if param.len() != args.len() {
                        return self.gagal_sesudah_argumen(&crate::opsi::pesan_argumen(method, &param, args.len()), args);
                    }
                    // `or`/`and`/`xor` atas bukan keluarganya (`Some(1).xor(42)`): kalimat `_keluarga` prelude SAAT JALAN,
                    // sesudah argumennya — dulu ditolak saat kompilasi ("`int` sebagai `Option$any`").
                    if matches!(method, "or" | "and" | "xor") && !(tipe == "Result" && method == "xor") {
                        let t = args.first().and_then(|a| match a {
                            Expr::Literal(LitKind::Int(_), _) => Some(JrgType::int_bawaan()),
                            Expr::Literal(LitKind::Float(_), _) => Some(JrgType::F64),
                            _ => self.peek_expr_type(a),
                        });
                        let sekeluarga = |c: &Self, t: &JrgType| match t {
                            JrgType::Enum(n) => if tipe == "Option" { c.option_args.contains_key(n) } else { c.result_args.contains_key(n) },
                            JrgType::Any => true,
                            _ => false,
                        };
                        if let Some(t) = t.filter(|t| !sekeluarga(self, t)) {
                            let pesan = format!("method `{}` butuh `{}` sebagai argumen ke-1, dapat `{}`", method, tipe, t.nama_typeof());
                            self.gagal_sesudah_argumen(&pesan, args)?;
                            // Tak terjangkau: penanda bertipe tempat tujuannya, bukan `()`.
                            let ty = _expected.cloned().unwrap_or_else(|| oty.clone());
                            return Ok(Val { text: "zeroinitializer".into(), ty });
                        }
                    }
                    let mut semua = Vec::with_capacity(args.len() + 1);
                    semua.push(self.lokal_sementara(optr.clone(), oty.clone(), span));
                    semua.extend(args.iter().cloned());
                    return self.call_named_function(&kunci, &semua, _expected, span);
                }
            }
            if let Some(t) = self.option_args.get(ename).cloned() {
                return self.codegen_option_method(&optr, ename, &t, method, args, span, _expected);
            }
            if let Some((t, e)) = self.result_args.get(ename).cloned() {
                return self.codegen_result_method(&optr, ename, &t, &e, method, args, span, _expected);
            }
        }
        if oty == JrgType::Str {
            // `parse_int`/`parse_float` alias method `to_int`/`to_float`, kalimatnya pun sama (`str::to_int`).
            if args.is_empty() && matches!(method, "to_int" | "to_float" | "parse_int" | "parse_float") {
                let sv = self.load_place(&optr, &JrgType::Str);
                return if matches!(method, "to_int" | "parse_int") { self.pintu_parse_bulat(&sv, "str::to_int", span) }
                       else { self.pintu_parse_pecahan(&sv, "str::to_float", span) };
            }
            if let Some(r) = self.metode_str_berargumen(&optr, method, args, span) { return r; }
            if let Some(r) = self.try_str_method(&optr, method, span) { return r; }
        }
        // Method pada koleksi.
        if matches!(oty, JrgType::Array(_, _) | JrgType::Slice(_)) {
            if method == "len" && args.is_empty() {
                let v = self.load_place(&optr, &oty);
                return self.panjang_koleksi(&v, span);
            }
            let v = self.load_place(&optr, &oty);
            let elem = match &oty {
                JrgType::Array(e, _) | JrgType::Slice(e) => (**e).clone(),
                _ => unreachable!("sudah disaring `matches!` di atas"),
            };
            if let Some(r) = self.metode_opsi_koleksi(&v, &elem, method, args, span) { return r; }
            if method == "pop" && args.is_empty() { return self.metode_pop(&v, &elem, span); }
            // Bentuk method dialihkan ke `arr::`/`str::` yang sudah ada (satu hal di acuannya), dengan nilai
            // yang SUDAH dievaluasi: `obj` diturunkan ulang berharapan `[]string` menolak elemen bulat
            // (`[1, 2].join("-")`) dan efeknya terjadi dua kali.
            if method == "join" && args.len() == 1 {
                let tempat = self.spill_to_place(&v);
                let semua = [self.lokal_sementara(tempat, v.ty.clone(), span), args[0].clone()];
                if let Some(r) = self.coba_builtin_str("str::join", &semua, span) { return r; }
            }
            const METODE_ARR: &[&str] =
                &["push", "contains", "sum", "reverse", "sort", "min", "max"];
            if METODE_ARR.contains(&method) {
                let mut semua = Vec::with_capacity(args.len() + 1);
                let penerima = if matches!(obj, Expr::Array { elems, .. } if elems.is_empty()) {
                    obj.clone()
                } else {
                    self.lokal_sementara(optr.clone(), oty.clone(), span)
                };
                semua.push(penerima);
                semua.extend(args.iter().cloned());
                if let Some(r) = self.coba_builtin_arr(
                    &format!("arr::{}", method), &semua, span)
                {
                    return r;
                }
            }
            if let Some(r) = self.coba_hof_koleksi(&v, method, args, span) { return r; }
        }
        // `d.len()` sama dengan `dict::len(d)`, dan seterusnya untuk ketujuh nama di
        // bawah — diukur di interpreter dan VM, yang memang menjawab sama untuk …
        if matches!(oty, JrgType::Dict(_) | JrgType::DictCampur(_)) {
            const METODE_DICT: &[&str] =
                &["len", "is_empty", "has", "get", "keys", "values", "remove", "merge"];
            if METODE_DICT.contains(&method) {
                let mut semua = Vec::with_capacity(args.len() + 1);
                semua.push(self.lokal_sementara(optr.clone(), oty.clone(), span));
                semua.extend(args.iter().cloned());
                if let Some(r) = self.coba_builtin_dict(
                    &format!("dict::{}", method), &semua, None, span)
                {
                    return r;
                }
            }
        }

        if oty == JrgType::Str && matches!(method, "sub" | "substring" | "slice") && matches!(args.len(), 1 | 2) {
            let v = self.load_place(&optr, &oty);
            return self.potong_string(&v, &Some(Box::new(args[0].clone())), &args.get(1).map(|e| Box::new(e.clone())));
        }
        let self_ty_name = match &oty {
            JrgType::Struct(n) | JrgType::Enum(n) => n.clone(),
            _ => {
                // Method yang ADA di mesin acuan untuk tipe ini disebut celah backend, bukan dituduh
                // tidak ada; nama tipenya nama bahasa (`array`), bukan `[3]i64`.
                let ns = match &oty {
                    JrgType::Array(_, _) | JrgType::Slice(_) => Some("arr"),
                    JrgType::Str => Some("str"),
                    JrgType::Dict(_) | JrgType::DictCampur(_) => Some("dict"),
                    _ => None,
                };
                let ada = ns.map_or(false, |n| crate::vm::ada_builtin(&format!("{}::{}", n, method)));
                // Nama `str::` yang penurunnya cuma ada di pintu namespace: satu badan, dua pintu.
                const STR_LEWAT_NAMESPACE: &[&str] = &["capitalize", "title", "snake_case", "camel_case",
                    "swap_case", "trim_start", "trim_end", "is_alpha", "is_alphanumeric", "is_lower",
                    "is_upper", "is_numeric", "words", "bytes", "byte_len"];
                let lewat = (oty == JrgType::Str && STR_LEWAT_NAMESPACE.contains(&method))
                    || (ns == Some("arr") && ["product", "concat", "drop", "get", "get_or", "skip", "swap", "take"].contains(&method))
                    || (oty == JrgType::Str && ["format", "to_string"].contains(&method))
                    || (ns == Some("dict") && method == "get_or");
                if let (true, Some(n)) = (lewat, ns) {
                    let mut semua = Vec::with_capacity(args.len() + 1);
                    // Literal teks diserahkan APA ADANYA: `"{} {}".format(..)` diurai saat kompilasi.
                    semua.push(match obj {
                        Expr::Literal(LitKind::Str(_) | LitKind::RawStr(_), _) => obj.clone(),
                        _ => self.lokal_sementara(optr.clone(), oty.clone(), span),
                    });
                    semua.extend(args.iter().cloned());
                    if let Some(r) = self.try_builtin_call(&format!("{}::{}", n, method), &semua, _expected, span) { return r; }
                }
                // `.to_string()` atas array dan dict: tampilannya, sama dengan `str(x)`.
                if method == "to_string" && args.is_empty() && matches!(ns, Some("arr") | Some("dict")) {
                    let penerima = self.lokal_sementara(optr.clone(), oty.clone(), span);
                    if let Some(r) = self.try_builtin_call("str", &[penerima], _expected, span) { return r; }
                }
                // Lapis ketiga melayani bentuk method juga; penerimanya SUDAH dievaluasi, jadi
                // ia diserahkan lewat lokal bernama mustahil, bukan dievaluasi sekali lagi.
                if ns == Some("arr") && method == "flat_map" && args.len() != 1 {
                    return self.gagal_sesudah_argumen(&crate::interpreter::pesan_hof_method_argumen(method, args.len()), args);
                }
                if ns == Some("arr") && method == "flat_map" && args.len() == 1 {
                    let penerima = self.lokal_sementara(optr.clone(), oty.clone(), span);
                    let jalur = Expr::PathExpr { segments: vec!["arr".to_string(), "flat_map".to_string()], span };
                    let panggil = Expr::Call { func: Box::new(jalur), args: vec![penerima, args[0].clone()], span };
                    return self.codegen_expr(&panggil, _expected);
                }
                // Urutan argumen bentuk method ini beda dengan namespace-nya (`interpreter::value::maks_arg_metode`).
                let kunci_metode = (ns == Some("arr") && ["fill", "starts_with", "ends_with"].contains(&method))
                    .then(|| self.unit_lapis.map(|u| super::modul::kunci(u, &format!("arr_metode__{}", method))))
                    .flatten().filter(|k| self.tables.functions.contains_key(k));
                if let Some(kunci) = kunci_metode.or_else(|| ns.filter(|_| ada).and_then(|n| self.kunci_lapis_menurut(n, method, Some(&oty)))) {
                    let mut semua = Vec::with_capacity(args.len() + 1);
                    semua.push(self.lokal_sementara(optr.clone(), oty.clone(), span));
                    semua.extend(args.iter().cloned());
                    return self.call_named_function(&kunci, &semua, _expected, span);
                }
                // Nilai bertag (handle `py::`, kanvas titipan, …): method-nya dicari saat jalan di `jrgc`.
                if oty == JrgType::Any {
                    let v = self.load_place(&optr, &oty);
                    return self.metode_keluarga_bertag(&v, method, args, span, |cg| {
                        if let Some(r) = cg.metode_bawaan_bertag(&v, method, args, span) { return r; }
                        if cg.ada_metode_program(method, args.len()) {
                            return cg.panggil_metode_dinamis(&v, method, args);
                        }
                        cg.metode_titipan(&v, method, args, span)
                    });
                }
                // Method sah menurut acuan yang belum punya pintu method di sini: lewat bentuk namespace.
                let metode_sah = ns.map_or(false, |n| crate::interpreter::calon_method(n).iter().any(|c| c == method));
                if let (true, true, Some(n)) = (metode_sah, ada, ns) {
                    let mut semua = Vec::with_capacity(args.len() + 1);
                    semua.push(self.lokal_sementara(optr.clone(), oty.clone(), span));
                    semua.extend(args.iter().cloned());
                    if let Some(r) = self.try_builtin_call(&format!("{}::{}", n, method), &semua, _expected, span) { return r; }
                }
                if let (false, Some(n)) = (metode_sah, ns) {
                    return self.metode_tak_ada_saat_jalan(n, &optr, &oty, method, args, span);
                }
                // Method skalar: `math::` yang sama dengan acuan, `to_string` lewat `str(x)`.
                let tipe = oty.nama_typeof();
                if matches!(tipe.as_str(), "int" | "float") && crate::interpreter::metode_skalar_math(&tipe, method) {
                    if let Some(p) = crate::interpreter::pesan_arg_metode_skalar(&tipe, method, args.len()) {
                        return self.gagal_sesudah_argumen(&p, args);
                    }
                    let mut semua = vec![self.lokal_sementara(optr.clone(), oty.clone(), span)];
                    semua.extend(args.iter().cloned());
                    let jalur = Expr::PathExpr { segments: vec!["math".to_string(), method.to_string()], span };
                    return self.codegen_expr(&Expr::Call { func: Box::new(jalur), args: semua, span }, _expected);
                }
                if method == "to_string" && args.is_empty() && matches!(tipe.as_str(), "int" | "float" | "bool" | "rune") {
                    let penerima = self.lokal_sementara(optr.clone(), oty.clone(), span);
                    if let Some(r) = self.try_builtin_call("str", &[penerima], _expected, span) { return r; }
                }
                let pesan = if ada {
                    format!("method `.{}` untuk `{}` ada di pustaka standar, tapi backend `--emit-llvm` \
                             belum mendukungnya\nbantuan: jalankan tanpa `--emit-llvm` (interpreter) \
                             atau dengan `--vm`", method, oty.nama_typeof())
                } else if let Some(p) = Self::pesan_skalar_tak_punya(&oty, method) {
                    return self.gagal_sesudah_argumen(&p, args);
                } else {
                    format!("tipe `{}` tidak punya method `{}`", oty.nama_typeof(), method)
                };
                return Err(crate::llvm::galat::tandai(span, pesan));
            }
        };
        let Some(decl) = self.tables.find_method(&self_ty_name, method).cloned() else {
            if let Some(p) = self.pesan_tak_punya(&oty, method) { return self.gagal_sesudah_argumen(&p, args); }
            return Err(format!("[{}:{}] `{}` tidak punya method `{}`", span.lo.0, span.hi.0, self_ty_name, method));
        };
        let takes_self = decl.params.first().map(|p| pattern_simple_name_pub(&p.pattern).as_deref() == Some("self")).unwrap_or(false);
        if !takes_self {
            return Err(format!("[{}:{}] `{}` bukan instance method (tidak punya parameter `self`)", span.lo.0, span.hi.0, method));
        }
        self.call_method_impl(&self_ty_name, &decl, &optr, &oty, args, span)
    }

    /// Pembungkus publik supaya `val_to_str` bisa memanggil hook tampilan
    /// lewat jalur pemanggilan metode yang SAMA — termasuk penyimpulan tipe
    /// parameter dan monomorfisasinya.
    pub(crate) fn call_method_impl_pub(&mut self, self_ty_name: &str, decl: &FnDecl, self_ptr: &str, self_ty: &JrgType, args: &[Expr], span: Span) -> Result<Val, String> {
        self.call_method_impl(self_ty_name, decl, self_ptr, self_ty, args, span)
    }

    pub(crate) fn call_method_impl(&mut self, self_ty_name: &str, decl: &FnDecl, self_ptr: &str, self_ty: &JrgType, args: &[Expr], span: Span) -> Result<Val, String> {
        self.call_method_impl_dgn(self_ty_name, decl, self_ptr, self_ty, args, false, span)
    }

    /// `milik`: penerimanya DIPINDAHKAN (`x = x.m(..)`), jadi method berjalan langsung di atas
    /// tempat `x` tanpa menyalinnya.
    pub(crate) fn call_method_impl_dgn(&mut self, self_ty_name: &str, decl: &FnDecl, self_ptr: &str, self_ty: &JrgType, args: &[Expr], milik: bool, span: Span) -> Result<Val, String> {
        let rest_params = &decl.params[1..];
        // Parameter pengumpul dikemas seperti `call_named_function`: `h.jumlah([10, 20])` dulu menyerahkan
        // larik itu sendiri sebagai `xs` (`len(xs)` 2, bukan 1) — AGI-20261120-22.
        let args_kemas: Vec<Expr>;
        let args: &[Expr] = if rest_params.last().is_some_and(|p| p.is_variadic) && args.len() + 1 >= rest_params.len() {
            let tetap = rest_params.len() - 1;
            let mut v: Vec<Expr> = args[..tetap].to_vec();
            v.push(Expr::Array { elems: args[tetap..].to_vec(), span });
            args_kemas = v;
            &args_kemas
        } else { args };
        // Parameter yang dihilangkan boleh, asal semuanya punya default (AGI-20261120-07/22), seperti fungsi bebas.
        if args.len() > rest_params.len()
            || rest_params[args.len()..].iter().any(|p| p.default.is_none() && !p.is_variadic) {
            return Err(format!("[{}:{}] method `{}.{}` butuh {} argumen, diberi {}", span.lo.0, span.hi.0, self_ty_name, decl.name, rest_params.len(), args.len()));
        }
        let terpakai = args.len() + 1;
        // Parameter method tanpa anotasi disimpulkan dari argumennya, sama seperti
        // fungsi bebas.
        let mut subst = TypeSubst::new();
        self.ikat_generik_penerima(self_ty_name, &decl.name, &mut subst);
        // Nilai yang sudah diturunkan di sini DIPAKAI LAGI di bawah: menurunkannya dua kali
        // menjalankan efek samping argumennya dua kali.
        let mut siap: Vec<Option<Val>> = vec![None; args.len()];
        for (i, (p, a)) in rest_params.iter().zip(args.iter()).enumerate() {
            if matches!(p.ty, TypeExpr::Inferred) {
                // Closure tanpa anotasi: tipe parameternya dari cara badan METHOD memakainya.
                let dari_badan = match a {
                    Expr::Closure { params, .. } if params.iter().any(|q| matches!(q.ty, TypeExpr::Inferred)) => {
                        let mut di_sini = super::infer::Lokal::new();
                        for lapis in &self.locals {
                            for (n, (_, t)) in lapis { di_sini.insert(n.clone(), t.clone()); }
                        }
                        let generik = self.cur_fn_generics.clone();
                        let mut tipe: Vec<Option<JrgType>> = vec![Some(self_ty.clone())];
                        for (j, b) in args.iter().enumerate() {
                            tipe.push(if j == i { None } else { self.tipe_ekspresi(b, &di_sini, &generik, "") });
                        }
                        let simbol = mangle_method(self_ty_name, &decl.name);
                        let u = self.tables.unit_tipe.get(super::generik::dasar(self_ty_name)).copied().unwrap_or(0);
                        self.unit_simbol.entry(simbol.clone()).or_insert(u);
                        self.tipe_param_fn_dari_badan(&simbol, decl, &tipe, i + 1, params.len(), 0)
                    }
                    _ => None,
                };
                let v = match (a, dari_badan) {
                    (Expr::Closure { params, body, is_move, span: sc, .. }, Some(ts)) =>
                        self.closure_dgn_params(params, body, &ts, *is_move, *sc)?,
                    _ => self.codegen_expr(a, None)?,
                };
                // `i + 1`, BUKAN `i`: `rest_params` sudah memotong `self`, sementara
                // `codegen_function` menelusuri `decl.params` yang lengkap.
                subst.insert(format!("$param{}", i + 1), v.ty.clone());
                siap[i] = Some(v);
            } else {
                // Urut tulis, seperti `call_named_function` (AGI-20261120-07).
                let pty = self.tipe_param(p, i + 1, &subst)?;
                siap[i] = Some(self.codegen_expr(a, Some(&pty))?);
            }
        }
        let mut final_args = Vec::new();
        for (i, (p, a)) in rest_params.iter().zip(args.iter()).enumerate() {
            let pty = self.tipe_param(p, i + 1, &subst)?;
            let v = match siap[i].take() {
                Some(v) => v,
                None => self.codegen_expr(a, Some(&pty))?,
            };
            let v = self.coerce(&v, &pty);
            let v = if self.boleh_pinjam(decl, i + 1, a, &v.ty) { v } else { self.ambil_milik(a, v)? };
            final_args.push((pty.clone(), v));
        }
        self.milik_berikutnya = milik;
        self.pancarkan_panggilan_metode_ar(self_ty_name, decl, self_ptr, self_ty, final_args, subst, terpakai)
    }

    /// Ekor bersama tiap pemanggilan metode: mangling, antrean monomorfisasi, dan
    /// pemancarannya.
    pub(crate) fn pancarkan_panggilan_metode(
        &mut self,
        self_ty_name: &str,
        decl: &FnDecl,
        self_ptr: &str,
        self_ty: &JrgType,
        final_args: Vec<(JrgType, Val)>,
        subst: TypeSubst,
    ) -> Result<Val, String> {
        self.pancarkan_panggilan_metode_ar(self_ty_name, decl, self_ptr, self_ty, final_args, subst, decl.params.len())
    }

    /// Seperti `pancarkan_panggilan_metode`, dengan `arity` parameter terisi (termasuk `self`); sisanya default.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn pancarkan_panggilan_metode_ar(
        &mut self,
        self_ty_name: &str,
        decl: &FnDecl,
        self_ptr: &str,
        self_ty: &JrgType,
        final_args: Vec<(JrgType, Val)>,
        mut subst: TypeSubst,
        arity: usize,
    ) -> Result<Val, String> {
        self.ikat_generik_penerima(self_ty_name, &decl.name, &mut subst);
        // Nama termangling ikut membawa tipe argumen kalau ada yang
        // disimpulkan — tanpa itu dua pemanggilan dengan tipe berbeda akan
        // memakai satu badan fungsi yang sama dan salah satunya salah.
        let milik = std::mem::take(&mut self.milik_berikutnya);
        let dasar = if arity == decl.params.len() { mangle_method(self_ty_name, &decl.name) }
            else { format!("{}$ar{}", mangle_method(self_ty_name, &decl.name), arity) };
        let mangled = if subst.is_empty() {
            dasar
        } else {
            let tys: Vec<JrgType> = final_args.iter().map(|(t, _)| t.clone()).collect();
            mangle_fn(&dasar, &tys)
        };
        // Method induk atas penerima turunan yang menimpanya (UFCS `Induk::m(anak)`): salinan per tipe penerima.
        let mangled = match self_ty {
            JrgType::Struct(n) if n != self_ty_name && super::generik::dasar(n) != super::generik::dasar(self_ty_name) =>
                format!("{}$pada{}", mangled, self_ty.mangle_frag()),
            _ => mangled,
        };
        // Varian ber-`self` MILIK punya simbolnya sendiri: badannya tidak menyalin penerima.
        let mangled = if milik { format!("{}{}", mangled, super::codegen_tumbuh::AKHIRAN_MILIK) } else { mangled };
        let u = self.tables.unit_tipe.get(super::generik::dasar(self_ty_name)).copied().unwrap_or(0);
        self.unit_simbol.entry(mangled.clone()).or_insert(u);
        let ret_ty = self.tipe_return_duga(decl, &subst, &mangled, Some(self_ty), arity)?;
        self.enqueue_fn_arity(&decl.name, decl, subst, mangled.clone(), Some(self_ty.clone()), arity);
        self.emit_call(&mangled, &final_args, &ret_ty, Some(self_ptr.to_string()))
    }

    /// Panggil metode operator dengan operand yang sudah diturunkan.
    pub(crate) fn panggil_operator(
        &mut self,
        tipe: &str,
        decl: &FnDecl,
        self_ptr: &str,
        self_ty: &JrgType,
        arg: Option<Val>,
        span: Span,
    ) -> Result<Val, String> {
        let rest = &decl.params[1..];
        let mut subst = TypeSubst::new();
        self.ikat_generik_penerima(tipe, &decl.name, &mut subst);
        let mut final_args = Vec::new();
        if let Some(v) = arg {
            if rest.len() != 1 {
                return Err(format!(
                    "[{}:{}] {}",
                    span.lo.0, span.hi.0,
                    crate::interpreter::operator::pesan_arity(tipe, &decl.name, decl.params.len())
                ));
            }
            if matches!(rest[0].ty, TypeExpr::Inferred) {
                subst.insert("$param1".to_string(), v.ty.clone());
            }
            let pty = self.tipe_param(&rest[0], 1, &subst)?;
            let v = self.coerce(&v, &pty);
            final_args.push((pty, v));
        } else if !rest.is_empty() {
            return Err(format!(
                "[{}:{}] {}",
                span.lo.0, span.hi.0,
                crate::interpreter::operator::pesan_arity_unary(tipe, &decl.name, decl.params.len())
            ));
        }
        self.pancarkan_panggilan_metode(tipe, decl, self_ptr, self_ty, final_args, subst)
    }

    pub(crate) fn emit_call(&mut self, mangled: &str, args: &[(JrgType, Val)], ret_ty: &JrgType, self_ptr: Option<String>) -> Result<Val, String> {
        let mut argstr = Vec::new();
        if let Some(sp) = self_ptr { argstr.push(format!("ptr {}", sp)); }
        for (t, v) in args {
            if *t == JrgType::Unit { continue; }
            argstr.push(format!("{} {}", t.llvm_ty(), v.text));
        }
        let qname = llvm_quoted_ident(mangled);
        if *ret_ty == JrgType::Unit {
            self.emit(format!("call void @{}({})", qname, argstr.join(", ")));
            // Instans yang tidak pernah kembali: sisa blok pemanggil tidak tercapai (dan tidak diturunkan).
            if self.fn_tak_kembali.contains(mangled) { self.terminate("unreachable".to_string()); }
            Ok(Val::unit())
        } else {
            let r = self.fresh("call.");
            self.emit(format!("{} = call {} @{}({})", r, ret_ty.llvm_ty(), qname, argstr.join(", ")));
            Ok(Val { text: r, ty: ret_ty.clone() })
        }
    }

}
