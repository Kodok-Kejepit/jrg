// src/llvm/codegen_korutin.rs — konkurensi backend LLVM: `spawn`, channel, `select` di atas
// korutin satu utas (`korutin.c`).

use crate::lexer::Span;
use crate::parser::*;

use super::codegen::{Codegen, Val};
use super::types::*;

impl Codegen {
    /// Channel baru ber-elemen `ety`, kapasitas dari `cap` (tanpa `cap`: 0, serah-terima langsung).
    fn chan_baru(&mut self, ety: JrgType, cap: Option<&Expr>) -> Result<Val, String> {
        let cap_v = match cap {
            Some(e) => {
                let v = self.codegen_expr(e, Some(&JrgType::I64))?;
                // Kapasitas bukan bilangan bulat gagal SAAT JALAN dengan kalimat acuan (`kapasitas_chan`), bukan saat kompilasi.
                if !v.ty.is_int() && v.ty != JrgType::Any {
                    self.panik_statis(&crate::interpreter::pesan_kapasitas_chan(None, &v.ty.nama_typeof()));
                    Val { text: "0".into(), ty: JrgType::I64 }
                } else { self.coerce_longgar(&v, &JrgType::I64) }
            }
            None => Val { text: "0".into(), ty: JrgType::I64 },
        };
        self.ensure_extern("declare ptr @jrg_chan_new(i64, i64)", "jrg_chan_new");
        let r = self.fresh("chan.");
        self.emit(format!("{} = call ptr @jrg_chan_new(i64 {}, i64 {})", r, cap_v.text, self.types.sizeof(&ety)));
        Ok(Val { text: r, ty: JrgType::Chan(Box::new(ety)) })
    }

    /// `make_chan(T, cap?)`.
    pub fn codegen_make_chan(&mut self, ty: &TypeExpr, cap: &Option<Box<Expr>>, _span: Span) -> Result<Val, String> {
        let ety = self.resolve_type_pub(ty)?;
        self.chan_baru(ety, cap.as_deref())
    }

    /// `Chan::new(cap?)` / `chan::make(cap?)`: channel tanpa tipe elemen, isinya nilai bertag.
    pub(crate) fn chan_bertag(&mut self, args: &[Expr]) -> Result<Val, String> {
        self.chan_baru(JrgType::Any, args.first())
    }

    fn chan_dari(&mut self, chan: &Expr, apa: &str, span: Span) -> Result<(Val, JrgType), String> {
        let cv = self.codegen_expr(chan, None)?;
        match &cv.ty {
            JrgType::Chan(e) => { let e = (**e).clone(); Ok((cv, e)) }
            other => Err(super::galat::tandai(span, format!("{} butuh channel, dapat `{}`", apa, other.nama_typeof()))),
        }
    }

    fn kirim_ke(&mut self, cv: &Val, ety: &JrgType, val: &Expr) -> Result<String, String> {
        let vv = self.codegen_expr(val, Some(ety))?;
        let vv = self.ambil_milik(val, vv)?;
        let vv = self.coerce(&vv, ety);
        if vv.ty != *ety {
            return Err(format!("nilai bertipe `{}` tidak bisa dikirim ke `{}`", vv.ty.display_name(), cv.ty.display_name()));
        }
        Ok(self.spill_to_place(&vv))
    }

    /// `c <- v`.
    pub fn codegen_send(&mut self, chan: &Expr, val: &Expr, span: Span) -> Result<Val, String> {
        let (cv, ety) = self.chan_dari(chan, "`<-` (kirim)", span)?;
        let vp = self.kirim_ke(&cv, &ety, val)?;
        self.ensure_extern("declare void @jrg_chan_send(ptr, ptr, i64)", "jrg_chan_send");
        self.emit(format!("call void @jrg_chan_send(ptr {}, ptr {}, i64 {})", cv.text, vp, self.types.sizeof(&ety)));
        Ok(Val::unit())
    }

    /// `<-c`.
    pub fn codegen_recv(&mut self, chan: &Expr, span: Span) -> Result<Val, String> {
        let (cv, ety) = self.chan_dari(chan, "`<-` (terima)", span)?;
        // Channel yang tidak pernah dikirimi (`Chan(!)`): yang diterima bertipe bebas — bertag, `nil` saat ditutup
        // (dulu `return <-ch` di closure ditolak saat kompilasi, AGI-20261120-24).
        if ety == JrgType::Never {
            self.ensure_extern("declare void @jrg_chan_recv(ptr, ptr, i64)", "jrg_chan_recv");
            let slot = self.alloca_typed("recv.", &JrgType::Any);
            self.emit(format!("store %JrgAny zeroinitializer, ptr {}", slot));
            self.emit(format!("call void @jrg_chan_recv(ptr {}, ptr {}, i64 0)", cv.text, slot));
            return Ok(self.load_place(&slot, &JrgType::Any));
        }
        let slot = self.alloca_typed("recv.", &ety);
        self.ensure_extern("declare void @jrg_chan_recv(ptr, ptr, i64)", "jrg_chan_recv");
        self.emit(format!("call void @jrg_chan_recv(ptr {}, ptr {}, i64 {})", cv.text, slot, self.types.sizeof(&ety)));
        Ok(self.load_place(&slot, &ety))
    }

