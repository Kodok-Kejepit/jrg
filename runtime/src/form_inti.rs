// src/form_inti.rs — badan formulir (`dok::form`, `dok::multipart`), nama berkas unggahan, jalur lokal, `Host`
// (`dok::host_check`) atas nilai netral `NilaiK`, tanpa `std`. SALINAN PERSISNYA di `runtime/src/form_inti.rs`, dijaga
// tes. Bentuk yang dibaca lain oleh pengurai lain (kelas pengurai multipart bahasa lain) jadi `Err`, bukan ditebak.
use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec;
use alloc::vec::Vec;
use crate::nilai_k::{byte_dari, larik_byte, Keluar, NilaiK};

/// Nama yang dilayani inti ini, untuk jembatan mini dan codegen.
pub const NAMA: &[&str] = &["dok::form", "dok::multipart", "dok::berkas_aman", "dok::host_check"];

/// Jalankan builtin bernama `nama`; `None` kalau bukan milik inti ini.
pub fn panggil(nama: &str, a: &[NilaiK]) -> Option<Result<Keluar, String>> {
    Some(match nama {
        "dok::form" => form(a),
        "dok::multipart" => multipart(a),
        "dok::berkas_aman" => berkas_aman(a),
        "dok::host_check" => host_check(a),
        _ => return None,
    })
}

/// Sama dengan `interpreter::pesan_arg_harus_teks`, yang tidak bisa dipanggil dari `no_std` (dijaga tes).
pub fn pesan_arg_harus_teks(nama: &str, peran: &str, dapat: &str) -> String {
    format!("{}: {} harus string, dapat `{}` — kalau yang dimaksud memang bentuk \
             TAMPILANNYA, tulis `str(x)` dulu", nama, peran, dapat)
}

/// Bagian multipart paling banyak (kelas CVE-2023-24536 Go `mime/multipart`, CVE-2023-25577 Werkzeug).
pub const MAKS_BAGIAN: usize = 1000;
/// Kepala satu bagian paling besar, dalam byte, dan paling banyak barisnya.
pub const MAKS_KEPALA_BAGIAN: usize = 8 * 1024;
const MAKS_BARIS_KEPALA: usize = 16;

fn ladang<'a>(v: &'a NilaiK, nama: &str) -> Option<&'a NilaiK> { v.field(nama) }

fn dict(isi: Vec<(&str, NilaiK)>) -> NilaiK {
    NilaiK::Struktur { nama: "dict".to_string(), field: isi.into_iter().map(|(k, v)| (k.to_string(), v)).collect(), tampil: String::new() }
}

fn teks(s: String) -> NilaiK { NilaiK::Str(s) }

/// Permintaan dari `dok::serve`, atau dict ber-`headers` yang ditulis tes handler.
fn req_arg<'a>(a: &'a [NilaiK], nama: &str) -> Result<&'a NilaiK, String> {
    match a.first() {
        Some(v @ NilaiK::Struktur { nama: n, .. }) if n == "DokRequest" || n == "dict" => Ok(v),
        Some(lain) => Err(format!("{}: argumen ke-1 harus request (`DokRequest`, atau dict ber-`headers`), dapat `{}`",
                                  nama, lain.nama_tipe())),
        None => Err(format!("{}: argumen ke-1 wajib diisi", nama)),
    }
}

/// Nilai kepala `nama` (huruf apa pun); dua kepala bernama sama jadi `Err` — server lain bisa memilih yang lain.
fn kepala(req: &NilaiK, nama: &str) -> Result<Option<String>, String> {
    let mut ketemu = None;
    if let Some(NilaiK::Larik { isi: hs, .. }) = ladang(req, "headers") {
        for h in hs.iter() {
            let NilaiK::Tupel { isi: t, .. } = h else { continue };
            let (Some(NilaiK::Str(k)), Some(NilaiK::Str(v))) = (t.get(0), t.get(1)) else { continue };
            if !k.eq_ignore_ascii_case(nama) { continue; }
            if ketemu.is_some() { return Err(format!("kepala `{}` dikirim dua kali — ambigu, ditolak", nama)); }
            ketemu = Some(v.clone());
        }
    }
    Ok(ketemu)
}

