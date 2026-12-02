// src/xml_inti.rs — `xml::` atas nilai netral `NilaiK`, tanpa `std`. SALINAN PERSISNYA di `runtime/src/xml_inti.rs`,
// dijaga tes: interpreter, VM dan jembatan mini runtime LLVM (kernel `--bebas`) memakai satu pengurai dan penulis.
// DTD ditolak utuh (XXE, ledakan entitas); sarang, atribut ganda, rujukan karakter dan nama yang menyisipkan markup diperiksa.
use alloc::collections::BTreeSet;
use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec;
use alloc::vec::Vec;
use crate::nilai_k::{Keluar, NilaiK};

/// Sarang elemen paling dalam, sama dengan batas sarang pengurai JRG.
pub const MAKS_SARANG: usize = 256;

/// Satu simpul hasil urai: elemen (nama, atribut urut tulis, anak) atau teks.
#[derive(Debug, PartialEq)]
pub enum Simpul { Elemen(String, Vec<(String, String)>, Vec<Simpul>), Teks(String) }

struct Pengurai<'a> { s: &'a str, i: usize }

/// Karakter yang boleh muncul di dokumen XML 1.0 (`Char`): tanpa kendali selain tab/baris, tanpa surrogate, U+FFFE/FFFF.
fn char_xml(c: char) -> bool {
    matches!(c, '\t' | '\n' | '\r' | '\u{20}'..='\u{D7FF}' | '\u{E000}'..='\u{FFFD}' | '\u{10000}'..='\u{10FFFF}')
}

fn awal_nama(c: char) -> bool { c.is_alphabetic() || c == '_' || c == ':' }
fn isi_nama(c: char) -> bool { awal_nama(c) || c.is_alphanumeric() || matches!(c, '-' | '.' | '\u{B7}') }

/// Nama elemen atau atribut yang sah — dipakai pengurai DAN penulis, jadi `a onload=x` tidak pernah jadi nama.
pub fn nama_sah(n: &str) -> bool {
    let mut c = n.chars();
    c.next().map_or(false, awal_nama) && c.all(isi_nama)
}

impl<'a> Pengurai<'a> {
    fn sisa(&self) -> &'a str { &self.s[self.i..] }
    fn mulai(&self, t: &str) -> bool { self.sisa().starts_with(t) }

    /// Baris dan kolom posisi kini (kolom dihitung karakter), untuk kalimat galat.
    fn galat(&self, pesan: &str) -> String {
        let depan = &self.s[..self.i];
        let baris = depan.matches('\n').count() + 1;
        let kolom = depan.rsplit('\n').next().unwrap_or("").chars().count() + 1;
        format!("baris {} kolom {}: {}", baris, kolom, pesan)
    }

    fn lewati_spasi(&mut self) {
        while let Some(c) = self.sisa().chars().next() {
            if matches!(c, ' ' | '\t' | '\n' | '\r') { self.i += 1 } else { break }
        }
    }

    fn nama(&mut self) -> Result<String, String> {
        let mulai = self.i;
        let mut c = self.sisa().char_indices();
        match c.next() {
            Some((_, a)) if awal_nama(a) => {}
            _ => return Err(self.galat("harusnya ada nama di sini")),
        }
        let akhir = c.find(|(_, x)| !isi_nama(*x)).map_or(self.sisa().len(), |(k, _)| k);
        self.i += akhir;
        Ok(self.s[mulai..self.i].to_string())
    }

    /// `&lt;` dan kawan-kawan, `&#65;`, `&#x41;` — entitas lain tidak ada, karena DTD tidak didukung.
    /// Isi CDATA, komentar dan PI juga `Char` XML 1.0, seperti teks dan atribut (AGI-20261119-27).
    fn isi_sah(&self, dari: usize, sampai: usize) -> Result<(), String> {
        match self.sisa()[dari..sampai].chars().find(|c| !char_xml(*c)) {
            Some(c) => Err(self.galat(&format!("karakter U+{:04X} tidak boleh ada di XML", c as u32))),
            None => Ok(()),
        }
    }

