// src/llvm/codegen_eq.rs — llvm/codegen_eq.rs — kesetaraan STRUKTURAL untuk nilai agregat.

use crate::lexer::Span;
use crate::parser::BinaryOp;

use super::codegen::{Codegen, Val};
use super::types::JrgType;

impl Codegen {
    /// Apakah tipe ini butuh perbandingan struktural (bukan satu `icmp`)?
    pub fn butuh_eq_struktural(ty: &JrgType) -> bool {
        matches!(
            ty,
            JrgType::Unit
                | JrgType::Array(_, _)
                | JrgType::Slice(_)
                | JrgType::Dict(_)
                | JrgType::Tuple(_)
                | JrgType::Struct(_)
                // Enum masuk daftar sejak sebelum ia didukung: waktu itu tanpa lengan ini ia
                // mendarat di penolakan generik `cmp_binop` dan pembacanya tidak tahu apa …
                | JrgType::Enum(_)
                // Kotak bertag: tagnya dibandingkan dulu, lalu isinya per
                // golongan.
                | JrgType::Any
                | JrgType::DictCampur(_)
        )
    }

    /// `a == b` / `a != b` untuk nilai agregat.
    pub fn agregat_cmp(&mut self, op: &BinaryOp, lv: &Val, rv: &Val, span: Span) -> Result<Val, String> {
        // Nilai bertag PUNYA urutan — kalau isinya angka atau string.
        if lv.ty == JrgType::Any && !matches!(op, BinaryOp::Eq | BinaryOp::Ne) {
            return self.urut_any(op, lv, rv, span);
        }
        match op {
            BinaryOp::Eq | BinaryOp::Ne => {}
            // Urutan array dan tuple: leksikografis, elemen per elemen, lalu panjangnya.
            _ => return self.urut_agregat(op, lv, rv, span),
        }

        if lv.ty != rv.ty {
            return Err(super::galat::tandai(span, format!(
                "tidak bisa membandingkan `{}` dengan `{}` — tipenya harus sama",
                lv.ty.display_name(), rv.ty.display_name()
            )));
        }

        let slot = self.alloca_raw("eqacc.", "i8", Some(1));
        self.emit(format!("store i8 1, ptr {}", slot));
        self.kumpul_sama(&slot, &lv.ty, &lv.text, &rv.text, span)?;

        let hasil = self.fresh("eqv.");
        self.emit(format!("{} = load i8, ptr {}", hasil, slot));

        // `!=` adalah negasi dari `==`, dihitung sekali di ujung — bukan
        // dibalik di tiap komponen, yang akan salah (a != b benar kalau SATU
        // komponen berbeda, bukan kalau SEMUA berbeda).
        if matches!(op, BinaryOp::Ne) {
            let i1 = self.fresh("eqi1.");
            self.emit(format!("{} = trunc i8 {} to i1", i1, hasil));
            let neg = self.fresh("nei1.");
            self.emit(format!("{} = xor i1 {}, true", neg, i1));
            return Ok(self.from_i1(&neg));
        }
        Ok(Val { text: hasil, ty: JrgType::Bool })
    }

    /// `<`/`<=`/`>`/`>=` atas array atau tuple, lewat pembanding tiga-arah.
    fn urut_agregat(&mut self, op: &BinaryOp, lv: &Val, rv: &Val, span: Span) -> Result<Val, String> {
        // Dua array beda panjang (atau array lawan slice) dibandingkan sebagai slice.
        let sebagai_slice = |t: &JrgType| match t {
            JrgType::Array(e, _) | JrgType::Slice(e) => Some(JrgType::Slice(Box::new(super::codegen_any::luruh(e)))),
            _ => None,
        };
        let (lv, rv) = match (sebagai_slice(&lv.ty), sebagai_slice(&rv.ty)) {
            (Some(a), Some(b)) if a == b && lv.ty != rv.ty => (self.coerce(lv, &a), self.coerce(rv, &b)),
            _ => (lv.clone(), rv.clone()),
        };
        if lv.ty != rv.ty {
            return Err(super::galat::tandai(span, format!(
                "tidak bisa membandingkan `{}` dengan `{}` — tipenya harus sama",
                lv.ty.display_name(), rv.ty.display_name())));
        }
        let hasil = self.alloca_raw("urt.", "i32", Some(4));
        self.emit(format!("store i32 0, ptr {}", hasil));
        let l_end = self.fresh_label("urt.end.");
        self.banding_ke(&hasil, &l_end, &lv.ty, &lv.text, &rv.text, span)?;
        if !self.is_terminated() { self.terminate(format!("br label %{}", l_end)); }
        self.start_block(l_end);
        let c = self.fresh("urtc.");
        self.emit(format!("{} = load i32, ptr {}", c, hasil));
        let pred = match op { BinaryOp::Lt => "slt", BinaryOp::Le => "sle", BinaryOp::Gt => "sgt", _ => "sge" };
        let r = self.fresh("urtr.");
        self.emit(format!("{} = icmp {} i32 {}, 0", r, pred, c));
        Ok(self.from_i1(&r))
    }