/// Badan sebagai byte: `body` kalau teks, `body_bytes` kalau bukan.
fn badan(req: &NilaiK) -> Result<Vec<u8>, String> {
    match (ladang(req, "body"), ladang(req, "body_bytes")) {
        (Some(NilaiK::Str(s)), _) => Ok(s.as_bytes().to_vec()),
        (_, Some(NilaiK::Larik { isi: b, .. })) => byte_dari(b, "body_bytes"),
        _ => Ok(Vec::new()),
    }
}

/// `tipe/sub; k=v; k="v"` → (tipe huruf kecil, parameter); parameter kembar jadi `Err`.
fn urai_jenis(s: &str) -> Result<(String, Vec<(String, String)>), String> {
    let mut it = s.splitn(2, ';');
    let jenis = it.next().unwrap_or("").trim().to_ascii_lowercase();
    let mut ps: Vec<(String, String)> = Vec::new();
    let mut sisa = it.next().unwrap_or("");
    loop {
        sisa = sisa.trim_start_matches([' ', '\t', ';']);
        if sisa.is_empty() { break; }
        let eq = sisa.find('=').ok_or_else(|| format!("parameter `{}` tanpa `=`", sisa.trim()))?;
        let k = sisa[..eq].trim().to_ascii_lowercase();
        if k.is_empty() || !k.bytes().all(|c| c.is_ascii_alphanumeric() || b"!#$&+-.^_`|~*".contains(&c)) {
            return Err(format!("nama parameter `{}` tidak sah", k));
        }
        let r = &sisa[eq + 1..];
        let (v, lanjut) = if let Some(q) = r.strip_prefix('"') {
            let tutup = q.find('"').ok_or_else(|| format!("nilai parameter `{}` tidak ditutup `\"`", k))?;
            let v = &q[..tutup];
            // `\"` dibaca lain oleh tiap pengurai: ada yang meloloskan, ada yang menutup di situ.
            if v.ends_with('\\') { return Err(format!("nilai parameter `{}` memuat `\\\"` — ambigu, ditolak", k)); }
            (v.to_string(), &q[tutup + 1..])
        } else {
            let akhir = r.find(';').unwrap_or(r.len());
            (r[..akhir].trim().to_string(), &r[akhir..])
        };
        if v.bytes().any(|c| c < 0x20 && c != b'\t' || c == 0x7f) {
            return Err(format!("nilai parameter `{}` memuat karakter kendali", k));
        }
        if ps.iter().any(|(pk, _)| *pk == k) { return Err(format!("parameter `{}` ditulis dua kali — ambigu, ditolak", k)); }
        ps.push((k, v));
        let l = lanjut.trim_start_matches([' ', '\t']);
        if !l.is_empty() && !l.starts_with(';') { return Err(format!("ada teks liar sesudah parameter `{}`", ps.last().unwrap().0)); }
        sisa = l;
    }
    Ok((jenis, ps))
}

fn param<'a>(ps: &'a [(String, String)], k: &str) -> Option<&'a str> {
    ps.iter().find(|(pk, _)| pk == k).map(|(_, v)| v.as_str())
}

