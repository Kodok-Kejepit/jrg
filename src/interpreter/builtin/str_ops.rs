// src/interpreter/builtin/str_ops.rs — interpreter/builtin/str_ops.rs
// Dispatch untuk namespace `str::` (format/pad/case/split/join/slice,

use crate::interpreter::{Value, Signal, RuntimeError, EvalResult, Interpreter};
use crate::interpreter::eval_expr::{bulat_untuk, cacah_untuk, jumlah_untuk};
use crate::runtime_err;
use super::NativeFnKind;

/// Argumen yang HARUS berupa teks, dengan PERANNYA disebut. `rune` diterima
/// karena ia memang satu karakter; sisanya ditolak alih-alih di-Display.
pub(crate) fn teks_peran(v: &Value, siapa: &str, peran: &str) -> Result<std::sync::Arc<String>, Signal> {
    // Berbagi isinya, tidak menyalin: dulu tiap `str::` atas teks besar O(panjang) per panggilan.
    match v {
        Value::Str(s) => Ok(std::sync::Arc::clone(s)),
        Value::Rune(c) => Ok(std::sync::Arc::new(c.to_string())),
        lain => Err(Signal::RuntimeError(RuntimeError::new(
            crate::interpreter::pesan_arg_harus_teks(siapa, peran, &lain.type_name())))),
    }
}

/// Argumen PERTAMA sebuah `str::`, yang harus berupa teks.
pub(crate) fn teks(v: &Value, siapa: &str) -> Result<std::sync::Arc<String>, Signal> {
    teks_peran(v, siapa, "argumen pertama")
}

/// `arr::join`/`str::join` — SATU definisi untuk dua nama dan dua mesin. Pemisahnya
/// harus teks: dulu `arr::join(a, nil)` menjawab `1nil2` di interpreter dan `12`
/// di `--vm`, dan kalimat `str::join` menyebut pemisahnya "argumen pertama".
pub(crate) fn gabung(nama: &str, args: &[Value]) -> EvalResult {
    if args.len() < 2 { return runtime_err!("{} butuh (arr, sep)", nama); }
    let arr = match &args[0] {
        Value::Array(a) => a,
        o => return runtime_err!("{}", crate::interpreter::pesan_arg_harus_array(nama, 1, &o.type_name())),
    };
    let sep = teks_peran(&args[1], nama, "pemisahnya")?;
    let bagian: Vec<String> = arr.iter().map(|v| format!("{}", v)).collect();
    // Pemisah panjang di antara jutaan elemen kosong dulu membangun gigabita dan mematikan prosesnya.
    let n = bagian.len() as i128;
    let total = bagian.iter().fold(0i128, |t, b| t + b.len() as i128)
        .saturating_add((n - 1).max(0).saturating_mul(sep.len() as i128));
    if total > crate::interpreter::MAKS_TEKS_HASIL {
        return runtime_err!("{}", crate::interpreter::pesan_gabung_kegedean(nama, n, sep.chars().count(), total));
    }
    Ok(Value::Str(std::sync::Arc::new(bagian.join(&sep))))
}