    /// Badan `@banding.<tipe>(ptr a, ptr b) -> i32`: pembanding tiga-arah untuk pengurutan.
    pub(crate) fn pancarkan_banding(&mut self, nama: &str, ty: &JrgType) -> Result<(), String> {
        let nol = Span { lo: crate::lexer::BytePos(0), hi: crate::lexer::BytePos(0), file_id: 0 };
        self.mulai_fungsi_kosong(JrgType::I32);
        let a = self.load_place("%a", ty);
        let b = self.load_place("%b", ty);
        let hasil = self.alloca_raw("bnd.", "i32", Some(4));
        self.emit(format!("store i32 0, ptr {}", hasil));
        let l_end = self.fresh_label("bnd.end.");
        // Dipanggil dari dalam `arr::sort` dkk., yang sudah memasang situsnya: galatnya memakai situs itu.
        let lama = std::mem::replace(&mut self.urut_untuk_sort, Some(ty.nama_typeof()));
        let warisi = std::mem::replace(&mut self.warisi_situs, true);
        let r = self.banding_ke(&hasil, &l_end, ty, &a.text, &b.text, nol);
        self.urut_untuk_sort = lama;
        self.warisi_situs = warisi;
        r?;
        if !self.is_terminated() { self.terminate(format!("br label %{}", l_end)); }
        self.start_block(l_end);
        let r = self.fresh("bndr.");
        self.emit(format!("{} = load i32, ptr {}", r, hasil));
        self.terminate(format!("ret i32 {}", r));
        let badan = self.take_function_body();
        self.tambah_definisi(format!(
            "define internal i32 @{}(ptr %a, ptr %b) nounwind {{\n{}}}\n", super::mangle::llvm_quoted_ident(nama), badan));
        self.selesai_fungsi_kosong();
        Ok(())
    }