/// `dok::form(req)` → `Result<array>` berisi `(kunci, nilai)` urut tulis, bentuk yang sama dengan `req.query`.
fn form(a: &[NilaiK]) -> Result<Keluar, String> {
    let nama = "dok::form";
    let req = req_arg(a, nama)?;
    let hasil = (|| {
        let ct = kepala(req, "content-type")?.ok_or("permintaannya tanpa `Content-Type`")?;
        let (jenis, ps) = urai_jenis(&ct)?;
        if jenis != "application/x-www-form-urlencoded" {
            return Err(format!("`Content-Type`-nya `{}`, bukan `application/x-www-form-urlencoded`{}", jenis,
                               if jenis == "multipart/form-data" { " — baca dengan `dok::multipart`" } else { "" }));
        }
        if let Some(cs) = param(&ps, "charset") {
            if !cs.eq_ignore_ascii_case("utf-8") { return Err(format!("charset `{}` tidak didukung, cuma UTF-8", cs)); }
        }
        let b = badan(req)?;
        let t = core::str::from_utf8(&b).map_err(|_| "badannya bukan teks".to_string())?;
        crate::url_inti::urai_query(t)
    })();
    Ok(match hasil {
        Ok(ps) => Keluar::Ok(NilaiK::Larik {
            isi: ps.into_iter().map(|(k, v)| NilaiK::Tupel { isi: vec![teks(k), teks(v)], tampil: String::new() }).collect(),
            tampil: String::new(),
        }),
        Err(e) => Keluar::Err(teks(format!("{}: {}", nama, e))),
    })
}

/// Boundary RFC 2046 §5.1.1: 1–70 karakter `bchars`, tidak diakhiri spasi.
pub fn boundary_sah(b: &str) -> bool {
    !b.is_empty() && b.len() <= 70 && !b.ends_with(' ')
        && b.bytes().all(|c| c.is_ascii_alphanumeric() || b"'()+_,-./:=? ".contains(&c))
}

fn cari(h: &[u8], jarum: &[u8], dari: usize) -> Option<usize> {
    if dari > h.len() { return None; }
    h[dari..].windows(jarum.len()).position(|w| w == jarum).map(|p| p + dari)
}

/// Satu bagian yang sudah diurai.
pub struct Bagian {
    pub nama: String,
    pub berkas: Option<String>,
    pub tipe: String,
    pub isi: Vec<u8>,
}

/// Kepala satu bagian: `Content-Disposition` wajib sekali, `Content-Type` paling banyak sekali.
fn urai_kepala_bagian(k: &[u8], ke: usize) -> Result<(String, Option<String>, String), String> {
    let teks = core::str::from_utf8(k).map_err(|_| format!("kepala bagian ke-{} bukan teks UTF-8", ke))?;
    let mut disp = None;
    let mut tipe = None;
    let baris: Vec<&str> = if teks.is_empty() { Vec::new() } else { teks.split("\r\n").collect() };
    if baris.len() > MAKS_BARIS_KEPALA { return Err(format!("kepala bagian ke-{} lebih dari {} baris", ke, MAKS_BARIS_KEPALA)); }
    for b in baris {
        if b.starts_with([' ', '\t']) { return Err(format!("kepala bagian ke-{} memakai lipatan baris — ditolak", ke)); }
        if b.contains('\n') || b.contains('\r') { return Err(format!("kepala bagian ke-{} memuat CR/LF telanjang", ke)); }
        let (n, v) = b.split_once(':').ok_or_else(|| format!("baris kepala bagian ke-{} tanpa `:`", ke))?;
        if n.is_empty() || n.ends_with([' ', '\t']) {
            return Err(format!("nama kepala `{}` di bagian ke-{} tidak sah", n, ke));
        }
        let v = v.trim().to_string();
        let slot = match n.to_ascii_lowercase().as_str() {
            "content-disposition" => &mut disp,
            "content-type" => &mut tipe,
            "content-transfer-encoding" => {
                if !matches!(v.to_ascii_lowercase().as_str(), "7bit" | "8bit" | "binary") {
                    return Err(format!("`Content-Transfer-Encoding: {}` di bagian ke-{} tidak didukung (RFC 7578 §4.7)", v, ke));
                }
                continue;
            }
            _ => continue,
        };
        if slot.is_some() { return Err(format!("kepala `{}` di bagian ke-{} ditulis dua kali — ambigu, ditolak", n, ke)); }
        *slot = Some(v);
    }
    let disp = disp.ok_or_else(|| format!("bagian ke-{} tanpa `Content-Disposition`", ke))?;
    let (jenis, ps) = urai_jenis(&disp).map_err(|e| format!("`Content-Disposition` bagian ke-{}: {}", ke, e))?;
    if jenis != "form-data" { return Err(format!("`Content-Disposition` bagian ke-{} `{}`, bukan `form-data`", ke, jenis)); }
    if param(&ps, "filename*").is_some() {
        return Err(format!("bagian ke-{} memakai `filename*` — RFC 7578 §4.2 melarangnya, dan pengurai lain memilih \
                            nama yang berbeda", ke));
    }
    let nama = param(&ps, "name").ok_or_else(|| format!("bagian ke-{} tanpa parameter `name`", ke))?.to_string();
    let berkas = param(&ps, "filename").map(str::to_string);
    let tipe = tipe.unwrap_or_else(|| "text/plain".into());
    Ok((nama, berkas, tipe))
}