    fn rujukan(&mut self, keluar: &mut String) -> Result<(), String> {
        let akhir = self.sisa().find(';').filter(|k| *k <= 12)
            .ok_or_else(|| self.galat("`&` tanpa `;` penutup — tulis `&amp;` untuk tanda & biasa"))?;
        let isi = &self.sisa()[1..akhir];
        let c = match isi {
            "lt" => '<', "gt" => '>', "amp" => '&', "quot" => '"', "apos" => '\'',
            // XML 1.0 cuma `[0-9]+`/`[0-9a-fA-F]+`: `from_str_radix`/`parse` Rust menerima `+` (AGI-20261119-27).
            _ if isi.starts_with("#x") && !isi[2..].bytes().all(|b| b.is_ascii_hexdigit()) || isi.starts_with("#x") && isi.len() == 2 =>
                return Err(self.galat(&format!("`&{};` bukan karakter XML yang sah", isi))),
            _ if isi.starts_with('#') && !isi.starts_with("#x") && (isi.len() == 1 || !isi[1..].bytes().all(|b| b.is_ascii_digit())) =>
                return Err(self.galat(&format!("`&{};` bukan karakter XML yang sah", isi))),
            _ if isi.starts_with("#x") => u32::from_str_radix(&isi[2..], 16).ok().and_then(char::from_u32)
                .filter(|c| char_xml(*c)).ok_or_else(|| self.galat(&format!("`&{};` bukan karakter XML yang sah", isi)))?,
            _ if isi.starts_with('#') => isi[1..].parse::<u32>().ok().and_then(char::from_u32)
                .filter(|c| char_xml(*c)).ok_or_else(|| self.galat(&format!("`&{};` bukan karakter XML yang sah", isi)))?,
            _ => return Err(self.galat(&format!("entitas `&{};` tidak dikenal — cuma lt, gt, amp, quot, apos dan \
                                                 rujukan angka (`&#65;`); entitas buatan butuh DTD, yang ditolak", isi))),
        };
        keluar.push(c);
        self.i += akhir + 1;
        Ok(())
    }

    fn nilai_atribut(&mut self) -> Result<String, String> {
        let kutip = match self.sisa().chars().next() {
            Some(q @ ('"' | '\'')) => q,
            _ => return Err(self.galat("nilai atribut harus diapit tanda kutip")),
        };
        self.i += 1;
        let mut v = String::new();
        loop {
            let Some(c) = self.sisa().chars().next() else { return Err(self.galat("nilai atribut tidak ditutup")) };
            match c {
                _ if c == kutip => { self.i += 1; return Ok(v); }
                '<' => return Err(self.galat("`<` di dalam nilai atribut — tulis `&lt;`")),
                '&' => self.rujukan(&mut v)?,
                // Normalisasi nilai atribut XML 1.0: tab dan baris baru jadi spasi.
                '\t' | '\n' | '\r' => { v.push(' '); self.i += 1; }
                _ if !char_xml(c) => return Err(self.galat(&format!("karakter U+{:04X} tidak boleh ada di XML", c as u32))),
                _ => { v.push(c); self.i += c.len_utf8(); }
            }
        }
    }