    /// Simpan -1/1 ke `slot` dan lompat ke `l_end` begitu `l` dan `r` berbeda; kalau sama, lanjut.
    fn banding_ke(&mut self, slot: &str, l_end: &str, ty: &JrgType, l: &str, r: &str, span: Span) -> Result<(), String> {
        // Dari dua `i1` "lebih kecil"/"lebih besar": simpan hasilnya, keluar kalau berbeda.
        let putus = |cg: &mut Self, lt: String, gt: String| {
            let a = cg.fresh("bk.");
            cg.emit(format!("{} = select i1 {}, i32 1, i32 0", a, gt));
            let c = cg.fresh("bk.");
            cg.emit(format!("{} = select i1 {}, i32 -1, i32 {}", c, lt, a));
            cg.emit(format!("store i32 {}, ptr {}", c, slot));
            let beda = cg.fresh("bkb.");
            cg.emit(format!("{} = icmp ne i32 {}, 0", beda, c));
            let lanjut = cg.fresh_label("bk.sama.");
            cg.terminate(format!("br i1 {}, label %{}, label %{}", beda, l_end, lanjut));
            cg.start_block(lanjut);
        };
        match ty {
            // `()`/`nil` tidak punya urutan, seperti di dua mesin lain — dulu dianggap sama dan lolos (AGI-20261120-20).
            JrgType::Unit | JrgType::Nil => {
                let n = ty.nama_typeof();
                self.panik(&crate::interpreter::pesan_banding(&n, &n));
                let lanjut = self.fresh_label("bk.mati.");
                self.start_block(lanjut);
                Ok(())
            }
            t if t.is_int() || matches!(t, JrgType::Bool | JrgType::Rune) => {
                let (pl, pg) = if t.is_signed_int() { ("slt", "sgt") } else { ("ult", "ugt") };
                let (lt, gt) = (self.fresh("bkl."), self.fresh("bkg."));
                self.emit(format!("{} = icmp {} {} {}, {}", lt, pl, t.llvm_ty(), l, r));
                self.emit(format!("{} = icmp {} {} {}, {}", gt, pg, t.llvm_ty(), l, r));
                putus(self, lt, gt);
                Ok(())
            }
            t if t.is_float() => {
                // NaN tidak terbanding: pembandingannya batal, seperti di dua mesin lain.
                let nan = self.fresh("bkn.");
                self.emit(format!("{} = fcmp uno {} {}, {}", nan, t.llvm_ty(), l, r));
                let (gagal, lanjut) = (self.fresh_label("bk.nan."), self.fresh_label("bk.ok."));
                self.terminate(format!("br i1 {}, label %{}, label %{}, !prof !0", nan, gagal, lanjut));
                self.start_block(gagal);
                self.panik(&crate::interpreter::pesan_banding("float", "float"));
                self.start_block(lanjut);
                let (lt, gt) = (self.fresh("bkl."), self.fresh("bkg."));
                self.emit(format!("{} = fcmp olt {} {}, {}", lt, t.llvm_ty(), l, r));
                self.emit(format!("{} = fcmp ogt {} {}, {}", gt, t.llvm_ty(), l, r));
                putus(self, lt, gt);
                Ok(())
            }
            JrgType::Str => {
                let (a, b) = (Val { text: l.to_string(), ty: JrgType::Str }, Val { text: r.to_string(), ty: JrgType::Str });
                let lt = self.str_cmp(&BinaryOp::Lt, &a, &b)?;
                let gt = self.str_cmp(&BinaryOp::Gt, &a, &b)?;
                let (lt1, gt1) = (self.to_i1(&lt), self.to_i1(&gt));
                putus(self, lt1, gt1);
                Ok(())
            }
            JrgType::Tuple(elems) => {
                for (i, ety) in elems.iter().enumerate() {
                    let le = self.ambil_elemen(ty, l, i, ety);
                    let re = self.ambil_elemen(ty, r, i, ety);
                    self.banding_ke(slot, l_end, ety, &le, &re, span)?;
                }
                Ok(())
            }
            JrgType::Array(elem, _) | JrgType::Slice(elem) => {
                let elem = (**elem).clone();
                let (lp, ln) = self.bagian_koleksi_pub(&Val { text: l.to_string(), ty: ty.clone() }, &elem);
                let (rp, rn) = self.bagian_koleksi_pub(&Val { text: r.to_string(), ty: ty.clone() }, &elem);
                let pendek = self.fresh("bkm.");
                let lk = self.fresh("bkm.");
                self.emit(format!("{} = icmp slt i64 {}, {}", lk, ln, rn));
                self.emit(format!("{} = select i1 {}, i64 {}, i64 {}", pendek, lk, ln, rn));
                let idx = self.alloca_raw("bki.", "i64", Some(8));
                self.emit(format!("store i64 0, ptr {}", idx));
                let (cek, badan, usai) = (self.fresh_label("bk.cek."), self.fresh_label("bk.badan."), self.fresh_label("bk.usai."));
                self.terminate(format!("br label %{}", cek));
                self.start_block(cek.clone());
                let i = self.fresh("bki.");
                self.emit(format!("{} = load i64, ptr {}", i, idx));
                let c = self.fresh("bkc.");
                self.emit(format!("{} = icmp slt i64 {}, {}", c, i, pendek));
                self.terminate(format!("br i1 {}, label %{}, label %{}", c, badan, usai));
                self.start_block(badan);
                let ety = elem.llvm_ty();
                let (ep, fp) = (self.fresh("bke."), self.fresh("bke."));
                self.emit(format!("{} = getelementptr {}, ptr {}, i64 {}", ep, ety, lp, i));
                self.emit(format!("{} = getelementptr {}, ptr {}, i64 {}", fp, ety, rp, i));
                let le = self.load_place(&ep, &elem);
                let re = self.load_place(&fp, &elem);
                self.banding_ke(slot, l_end, &elem, &le.text, &re.text, span)?;
                let n1 = self.fresh("bkn.");
                self.emit(format!("{} = add i64 {}, 1", n1, i));
                self.emit(format!("store i64 {}, ptr {}", n1, idx));
                self.terminate(format!("br label %{}", cek));
                self.start_block(usai);
                // Awalan yang sama: yang lebih pendek lebih kecil.
                let (lt, gt) = (self.fresh("bkl."), self.fresh("bkg."));
                self.emit(format!("{} = icmp slt i64 {}, {}", lt, ln, rn));
                self.emit(format!("{} = icmp sgt i64 {}, {}", gt, ln, rn));
                putus(self, lt, gt);
                Ok(())
            }
            // Nilai bertag (juga array bertag, leksikografis): `jrg_banding_any` di runtime C.
            JrgType::Any => {
                // Pengurutan menyebut nilai puncaknya, operator `<` menyebut tipe daunnya — seperti acuan.
                // Pengurutan menyebut tipe elemen PUNCAK yang diurutkan (diketahui saat kompilasi), operator
                // `<` menyebut tipe daunnya — seperti acuan.
                let pola = match &self.urut_untuk_sort {
                    Some(t) => crate::interpreter::pesan_urut_tak_sebanding("arr::sort", t, t),
                    None => crate::interpreter::pesan_banding("\u{1}", "\u{2}"),
                };
                let daun = if self.urut_untuk_sort.is_some() { 0 } else { 1 };
                let pv = self.intern_string(&pola);
                let (pp, pl) = self.split_str(&pv);
                self.ensure_extern("declare i32 @jrg_banding_any(ptr, ptr, ptr, i64, i32)", "jrg_banding_any");
                let (ta, tb) = (self.alloca_typed("bka.", &JrgType::Any), self.alloca_typed("bkb.", &JrgType::Any));
                self.emit(format!("store %JrgAny {}, ptr {}", l, ta));
                self.emit(format!("store %JrgAny {}, ptr {}", r, tb));
                let (h, lt, gt) = (self.fresh("bkh."), self.fresh("bkl."), self.fresh("bkg."));
                self.emit(format!("{} = call i32 @jrg_banding_any(ptr {}, ptr {}, ptr {}, i64 {}, i32 {})", h, ta, tb, pp, pl, daun));
                self.emit(format!("{} = icmp slt i32 {}, 0", lt, h));
                self.emit(format!("{} = icmp sgt i32 {}, 0", gt, h));
                putus(self, lt, gt);
                Ok(())
            }
            // `Option` seperti Rust: `None` < `Some`, dua `Some` lewat isinya (keputusan pemilik 2026-12-02).
            JrgType::Enum(en) if self.option_args.contains_key(en) => {
                let isi_t = self.option_args[en].clone();
                let layout = self.types.enums.get(en).cloned().ok_or("Option hilang")?;
                let some = layout.variant("Some").cloned().ok_or("varian Some hilang")?;
                let (pl, pr) = (self.alloca_typed("bko.", ty), self.alloca_typed("bko.", ty));
                self.emit(format!("store {} {}, ptr {}", ty.llvm_ty(), l, pl));
                self.emit(format!("store {} {}, ptr {}", ty.llvm_ty(), r, pr));
                let (tl, tr) = (self.get_tag(&pl, ty), self.get_tag(&pr, ty));
                let (sl, sr, nl, nr, lt, gt) = (self.fresh("bko."), self.fresh("bko."), self.fresh("bko."),
                    self.fresh("bko."), self.fresh("bko."), self.fresh("bko."));
                self.emit(format!("{} = icmp eq i32 {}, {}", sl, tl, some.tag));
                self.emit(format!("{} = icmp eq i32 {}, {}", sr, tr, some.tag));
                self.emit(format!("{} = xor i1 {}, true", nl, sl));
                self.emit(format!("{} = xor i1 {}, true", nr, sr));
                self.emit(format!("{} = and i1 {}, {}", lt, nl, sr));
                self.emit(format!("{} = and i1 {}, {}", gt, sl, nr));
                putus(self, lt, gt);
                // Golongannya sama: dua `None` sama, dua `Some` dibandingkan isinya.
                let (l_isi, l_usai) = (self.fresh_label("bko.isi."), self.fresh_label("bko.usai."));
                self.terminate(format!("br i1 {}, label %{}, label %{}", sl, l_isi, l_usai));
                self.start_block(l_isi);
                let st = some.payload.as_llvm_struct();
                let a = self.get_payload_field(&pl, ty, &st, 0, &isi_t);
                let b = self.get_payload_field(&pr, ty, &st, 0, &isi_t);
                self.banding_ke(slot, l_end, &isi_t, &a.text, &b.text, span)?;
                if !self.is_terminated() { self.terminate(format!("br label %{}", l_usai)); }
                self.start_block(l_usai);
                Ok(())
            }
            // Tipe tanpa urutan (enum, `Option`, struct, dict, fungsi): gagal saat jalan dengan kalimat acuan,
            // jadi `[] < []` dan keluaran sebelumnya tetap seperti di dua mesin lain.
            lain => {
                let n = self.nama_acuan(lain);
                self.panik(&crate::interpreter::pesan_banding(&n, &n));
                let lanjut = self.fresh_label("bk.mati.");
                self.start_block(lanjut);
                let _ = span;
                Ok(())
            }
        }
    }