    /// `spawn { .. }`: badannya jadi closure `move` tanpa hasil, lalu diserahkan ke penjadwal.
    pub fn codegen_spawn(&mut self, s: &SpawnStmt) -> Result<(), String> {
        // `spawn |i, ch| { .. }`: daftar tangkapan yang ditulis — tiap namanya harus sudah ada di sini.
        for p in s.params.iter().flatten() {
            let nama = super::codegen_access::pattern_simple_name_pub(&p.pattern).unwrap_or_default();
            if self.lookup_local(&nama).is_none() {
                return Err(super::galat::tandai(p.span, crate::interpreter::pesan_spawn_tangkap_tak_ada(&nama)));
            }
        }
        let mut badan = s.body.clone();
        // Ekor blok dibuang: goroutine tidak punya hasil.
        if let Some(ekor) = badan.tail.take() { badan.stmts.push(Stmt::Expr(ekor)); }
        self.spawn_berikut = true;
        let f = self.closure_tanpa_hasil(&Expr::Block(badan), s.span);
        self.spawn_berikut = false;
        let f = f?;
        let kode = self.fresh("spk.");
        self.emit(format!("{} = extractvalue %JrgFn {}, 0", kode, f.text));
        let env = self.fresh("spe.");
        self.emit(format!("{} = extractvalue %JrgFn {}, 1", env, f.text));
        self.ensure_extern("declare void @jrg_ko_spawn(ptr, ptr)", "jrg_ko_spawn");
        self.emit(format!("call void @jrg_ko_spawn(ptr {}, ptr {})", kode, env));
        Ok(())
    }

    /// `Future::new(f, args..)` / `Task::spawn(f, args..)`: `f(args..)` jalan sebagai goroutine
    /// dan hasilnya menunggu di channel sekali-serah.
    pub(crate) fn masa_baru(&mut self, args: &[Expr], tugas: bool, span: Span) -> Result<Val, String> {
        self.masa_baru_dgn(args, tugas, true, span)
    }

    /// `salin`: tangkapan closure-nya disalin, seperti `Future::new`; `tangkap` menjalankannya di tempat, jadi tidak.
    fn masa_baru_dgn(&mut self, args: &[Expr], tugas: bool, salin: bool, span: Span) -> Result<Val, String> {
        let nama = if tugas { "Task::spawn" } else { "Future::new" };
        let Some((f, sisa)) = args.split_first() else {
            return Err(super::galat::tandai(span, format!("`{}` butuh fungsi yang dijalankan", nama)));
        };
        let panggil = Expr::Call { func: Box::new(f.clone()), args: sisa.to_vec(), span };
        let clo = self.closure_dgn_params(&[], &panggil, &[], salin, span)?;
        let JrgType::Fn(_, ret) = clo.ty.clone() else { return Err("closure tugas bukan fungsi".to_string()); };
        let ret = *ret;
        let kode = self.fresh("msk.");
        self.emit(format!("{} = extractvalue %JrgFn {}, 0", kode, clo.text));
        let env = self.fresh("mse.");
        self.emit(format!("{} = extractvalue %JrgFn {}, 1", env, clo.text));
        // Pembungkus per tugas: panggil closure-nya, kirim hasilnya ke channel milik tugas itu.
        self.penerima_lapis += 1;
        let bungkus = format!("masa.{}", self.penerima_lapis);
        let kosong = ret == JrgType::Unit || ret == JrgType::Never;
        let lty = ret.llvm_ty();
        let badan = if kosong {
            "  call void %k(ptr %e)\n  call void @jrg_chan_send(ptr %c, ptr %p, i64 0)\n".to_string()
        } else {
            format!("  %r = call {t} %k(ptr %e)\n  %s = alloca {t}\n  store {t} %r, ptr %s\n  \
                     call void @jrg_chan_send(ptr %c, ptr %s, i64 {n})\n", t = lty, n = self.types.sizeof(&ret))
        };
        self.ensure_extern("declare void @jrg_chan_send(ptr, ptr, i64)", "jrg_chan_send");
        self.tambah_definisi(format!(
            "define internal void @{b}(ptr %p) nounwind {{\nentry:\n  %e = load ptr, ptr %p\n  \
             %pk = getelementptr ptr, ptr %p, i64 1\n  %c = load ptr, ptr %pk\n  \
             %pf = getelementptr ptr, ptr %p, i64 2\n  %k = load ptr, ptr %pf\n{badan}  ret void\n}}\n",
            b = bungkus, badan = badan));
        self.ensure_extern("declare ptr @jrg_masa_baru(ptr, ptr, ptr, i64, i32)", "jrg_masa_baru");
        let r = self.fresh("masa.");
        self.emit(format!("{} = call ptr @jrg_masa_baru(ptr @{}, ptr {}, ptr {}, i64 {}, i32 {})",
            r, bungkus, env, kode, self.types.sizeof(&ret), tugas as i32));
        Ok(Val { text: r, ty: JrgType::Masa(Box::new(ret), tugas) })
    }