/// Argumen pertama dari daftar argumen, kosong dibaca sebagai `nil` seperti dulu.
/// Inti teks murni untuk dua pintu: lengan interpreter di bawah dan pintu VM (`stdlib::koleksi`, yang
/// memanggilnya langsung kalau argumennya teks — tanpa jembatan nilai). Satu definisi per operasi.
pub(crate) mod inti {
    /// Varian `_ke` menulis ke ujung `o` (pintu VM memberi penyangga cadangan, tanpa alokasi baru); varian
    /// biasa = `_ke` ke teks kosong, jadi dua pintu tetap satu definisi.
    pub fn upper(s: &str) -> String { let mut o = String::new(); upper_ke(s, &mut o); o }
    pub fn upper_ke(s: &str, o: &mut String) {
        if s.is_ascii() { let n = o.len(); o.reserve(s.len()); o.push_str(s); o[n..].make_ascii_uppercase(); } else { o.push_str(&s.to_uppercase()) }
    }
    pub fn lower(s: &str) -> String { let mut o = String::new(); lower_ke(s, &mut o); o }
    pub fn lower_ke(s: &str, o: &mut String) {
        if s.is_ascii() { let n = o.len(); o.reserve(s.len()); o.push_str(s); o[n..].make_ascii_lowercase(); } else { o.push_str(&s.to_lowercase()) }
    }
    pub fn trim(s: &str) -> String { s.trim().to_string() }
    pub fn reverse(s: &str) -> String { let mut o = String::new(); reverse_ke(s, &mut o); o }
    /// Teks ASCII dibalik per byte (hasilnya sama dengan per karakter, tanpa mendekode UTF-8).
    pub fn reverse_ke(s: &str, o: &mut String) {
        if s.is_ascii() {
            // Aman: tiap byte ASCII adalah satu karakter, urutan apa pun tetap UTF-8 sah.
            let b = unsafe { o.as_mut_vec() };
            let n = b.len();
            b.extend_from_slice(s.as_bytes());
            b[n..].reverse();
            return;
        }
        o.reserve(s.len());
        o.extend(s.chars().rev());
    }
    pub fn replace(s: &str, dari: &str, ke: &str) -> Result<String, String> {
        let mut o = String::new();
        replace_ke(s, dari, ke, &mut o)?;
        Ok(o)
    }
    /// Hasilnya diukur SEBELUM dibangun: pola kosong atau kecocokan banyak kali pengganti panjang dulu
    /// membangun gigabita dari masukan sekilobita dan prosesnya mati (`memory allocation .. failed`).
    /// Penggantiannya algoritma `str::replace` sendiri (`match_indices`), ditulis ke `o`.
    pub fn replace_ke(s: &str, dari: &str, ke: &str, o: &mut String) -> Result<(), String> {
        // Pola satu byte selalu ASCII, jadi memecah di byte itu tetap menjaga UTF-8.
        let satu = (dari.len() == 1).then(|| dari.as_bytes()[0]);
        let mut ukuran = s.len();
        if ke.len() > dari.len() {
            let n = match satu {
                Some(d) => s.bytes().filter(|&b| b == d).count(),
                None if dari.is_empty() => s.chars().count() + 1,
                None => s.matches(dari).count(),
            } as i128;
            let total = (s.len() as i128).saturating_add(n.saturating_mul((ke.len() - dari.len()) as i128));
            if total > crate::interpreter::MAKS_TEKS_HASIL {
                return Err(crate::interpreter::pesan_ganti_kegedean("str::replace", n, ke.chars().count(), total));
            }
            ukuran = total as usize;
        }
        o.reserve(ukuran);
        if let Some(d) = satu {
            // Aman: `ukuran` (dipesan di atas) >= hasil; cuma byte utuh `s` dan `ke` ditulis, dipecah di byte ASCII.
            unsafe {
                let v = o.as_mut_vec();
                let (p, mut k) = (v.as_mut_ptr(), v.len());
                for &b in s.as_bytes() {
                    if b == d {
                        std::ptr::copy_nonoverlapping(ke.as_ptr(), p.add(k), ke.len());
                        k += ke.len();
                    } else {
                        *p.add(k) = b;
                        k += 1;
                    }
                }
                v.set_len(k);
            }
            return Ok(());
        }
        let mut akhir = 0;
        for (i, m) in s.match_indices(dari) {
            o.push_str(&s[akhir..i]);
            o.push_str(ke);
            akhir = i + m.len();
        }
        o.push_str(&s[akhir..]);
        Ok(())
    }
    pub fn contains(s: &str, p: &str) -> bool { s.contains(p) }
    pub fn starts_with(s: &str, p: &str) -> bool { s.starts_with(p) }
    pub fn ends_with(s: &str, p: &str) -> bool { s.ends_with(p) }
}

fn teks1(args: &[Value], siapa: &str) -> Result<std::sync::Arc<String>, Signal> {
    teks(args.first().unwrap_or(&Value::Nil), siapa)
}