    /// Komentar, PI, dan (di prolog) deklarasi `<?xml ..?>`; `<!DOCTYPE` ditolak di mana pun.
    fn lewati_lain(&mut self) -> Result<bool, String> {
        if self.mulai("<!--") {
            let k = self.sisa()[4..].find("--").ok_or_else(|| self.galat("komentar tidak ditutup"))?;
            if !self.sisa()[4 + k..].starts_with("-->") { return Err(self.galat("`--` di dalam komentar")); }
            self.isi_sah(4, 4 + k)?;
            self.i += 4 + k + 3;
            return Ok(true);
        }
        if self.mulai("<?") {
            // Dicari sesudah `<?`: `<?>` dulu tertutup oleh `?` pembukanya sendiri (AGI-20261119-27).
            let k = 2 + self.sisa()[2..].find("?>").ok_or_else(|| self.galat("instruksi pemrosesan tidak ditutup"))?;
            let isi = &self.sisa()[2..k];
            let target = isi.split(|c: char| matches!(c, ' ' | '\t' | '\n' | '\r')).next().unwrap_or("");
            if !nama_sah(target) { return Err(self.galat("instruksi pemrosesan tanpa nama target yang sah (`<?nama ...?>`)")); }
            self.isi_sah(2, k)?;
            self.i += k + 2;
            return Ok(true);
        }
        if self.mulai("<!DOCTYPE") || self.mulai("<!ENTITY") {
            return Err(self.galat("DTD (`<!DOCTYPE`) ditolak: lewat DTD sebuah dokumen bisa membaca berkas atau \
                                   jaringan (XXE) dan mengembang jutaan kali lipat (ledakan entitas)"));
        }
        Ok(false)
    }

    fn elemen(&mut self, kedalaman: usize) -> Result<Simpul, String> {
        if kedalaman > MAKS_SARANG {
            return Err(self.galat(&format!("elemen bersarang lebih dari {} tingkat", MAKS_SARANG)));
        }
        self.i += 1; // `<`
        let nama = self.nama()?;
        let mut atribut: Vec<(String, String)> = Vec::new();
        // Kembar diperiksa lewat himpunan: memindai `atribut` tiap kali kuadrat (160 ribu atribut 34 dtk, AMAN-42).
        let mut terlihat: BTreeSet<String> = BTreeSet::new();
        loop {
            let ada_spasi = self.sisa().starts_with(|c: char| c.is_whitespace());
            self.lewati_spasi();
            if self.mulai("/>") { self.i += 2; return Ok(Simpul::Elemen(nama, atribut, Vec::new())); }
            if self.mulai(">") { self.i += 1; break; }
            if !ada_spasi { return Err(self.galat("harusnya ada spasi sebelum atribut")); }
            let a = self.nama()?;
            self.lewati_spasi();
            if !self.mulai("=") { return Err(self.galat(&format!("atribut `{}` tanpa `=`", a))); }
            self.i += 1;
            self.lewati_spasi();
            let v = self.nilai_atribut()?;
            if !terlihat.insert(a.clone()) {
                return Err(self.galat(&format!("atribut `{}` ditulis dua kali di `<{}>`", a, nama)));
            }
            atribut.push((a, v));
        }
        let mut anak = Vec::new();
        let mut teks = String::new();
        loop {
            if self.i >= self.s.len() { return Err(self.galat(&format!("`<{}>` tidak ditutup", nama))); }
            if self.mulai("</") {
                if !teks.is_empty() { anak.push(Simpul::Teks(core::mem::take(&mut teks))); }
                self.i += 2;
                let tutup = self.nama()?;
                if tutup != nama {
                    return Err(self.galat(&format!("`</{}>` menutup `<{}>`", tutup, nama)));
                }
                self.lewati_spasi();
                if !self.mulai(">") { return Err(self.galat("harusnya `>` di sini")); }
                self.i += 1;
                return Ok(Simpul::Elemen(nama, atribut, anak));
            }
            if self.mulai("<![CDATA[") {
                let k = self.sisa().find("]]>").ok_or_else(|| self.galat("CDATA tidak ditutup"))?;
                self.isi_sah(9, k)?;
                teks.push_str(&self.sisa()[9..k]);
                self.i += k + 3;
                continue;
            }
            if self.lewati_lain()? { continue; }
            let c = self.sisa().chars().next().unwrap();
            match c {
                '<' => {
                    if !teks.is_empty() { anak.push(Simpul::Teks(core::mem::take(&mut teks))); }
                    anak.push(self.elemen(kedalaman + 1)?);
                }
                '&' => self.rujukan(&mut teks)?,
                _ if self.mulai("]]>") => return Err(self.galat("`]]>` di luar CDATA — tulis `]]&gt;`")),
                _ if !char_xml(c) => return Err(self.galat(&format!("karakter U+{:04X} tidak boleh ada di XML", c as u32))),
                _ => { teks.push(c); self.i += c.len_utf8(); }
            }
        }
    }
}