    /// `tangkap(f)`: `f` dijalankan sebagai tugas (seperti `Future::new`), dan hasilnya diambil tanpa melempar galatnya —
    /// gagal = `Err(Galat)` yang diisi runtime (`jrg_tangkap_rekam`: kalimat dalam bahasa pesan, lokasi dari blok situs).
    pub(crate) fn tangkap(&mut self, f: &Expr, span: Span) -> Result<Val, String> {
        // Closure literal dipakai apa adanya; yang lain dihitung sekali dulu, seperti di dua mesin acuan.
        let fexpr = match f {
            Expr::Closure { params, .. } if !params.is_empty() => {
                self.panik_statis(&crate::interpreter::tangkap::pesan_butuh_argumen(params.len()));
                return Ok(Val { text: "undef".into(), ty: JrgType::Unit });
            }
            Expr::Closure { .. } => f.clone(),
            _ => {
                let v = self.codegen_expr(f, None)?;
                let pesan = match &v.ty {
                    JrgType::Fn(p, _) if !p.is_empty() => Some(crate::interpreter::tangkap::pesan_butuh_argumen(p.len())),
                    JrgType::Fn(..) => None,
                    t => Some(crate::interpreter::tangkap::pesan_bukan_fungsi(&t.nama_typeof())),
                };
                if let Some(p) = pesan {
                    self.panik_statis(&p);
                    return Ok(Val { text: "undef".into(), ty: JrgType::Unit });
                }
                let tempat = self.spill_to_place(&v);
                self.lokal_sementara(tempat, v.ty.clone(), span)
            }
        };
        // Badannya bertindak atas nama pemanggil (kunci yang dipegang, `ptr::update`) — AGI-20261119-13.
        self.ensure_extern("declare void @jrg_ko_wakil_berikut()", "jrg_ko_wakil_berikut");
        self.emit("call void @jrg_ko_wakil_berikut()".to_string());
        let m = self.masa_baru_dgn(std::slice::from_ref(&fexpr), false, false, span)?;
        let JrgType::Masa(t, _) = m.ty.clone() else { return Err("tangkap: bukan tugas".to_string()) };
        let t = *t;
        let galat = self.daftar_galat();
        let slot = self.alloca_typed("tkh.", &t);
        if t != JrgType::Unit { self.emit(format!("store {} zeroinitializer, ptr {}", t.llvm_ty(), slot)); }
        let gslot = self.alloca_typed("tkg.", &galat);
        self.emit(format!("store {} zeroinitializer, ptr {}", galat.llvm_ty(), gslot));
        self.ensure_extern("declare i32 @jrg_tangkap_ambil(ptr, ptr, ptr)", "jrg_tangkap_ambil");
        let rc = self.fresh("tkr.");
        self.emit(format!("{} = call i32 @jrg_tangkap_ambil(ptr {}, ptr {}, ptr {})", rc, m.text, slot, gslot));
        let ok = self.fresh("tko.");
        self.emit(format!("{} = icmp ne i32 {}, 0", ok, rc));
        let harap = JrgType::Enum(self.instantiate_result(&t, &galat));
        let isi = self.lokal_sementara(slot, t.clone(), span);
        let gal = self.lokal_sementara(gslot, galat.clone(), span);
        let v_ok = self.construct_option_result("Ok", &[isi], Some(&harap), span)?;
        let v_err = self.construct_option_result("Err", &[gal], Some(&harap), span)?;
        let p = self.fresh("tkp.");
        self.emit(format!("{} = select i1 {}, {} {}, {} {}", p, ok, harap.llvm_ty(), v_ok.text, harap.llvm_ty(), v_err.text));
        Ok(Val { text: p, ty: harap })
    }

    /// Label rekaman `Galat`: `Galat` polos, kecuali program mendeklarasikan struct bernama sama.
    pub(crate) fn nama_galat(&self) -> String {
        let n = crate::interpreter::tangkap::NAMA;
        if self.tables.structs.contains_key(n) { format!("{}{}0", n, crate::ruang_tipe::PENANDA) } else { n.to_string() }
    }

    /// Tata letak rekaman `tangkap` (field urut abjad), didaftarkan sekali; `struct Galat` milik program tidak
    /// dipakai (AGI-20261120-16), labelnya `nama_galat`.
    pub(crate) fn daftar_galat(&mut self) -> JrgType {
        let nama = self.nama_galat();
        if self.types.structs.contains_key(&nama) { return JrgType::Struct(nama); }
        self.types.register_struct(super::types::StructLayout { name: nama.clone(), fields: vec![
            ("baris".to_string(), JrgType::I64), ("berkas".to_string(), JrgType::Str),
            ("kolom".to_string(), JrgType::I64), ("pesan".to_string(), JrgType::Str)] });
        JrgType::Struct(nama)
    }

    fn masa_dari(&mut self, e: &Expr, nama: &str, span: Span) -> Result<(Val, JrgType), String> {
        let v = self.codegen_expr(e, None)?;
        match &v.ty {
            JrgType::Masa(t, _) => { let t = (**t).clone(); Ok((v, t)) }
            other => Err(super::galat::tandai(span, format!(
                "{}: harus `Future`/`Task`, dapat `{}`", nama, other.nama_typeof()))),
        }
    }