impl Interpreter {
    pub(super) fn dispatch_str(&mut self, kind: &NativeFnKind, args: &[Value]) -> Option<EvalResult> {
        use NativeFnKind::*;
        if !matches!(kind,
            StrFormat | StrPadLeft | StrPadRight | StrCenter | StrRepeat |
            StrWords | StrLines | StrIsNumeric | StrIsAlpha | StrIsAlphaNum |
            StrTitle | StrSnakeCase | StrCamelCase | StrReverse | StrCount |
            StrStartsWith | StrEndsWith | StrContains | StrSplit | StrJoin |
            StrTrim | StrUpper | StrLower | StrReplace | StrSlice | StrCharAt |
            StrBytes | StrChars | StrFind |
            StrCapitalize | StrIsEmpty | StrStripPrefix | StrStripSuffix | StrSubstr |
            StrIsUpper | StrIsLower | StrSwapCase
        ) {
            return None;
        }
        Some(Self::dispatch_str_inner(kind, args))
    }

    /// Isi pelebar: TEPAT satu karakter. Dulu `"xy"` diam-diam jadi `x` dan `""` jadi spasi.
    fn isi_pad(nama: &str, args: &[Value]) -> Result<char, Signal> {
        let Some(v) = args.get(2) else { return Ok(' ') };
        let t = format!("{}", v);
        let mut cs = t.chars();
        match (cs.next(), cs.next()) {
            (Some(c), None) => Ok(c),
            _ => Err(Signal::RuntimeError(RuntimeError::new(format!(
                "{}: isinya harus tepat satu karakter, dapat {} karakter\n  \
                 bantuan: untuk pola berulang, bangun dulu dengan `str::repeat`, lalu potong \
                 dengan `str::slice`", nama, t.chars().count())))),
        }
    }