/// `CRLF--boundary` di `i` yang memang pembatas (RFC 2046 §5.1.1): sesudahnya `--`, atau spasi/tab lalu CRLF.
/// Selain itu isi bagian (`--B_ekstra` untuk pembatas `B`), dan pencarian berlanjut (AGI-20261201-07).
fn cari_pembatas(b: &[u8], sela: &[u8], mulai: usize) -> Option<usize> {
    let mut dari = mulai;
    loop {
        let i = cari(b, sela, dari)?;
        let mut j = i + sela.len();
        if b[j..].starts_with(b"--") { return Some(i); }
        while j < b.len() && (b[j] == b' ' || b[j] == b'\t') { j += 1; }
        if b[j..].starts_with(b"\r\n") { return Some(i); }
        dari = i + 1;
    }
}

/// Urai badan `multipart/form-data` (RFC 7578) berpembatas `boundary`; baris wajib CRLF.
pub fn urai_multipart(b: &[u8], boundary: &str) -> Result<Vec<Bagian>, String> {
    let pembatas = format!("--{}", boundary).into_bytes();
    let mut sela = b"\r\n".to_vec();
    sela.extend_from_slice(&pembatas);
    // Pembatas pertama: di awal badan, atau sesudah CRLF pembuka (preamble diabaikan, RFC 2046).
    let mut pos = if b.starts_with(&pembatas) { 0 } else {
        cari_pembatas(b, &sela, 0).ok_or("pembatas pertamanya tidak ditemukan")? + 2
    };
    let mut hasil = Vec::new();
    loop {
        pos += pembatas.len();
        if b[pos..].starts_with(b"--") { return Ok(hasil); }
        while pos < b.len() && (b[pos] == b' ' || b[pos] == b'\t') { pos += 1; }
        if !b[pos..].starts_with(b"\r\n") { return Err("pembatas tidak diikuti CRLF".into()); }
        pos += 2;
        let ke = hasil.len() + 1;
        if ke > MAKS_BAGIAN { return Err(format!("lebih dari {} bagian", MAKS_BAGIAN)); }
        let (akhir_kepala, mulai_isi) = if b[pos..].starts_with(b"\r\n") { (pos, pos + 2) } else {
            let batas = (pos + MAKS_KEPALA_BAGIAN + 4).min(b.len());
            let p = cari(&b[..batas], b"\r\n\r\n", pos)
                .ok_or_else(|| format!("kepala bagian ke-{} tidak diakhiri baris kosong dalam {} byte", ke, MAKS_KEPALA_BAGIAN))?;
            (p, p + 4)
        };
        let (nama, berkas, tipe) = urai_kepala_bagian(&b[pos..akhir_kepala], ke)?;
        let akhir_isi = cari_pembatas(b, &sela, mulai_isi)
            .ok_or_else(|| format!("bagian ke-{} tidak ditutup pembatas — badannya terpotong", ke))?;
        hasil.push(Bagian { nama, berkas, tipe, isi: b[mulai_isi..akhir_isi].to_vec() });
        pos = akhir_isi + 2;
    }
}

