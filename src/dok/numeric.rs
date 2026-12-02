// src/dok/numeric.rs — dok::numeric — "numerik tajam": vektor, matriks, statistik lanjutan,
// teori bilangan, dan pencarian akar numerik. Isinya di `crate::numerik_inti` (satu definisi untuk
// interpreter, VM dan runtime LLVM); di sini cuma penerjemah `Value` dan `num_solve`.

use crate::interpreter::{err_value, ok_value, Interpreter, RuntimeError, Signal, Value};
use crate::nilai_k::{Keluar, NilaiK};

/// `Value` sejauh yang dibaca inti bersama: angka, teks, larik, tuple, dict dan struct; selain itu cuma nama tipenya. Di bawah
/// `SARANG_NILAI` tingkat juga cuma nama tipenya — tidak ada inti yang membaca sedalam itu, dan stack tidak habis.
pub(crate) fn ke_nilai(v: &Value) -> NilaiK { ke_nilai_di(v, 0) }

pub(crate) const SARANG_NILAI: usize = 512;

fn ke_nilai_di(v: &Value, dalam: usize) -> NilaiK {
    match v {
        Value::Nil => NilaiK::Nil,
        Value::Unit => NilaiK::Unit,
        Value::Bool(b) => NilaiK::Bool(*b),
        Value::Int(n) => NilaiK::Int(*n),
        Value::Float(f) => NilaiK::Float(*f),
        Value::Str(s) => NilaiK::Str(s.to_string()),
        Value::Array(a) if dalam < SARANG_NILAI =>
            NilaiK::Larik { isi: a.iter().map(|x| ke_nilai_di(x, dalam + 1)).collect(), tampil: String::new() },
        Value::Tuple(t) if dalam < SARANG_NILAI =>
            NilaiK::Tupel { isi: t.iter().map(|x| ke_nilai_di(x, dalam + 1)).collect(), tampil: String::new() },
        Value::Struct { name, fields } if dalam < SARANG_NILAI => NilaiK::Struktur {
            nama: name.clone(), field: fields.iter().map(|(k, x)| (k.clone(), ke_nilai_di(x, dalam + 1))).collect(),
            tampil: String::new(),
        },
        lain => NilaiK::Lain { tipe: lain.type_name(), tampil: String::new() },
    }
}

pub(crate) fn dari_nilai(v: NilaiK) -> Value {
    match v {
        NilaiK::Nil | NilaiK::Kanvas(_) | NilaiK::Lain { .. } => Value::Nil,
        NilaiK::Unit => Value::Unit,
        NilaiK::Bool(b) => Value::Bool(b),
        NilaiK::Int(n) => Value::Int(n),
        NilaiK::Float(f) => Value::Float(f),
        NilaiK::Str(s) => Value::Str(std::sync::Arc::new(s)),
        NilaiK::Larik { isi, .. } => Value::Array(isi.into_iter().map(dari_nilai).collect::<Vec<_>>().into()),
        NilaiK::Tupel { isi, .. } => Value::Tuple(isi.into_iter().map(dari_nilai).collect::<Vec<_>>().into()),
        NilaiK::Struktur { nama, field, .. } => Value::Struct {
            name: nama,
            fields: field.into_iter().map(|(k, x)| (k, dari_nilai(x))).collect::<std::collections::HashMap<_, _>>().into(),
        },
    }
}

fn lewat(nama: &str, args: &[Value]) -> Result<Value, String> {
    let a: Vec<NilaiK> = args.iter().map(ke_nilai).collect();
    crate::numerik_inti::panggil(nama, &a).expect("nama milik numerik_inti").map(dari_nilai)
}