    /// Bebas `self`, dan itu yang membuat VM bisa memanggil yang SAMA.
    pub fn dispatch_str_inner(kind: &NativeFnKind, args: &[Value]) -> EvalResult {
        use NativeFnKind::*;
        match kind {
            StrFormat => Self::dispatch_str_inner_lepas(&StrFormat, args),
            StrPadLeft => {
                if args.len() < 2 {
                    // `< 2`, bukan `is_empty()`.
                    return runtime_err!(
                        "str::pad_left butuh (s, lebar[, isi]) — mau dilebarkan sampai berapa?");
                }
                let s  = format!("{}", args[0]);
                let w  = if args.len() > 1 { jumlah_untuk("str::pad_left", "lebar", &args[1])? } else { 0 };
                let pc = Self::isi_pad("str::pad_left", args)?;
                let n  = s.chars().count();
                if n >= w { return Ok(Value::Str(std::sync::Arc::new(s))); }
                // Lebarnya menentukan BESAR ALOKASI, jadi batasnya diperiksa sebelum
                // alokasinya.
                crate::interpreter::cek_batas_elemen("str::pad", w as i128)
                    .map_err(|e| Signal::RuntimeError(RuntimeError::new(e)))?;
                let pad: String = std::iter::repeat(pc).take(w - n).collect();
                Ok(Value::teks(format!("{}{}", pad, s)))
            }
            StrPadRight => {
                if args.len() < 2 {
                    // `< 2`, bukan `is_empty()`.
                    return runtime_err!(
                        "str::pad_right butuh (s, lebar[, isi]) — mau dilebarkan sampai berapa?");
                }
                let s  = format!("{}", args[0]);
                let w  = if args.len() > 1 { jumlah_untuk("str::pad_right", "lebar", &args[1])? } else { 0 };
                let pc = Self::isi_pad("str::pad_right", args)?;
                let n  = s.chars().count();
                if n >= w { return Ok(Value::Str(std::sync::Arc::new(s))); }
                // Lebarnya menentukan BESAR ALOKASI, jadi batasnya diperiksa sebelum
                // alokasinya.
                crate::interpreter::cek_batas_elemen("str::pad", w as i128)
                    .map_err(|e| Signal::RuntimeError(RuntimeError::new(e)))?;
                let pad: String = std::iter::repeat(pc).take(w - n).collect();
                Ok(Value::teks(format!("{}{}", s, pad)))
            }
            StrCenter => {
                if args.len() < 2 {
                    // `< 2`, bukan `is_empty()`.
                    return runtime_err!(
                        "str::center butuh (s, lebar[, isi]) — mau dilebarkan sampai berapa?");
                }
                let s  = format!("{}", args[0]);
                let w  = if args.len() > 1 { jumlah_untuk("str::center", "lebar", &args[1])? } else { 0 };
                let pc = Self::isi_pad("str::center", args)?;
                let n  = s.chars().count();
                if n >= w { return Ok(Value::Str(std::sync::Arc::new(s))); }
                // Lebarnya menentukan BESAR ALOKASI, jadi batasnya diperiksa sebelum
                // alokasinya.
                crate::interpreter::cek_batas_elemen("str::pad", w as i128)
                    .map_err(|e| Signal::RuntimeError(RuntimeError::new(e)))?;
                let total = w - n; let lp = total / 2; let rp = total - lp;
                let lpad: String = std::iter::repeat(pc).take(lp).collect();
                let rpad: String = std::iter::repeat(pc).take(rp).collect();
                Ok(Value::teks(format!("{}{}{}", lpad, s, rpad)))
            }
            // `Interpreter::v_repeat_str` yang sama dengan operator `*` (`"ab" * n`) —
            // dulu di sini `s.repeat(n)` dipanggil langsung tanpa batas apa pun, jadi …
            StrRepeat => {
                if args.len() < 2 { return runtime_err!("str::repeat butuh (s, n)"); }
                let s = teks(&args[0], "str::repeat")?;
                let n = bulat_untuk("str::repeat", &args[1])?;
                Interpreter::v_repeat_str(&s, n)
            }
            StrWords     => { let s = teks1(args, "str::words")?; Ok(Value::Array(s.split_whitespace().map(|w| Value::Str(std::sync::Arc::new(w.to_string()))).collect())) }
            StrLines     => { let s = teks1(args, "str::lines")?; Ok(Value::Array(s.lines().map(|l| Value::Str(std::sync::Arc::new(l.to_string()))).collect())) }
            // Yang diperiksa kosong adalah hasil TRIM-nya: `" "` men-trim jadi
            // kosong, dan `"".chars().all(..)` selalu true — jadi spasi dulu
            // dijawab "angka", sementara `is_alpha`/`is_alphanumeric` menolaknya.
            StrIsNumeric => {
                // Satu angka utuh (`-3.5`, ` 42 `), bukan "tiap karakter digit, `.` atau `-`" —
                // yang dulu menjawab true untuk `-`, `.` dan `1.2.3`.
                let s = teks1(args, "str::is_numeric")?;
                Ok(Value::Bool(teks_angka(&s)))
            }
            StrIsAlpha   => { let s = teks1(args, "str::is_alpha")?; Ok(Value::Bool(!s.is_empty() && s.chars().all(|c| c.is_alphabetic()))) }
            StrIsAlphaNum => { let s = teks1(args, "str::is_alphanumeric")?; Ok(Value::Bool(!s.is_empty() && s.chars().all(|c| c.is_alphanumeric()))) }
            StrTitle => {
                let s = teks1(args, "str::title")?;
                let r: String = s.split_whitespace().map(|w| {
                    let mut ch = w.chars();
                    match ch.next() { None => String::new(), Some(c) => c.to_uppercase().to_string() + ch.as_str() }
                }).collect::<Vec<_>>().join(" ");
                Ok(Value::Str(std::sync::Arc::new(r)))
            }
            StrSnakeCase => {
                let s = teks1(args, "str::snake_case")?; let mut r = String::new();
                for (i, c) in s.chars().enumerate() {
                    if c.is_uppercase() && i > 0 { r.push('_'); }
                    r.push(c.to_lowercase().next().unwrap_or(c));
                }
                Ok(Value::Str(std::sync::Arc::new(r.replace(' ', "_"))))
            }
            StrCamelCase => {
                let s = teks1(args, "str::camel_case")?;
                let words: Vec<&str> = s.split(|c: char| c == '_' || c == ' ').collect();
                let r: String = words.iter().enumerate().map(|(i, w)| {
                    if i == 0 { w.to_lowercase() } else {
                        let mut ch = w.chars();
                        match ch.next() { None => String::new(), Some(c) => c.to_uppercase().to_string() + &ch.as_str().to_lowercase() }
                    }
                }).collect();
                Ok(Value::Str(std::sync::Arc::new(r)))
            }
            StrReverse   => { let s = teks1(args, "str::reverse")?; Ok(Value::teks(inti::reverse(&s))) }
            StrCount => {
                if args.len() < 2 { return runtime_err!("str::count butuh (s, sub)"); }
                let s = teks(&args[0], "str::count")?; let sub = teks_peran(&args[1], "str::count", "yang dihitung")?;
                Ok(Value::Int(s.matches(&sub as &str).count() as i128))
            }
            StrStartsWith => {
                if args.len() < 2 { return runtime_err!("str::starts_with butuh (s, prefix)"); }
                let s = teks(&args[0], "str::starts_with")?; let p = teks_peran(&args[1], "str::starts_with", "awalan yang dicocokkan")?;
                Ok(Value::Bool(inti::starts_with(&s, &p)))
            }
            StrEndsWith => {
                if args.len() < 2 { return runtime_err!("str::ends_with butuh (s, suffix)"); }
                let s = teks(&args[0], "str::ends_with")?; let p = teks_peran(&args[1], "str::ends_with", "akhiran yang dicocokkan")?;
                Ok(Value::Bool(inti::ends_with(&s, &p)))
            }
            StrContains => {
                if args.len() < 2 { return runtime_err!("str::contains butuh (s, sub)"); }
                let s = teks(&args[0], "str::contains")?; let p = teks_peran(&args[1], "str::contains", "yang dicari")?;
                Ok(Value::Bool(inti::contains(&s, &p)))
            }
            StrSplit => {
                if args.len() < 2 { return runtime_err!("str::split butuh (s, sep)"); }
                let s = teks(&args[0], "str::split")?; let sep = teks_peran(&args[1], "str::split", "pemisahnya")?;
                Ok(Value::Array(s.split(&sep as &str).map(|p| Value::Str(std::sync::Arc::new(p.to_string()))).collect()))
            }
            StrJoin => gabung("str::join", args),
            StrTrim    => { let s = teks1(args, "str::trim")?; Ok(Value::Str(std::sync::Arc::new(inti::trim(&s))))    }
            StrUpper   => { let s = teks1(args, "str::upper")?; Ok(Value::Str(std::sync::Arc::new(inti::upper(&s))))  }
            StrLower   => { let s = teks1(args, "str::lower")?; Ok(Value::Str(std::sync::Arc::new(inti::lower(&s))))  }
            StrReplace => {
                if args.len() < 3 { return runtime_err!("str::replace butuh (s, from, to)"); }
                let s    = teks(&args[0], "str::replace")?;
                let from = teks_peran(&args[1], "str::replace", "yang diganti")?;
                let to   = format!("{}", args[2]);
                match inti::replace(&s, &from, &to) {
                    Ok(h) => Ok(Value::Str(std::sync::Arc::new(h))),
                    Err(e) => runtime_err!("{}", e),
                }
            }
            // Sama persis dengan `s[awal:akhir]` — dilempar ke `eval_slice` yang sama,
            // bukan diimplementasikan ulang di sini.
            StrSlice => {
                Self::dispatch_str_inner_lepas(&StrSlice, args)
            }
            StrCharAt => {
                if args.len() < 2 { return runtime_err!("str::char_at butuh (s, idx)"); }
                let s = teks(&args[0], "str::char_at")?;
                let i = crate::interpreter::eval_expr::indeks_karakter(&args[1], &s)?;
                Ok(Value::Rune(s.chars().nth(i).unwrap_or_default()))
            }
            StrBytes => { let s = teks1(args, "str::bytes")?; Ok(Value::Array(s.bytes().map(|b| Value::Int(b as i128)).collect())) }
            StrChars => { let s = teks1(args, "str::chars")?; Ok(Value::Array(s.chars().map(Value::Rune).collect())) }
            StrFind => {
                if args.len() < 2 { return runtime_err!("str::find butuh (s, sub)"); }
                let s = teks(&args[0], "str::find")?; let sub = teks_peran(&args[1], "str::find", "yang dicari")?;
                Ok(posisi_karakter(&s, &sub))
            }
            StrCapitalize => {
                let s = teks1(args, "str::capitalize")?;
                let mut c = s.chars();
                Ok(Value::Str(match c.next() {
                    Some(f) => std::sync::Arc::new(f.to_uppercase().collect::<String>() + c.as_str()),
                    None => std::sync::Arc::new(String::new()),
                }))
            }
            StrIsEmpty => { let s = teks1(args, "str::is_empty")?; Ok(Value::Bool(s.is_empty())) }
            StrStripPrefix => {
                if args.len() < 2 { return runtime_err!("str::strip_prefix butuh (s, prefix)"); }
                let s = teks(&args[0], "str::strip_prefix")?; let p = teks_peran(&args[1], "str::strip_prefix", "awalannya")?;
                Ok(Value::Str(std::sync::Arc::new(s.strip_prefix(&p as &str).unwrap_or(&s).to_string())))
            }
            StrStripSuffix => {
                if args.len() < 2 { return runtime_err!("str::strip_suffix butuh (s, suffix)"); }
                let s = teks(&args[0], "str::strip_suffix")?; let p = teks_peran(&args[1], "str::strip_suffix", "akhirannya")?;
                Ok(Value::Str(std::sync::Arc::new(s.strip_suffix(&p as &str).unwrap_or(&s).to_string())))
            }
            StrSubstr => Self::dispatch_str_inner_lepas(&StrSubstr, args),
            StrIsUpper => { let s = teks1(args, "str::is_upper")?; Ok(Value::Bool(!s.is_empty() && s.chars().all(|c| !c.is_alphabetic() || c.is_uppercase()) && s.chars().any(|c| c.is_alphabetic()))) }
            StrIsLower => { let s = teks1(args, "str::is_lower")?; Ok(Value::Bool(!s.is_empty() && s.chars().all(|c| !c.is_alphabetic() || c.is_lowercase()) && s.chars().any(|c| c.is_alphabetic()))) }
            StrSwapCase => {
                let s = teks1(args, "str::swap_case")?;
                Ok(Value::teks(s.chars().map(|c| {
                    if c.is_uppercase() { c.to_lowercase().next().unwrap_or(c) }
                    else if c.is_lowercase() { c.to_uppercase().next().unwrap_or(c) }
                    else { c }
                }).collect::<String>()))
            }
            // BUKAN `unreachable!`.
            lain => runtime_err!(
                "builtin `{:?}` dikirim ke dispatch string, padahal bukan miliknya — \
                 ini bug di jrgc, bukan di programmu", lain),
        }
    }
}