    /// AND-kan hasil perbandingan satu komponen ke akumulator.
    pub fn dan_ke_slot(&mut self, slot: &str, komponen: &Val) {
        let lama = self.fresh("eqold.");
        self.emit(format!("{} = load i8, ptr {}", lama, slot));
        let baru = self.fresh("eqand.");
        self.emit(format!("{} = and i8 {}, {}", baru, lama, komponen.text));
        self.emit(format!("store i8 {}, ptr {}", baru, slot));
    }

    /// Bandingkan dua nilai bertipe `ty`, AND-kan hasilnya ke `slot`.
    pub fn kumpul_sama(
        &mut self,
        slot: &str,
        ty: &JrgType,
        lval: &str,
        rval: &str,
        span: Span,
    ) -> Result<(), String> {
        // Field ber-kotak: yang dibandingkan isinya, bukan alamatnya.
        if let JrgType::Kotak(t) = ty {
            let (l, r) = (self.load_place(lval, t).text, self.load_place(rval, t).text);
            return self.kumpul_sama(slot, t, &l, &r, span);
        }
        if self.lewat_bantu(ty) {
            self.sama_lewat_bantu(slot, ty, lval, rval);
            return Ok(());
        }
        match ty {
            // `() == ()` selalu benar, dan tidak ada bit apa pun untuk dibandingkan.
            JrgType::Unit | JrgType::Nil => Ok(()),

            JrgType::Tuple(elems) => {
                for (i, ety) in elems.iter().enumerate() {
                    let le = self.ambil_elemen(ty, lval, i, ety);
                    let re = self.ambil_elemen(ty, rval, i, ety);
                    self.kumpul_sama(slot, ety, &le, &re, span)?;
                }
                Ok(())
            }

            JrgType::Struct(name) => {
                let layout = self.types.structs.get(name).cloned().ok_or_else(|| {
                    super::galat::tandai(span, format!("struct `{}` tidak dikenal", name))
                })?;
                // Visibilitas field TIDAK diperiksa di sini, dan itu memang benar: yang
                // dibandingkan adalah nilainya sebagai satu kesatuan, bukan sebuah akses …
                for (i, (_, fty)) in layout.fields.iter().enumerate() {
                    let le = self.ambil_elemen(ty, lval, i, fty);
                    let re = self.ambil_elemen(ty, rval, i, fty);
                    self.kumpul_sama(slot, fty, &le, &re, span)?;
                }
                Ok(())
            }

            JrgType::Array(elem, n) => {
                let panjang = Val { text: n.to_string(), ty: JrgType::I64 };
                self.bandingkan_berurut(slot, ty, lval, rval, elem, &panjang, span)
            }

            JrgType::DictCampur(_) => {
                self.kumpul_sama(slot, &JrgType::Dict(Box::new(JrgType::Any)), lval, rval, span)
            }

            JrgType::Dict(vty) => {
                let vty = (**vty).clone();
                self.kumpul_sama_dict(slot, &vty, lval, rval, span)
            }

            JrgType::Slice(elem) => {
                // Panjang dibandingkan lebih dulu: dua slice beda panjang
                // tidak sama, dan tanpa ini loopnya akan membaca melewati
                // ujung yang lebih pendek.
                let ll = self.fresh("sll.");
                self.emit(format!("{} = extractvalue %JrgSlice {}, 1", ll, lval));
                let rl = self.fresh("srl.");
                self.emit(format!("{} = extractvalue %JrgSlice {}, 1", rl, rval));
                let sama_panjang = self.fresh("slc.");
                self.emit(format!("{} = icmp eq i64 {}, {}", sama_panjang, ll, rl));
                let sp8 = self.from_i1(&sama_panjang);
                self.dan_ke_slot(slot, &sp8);

                let panjang = Val { text: ll, ty: JrgType::I64 };
                self.bandingkan_berurut(slot, ty, lval, rval, elem, &panjang, span)
            }

            // Enum: bandingkan TAG dulu, lalu payload variant itu saja.
            JrgType::Any => {
                let lt = self.tag_any(&Val { text: lval.to_string(), ty: JrgType::Any });
                let rt = self.tag_any(&Val { text: rval.to_string(), ty: JrgType::Any });
                let l_gab = self.fresh_label("anyeq.gab.");
                // Bulat lawan pecahan: tagnya beda tapi nilainya terbanding, seperti di dua mesin lain.
                let mut angka = Vec::new();
                for (nilai, tag) in [(lval, &lt.text), (rval, &rt.text)] {
                    let tmp = self.alloca_typed("anyeqn.", &JrgType::Any);
                    self.emit(format!("store %JrgAny {}, ptr {}", nilai, tmp));
                    let (mp, w, bulat, pecah, fi, ff, d) = (self.fresh("aqm."), self.fresh("aqw."), self.fresh("aqb."),
                        self.fresh("aqp."), self.fresh("aqi."), self.fresh("aqf."), self.fresh("aqd."));
                    self.emit(format!("{} = getelementptr %JrgAny, ptr {}, i32 0, i32 1", mp, tmp));
                    self.emit(format!("{} = load i64, ptr {}", w, mp));
                    self.emit(format!("{} = icmp eq i32 {}, {}", bulat, tag, super::codegen_any::TAG_INT));
                    self.emit(format!("{} = icmp eq i32 {}, {}", pecah, tag, super::codegen_any::TAG_FLOAT));
                    self.emit(format!("{} = sitofp i64 {} to double", fi, w));
                    self.emit(format!("{} = bitcast i64 {} to double", ff, w));
                    self.emit(format!("{} = select i1 {}, double {}, double {}", d, bulat, fi, ff));
                    angka.push((bulat, pecah, d, w, ff));
                }
                let (c1, c2, campur) = (self.fresh("aqc."), self.fresh("aqc."), self.fresh("aqc."));
                self.emit(format!("{} = and i1 {}, {}", c1, angka[0].0, angka[1].1));
                self.emit(format!("{} = and i1 {}, {}", c2, angka[0].1, angka[1].0));
                self.emit(format!("{} = or i1 {}, {}", campur, c1, c2));
                let (l_camp, l_biasa) = (self.fresh_label("anyeq.camp."), self.fresh_label("anyeq.biasa."));
                self.terminate(format!("br i1 {}, label %{}, label %{}", campur, l_camp, l_biasa));
                self.start_block(l_camp);
                // Tepat, bukan lewat `sitofp` yang membulatkan di atas 2^53 (AGI-20261202-03).
                let (iv, fv, r, fs) = (self.fresh("aqi."), self.fresh("aqf."), self.fresh("aqr."), self.fresh("aqs."));
                self.emit(format!("{} = select i1 {}, i64 {}, i64 {}", iv, c1, angka[0].3, angka[1].3));
                self.emit(format!("{} = select i1 {}, double {}, double {}", fv, c1, angka[1].4, angka[0].4));
                self.ensure_extern("declare i32 @jrg_banding_if(i64, double)", "jrg_banding_if");
                self.emit(format!("{} = call i32 @jrg_banding_if(i64 {}, double {})", r, iv, fv));
                self.emit(format!("{} = icmp eq i32 {}, 0", fs, r));
                let fs8 = self.from_i1(&fs);
                self.dan_ke_slot(slot, &fs8);
                self.terminate(format!("br label %{}", l_gab));
                self.start_block(l_biasa);
                let sama_tag = self.fresh("anyeqt.");
                self.emit(format!("{} = icmp eq i32 {}, {}", sama_tag, lt.text, rt.text));
                let st8 = self.from_i1(&sama_tag);
                self.dan_ke_slot(slot, &st8);

                let l_isi = self.fresh_label("anyeq.isi.");
                self.terminate(format!(
                    "br i1 {}, label %{}, label %{}", sama_tag, l_isi, l_gab));

                self.start_block(l_isi);
                use super::codegen_any::{TAG_STR, TAG_FLOAT, TAG_SLICE, TAG_DICT, TAG_BURAM};
                let l_bur = self.fresh_label("anyeq.bur.");
                let l_str = self.fresh_label("anyeq.str.");
                let l_num = self.fresh_label("anyeq.num.");
                let l_flt = self.fresh_label("anyeq.flt.");
                let l_tolak = self.fresh_label("anyeq.tolak.");
                let l_tit = self.fresh_label("anyeq.tit.");
                self.terminate(format!(
                    "switch i32 {}, label %{} [ i32 {}, label %{} i32 {}, label %{} \
                     i32 {}, label %{} i32 {}, label %{} i32 {}, label %{} i32 9, label %{} ]",
                    lt.text, l_num, TAG_STR, l_str, TAG_FLOAT, l_flt,
                    TAG_SLICE, l_tolak, TAG_DICT, l_tolak, TAG_BURAM, l_bur, l_tit));

                let lv = Val { text: lval.to_string(), ty: JrgType::Any };
                let rv = Val { text: rval.to_string(), ty: JrgType::Any };

                // Titipan `jrgc` (tag 9): dibandingkan isinya oleh jembatan, bukan alamat kotaknya (AGI-20261120-20).
                self.start_block(l_tit);
                let pasangan = self.alloca_raw("anyeqtp.", "[2 x %JrgAny]", None);
                for (i, v) in [&lv, &rv].iter().enumerate() {
                    let p = self.fresh("anyeqtq.");
                    self.emit(format!("{} = getelementptr [2 x %JrgAny], ptr {}, i64 0, i64 {}", p, pasangan, i));
                    self.emit(format!("store %JrgAny {}, ptr {}", v.text, p));
                }
                let keluar = self.alloca_typed("anyeqto.", &JrgType::Any);
                let teks = self.intern_string("::sama");
                let (np, nl) = self.split_str(&teks);
                self.ensure_extern("declare i32 @jrg_jembatan(ptr, i64, ptr, i64, ptr)", "jrg_jembatan");
                let r = self.fresh("anyeqtr.");
                self.emit(format!("{} = call i32 @jrg_jembatan(ptr {}, i64 {}, ptr {}, i64 2, ptr {})", r, np, nl, pasangan, keluar));
                let mp = self.fresh("anyeqtm.");
                self.emit(format!("{} = getelementptr %JrgAny, ptr {}, i32 0, i32 1, i64 0", mp, keluar));
                let hasil = self.load_place(&mp, &JrgType::I64);
                let bit = self.fresh("anyeqtb.");
                self.emit(format!("{} = and i64 {}, 255", bit, hasil.text));
                self.kumpul_sama(slot, &JrgType::I64, &bit, "1", span)?;
                self.terminate(format!("br label %{}", l_gab));

                self.start_block(l_str);
                let ls = self.buka_any(&lv, &JrgType::Str, span)?;
                let rs = self.buka_any(&rv, &JrgType::Str, span)?;
                self.kumpul_sama(slot, &JrgType::Str, &ls.text, &rs.text, span)?;
                self.terminate(format!("br label %{}", l_gab));

                self.start_block(l_flt);
                let lf = self.buka_any(&lv, &JrgType::F64, span)?;
                let rf = self.buka_any(&rv, &JrgType::F64, span)?;
                self.kumpul_sama(slot, &JrgType::F64, &lf.text, &rf.text, span)?;
                self.terminate(format!("br label %{}", l_gab));

                self.start_block(l_num);
                let li = self.buka_any(&lv, &JrgType::I64, span)?;
                let ri = self.buka_any(&rv, &JrgType::I64, span)?;
                self.kumpul_sama(slot, &JrgType::I64, &li.text, &ri.text, span)?;
                self.terminate(format!("br label %{}", l_gab));

                // Tipe buram: kata-tag penuhnya harus sama, lalu isinya lewat pembanding tipenya.
                self.start_block(l_bur);
                let (lw, lp) = self.bagian_buram(&lv);
                let (rw, rp) = self.bagian_buram(&rv);
                self.pakai_sama_buram = true;
                let setipe = self.fresh("anyeqw.");
                self.emit(format!("{} = icmp eq i32 {}, {}", setipe, lw, rw));
                let (l_isi_b, l_beda) = (self.fresh_label("anyeq.buri."), self.fresh_label("anyeq.burb."));
                self.terminate(format!("br i1 {}, label %{}, label %{}", setipe, l_isi_b, l_beda));
                self.start_block(l_isi_b);
                let rb = self.fresh("anyeqb.");
                self.emit(format!("{} = call i8 @jrg_sama_buram(i32 {}, ptr {}, ptr {})", rb, lw, lp, rp));
                self.dan_ke_slot(slot, &Val { text: rb, ty: JrgType::Bool });
                self.terminate(format!("br label %{}", l_gab));
                // Dua tuple sama panjang tapi beda tipe elemen bisa saja sama isinya (`(1, 2)` lawan
                // `(1.0, 2.0)`): belum bisa dibandingkan di sini, jadi ditolak, bukan dijawab `false`.
                self.start_block(l_beda);
                let (la, ra, sp, ad, dua) = (self.fresh("aqa."), self.fresh("aqa."), self.fresh("aqa."), self.fresh("aqa."), self.fresh("aqa."));
                self.emit(format!("{} = call i32 @jrg_buram_aritas(i32 {})", la, lw));
                self.emit(format!("{} = call i32 @jrg_buram_aritas(i32 {})", ra, rw));
                self.emit(format!("{} = icmp eq i32 {}, {}", sp, la, ra));
                self.emit(format!("{} = icmp sgt i32 {}, 0", ad, la));
                self.emit(format!("{} = and i1 {}, {}", dua, sp, ad));
                let (l_tup, l_lain) = (self.fresh_label("anyeq.tup."), self.fresh_label("anyeq.lain."));
                self.terminate(format!("br i1 {}, label %{}, label %{}, !prof !0", dua, l_tup, l_lain));
                // Keduanya dibuka jadi larik bertag berisi elemennya, lalu dibandingkan seperti larik (AGI-20261120-23).
                self.start_block(l_tup);
                self.pakai_tup_larik = true;
                if !self.is_fn_emitted_or_queued("jrg_sama_daun") {
                    self.tandai_fn_terpakai("jrg_sama_daun");
                    self.antre_fn(super::codegen::KerjaFn::SamaDaun);
                }
                let (xa, xb) = (self.fresh("aqt."), self.fresh("aqt."));
                self.emit(format!("{} = call %JrgAny @jrg_tuple_ke_larik(i32 {}, ptr {})", xa, lw, lp));
                self.emit(format!("{} = call %JrgAny @jrg_tuple_ke_larik(i32 {}, ptr {})", xb, rw, rp));
                let (ta, tb) = (self.alloca_typed("aqta.", &JrgType::Any), self.alloca_typed("aqtb.", &JrgType::Any));
                self.emit(format!("store %JrgAny {}, ptr {}", xa, ta));
                self.emit(format!("store %JrgAny {}, ptr {}", xb, tb));
                self.ensure_extern("declare i8 @jrg_sama_lukis(ptr, ptr, ptr, ptr, i64)", "jrg_sama_lukis");
                let pesan = self.intern_string(
                    "membandingkan array/dict berisi nilai buram dari tempat campur tipe belum didukung backend --emit-llvm");
                let (pp, pl) = self.split_str(&pesan);
                let r = self.fresh("aqtr.");
                self.emit(format!("{} = call i8 @jrg_sama_lukis(ptr {}, ptr {}, ptr @jrg_sama_daun, ptr {}, i64 {})",
                                  r, ta, tb, pp, pl));
                self.dan_ke_slot(slot, &Val { text: r, ty: JrgType::Bool });
                self.terminate(format!("br label %{}", l_gab));
                self.start_block(l_lain);
                self.emit(format!("store i8 0, ptr {}", slot));
                self.terminate(format!("br label %{}", l_gab));

                // Array/dict: dijelajahi `jrg_sama_lukis` (C, tanpa rekursi), daunnya `@jrg_sama_daun`.
                self.start_block(l_tolak);
                if !self.is_fn_emitted_or_queued("jrg_sama_daun") {
                    self.tandai_fn_terpakai("jrg_sama_daun");
                    self.antre_fn(super::codegen::KerjaFn::SamaDaun);
                }
                self.ensure_extern("declare i8 @jrg_sama_lukis(ptr, ptr, ptr, ptr, i64)", "jrg_sama_lukis");
                let pesan = self.intern_string(
                    "membandingkan array/dict berisi nilai buram dari tempat campur tipe belum didukung backend --emit-llvm");
                let (pp, pl) = (self.fresh("aqpp."), self.fresh("aqpl."));
                self.emit(format!("{} = extractvalue %JrgStr {}, 0", pp, pesan.text));
                self.emit(format!("{} = extractvalue %JrgStr {}, 1", pl, pesan.text));
                let (ta, tb) = (self.alloca_typed("aqla.", &JrgType::Any), self.alloca_typed("aqlb.", &JrgType::Any));
                self.emit(format!("store %JrgAny {}, ptr {}", lval, ta));
                self.emit(format!("store %JrgAny {}, ptr {}", rval, tb));
                let r = self.fresh("aqlr.");
                self.emit(format!("{} = call i8 @jrg_sama_lukis(ptr {}, ptr {}, ptr @jrg_sama_daun, ptr {}, i64 {})",
                                  r, ta, tb, pp, pl));
                self.dan_ke_slot(slot, &Val { text: r, ty: JrgType::Bool });
                self.terminate(format!("br label %{}", l_gab));

                self.start_block(l_gab);
                Ok(())
            }

            JrgType::Enum(nama) => {
                let layout = self.types.enums.get(nama).cloned().ok_or_else(|| {
                    super::galat::tandai(span, format!("enum `{}` tidak dikenal", nama))
                })?;
                let lp = self.alloca_typed("eqle.", ty);
                self.emit(format!("store {} {}, ptr {}", ty.llvm_ty(), lval, lp));
                let rp = self.alloca_typed("eqre.", ty);
                self.emit(format!("store {} {}, ptr {}", ty.llvm_ty(), rval, rp));

                let ltp = self.fresh("eqlt.");
                self.emit(format!("{} = getelementptr {}, ptr {}, i32 0, i32 0", ltp, ty.llvm_ty(), lp));
                let lt = self.fresh("eqltv.");
                self.emit(format!("{} = load i32, ptr {}", lt, ltp));
                let rtp = self.fresh("eqrt.");
                self.emit(format!("{} = getelementptr {}, ptr {}, i32 0, i32 0", rtp, ty.llvm_ty(), rp));
                let rt = self.fresh("eqrtv.");
                self.emit(format!("{} = load i32, ptr {}", rt, rtp));
                let sama_tag = self.fresh("eqet.");
                self.emit(format!("{} = icmp eq i32 {}, {}", sama_tag, lt, rt));
                let st8 = self.from_i1(&sama_tag);
                self.dan_ke_slot(slot, &st8);

                let berpayload: Vec<_> = layout.variants.iter()
                    .filter(|v| !v.payload.field_types().is_empty())
                    .cloned().collect();
                if berpayload.is_empty() {
                    return Ok(());
                }

                let pilih_lbl = self.fresh_label("eq.enum.pilih.");
                let gabung_lbl = self.fresh_label("eq.enum.gabung.");
                self.terminate(format!(
                    "br i1 {}, label %{}, label %{}", sama_tag, pilih_lbl, gabung_lbl));

                self.start_block(pilih_lbl);
                let label_var: Vec<String> = berpayload.iter()
                    .map(|v| self.fresh_label(&format!("eq.enum.{}.", v.name.to_lowercase())))
                    .collect();
                let kasus: Vec<String> = berpayload.iter().zip(&label_var)
                    .map(|(v, l)| format!("i32 {}, label %{}", v.tag, l))
                    .collect();
                self.terminate(format!(
                    "switch i32 {}, label %{} [ {} ]", lt, gabung_lbl, kasus.join(" ")));

                for (v, lbl) in berpayload.iter().zip(&label_var) {
                    self.start_block(lbl.clone());
                    let ps = v.payload.as_llvm_struct();
                    let lb = self.fresh("eqlb.");
                    self.emit(format!("{} = getelementptr {}, ptr {}, i32 0, i32 1", lb, ty.llvm_ty(), lp));
                    let rb = self.fresh("eqrb.");
                    self.emit(format!("{} = getelementptr {}, ptr {}, i32 0, i32 1", rb, ty.llvm_ty(), rp));
                    for (i, fty) in v.payload.field_types().iter().enumerate() {
                        let lfp = self.fresh("eqlf.");
                        self.emit(format!("{} = getelementptr {}, ptr {}, i32 0, i32 {}", lfp, ps, lb, i));
                        let lf = self.load_place(&lfp, fty).text;
                        let rfp = self.fresh("eqrf.");
                        self.emit(format!("{} = getelementptr {}, ptr {}, i32 0, i32 {}", rfp, ps, rb, i));
                        let rf = self.load_place(&rfp, fty).text;
                        self.kumpul_sama(slot, &fty.tanpa_kotak(), &lf, &rf, span)?;
                    }
                    self.terminate(format!("br label %{}", gabung_lbl));
                }

                self.start_block(gabung_lbl);
                Ok(())
            }

            // Sisa tipe sudah ditangani `cmp_binop` sebelum sampai ke sini,
            // tapi bisa muncul sebagai ELEMEN sebuah agregat, jadi jalurnya
            // dipanggil balik — bukan diduplikasi.
            _ => {
                let l = Val { text: lval.to_string(), ty: ty.clone() };
                let r = Val { text: rval.to_string(), ty: ty.clone() };
                let c = self.cmp_binop_pub_entry(&BinaryOp::Eq, &l, &r, span)?;
                self.dan_ke_slot(slot, &c);
                Ok(())
            }
        }
    }