    /// `future::`/`task::` atas sebuah Future/Task; `None` kalau `nama` bukan salah satunya.
    pub(crate) fn coba_builtin_masa(&mut self, nama: &str, args: &[Expr], span: Span) -> Option<Result<Val, String>> {
        // Cuma nama yang ada di acuan (`task::await`, `future::join` tidak) — dulu dua awalan untuk semua (#760).
        if !crate::vm::ada_builtin(nama) { return None; }
        let item = nama.strip_prefix("future::").or_else(|| nama.strip_prefix("task::"))?;
        let aritas = match item { "await" | "join" | "is_done" | "try_get" | "all" | "race" => 1, "timeout" => 2, _ => return None };
        if args.len() != aritas { return None; }
        Some((|| {
            let teks = self.intern_string(nama);
            let (np, nl) = self.split_str(&teks);
            if item == "all" || item == "race" {
                return self.masa_banyak(&args[0], item == "race", nama, &np, &nl, span);
            }
            let (m, t) = self.masa_dari(&args[0], nama, span)?;
            let slot = self.alloca_typed("msh.", &t);
            if t != JrgType::Unit { self.emit(format!("store {} zeroinitializer, ptr {}", t.llvm_ty(), slot)); }
            match item {
                "await" | "join" => {
                    self.ensure_extern("declare void @jrg_masa_ambil(ptr, ptr, ptr, i64)", "jrg_masa_ambil");
                    self.emit(format!("call void @jrg_masa_ambil(ptr {}, ptr {}, ptr {}, i64 {})", m.text, slot, np, nl));
                    Ok(self.load_place(&slot, &t))
                }
                "is_done" => {
                    self.ensure_extern("declare i32 @jrg_masa_selesai(ptr)", "jrg_masa_selesai");
                    let r = self.fresh("msd.");
                    self.emit(format!("{} = call i32 @jrg_masa_selesai(ptr {})", r, m.text));
                    let b = self.fresh("msdb.");
                    self.emit(format!("{} = icmp ne i32 {}, 0", b, r));
                    Ok(self.from_i1(&b))
                }
                _ => {
                    // `try_get` (tanpa menunggu) dan `timeout(f, ms)`: `Some(hasil)` atau `None`.
                    let mikro = if item == "timeout" {
                        let ms = self.codegen_expr(&args[1], None)?;
                        if !ms.ty.is_int() && ms.ty != JrgType::Any {
                            self.panik_statis(&crate::interpreter::tugas::pesan_timeout_ms(nama, &ms.ty.nama_typeof()));
                            return Ok(Val { text: "undef".into(), ty: JrgType::Enum(self.instantiate_option(&t)) });
                        }
                        let ms = self.bulat_arg(&ms, "future::timeout", span)?;
                        let u = self.fresh("msu.");
                        self.emit(format!("{} = mul i64 {}, 1000", u, ms.text));
                        u
                    } else { "0".to_string() };
                    self.ensure_extern("declare i32 @jrg_masa_coba(ptr, ptr, i64, ptr, i64)", "jrg_masa_coba");
                    let r = self.fresh("msc.");
                    self.emit(format!("{} = call i32 @jrg_masa_coba(ptr {}, ptr {}, i64 {}, ptr {}, i64 {})", r, m.text, slot, mikro, np, nl));
                    let ada = self.fresh("msa.");
                    self.emit(format!("{} = icmp ne i32 {}, 0", ada, r));
                    let isi = self.lokal_sementara(slot, t.clone(), span);
                    let harap = JrgType::Enum(self.instantiate_option(&t));
                    let some = self.construct_option_result("Some", &[isi], Some(&harap), span)?;
                    let none = self.construct_option_result("None", &[], Some(&harap), span)?;
                    let p = self.fresh("msp.");
                    self.emit(format!("{} = select i1 {}, {} {}, {} {}", p, ada, harap.llvm_ty(), some.text, harap.llvm_ty(), none.text));
                    Ok(Val { text: p, ty: harap })
                }
            }
        })())
    }

    /// `future::all(fs)` (semua hasil, urut) dan `future::race(fs)` (hasil yang pertama siap).
    fn masa_banyak(&mut self, e: &Expr, balap: bool, nama: &str, np: &str, nl: &str, span: Span) -> Result<Val, String> {
        let a = self.codegen_expr(e, None)?;
        let (t, n) = match &a.ty {
            JrgType::Array(el, n) => match &**el { JrgType::Masa(t, _) => ((**t).clone(), Some(*n)), _ if *n == 0 => (JrgType::I64, Some(0)), _ => (JrgType::Never, None) },
            JrgType::Slice(el) => match &**el { JrgType::Masa(t, _) => ((**t).clone(), None), _ => (JrgType::Never, None) },
            _ => (JrgType::Never, None),
        };
        if t == JrgType::Never {
            return Err(super::galat::tandai(span, format!("{}: butuh array berisi `Future`/`Task`, dapat `{}`", nama, a.ty.display_name())));
        }
        if n == Some(0) && !balap {
            return Ok(Val { text: "zeroinitializer".into(), ty: JrgType::Array(Box::new(JrgType::I64), 0) });
        }
        let elem = JrgType::Masa(Box::new(t.clone()), false);
        let (ptr, len) = self.bagian_koleksi_pub(&a, &elem);
        self.ensure_extern("declare void @jrg_masa_ambil(ptr, ptr, ptr, i64)", "jrg_masa_ambil");
        if balap {
            self.ensure_extern("declare i64 @jrg_masa_balap(ptr, i64)", "jrg_masa_balap");
            let i = self.fresh("msb.");
            self.emit(format!("{} = call i64 @jrg_masa_balap(ptr {}, i64 {})", i, ptr, len));
            let ep = self.fresh("msbp.");
            self.emit(format!("{} = getelementptr ptr, ptr {}, i64 {}", ep, ptr, i));
            let m = self.fresh("msbm.");
            self.emit(format!("{} = load ptr, ptr {}", m, ep));
            let slot = self.alloca_typed("msbh.", &t);
            self.emit(format!("call void @jrg_masa_ambil(ptr {}, ptr {}, ptr {}, i64 {})", m, slot, np, nl));
            return Ok(self.load_place(&slot, &t));
        }
        let buf = self.buffer_baru(&len, &t);
        let idx = self.alloca_raw("msai.", "i64", Some(8));
        self.emit(format!("store i64 0, ptr {}", idx));
        let (cek, badan, usai) = (self.fresh_label("msa.cek."), self.fresh_label("msa.badan."), self.fresh_label("msa.usai."));
        self.terminate(format!("br label %{}", cek));
        self.start_block(cek.clone());
        let i = self.fresh("msai.");
        self.emit(format!("{} = load i64, ptr {}", i, idx));
        let c = self.fresh("msac.");
        self.emit(format!("{} = icmp slt i64 {}, {}", c, i, len));
        self.terminate(format!("br i1 {}, label %{}, label %{}", c, badan, usai));
        self.start_block(badan);
        let ep = self.fresh("msap.");
        self.emit(format!("{} = getelementptr ptr, ptr {}, i64 {}", ep, ptr, i));
        let m = self.fresh("msam.");
        self.emit(format!("{} = load ptr, ptr {}", m, ep));
        let dst = self.fresh("msad.");
        self.emit(format!("{} = getelementptr {}, ptr {}, i64 {}", dst, t.llvm_ty(), buf, i));
        self.emit(format!("call void @jrg_masa_ambil(ptr {}, ptr {}, ptr {}, i64 {})", m, dst, np, nl));
        let n1 = self.fresh("msan.");
        self.emit(format!("{} = add i64 {}, 1", n1, i));
        self.emit(format!("store i64 {}, ptr {}", n1, idx));
        self.terminate(format!("br label %{}", cek));
        self.start_block(usai);
        Ok(self.rakit_slice(&buf, &len, &t))
    }