impl Interpreter {
    /// Arm `str::` yang aturannya dipakai VM juga.
    pub const MAKS_DESIMAL: usize = 30;

    /// Render satu nilai dengan `n` desimal tetap.
    pub fn desimal_tetap(n: usize, v: &Value) -> Result<String, Signal> {
        match v {
            Value::Float(f) => Ok(if f.is_finite() {
                format!("{:.*}", n, f)
            } else {
                // `inf`/`nan` tidak punya desimal. Dirender lewat jalur tampil
                // yang biasa supaya satu nilai tidak punya dua nama.
                format!("{}", v)
            }),
            Value::Int(i) => Ok(if n == 0 {
                format!("{}", i)
            } else {
                format!("{}.{}", i, "0".repeat(n))
            }),
            lain => runtime_err!(
                "str::format: spec `{{:.{}}}` cuma untuk angka, dapat `{}`",
                n, lain.type_name()),
        }
    }

    /// Berapa placeholder yang benar-benar akan disubstitusi.
    fn hitung_placeholder(template: &str) -> usize {
        SegmenFormat::pindai(template)
            .map(|segs| segs.iter().filter(|s| matches!(s, SegmenFormat::Nilai { .. })).count())
            .unwrap_or(0)
    }

    pub fn dispatch_str_inner_lepas(kind: &NativeFnKind, args: &[Value]) -> EvalResult {
        use NativeFnKind::*;
        match kind {
            StrSlice => {
                if args.is_empty() { return runtime_err!("str::slice butuh >= 2 arg"); }
                // Pintunya `str::`, jadi penerimanya harus teks. `potong_nilai`
                // sendiri juga melayani array, dan tanpa penjaga ini
                // `str::slice([1, 2], 0, 1)` menjawab sebuah ARRAY.
                let s = teks(&args[0], "str::slice")?;
                Self::potong_nilai(Value::Str(s), args.get(1).cloned(), args.get(2).cloned())
            }
            // `str::format(template, ...)` — SATU definisi, dipakai kedua backend.
            StrFormat => {
                let Some(tv) = args.first() else {
                    return runtime_err!("str::format butuh minimal templatenya, satu string");
                };
                let template = teks_peran(tv, "str::format", "polanya")?;
                let segmen = match SegmenFormat::pindai(&template) {
                    Ok(s) => s,
                    Err(e) => return runtime_err!("{}", e),
                };
                let jml = segmen.iter()
                    .filter(|s| matches!(s, SegmenFormat::Nilai { .. })).count();
                let diberi = args.len() - 1;
                // Kedua arah diperiksa. Dulu cuma yang KURANG: argumen berlebih
                // dibuang diam-diam, jadi separuh kesalahan yang sama lewat
                // tanpa suara.
                if jml != diberi {
                    return runtime_err!("{}",
                        SegmenFormat::pesan_jumlah(jml, diberi, &template));
                }
                let mut out = String::with_capacity(template.len());
                let mut idx = 1usize;
                for seg in &segmen {
                    match seg {
                        SegmenFormat::Teks(t) => out.push_str(t),
                        SegmenFormat::Nilai { desimal } => {
                            let v = &args[idx];
                            idx += 1;
                            match desimal {
                                None => out.push_str(&format!("{}", v)),
                                Some(n) => out.push_str(&Self::desimal_tetap(*n, v)?),
                            }
                        }
                    }
                }
                Ok(Value::Str(std::sync::Arc::new(out)))
            }
            StrSubstr => {
                if args.len() < 2 { return runtime_err!("str::substr butuh (s, start[, panjang])"); }
                let t = teks(&args[0], "str::substr")?;
                let n = t.chars().count();
                let tulis = bulat_untuk("str::substr", &args[1])?;
                // Awal negatif dihitung dari belakang, seperti `s[i]` (Fase SUBSTR); di luar
                // jangkauan gagal, tidak pernah dijepit ke ujung string.
                let Some(start) = crate::interpreter::normal_indeks(tulis, n, true) else {
                    return runtime_err!(
                        "str::substr: posisi awal {} di luar jangkauan — string ini cuma {} karakter",
                        tulis, n
                    );
                };
                // Argumen ketiga adalah PANJANG, bukan indeks akhir. Itu beda
                // dari `str::slice`, dan bedanya disengaja — keduanya memang
                // dua fungsi, bukan dua nama untuk satu fungsi.
                let len = if args.len() > 2 { jumlah_untuk("str::substr", "panjang", &args[2])? } else { n - start };
                let end = start.saturating_add(len).min(n);
                Ok(Value::teks(crate::interpreter::potong_karakter(&t, n, start, end)))
            }
            lain => unreachable!("{:?} bukan arm `dispatch_str_inner_lepas`", lain),
        }
    }
}