/// Builtin milik inti bersama ber-`Keluar` (`semver_inti`, ..) atas `Value`; nama yang bukan miliknya adalah bug pendaftaran.
pub(crate) fn lewat_keluar(nama: &str, args: &[Value],
                           f: fn(&str, &[NilaiK]) -> Option<Result<Keluar, String>>) -> Result<Value, String> {
    let a: Vec<NilaiK> = args.iter().map(ke_nilai).collect();
    f(nama, &a).expect("nama milik inti bersama").map(|k| match k {
        Keluar::Nilai(v) => dari_nilai(v),
        Keluar::Ok(v) => ok_value(dari_nilai(v)),
        Keluar::Some(v) => crate::interpreter::some_value(dari_nilai(v)),
        Keluar::None => crate::interpreter::none_value(),
        Keluar::Err(v) => Value::Enum { type_name: "Result".to_string(), variant: "Err".to_string(), payload: Some(Box::new(dari_nilai(v))) },
    })
}

fn as_f64(v: &Value) -> Result<f64, String> { crate::numerik_inti::as_f64(&ke_nilai(v)) }

fn arg(args: &[Value], i: usize) -> &Value { args.get(i).unwrap_or(&Value::Nil) }

pub fn vec_add(args: &[Value]) -> Result<Value, String> { lewat("dok::vec_add", args) }
pub fn vec_sub(args: &[Value]) -> Result<Value, String> { lewat("dok::vec_sub", args) }
pub fn vec_scale(args: &[Value]) -> Result<Value, String> { lewat("dok::vec_scale", args) }
pub fn vec_dot(args: &[Value]) -> Result<Value, String> { lewat("dok::vec_dot", args) }
pub fn vec_cross(args: &[Value]) -> Result<Value, String> { lewat("dok::vec_cross", args) }
pub fn vec_norm(args: &[Value]) -> Result<Value, String> { lewat("dok::vec_norm", args) }
pub fn vec_normalize(args: &[Value]) -> Result<Value, String> { lewat("dok::vec_normalize", args) }
pub fn vec_lerp(args: &[Value]) -> Result<Value, String> { lewat("dok::vec_lerp", args) }
pub fn vec_distance(args: &[Value]) -> Result<Value, String> { lewat("dok::vec_distance", args) }
pub fn vec_angle(args: &[Value]) -> Result<Value, String> { lewat("dok::vec_angle", args) }
pub fn mat_new(args: &[Value]) -> Result<Value, String> { lewat("dok::mat_new", args) }
pub fn mat_identity(args: &[Value]) -> Result<Value, String> { lewat("dok::mat_identity", args) }
pub fn mat_add(args: &[Value]) -> Result<Value, String> { lewat("dok::mat_add", args) }
pub fn mat_sub(args: &[Value]) -> Result<Value, String> { lewat("dok::mat_sub", args) }
pub fn mat_mul(args: &[Value]) -> Result<Value, String> { lewat("dok::mat_mul", args) }
pub fn mat_transpose(args: &[Value]) -> Result<Value, String> { lewat("dok::mat_transpose", args) }
pub fn mat_get(args: &[Value]) -> Result<Value, String> { lewat("dok::mat_get", args) }
pub fn mat_set(args: &[Value]) -> Result<Value, String> { lewat("dok::mat_set", args) }
pub fn mat_det(args: &[Value]) -> Result<Value, String> { lewat("dok::mat_det", args) }
pub fn mat_inverse(args: &[Value]) -> Result<Value, String> { lewat("dok::mat_inverse", args) }
pub fn stat_correlation(args: &[Value]) -> Result<Value, String> { lewat("dok::stat_correlation", args) }
pub fn stat_covariance(args: &[Value]) -> Result<Value, String> { lewat("dok::stat_covariance", args) }
pub fn stat_percentile(args: &[Value]) -> Result<Value, String> { lewat("dok::stat_percentile", args) }
pub fn stat_mode(args: &[Value]) -> Result<Value, String> { lewat("dok::stat_mode", args) }
pub fn stat_linreg(args: &[Value]) -> Result<Value, String> { lewat("dok::stat_linreg", args) }
pub fn stat_zscore(args: &[Value]) -> Result<Value, String> { lewat("dok::stat_zscore", args) }
pub fn stat_normal_pdf(args: &[Value]) -> Result<Value, String> { lewat("dok::stat_normal_pdf", args) }
pub fn stat_normal_cdf(args: &[Value]) -> Result<Value, String> { lewat("dok::stat_normal_cdf", args) }
pub fn num_is_prime(args: &[Value]) -> Result<Value, String> { lewat("dok::num_is_prime", args) }
pub fn num_next_prime(args: &[Value]) -> Result<Value, String> { lewat("dok::num_next_prime", args) }
pub fn num_prime_factors(args: &[Value]) -> Result<Value, String> { lewat("dok::num_prime_factors", args) }
pub fn num_mod_pow(args: &[Value]) -> Result<Value, String> { lewat("dok::num_mod_pow", args) }
pub fn num_to_base(args: &[Value]) -> Result<Value, String> { lewat("dok::num_to_base", args) }
pub fn num_from_base(args: &[Value]) -> Result<Value, String> { lewat("dok::num_from_base", args) }