    /// `extractvalue` satu komponen agregat pada indeks tetap.
    fn ambil_elemen(&mut self, agg_ty: &JrgType, agg: &str, idx: usize, _elem_ty: &JrgType) -> String {
        let r = self.fresh("eqel.");
        self.emit(format!(
            "{} = extractvalue {} {}, {}",
            r, agg_ty.llvm_ty(), agg, idx
        ));
        r
    }

    /// Bandingkan `panjang` elemen berurutan dari dua agregat, lewat loop.
    fn bandingkan_berurut(
        &mut self,
        slot: &str,
        agg_ty: &JrgType,
        lval: &str,
        rval: &str,
        elem: &JrgType,
        panjang: &Val,
        span: Span,
    ) -> Result<(), String> {
        let (lbase, rbase) = match agg_ty {
            JrgType::Slice(_) => {
                let lp = self.fresh("slp.");
                self.emit(format!("{} = extractvalue %JrgSlice {}, 0", lp, lval));
                let rp = self.fresh("srp.");
                self.emit(format!("{} = extractvalue %JrgSlice {}, 0", rp, rval));
                (lp, rp)
            }
            _ => {
                let ls = self.alloca_typed("eqls.", agg_ty);
                self.emit(format!("store {} {}, ptr {}", agg_ty.llvm_ty(), lval, ls));
                let rs = self.alloca_typed("eqrs.", agg_ty);
                self.emit(format!("store {} {}, ptr {}", agg_ty.llvm_ty(), rval, rs));
                (ls, rs)
            }
        };

        let iv = self.alloca_raw("eqi.", "i64", Some(8));
        self.emit(format!("store i64 0, ptr {}", iv));

        let cond_lbl = self.fresh_label("eq.cond.");
        let body_lbl = self.fresh_label("eq.body.");
        let end_lbl = self.fresh_label("eq.end.");
        self.terminate(format!("br label %{}", cond_lbl));

        self.start_block(cond_lbl.clone());
        let i = self.fresh("eqiv.");
        self.emit(format!("{} = load i64, ptr {}", i, iv));
        let belum_habis = self.fresh("eqlt.");
        self.emit(format!("{} = icmp slt i64 {}, {}", belum_habis, i, panjang.text));
        // Keluar juga kalau sudah terbukti berbeda.
        let acc = self.fresh("eqa.");
        self.emit(format!("{} = load i8, ptr {}", acc, slot));
        let masih_sama = self.fresh("eqas.");
        self.emit(format!("{} = icmp eq i8 {}, 1", masih_sama, acc));
        let lanjut = self.fresh("eqgo.");
        self.emit(format!("{} = and i1 {}, {}", lanjut, belum_habis, masih_sama));
        self.terminate(format!("br i1 {}, label %{}, label %{}", lanjut, body_lbl, end_lbl));

        self.start_block(body_lbl);
        let lep = self.fresh("eqlp.");
        let rep = self.fresh("eqrp.");
        match agg_ty {
            // Slice: `lbase` sudah pointer ke elemen pertama.
            JrgType::Slice(_) => {
                self.emit(format!("{} = getelementptr {}, ptr {}, i64 {}", lep, elem.llvm_ty(), lbase, i));
                self.emit(format!("{} = getelementptr {}, ptr {}, i64 {}", rep, elem.llvm_ty(), rbase, i));
            }
            // Array tetap: `lbase` pointer ke seluruh array, jadi butuh
            // indeks nol dulu untuk masuk ke dalamnya.
            _ => {
                self.emit(format!("{} = getelementptr {}, ptr {}, i64 0, i64 {}", lep, agg_ty.llvm_ty(), lbase, i));
                self.emit(format!("{} = getelementptr {}, ptr {}, i64 0, i64 {}", rep, agg_ty.llvm_ty(), rbase, i));
            }
        }
        let le = self.fresh("eqle.");
        self.emit(format!("{} = load {}, ptr {}", le, elem.llvm_ty(), lep));
        let re = self.fresh("eqre.");
        self.emit(format!("{} = load {}, ptr {}", re, elem.llvm_ty(), rep));

        self.kumpul_sama(slot, elem, &le, &re, span)?;

        let inext = self.fresh("eqin.");
        self.emit(format!("{} = add i64 {}, 1", inext, i));
        self.emit(format!("store i64 {}, ptr {}", inext, iv));
        if !self.is_terminated() {
            self.terminate(format!("br label %{}", cond_lbl));
        }

        self.start_block(end_lbl);
        Ok(())
    }