/// Posisi `sub` di dalam `s`, dihitung per KARAKTER — atau `-1`.
fn posisi_karakter(s: &str, sub: &str) -> Value {
    match s.find(sub) {
        Some(b) => crate::interpreter::some_value(
            Value::Int(s[..b].chars().count() as i128)),
        None => crate::interpreter::none_value(),
    }
}

/// Satu potongan dari sebuah template `str::format`.
#[derive(Debug, Clone, PartialEq)]
pub enum SegmenFormat {
    /// Teks apa adanya. Termasuk `{x}`, `{ }`, `{1,2}` dan `{` tanpa penutup —
    /// sebuah string memang boleh berisi kurung kurawal.
    Teks(String),
    /// Placeholder yang mengkonsumsi satu argumen.
    /// `desimal` kosong untuk `{}`, `Some(n)` untuk `{:.n}`.
    Nilai { desimal: Option<usize> },
}

impl SegmenFormat {
    /// Pindai template SEKALI dari kiri ke kanan.
    pub fn pindai(template: &str) -> Result<Vec<SegmenFormat>, String> {
        let mut keluar: Vec<SegmenFormat> = Vec::new();
        let mut teks = String::new();
        let mut sisa = template;
        while let Some(buka) = sisa.find('{') {
            let (depan, ekor) = sisa.split_at(buka);
            teks.push_str(depan);
            let Some(rel) = ekor.find('}') else {
                // `{` tanpa penutup: teks biasa sampai habis.
                teks.push_str(ekor);
                sisa = "";
                break;
            };
            // `{` lain sebelum `}`: yang ini teks biasa, pemindaian lanjut dari `{` berikutnya — `{"x": {}}` dulu
            // dibaca satu placeholder berisi `"x": {` (AGI-20261120-11).
            if let Some(lain) = ekor[1..rel].find('{') {
                teks.push_str(&ekor[..lain + 1]);
                sisa = &ekor[lain + 1..];
                continue;
            }
            let isi = &ekor[1..rel];
            if isi.is_empty() {
                if !teks.is_empty() { keluar.push(SegmenFormat::Teks(std::mem::take(&mut teks))); }
                keluar.push(SegmenFormat::Nilai { desimal: None });
            } else if isi.chars().all(|c| c.is_ascii_digit()) {
                // `{0}` DULU dikembalikan apa adanya di interpreter dan disubstitusi di VM —
                // satu program, dua jawaban, dua-duanya "berhasil".
                return Err(format!(
                    "str::format: `{{{}}}` tidak didukung — placeholder berposisi belum ada \
                     di JRG. Pakai `{{}}` sesuai urutan argumennya; kalau satu nilai perlu \
                     muncul dua kali, serahkan dua kali", isi));
            } else if let Some(spec) = isi.strip_prefix(':') {
                let n = Self::baca_desimal(spec)?;
                if !teks.is_empty() { keluar.push(SegmenFormat::Teks(std::mem::take(&mut teks))); }
                keluar.push(SegmenFormat::Nilai { desimal: Some(n) });
            } else {
                // `{x}`, `{ }`, `{1,2}`: teks biasa.
                teks.push_str(&ekor[..=rel]);
            }
            sisa = &ekor[rel + 1..];
        }
        teks.push_str(sisa);
        if !teks.is_empty() { keluar.push(SegmenFormat::Teks(teks)); }
        Ok(keluar)
    }