/// Urai satu dokumen: prolog (deklarasi, komentar, PI), tepat satu elemen akar, lalu cuma komentar/PI/spasi.
pub fn urai(s: &str) -> Result<Simpul, String> {
    let mut p = Pengurai { s: s.strip_prefix('\u{FEFF}').unwrap_or(s), i: 0 };
    loop { p.lewati_spasi(); if !p.lewati_lain()? { break } }
    if !p.mulai("<") { return Err(p.galat("dokumen XML harus diawali satu elemen")); }
    let akar = p.elemen(1)?;
    loop { p.lewati_spasi(); if !p.lewati_lain()? { break } }
    if p.i < p.s.len() { return Err(p.galat("ada isi sesudah elemen akar — dokumen XML cuma punya satu akar")); }
    Ok(akar)
}

/// Escape teks (`&`, `<`, `>`) atau nilai atribut (juga `"` dan tab/baris, supaya terbaca kembali utuh).
pub fn escape(t: &str, atribut: bool) -> String {
    let mut o = String::with_capacity(t.len());
    for c in t.chars() {
        match c {
            '&' => o.push_str("&amp;"), '<' => o.push_str("&lt;"), '>' => o.push_str("&gt;"),
            '"' if atribut => o.push_str("&quot;"),
            '\t' if atribut => o.push_str("&#9;"), '\n' if atribut => o.push_str("&#10;"), '\r' => o.push_str("&#13;"),
            _ => o.push(c),
        }
    }
    o
}

/// Nama yang dilayani inti ini, untuk jembatan mini dan codegen.
pub const NAMA: &[&str] = &["xml::parse", "xml::stringify", "xml::escape"];

fn dict(field: Vec<(String, NilaiK)>) -> NilaiK { NilaiK::Struktur { nama: "dict".to_string(), field, tampil: String::new() } }

fn ke_nilai(s: Simpul) -> NilaiK {
    match s {
        Simpul::Teks(t) => NilaiK::Str(t),
        Simpul::Elemen(n, a, anak) => dict(vec![
            ("nama".to_string(), NilaiK::Str(n)),
            ("atribut".to_string(), dict(a.into_iter().map(|(k, v)| (k, NilaiK::Str(v))).collect())),
            ("anak".to_string(), NilaiK::Larik { isi: anak.into_iter().map(ke_nilai).collect(), tampil: String::new() }),
        ]),
    }
}

/// Tulisan sebuah nilai atribut: teks apa adanya, selain itu tampilannya. `None` kalau tampilan wadahnya tidak dibawa
/// (jembatan mini tidak menyusunnya) — pemanggilnya menyerahkan ke jembatan, tidak menulis teks kosong.
fn isi_atribut(v: &NilaiK) -> Option<String> {
    match v {
        NilaiK::Str(s) => Some(s.clone()),
        NilaiK::Struktur { tampil, .. } | NilaiK::Larik { tampil, .. } | NilaiK::Tupel { tampil, .. }
        | NilaiK::Lain { tampil, .. } if tampil.is_empty() => None,
        lain => Some(lain.tampil()),
    }
}