/// `dok::multipart(req)` → `Result<array>` dict per bagian: `nama`, `tipe`, `berkas` kalau ada, dan
/// `isi` (teks) atau `isi_bytes` (bukan teks).
fn multipart(a: &[NilaiK]) -> Result<Keluar, String> {
    let nama = "dok::multipart";
    let req = req_arg(a, nama)?;
    let hasil = (|| {
        let ct = kepala(req, "content-type")?.ok_or("permintaannya tanpa `Content-Type`")?;
        let (jenis, ps) = urai_jenis(&ct)?;
        if jenis != "multipart/form-data" {
            return Err(format!("`Content-Type`-nya `{}`, bukan `multipart/form-data`{}", jenis,
                               if jenis == "application/x-www-form-urlencoded" { " — baca dengan `dok::form`" } else { "" }));
        }
        let bd = param(&ps, "boundary").ok_or("`Content-Type`-nya tanpa `boundary`")?;
        if !boundary_sah(bd) { return Err(format!("boundary `{}` tidak sah (RFC 2046: 1–70 karakter tertentu)", bd)); }
        urai_multipart(&badan(req)?, bd)
    })();
    Ok(match hasil {
        Err(e) => Keluar::Err(teks(format!("{}: {}", nama, e))),
        Ok(bs) => Keluar::Ok(NilaiK::Larik { isi: bs.into_iter().map(|b| {
            let mut f = vec![("nama", teks(b.nama)), ("tipe", teks(b.tipe))];
            if let Some(n) = b.berkas { f.push(("berkas", teks(n))); }
            match String::from_utf8(b.isi) {
                Ok(t) => f.push(("isi", teks(t))),
                Err(e) => f.push(("isi_bytes", larik_byte(e.into_bytes()))),
            }
            dict(f)
        }).collect(), tampil: String::new() }),
    })
}