// ─── Pencarian akar (butuh callback ke interpreter) ─────────────────────

/// `dok::num_solve(f, x0, x1, tol?, max_iter?) -> Result<float, str>` —
/// metode secant (tidak butuh turunan eksplisit, cukup dua tebakan awal).
pub type Pemanggil<'a> = &'a mut dyn FnMut(&Value, Vec<Value>) -> Result<Value, String>;

/// Pembungkus untuk interpreter, supaya situs panggilan lamanya tak berubah.
pub fn num_solve(interp: &mut Interpreter, args: &[Value]) -> Result<Value, Signal> {
    let mut panggil = |f: &Value, a: Vec<Value>| -> Result<Value, String> {
        match interp.call_fn(f.clone(), a) {
            Ok(v) => Ok(v),
            Err(Signal::Return(v)) => Ok(v),
            Err(e) => Err(format!("{}", e)),
        }
    };
    num_solve_dgn(&mut panggil, args)
        .map_err(|e| Signal::RuntimeError(RuntimeError::new(e)))
}

pub fn num_solve_dgn(panggil: Pemanggil<'_>, args: &[Value]) -> Result<Value, String> {
    let f = match args.get(0) {
        Some(v) if v.bisa_dipanggil() => v.clone(),
        _ => return Err("dok::num_solve: argumen 1 harus function/closure".to_string()),
    };
    let mut x0 = as_f64(arg(args, 1)).map_err(|e| format!("dok::num_solve: {}", e))?;
    let mut x1 = as_f64(arg(args, 2)).map_err(|e| format!("dok::num_solve: {}", e))?;
    let tol = match args.get(3) { Some(v) => as_f64(v).unwrap_or(1e-9), None => 1e-9 };
    let max_iter = match args.get(4) { Some(Value::Int(n)) => (*n).clamp(1, 10_000) as usize, _ => 100 };

    let call = |panggil: Pemanggil<'_>, x: f64| -> Result<f64, String> {
        let r = panggil(&f, vec![Value::Float(x)])?;
        as_f64(&r).map_err(|e| format!("dok::num_solve: fungsi harus balikin number: {}", e))
    };

    let mut f0 = call(panggil, x0)?;
    for _ in 0..max_iter {
        let f1 = call(panggil, x1)?;
        if (f1 - f0).abs() < 1e-15 {
            return Ok(if f1.abs() < tol { ok_value(Value::Float(x1)) } else { err_value("dok::num_solve: turunan mendekati nol, berhenti") });
        }
        let x2 = x1 - f1 * (x1 - x0) / (f1 - f0);
        if (x2 - x1).abs() < tol {
            return Ok(ok_value(Value::Float(x2)));
        }
        x0 = x1; f0 = f1; x1 = x2;
    }
    Ok(err_value("dok::num_solve: tidak konvergen dalam batas iterasi"))
}