    /// Kalimat untuk jumlah argumen yang tidak cocok.
    pub fn pesan_jumlah(jml: usize, diberi: usize, template: &str) -> String {
        if diberi < jml {
            format!(
                "str::format: template ini punya {} placeholder, tapi cuma dikasih {} \
                 argumen (template: `{}`)", jml, diberi, template)
        } else {
            format!(
                "str::format: template ini punya {} placeholder, tapi dikasih {} argumen \
                 — {} argumen terakhir tidak terpakai (template: `{}`)",
                jml, diberi, diberi - jml, template)
        }
    }

    /// Baca spec sesudah `:`.
    fn baca_desimal(spec: &str) -> Result<usize, String> {
        let Some(digit) = spec.strip_prefix('.') else {
            return Err(format!(
                "str::format: spec `{{:{}}}` tidak dikenal — yang ada cuma `{{:.N}}` \
                 (jumlah desimal). Untuk merapikan lebar pakai `str::pad_left`/\
                 `str::pad_right`/`str::center`", spec));
        };
        if digit.is_empty() || !digit.chars().all(|c| c.is_ascii_digit()) {
            return Err(format!(
                "str::format: spec `{{:{}}}` tidak dikenal — sesudah `.` harus angka, \
                 mis. `{{:.2}}`", spec));
        }
        let n: usize = digit.parse().unwrap_or(usize::MAX);
        if n > Interpreter::MAKS_DESIMAL {
            return Err(format!(
                "str::format: `{{:.{}}}` terlalu banyak desimal — maksimum {}. `float` \
                 cuma membawa sekitar 17 digit berarti, jadi selebihnya bukan ketelitian",
                n, Interpreter::MAKS_DESIMAL));
        }
        Ok(n)
    }
}


/// Satu angka utuh (`-3.5`, ` 42 `) — satu definisi untuk `str::is_numeric` dan `s.is_numeric()` (AGI-20261119-51).
pub(crate) fn teks_angka(s: &str) -> bool {
    let t = s.trim();
    let t = t.strip_prefix('-').unwrap_or(t);
    let (bulat, pecahan) = t.split_once('.').unwrap_or((t, ""));
    let digit = |x: &str| x.chars().all(|c| c.is_ascii_digit());
    digit(bulat) && digit(pecahan) && !(bulat.is_empty() && pecahan.is_empty())
}