    /// Angka tentang sebuah channel: 0 panjang, 1 kapasitas, 2 tertutup, 3 ada nilai.
    fn chan_info(&mut self, cv: &Val, apa: i32) -> String {
        self.ensure_extern("declare i64 @jrg_chan_info(ptr, i32)", "jrg_chan_info");
        let r = self.fresh("chi.");
        self.emit(format!("{} = call i64 @jrg_chan_info(ptr {}, i32 {})", r, cv.text, apa));
        r
    }

    /// `chan::nama(c, ..)` dan `c.nama(..)`; `None` kalau `nama` bukan operasi channel.
    pub(crate) fn coba_builtin_chan(&mut self, nama: &str, args: &[Expr], span: Span) -> Option<Result<Val, String>> {
        let aritas = match nama {
            "send" | "try_send" => 2,
            "recv" | "try_recv" | "close" | "len" | "cap" | "is_closed" | "has_value" => 1,
            _ => return None,
        };
        if args.len() != aritas { return None; }
        Some((|| {
            let (cv, ety) = self.chan_dari(&args[0], &format!("`chan::{}`", nama), span)?;
            let esize = self.types.sizeof(&ety);
            let bool_dari = |cg: &mut Self, r: String, lebar: &str| {
                let b = cg.fresh("chb.");
                cg.emit(format!("{} = icmp ne {} {}, 0", b, lebar, r));
                cg.from_i1(&b)
            };
            match nama {
                "send" => self.codegen_send(&args[0], &args[1], span),
                "recv" => self.codegen_recv(&args[0], span),
                "close" => {
                    self.ensure_extern("declare void @jrg_chan_close(ptr)", "jrg_chan_close");
                    self.emit(format!("call void @jrg_chan_close(ptr {})", cv.text));
                    Ok(Val::unit())
                }
                "len" => { let r = self.chan_info(&cv, 0); Ok(Val { text: r, ty: JrgType::I64 }) }
                "cap" => { let r = self.chan_info(&cv, 1); Ok(Val { text: r, ty: JrgType::I64 }) }
                "is_closed" => { let r = self.chan_info(&cv, 2); Ok(bool_dari(self, r, "i64")) }
                "has_value" => { let r = self.chan_info(&cv, 3); Ok(bool_dari(self, r, "i64")) }
                "try_send" => {
                    let vp = self.kirim_ke(&cv, &ety, &args[1])?;
                    self.ensure_extern("declare i32 @jrg_chan_try_send(ptr, ptr, i64)", "jrg_chan_try_send");
                    let r = self.fresh("cts.");
                    self.emit(format!("{} = call i32 @jrg_chan_try_send(ptr {}, ptr {}, i64 {})", r, cv.text, vp, esize));
                    let ok = Expr::Tuple { elems: Vec::new(), span };
                    self.hasil_coba(&r, &JrgType::Unit, ok,
                        "channel penuh, kirim akan block (would block)", "channel sudah ditutup: tidak ada penerima", span)
                }
                _ => {
                    let slot = self.alloca_typed("ctr.", &ety);
                    self.emit(format!("store {} zeroinitializer, ptr {}", ety.llvm_ty(), slot));
                    self.ensure_extern("declare i32 @jrg_chan_try_recv(ptr, ptr, i64)", "jrg_chan_try_recv");
                    let r = self.fresh("ctr.");
                    self.emit(format!("{} = call i32 @jrg_chan_try_recv(ptr {}, ptr {}, i64 {})", r, cv.text, slot, esize));
                    let isi = self.lokal_sementara(slot, ety.clone(), span);
                    self.hasil_coba(&r, &ety, isi,
                        "channel kosong, terima akan block (would block)", "channel sudah ditutup: tidak ada pengirim", span)
                }
            }
        })())
    }