/// Nama berkas yang aman ditulis di satu folder: bagian sesudah `/` atau `\` terakhir, huruf ASCII, angka, `.`,
/// `-`, `_` (yang lain jadi `_`), tanpa titik di depan, bukan nama perangkat Windows; `None` kalau tak tersisa.
pub fn nama_berkas_aman(s: &str) -> Option<String> {
    let dasar = s.rsplit(['/', '\\']).next().unwrap_or("");
    let bersih: String = dasar.chars()
        .map(|c| if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_') { c } else { '_' }).collect();
    let bersih = bersih.trim_start_matches(['.', '_']).trim_end_matches(['.', ' ']).to_string();
    if bersih.is_empty() || bersih.len() > 255 { return None; }
    let akar = bersih.split('.').next().unwrap_or("").to_ascii_uppercase();
    let perangkat = matches!(akar.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (akar.len() == 4 && (akar.starts_with("COM") || akar.starts_with("LPT")) && akar.as_bytes()[3].is_ascii_digit());
    Some(if perangkat { format!("_{}", bersih) } else { bersih })
}

/// `dok::berkas_aman(nama)` → `Option<string>`.
fn berkas_aman(a: &[NilaiK]) -> Result<Keluar, String> {
    let s = match a.first() {
        Some(NilaiK::Str(s)) => s.clone(),
        Some(lain) => return Err(pesan_arg_harus_teks("dok::berkas_aman", "nama berkasnya", &lain.nama_tipe())),
        None => return Err("dok::berkas_aman: argumen ke-1 wajib diisi".into()),
    };
    Ok(match nama_berkas_aman(&s) {
        Some(n) => Keluar::Some(teks(n)),
        None => Keluar::None,
    })
}

/// Jalur lokal: diawali satu `/`, tanpa `\`, kendali atau spasi, dan tetap di host yang sama sesudah diselesaikan
/// pengurai `url::` (`//evil`, `/\evil`, `/%09/evil` tidak lolos).
pub fn jalur_lokal(s: &str) -> bool {
    let b = s.as_bytes();
    if b.first() != Some(&b'/') || matches!(b.get(1), Some(b'/') | Some(b'\\')) { return false; }
    if b.iter().any(|&c| c <= b' ' || c == 0x7f || c == b'\\') { return false; }
    const DASAR: &str = "http://jrg-lokal.invalid/";
    match crate::url_inti::gabung(DASAR, s) {
        Ok(u) => u.strip_prefix(DASAR).map_or(false, |sisa| !sisa.starts_with('/')),
        Err(_) => false,
    }
}

/// Satu entri daftar izin `dok::host_check`: (host, port, termasuk subdomain).
fn pola_host(p: &str) -> Result<(String, Option<u16>, bool), String> {
    let nama = "dok::host_check";
    if p == "*" || p.contains('*') {
        return Err(format!("{}: pola `{}` ditolak — `*` mengizinkan host apa pun, jadi pemeriksaannya tidak memeriksa; \
                            tulis `.contoh.id` untuk contoh.id beserta subdomainnya", nama, p));
    }
    let (sub, inti) = match p.strip_prefix('.') { Some(r) => (true, r), None => (false, p) };
    let (h, port) = crate::url_inti::urai_kepala_host(inti).map_err(|e| format!("{}: pola `{}` tidak sah: {}", nama, p, e))?;
    if sub && h.starts_with('[') { return Err(format!("{}: pola `{}`: alamat IPv6 tidak punya subdomain", nama, p)); }
    Ok((h, port, sub))
}

/// `dok::host_check(req, izin)` → `Ok(host)` kalau kepala `Host` ada di daftar izin, `Err(alasan)` kalau tidak.
/// `X-Forwarded-Host` tidak dibaca: kepala itu ditulis klien kecuali proxy-nya menimpanya.
fn host_check(a: &[NilaiK]) -> Result<Keluar, String> {
    let nama = "dok::host_check";
    let req = req_arg(a, nama)?;
    let pola: Vec<(String, Option<u16>, bool)> = match a.get(1) {
        Some(NilaiK::Larik { isi: xs, .. }) if !xs.is_empty() => xs.iter().map(|x| match x {
            NilaiK::Str(p) => pola_host(p),
            lain => Err(format!("{}: tiap pola izin harus teks, dapat `{}`", nama, lain.nama_tipe())),
        }).collect::<Result<_, _>>()?,
        Some(NilaiK::Larik { .. }) => return Err(format!("{}: daftar izin kosong — tidak ada host yang bisa lolos; tulis \
                                                     host situsnya, mis. [\"contoh.id\"]", nama)),
        Some(lain) => return Err(format!("{}: argumen ke-2 harus array host yang diizinkan, dapat `{}`", nama,
                                         lain.nama_tipe())),
        None => return Err(format!("{}: argumen ke-2 wajib diisi", nama)),
    };
    let tolak = |m: String| Ok(Keluar::Err(teks(format!("{}: {}", nama, m))));
    let v = match kepala(req, "host") {
        Ok(Some(v)) => v,
        Ok(None) => return tolak("permintaan tanpa kepala `Host`".into()),
        Err(e) => return tolak(e),
    };
    let (h, port) = match crate::url_inti::urai_kepala_host(&v) { Ok(x) => x, Err(e) => return tolak(e) };
    let cocok = pola.iter().any(|(ph, pp, sub)| {
        let nama_cocok = h == *ph || (*sub && h.len() > ph.len() && h.ends_with(ph.as_str())
            && h.as_bytes()[h.len() - ph.len() - 1] == b'.');
        nama_cocok && pp.map_or(true, |p| port == Some(p))
    });
    if !cocok { return tolak(format!("host `{}` tidak ada di daftar izin", v.escape_debug())); }
    Ok(Keluar::Ok(teks(match port { Some(p) => format!("{}:{}", h, p), None => h })))
}