    /// `@tup.larik.N(ptr) -> %JrgAny`: tuple buram ke-N sebagai larik bertag berisi elemennya; yang bukan tuple nil.
    pub(crate) fn pancarkan_tup_larik(&mut self, no: usize) -> Result<(), String> {
        let t = self.tipe_buram[no].clone();
        let nol = Span { lo: crate::lexer::BytePos(0), hi: crate::lexer::BytePos(0), file_id: 0 };
        self.mulai_fungsi_kosong(JrgType::Any);
        let k = match &t {
            JrgType::Tuple(ts) if !ts.is_empty() => {
                let n = ts.len().to_string();
                let buf = self.buffer_baru(&n, &JrgType::Any);
                for (i, et) in ts.iter().enumerate() {
                    let gp = self.fresh("tupl.");
                    self.emit(format!("{} = getelementptr {}, ptr %p, i32 0, i32 {}", gp, t.llvm_ty(), i));
                    let x = self.load_place(&gp, et);
                    let x = self.kotak_any(&x, nol)?;
                    let dp = self.fresh("tupl.");
                    self.emit(format!("{} = getelementptr %JrgAny, ptr {}, i64 {}", dp, buf, i));
                    self.emit(format!("store %JrgAny {}, ptr {}", x.text, dp));
                }
                let sl = self.rakit_slice(&buf, &n, &JrgType::Any);
                self.kotak_any(&sl, nol)?
            }
            _ => Val { text: "zeroinitializer".into(), ty: JrgType::Any },
        };
        self.terminate(format!("ret %JrgAny {}", k.text));
        let badan = self.take_function_body();
        self.tambah_definisi(format!("define internal %JrgAny @tup.larik.{}(ptr %p) {{\n{}}}\n", no + 1, badan));
        self.selesai_fungsi_kosong();
        Ok(())
    }

    /// `@jrg_tuple_ke_larik(kata, p)`: pemilih `@tup.larik.N` menurut kata-tag buramnya.
    pub(crate) fn definisi_tup_larik(&self) -> String {
        let mut s = String::from("define internal %JrgAny @jrg_tuple_ke_larik(i32 %w, ptr %p) {\nentry:\n  switch i32 %w, label %lain [");
        let mut badan = String::new();
        for i in 0..self.tup_terpancar {
            s.push_str(&format!(" i32 {}, label %b{}", super::codegen_any::TAG_BURAM | ((i as i32 + 1) << 8), i + 1));
            badan.push_str(&format!("b{0}:\n  %r{0} = call %JrgAny @tup.larik.{0}(ptr %p)\n  ret %JrgAny %r{0}\n", i + 1));
        }
        format!("{} ]\n{}lain:\n  ret %JrgAny zeroinitializer\n}}\n", s, badan)
    }
}