    /// Di `select`, channel yang sudah ditutup tidak pernah "siap": ditolak, seperti dua mesin lain.
    fn tolak_tertutup(&mut self, hasil: &str, pesan: &str) {
        let c = self.fresh("selt.");
        self.emit(format!("{} = icmp eq i32 {}, 2", c, hasil));
        let (gagal, lanjut) = (self.fresh_label("sel.tutup."), self.fresh_label("sel.buka."));
        self.terminate(format!("br i1 {}, label %{}, label %{}, !prof !0", c, gagal, lanjut));
        self.start_block(gagal);
        // Acuan tidak menyebut lokasi untuk kalimat ini; lokasi yang tak dimiliki acuan tidak dikarang.
        let situs_lama = std::mem::replace(&mut self.tanpa_situs, true);
        self.panik(pesan);
        self.tanpa_situs = situs_lama;
        self.start_block(lanjut);
    }

    /// Hasil `try_send`/`try_recv` sebagai `Result`: 1 → `Ok(nilai)`, 0 → `Err(menunggu)`,
    /// 2 → `Err(tertutup)` — ketiganya dibangun, lalu satu dipilih.
    fn hasil_coba(&mut self, r: &str, ety: &JrgType, nilai: Expr, menunggu: &str, tertutup: &str, span: Span)
        -> Result<Val, String>
    {
        let harap = JrgType::Enum(self.instantiate_result(ety, &JrgType::Str));
        let teks = |t: &str| Expr::Literal(LitKind::Str(t.to_string()), span);
        let ok = self.construct_option_result("Ok", &[nilai], Some(&harap), span)?;
        let e0 = self.construct_option_result("Err", &[teks(menunggu)], Some(&harap), span)?;
        let e2 = self.construct_option_result("Err", &[teks(tertutup)], Some(&harap), span)?;
        let lty = harap.llvm_ty();
        let nol = self.fresh("hc0.");
        self.emit(format!("{} = icmp eq i32 {}, 0", nol, r));
        let gagal = self.fresh("hcg.");
        self.emit(format!("{} = select i1 {}, {} {}, {} {}", gagal, nol, lty, e0.text, lty, e2.text));
        let satu = self.fresh("hc1.");
        self.emit(format!("{} = icmp eq i32 {}, 1", satu, r));
        let p = self.fresh("hcp.");
        self.emit(format!("{} = select i1 {}, {} {}, {} {}", p, satu, lty, ok.text, lty, gagal));
        Ok(Val { text: p, ty: harap })
    }

    /// `select`: tiap case dicoba tanpa menunggu, berurutan; kalau belum ada yang siap dan
    /// tidak ada `default`, giliran diserahkan dulu ke goroutine lain lalu dicoba lagi.
    /// Lengan yang berhasil: tawaran `select` ditarik dari semua kanal terimanya.
    fn pilih_lepas(&mut self, pilih: &Option<String>, kanal: &[String]) {
        let Some(p) = pilih else { return };
        self.ensure_extern("declare void @jrg_pilih_lepas(ptr, ptr)", "jrg_pilih_lepas");
        for c in kanal { self.emit(format!("call void @jrg_pilih_lepas(ptr {}, ptr {})", p, c)); }
    }