/// Tulis kembali sebuah simpul (dict ber-`nama`/`atribut`/`anak`, atau teks). Yang tidak bisa jadi XML sah ditolak;
/// `Ok(false)` kalau ada nilai atribut yang tampilannya tidak dibawa.
fn tulis(v: &NilaiK, keluar: &mut String, kedalaman: usize) -> Result<bool, String> {
    if kedalaman > MAKS_SARANG { return Err(format!("simpul bersarang lebih dari {} tingkat", MAKS_SARANG)); }
    let f = match v {
        NilaiK::Str(t) => {
            if let Some(c) = t.chars().find(|c| !char_xml(*c)) {
                return Err(format!("teks memuat U+{:04X}, yang tidak bisa ditulis di XML", c as u32));
            }
            keluar.push_str(&escape(t, false));
            return Ok(true);
        }
        NilaiK::Struktur { nama, .. } if nama == "dict" => v,
        lain => return Err(format!("simpul harus dict {{nama, atribut, anak}} atau teks, dapat `{}`", lain.nama_tipe())),
    };
    let nama = match f.field("nama") {
        Some(NilaiK::Str(n)) if nama_sah(n) => n.clone(),
        Some(NilaiK::Str(n)) => return Err(format!("`{}` bukan nama elemen XML yang sah", n)),
        _ => return Err("simpul tanpa `nama` berupa teks".into()),
    };
    keluar.push('<');
    keluar.push_str(&nama);
    match f.field("atribut") {
        None | Some(NilaiK::Nil) => {}
        Some(NilaiK::Struktur { nama: d, field, .. }) if d == "dict" => {
            let mut kunci: Vec<&(String, NilaiK)> = field.iter().collect();
            kunci.sort_by(|a, b| a.0.cmp(&b.0));
            for (k, x) in kunci {
                if !nama_sah(k) { return Err(format!("`{}` bukan nama atribut XML yang sah", k)); }
                let Some(isi) = isi_atribut(x) else { return Ok(false) };
                if let Some(c) = isi.chars().find(|c| !char_xml(*c)) {
                    return Err(format!("atribut `{}` memuat U+{:04X}, yang tidak bisa ditulis di XML", k, c as u32));
                }
                keluar.push_str(&format!(" {}=\"{}\"", k, escape(&isi, true)));
            }
        }
        Some(lain) => return Err(format!("`atribut` harus dict, dapat `{}`", lain.nama_tipe())),
    }
    let anak: &[NilaiK] = match f.field("anak") {
        None | Some(NilaiK::Nil) => &[],
        Some(NilaiK::Larik { isi, .. }) => isi,
        Some(lain) => return Err(format!("`anak` harus array, dapat `{}`", lain.nama_tipe())),
    };
    if anak.is_empty() { keluar.push_str("/>"); return Ok(true); }
    keluar.push('>');
    for a in anak { if !tulis(a, keluar, kedalaman + 1)? { return Ok(false); } }
    keluar.push_str(&format!("</{}>", nama));
    Ok(true)
}

fn teks_arg<'a>(a: &'a [NilaiK], nama: &str) -> Result<&'a str, String> {
    match a.first() {
        Some(NilaiK::Str(s)) => Ok(s),
        Some(lain) => Err(format!("{}: argumen ke-1 harus string, dapat `{}`", nama, lain.nama_tipe())),
        None => Err(format!("{}: argumen ke-1 wajib diisi", nama)),
    }
}

/// `xml::parse(teks)` → `Result<dict>` (akar `{nama, atribut, anak}`); `xml::stringify(simpul)` → `Result<string>`,
/// atribut urut nama; `xml::escape(teks)` → `string`, aman di teks maupun atribut berkutip ganda. `None` kalau bukan
/// milik inti ini, atau ada nilai atribut yang tampilannya tidak dibawa.
pub fn panggil(nama: &str, a: &[NilaiK]) -> Option<Result<Keluar, String>> {
    Some(match nama {
        "xml::parse" => teks_arg(a, nama).map(|t| match urai(t) {
            Ok(s) => Keluar::Ok(ke_nilai(s)),
            Err(e) => Keluar::Err(NilaiK::Str(format!("xml::parse: {}", e))),
        }),
        "xml::stringify" => match a.first() {
            None => Err("xml::stringify: argumen ke-1 wajib diisi".into()),
            Some(v) => {
                let mut o = String::new();
                match tulis(v, &mut o, 1) {
                    Ok(false) => return None,
                    Ok(true) => Ok(Keluar::Ok(NilaiK::Str(o))),
                    Err(e) => Ok(Keluar::Err(NilaiK::Str(format!("xml::stringify: {}", e)))),
                }
            }
        },
        "xml::escape" => teks_arg(a, nama).map(|t| Keluar::Nilai(NilaiK::Str(escape(t, true)))),
        _ => return None,
    })
}