    pub fn codegen_select(&mut self, sel: &SelectStmt) -> Result<(), String> {
        if sel.cases.is_empty() && sel.default.is_none() {
            return Err(super::galat::tandai(sel.span, "`select` butuh minimal satu case"));
        }
        self.ensure_extern("declare i32 @jrg_chan_try_recv(ptr, ptr, i64)", "jrg_chan_try_recv");
        self.ensure_extern("declare i32 @jrg_chan_try_send(ptr, ptr, i64)", "jrg_chan_try_send");
        self.ensure_extern("declare i64 @jrg_chan_info(ptr, i32)", "jrg_chan_info");
        // Kanal dan nilai kirim dievaluasi SEKALI, urut tulis, seperti acuan — dulu tiap putaran tunggu.
        let mut lengan: Vec<(Val, JrgType, Option<String>, &SelectCase)> = Vec::new();
        for case in &sel.cases {
            match case {
                SelectCase::Recv { chan, span, .. } => {
                    let (cv, ety) = self.chan_dari(chan, "`select`", *span)?;
                    lengan.push((cv, ety, None, case));
                }
                SelectCase::Send { chan, val, span, .. } => {
                    let (cv, ety) = self.chan_dari(chan, "`select`", *span)?;
                    let vp = self.kirim_ke(&cv, &ety, val)?;
                    lengan.push((cv, ety, Some(vp), case));
                }
                SelectCase::Let { span, .. } => {
                    return Err(super::galat::tandai(*span, "`select` dengan case `let` belum didukung backend `--emit-llvm`"));
                }
            }
        }
        let m = lengan.len();
        let j_slot = if m > 1 { Some(self.alloca_raw("selj.", "i64", Some(8))) } else { None };
        let poll_lbl = self.fresh_label("sel.poll.");
        let end_lbl = self.fresh_label("sel.end.");
        let tidak_ada = self.fresh_label("sel.tiada.");
        // `select` yang menunggu punya tawaran terima (AGI-20261119-52): ditutup di AWAL putaran, sebelum apa pun
        // yang bisa panik, jadi tawaran yang tertinggal selalu tertutup.
        let pilih = if sel.default.is_none() && lengan.iter().any(|l| l.2.is_none()) {
            self.ensure_extern("declare ptr @jrg_pilih_baru()", "jrg_pilih_baru");
            let p = self.fresh("selp.");
            self.emit(format!("{} = call ptr @jrg_pilih_baru()", p));
            Some(p)
        } else { None };
        self.terminate(format!("br label %{}", poll_lbl));
        self.start_block(poll_lbl.clone());
        if sel.default.is_none() {
            self.ensure_extern("declare void @jrg_ko_pilih_mulai()", "jrg_ko_pilih_mulai");
            self.emit("call void @jrg_ko_pilih_mulai()".to_string());
        }
        let dari = pilih.as_ref().map(|p| {
            self.ensure_extern("declare ptr @jrg_pilih_tutup(ptr)", "jrg_pilih_tutup");
            let d = self.fresh("seld.");
            self.emit(format!("{} = call ptr @jrg_pilih_tutup(ptr {})", d, p));
            d
        });
        let kanal_terima: Vec<String> = lengan.iter().filter(|l| l.2.is_none()).map(|l| l.0.text.clone()).collect();
        // Kanal tertutup ditolak di SEMUA lengan sebelum satu pun dicoba (urutan acuan).
        for (cv, _, vp, _) in &lengan {
            let t = self.fresh("seltt.");
            self.emit(format!("{} = call i64 @jrg_chan_info(ptr {}, i32 4)", t, cv.text));
            let mut tutup = self.fresh("selttb.");
            self.emit(format!("{} = icmp ne i64 {}, 0", tutup, t));
            // Terima dari kanal tertutup yang masih berisi tetap sah; kirim ke kanal tertutup tidak pernah.
            if vp.is_none() {
                let n = self.fresh("seltn.");
                self.emit(format!("{} = call i64 @jrg_chan_info(ptr {}, i32 5)", n, cv.text));
                let kosong = self.fresh("seltk.");
                self.emit(format!("{} = icmp eq i64 {}, 0", kosong, n));
                let dua = self.fresh("seltd.");
                self.emit(format!("{} = and i1 {}, {}", dua, tutup, kosong));
                tutup = dua;
            }
            let z = self.fresh("seltz.");
            self.emit(format!("{} = select i1 {}, i32 2, i32 0", z, tutup));
            let pesan = if vp.is_some() { crate::antrean::PESAN_KIRIM_TERTUTUP } else { crate::antrean::PESAN_TERIMA_TERTUTUP };
            self.tolak_tertutup(&z, pesan);
        }
        // Dua lengan atau lebih: mulai dari lengan acak (`rand::int` di lapis memakai `jrg_acak63` yang sama).
        let coba: Vec<String> = (0..m).map(|_| self.fresh_label("sel.coba.")).collect();
        let uji = self.fresh_label("sel.uji.");
        if let Some(js) = &j_slot {
            self.ensure_extern("declare i64 @jrg_acak63()", "jrg_acak63");
            let a = self.fresh("sela.");
            self.emit(format!("{} = call i64 @jrg_acak63()", a));
            let k = self.fresh("selk.");
            self.emit(format!("{} = urem i64 {}, {}", k, a, m));
            self.emit(format!("store i64 0, ptr {}", js));
            self.terminate(format!("br label %{}", uji));
            self.start_block(uji.clone());
            let j = self.fresh("selj.");
            self.emit(format!("{} = load i64, ptr {}", j, js));
            let masih = self.fresh("selm.");
            self.emit(format!("{} = icmp ult i64 {}, {}", masih, j, m));
            let pilih = self.fresh_label("sel.pilih.");
            self.terminate(format!("br i1 {}, label %{}, label %{}", masih, pilih, tidak_ada));
            self.start_block(pilih);
            let kj = self.fresh("selkj.");
            self.emit(format!("{} = add i64 {}, {}", kj, k, j));
            let idx = self.fresh("seli.");
            self.emit(format!("{} = urem i64 {}, {}", idx, kj, m));
            let j1 = self.fresh("selj1.");
            self.emit(format!("{} = add i64 {}, 1", j1, j));
            self.emit(format!("store i64 {}, ptr {}", j1, js));
            let kasus: Vec<String> = (0..m).map(|i| format!("i64 {}, label %{}", i, coba[i])).collect();
            self.terminate(format!("switch i64 {}, label %{} [ {} ]", idx, coba[m - 1], kasus.join(" ")));
        }

        for (ke, (cv, ety, vp, case)) in lengan.iter().enumerate() {
            let gagal_lbl = if j_slot.is_some() { uji.clone() } else { self.fresh_label("sel.next.") };
            let body_lbl = self.fresh_label("sel.body.");
            if j_slot.is_some() { self.start_block(coba[ke].clone()); }
            match case {
                SelectCase::Recv { names, body, is_decl, span, .. } => {
                    let slot = self.alloca_typed("selrv.", ety);
                    let ok = self.fresh("selok.");
                    if let (Some(p), Some(d)) = (&pilih, &dari) {
                        self.ensure_extern("declare i32 @jrg_pilih_terima(ptr, ptr, ptr, ptr, i64)", "jrg_pilih_terima");
                        self.emit(format!("{} = call i32 @jrg_pilih_terima(ptr {}, ptr {}, ptr {}, ptr {}, i64 {})",
                            ok, p, d, cv.text, slot, self.types.sizeof(ety)));
                    } else {
                        self.emit(format!("{} = call i32 @jrg_chan_try_recv(ptr {}, ptr {}, i64 {})", ok, cv.text, slot, self.types.sizeof(ety)));
                    }
                    self.tolak_tertutup(&ok, crate::antrean::PESAN_TERIMA_TERTUTUP);
                    let okb = self.fresh("selokb.");
                    self.emit(format!("{} = icmp eq i32 {}, 1", okb, ok));
                    self.terminate(format!("br i1 {}, label %{}, label %{}", okb, body_lbl, gagal_lbl));
                    self.start_block(body_lbl);
                    self.pilih_lepas(&pilih, &kanal_terima);
                    self.push_scope();
                    if let Some(n) = names.first() {
                        if n != "_" && !*is_decl {
                            // `case x = <-ch` menugasi `x` yang sudah ada lewat penugasan biasa; dulu jadi
                            // bayangan di lengan itu dan nilainya hilang (AGI-20261119-52).
                            let v = self.load_place(&slot, ety);
                            let s = self.alloca_local("__select_terima__", ety.clone());
                            self.emit(format!("store {} {}, ptr {}", ety.llvm_ty(), v.text, s));
                            let tugas = crate::parser::AssignStmt {
                                targets: vec![crate::parser::Expr::Ident(n.clone(), *span)],
                                op: crate::parser::AssignOp::Eq,
                                values: vec![crate::parser::Expr::Ident("__select_terima__".into(), *span)],
                                span: *span,
                            };
                            self.codegen_assign(&tugas)?;
                        } else if n != "_" {
                            let v = self.load_place(&slot, ety);
                            let s = self.alloca_local(n, ety.clone());
                            self.emit(format!("store {} {}, ptr {}", ety.llvm_ty(), v.text, s));
                        }
                    }
                    self.codegen_stmt_block(body)?;
                    self.pop_scope();
                }
                SelectCase::Send { body, .. } => {
                    let vp = vp.clone().unwrap_or_default();
                    let ok = self.fresh("selsok.");
                    if let (Some(p), Some(d)) = (&pilih, &dari) {
                        self.ensure_extern("declare i32 @jrg_pilih_kirim(ptr, ptr, ptr, ptr, i64)", "jrg_pilih_kirim");
                        self.emit(format!("{} = call i32 @jrg_pilih_kirim(ptr {}, ptr {}, ptr {}, ptr {}, i64 {})",
                            ok, p, d, cv.text, vp, self.types.sizeof(ety)));
                    } else {
                        self.emit(format!("{} = call i32 @jrg_chan_try_send(ptr {}, ptr {}, i64 {})", ok, cv.text, vp, self.types.sizeof(ety)));
                    }
                    self.tolak_tertutup(&ok, crate::antrean::PESAN_KIRIM_TERTUTUP);
                    let okb = self.fresh("selsokb.");
                    self.emit(format!("{} = icmp eq i32 {}, 1", okb, ok));
                    self.terminate(format!("br i1 {}, label %{}, label %{}", okb, body_lbl, gagal_lbl));
                    self.start_block(body_lbl);
                    self.pilih_lepas(&pilih, &kanal_terima);
                    self.push_scope();
                    self.codegen_stmt_block(body)?;
                    self.pop_scope();
                }
                SelectCase::Let { .. } => unreachable!("ditolak di atas"),
            }
            if !self.is_terminated() { self.terminate(format!("br label %{}", end_lbl)); }
            if j_slot.is_none() { self.start_block(gagal_lbl); }
        }
        // Tanpa putaran, lengan terakhir yang gagal jatuh ke sini; dengan putaran, `sel.uji` yang habis.
        if j_slot.is_none() && !self.is_terminated() { self.terminate(format!("br label %{}", tidak_ada)); }
        self.start_block(tidak_ada);

        if let Some(default_body) = &sel.default {
            self.push_scope();
            self.codegen_stmt_block(default_body)?;
            self.pop_scope();
            if !self.is_terminated() { self.terminate(format!("br label %{}", end_lbl)); }
        } else {
            // Pemutar yang tidur tercatat: semua korutin hidup tinggal pemutar gagal = kebuntuan (AGI-20261119-52).
            // Putaran tanpa hasil: tawaran didaftarkan di kanal terima lalu dibuka selama menunggu.
            if let Some(p) = &pilih {
                self.ensure_extern("declare void @jrg_pilih_daftar(ptr, ptr)", "jrg_pilih_daftar");
                self.ensure_extern("declare void @jrg_pilih_buka(ptr)", "jrg_pilih_buka");
                for c in &kanal_terima { self.emit(format!("call void @jrg_pilih_daftar(ptr {}, ptr {})", p, c)); }
                self.emit(format!("call void @jrg_pilih_buka(ptr {})", p));
            }
            self.ensure_extern("declare void @jrg_ko_pilih_tunggu()", "jrg_ko_pilih_tunggu");
            self.emit("call void @jrg_ko_pilih_tunggu()".to_string());
            self.terminate(format!("br label %{}", poll_lbl));
        }
        self.start_block(end_lbl);
        Ok(())
    }
}
