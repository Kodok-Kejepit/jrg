// src/stdlib/json.rs
// JSON parse + stringify (zero deps, pakai parser dari lsp/mod.rs)

use crate::vm::vm::Vm;
use crate::vm::value::VmValue;
use std::sync::Arc;
use std::collections::HashMap;

/// Pasangan key/value sebuah map, DIURUTKAN menurut key.
/// Objek untuk `json::get`/`has`/`keys`/`values`/`merge`: dict, atau struct milik program. Pegangan pustaka (`Ptr`, `DokDb`, …)
/// dan enum juga `Map` di VM, tapi membaca atau menimpanya memalsukan id milik orang lain dan merusak tipenya (AGI-20261119-05).
fn objek<'a>(nama: &str, ke: usize, v: Option<&'a VmValue>, pakai: &str) -> Result<&'a Arc<crate::vm::value::Peta>, String> {
    let Some(VmValue::Map(m)) = v else { return Err(pakai.to_string()) };
    match &m.label {
        crate::vm::value::Label::Dict => Ok(m),
        crate::vm::value::Label::Struct(t) => {
            if crate::interpreter::galat_index::HANDLE_PUSTAKA.contains(&t.as_ref())
                && crate::vm::visibilitas::field_dideklarasikan(t).is_none() {
                return Err(format!("json::{}: argumen ke-{} adalah pegangan pustaka `{}`, bukan data — kirim datanya, bukan handle-nya", nama, ke, t));
            }
            Ok(m)
        }
        crate::vm::value::Label::Enum { .. } => Err(format!(
            "json::{}: argumen ke-{} harus dict atau struct, dapat `{}`", nama, ke, v.map_or(String::new(), |x| x.type_name_penuh()))),
    }
}

/// Field `k` terlihat dari luar: dict selalu, struct hanya kalau field-nya tidak privat. Pustaka tidak tahu method mana yang
/// memanggilnya, jadi ia melihat apa yang dilihat kode di luar tipe itu.
fn terbuka(m: &crate::vm::value::Peta, k: &str) -> bool {
    match &m.label {
        crate::vm::value::Label::Struct(t) => crate::vm::visibilitas::periksa(t, k, None).is_ok(),
        _ => true,
    }
}

/// Keputusan pemilik 2026-12-02: serialisasi menghormati visibilitas — field privat tidak bocor ke JSON dan tidak
/// dibuang diam-diam, jadi struct yang memilikinya DITOLAK. Pustaka melihat dari luar tipe, seperti `json::get`.
fn privat_tidak_bocor(m: &crate::vm::value::Peta) -> Result<(), String> {
    let crate::vm::value::Label::Struct(t) = &m.label else { return Ok(()) };
    let mut privat: Vec<String> = bagian_json(m).into_iter().map(|(k, _)| k).filter(|k| !terbuka(m, k)).collect();
    privat.sort();
    match privat.first() {
        Some(k) => Err(crate::interpreter::galat_index::json_field_privat(&crate::ruang_tipe::bersih(t), k)),
        None => Ok(()),
    }
}

fn pasangan_terurut(
    g: &crate::vm::value::IsiPeta,
) -> Vec<(&String, &VmValue)> {
    let mut v: Vec<(&String, &VmValue)> =
        g.iter().map(|(k, v)| (&**k, v)).collect();
    v.sort_unstable_by(|a, b| a.0.cmp(b.0));
    v
}

/// Pasangan yang ditulis untuk sebuah `Map` biasa (dict atau struct).
fn bagian_json(m: &crate::vm::value::Peta) -> Vec<(String, VmValue)> {
    let g = m.lock().unwrap_or_else(|p| p.into_inner());
    pasangan_terurut(&g).into_iter().map(|(k, x)| (k.clone(), x.clone())).collect()
}

/// Sama, untuk penulis yang boleh GAGAL: payload sebuah varian bisa memuat
/// nilai yang tidak punya padanan JSON.
fn enum_ke_json_hasil(v: &VmValue) -> Result<Option<String>, String> {
    let Some((_, varian, payload)) = v.bagian_enum() else { return Ok(None) };
    Ok(Some(match payload {
        None => json_escape(varian),
        Some(p) => format!("{{{}:{}}}", json_escape(varian), stringify(p, 0, false)?),
    }))
}

/// Pintu untuk `dok::json_encode`, supaya bahasa ini punya SATU penyandi JSON.
pub fn stringify_pub(v: &VmValue) -> Result<String, String> { stringify(v, 0, false) }

pub fn register(vm: &mut Vm) {
    use VmValue::*;

    vm.def("json::parse", |a| match a.get(0) {
        Some(Str(s)) => parse_json(s.as_str())
            .map_err(|e| format!("json::parse: {}", e)),
        _ => Err("json::parse(s: string)".to_string()),
    });

    vm.def("json::stringify", |a| match a.get(0) {
        Some(v) => Ok(Str(Arc::new(stringify(v, 0, false)?))),
        None    => Ok(Str(Arc::new("null".to_string()))),
    });

    // Lebar indentasinya DIPAKAI: dulu dibaca lalu dibuang, jadi `json::pretty(v, 4)`
    // tetap dua spasi dan argumen bertipe apa pun diterima diam-diam.
    vm.def("json::pretty", |a| {
        let val    = a.get(0).unwrap_or(&Nil);
        let indent = match a.get(1) {
            None => 2,
            Some(Int(n)) if (0..=16).contains(n) => *n as usize,
            Some(Int(n)) => return Err(format!(
                "json::pretty: lebar indentasi {} di luar jangkauan 0 sampai 16", n)),
            Some(lain) => return Err(format!(
                "json::pretty: argumen ke-2 (lebar indentasi) harus bilangan bulat, dapat `{}`",
                lain.type_name_penuh())),
        };
        Ok(Str(Arc::new(stringify_pretty(val, 0, indent)?)))
    });

    vm.def("json::get", |a| {
        let m = objek("get", 1, a.get(0), "json::get(obj, key)")?;
        let Some(Str(k)) = a.get(1) else { return Err("json::get(obj, key)".to_string()) };
        // Field privat tidak dibaca dari luar tipenya: kalimat yang sama dengan `x.f`.
        if let crate::vm::value::Label::Struct(t) = &m.label { crate::vm::visibilitas::periksa(t, k, None)?; }
        // `Option`: kunci ber-isi `null` dan kunci yang tidak ada dulu sama-sama `nil`.
        Ok(m.lock().unwrap().get(k.as_str()).cloned().map(VmValue::some).unwrap_or_else(VmValue::none))
    });

    // Menjawab objek BARU, seperti `dict::set`. Dulu ia menulis ke peta
    // argumennya: `--vm` mengubah milik pemanggil lewat alias, sementara acuan
    // (lewat jembatan yang menyalin) tidak mengubah apa pun — dan dua-duanya `nil`.
    vm.def("json::set", |a| match (a.get(0), a.get(1), a.get(2)) {
        (Some(o @ Map(m)), Some(Str(k)), Some(v)) if o.type_name_penuh() == "dict" => {
            let mut isi = m.lock().unwrap().clone();
            isi.insert(crate::vm::value::Kunci(k.clone()), v.clone());
            Ok(VmValue::Map(Arc::new(crate::vm::value::Peta::dari_isi(crate::vm::value::Label::Dict, isi))))
        }
        _ => Err("json::set(obj, key, val)".to_string()),
    });

    vm.def("json::has", |a| {
        let m = objek("has", 1, a.get(0), "json::has(obj, key)")?;
        let Some(Str(k)) = a.get(1) else { return Err("json::has(obj, key)".to_string()) };
        if let crate::vm::value::Label::Struct(t) = &m.label { crate::vm::visibilitas::periksa(t, k, None)?; }
        Ok(Bool(m.lock().unwrap().contains_key(k.as_str())))
    });

    vm.def("json::keys", |a| {
        let m = objek("keys", 1, a.get(0), "json::keys(obj)")?;
        let g = m.lock().unwrap();
        let ks: Vec<VmValue> = pasangan_terurut(&g).into_iter()
            .filter(|(k, _)| terbuka(m, k))
            .map(|(k, _)| Str(Arc::new(k.clone())))
            .collect();
        Ok(Array(Arc::new(std::sync::Mutex::new(ks.into()))))
    });

    vm.def("json::values", |a| {
        let m = objek("values", 1, a.get(0), "json::values(obj)")?;
        // Urutannya harus SAMA dengan `json::keys` (termasuk saringan field privat), supaya `keys[i]` dan `values[i]`
        // benar-benar sepasang.
        let g = m.lock().unwrap();
        let vs: Vec<VmValue> = pasangan_terurut(&g).into_iter()
            .filter(|(k, _)| terbuka(m, k))
            .map(|(_, v)| v.clone())
            .collect();
        Ok(Array(Arc::new(std::sync::Mutex::new(vs.into()))))
    });

    vm.def("json::merge", |a| {
        use crate::vm::value::Label;
        let a_map = objek("merge", 1, a.get(0), "json::merge(a, b)")?;
        let b_map = objek("merge", 2, a.get(1), "json::merge(a, b)")?;
        // Label mengikuti aturan kuncinya: milik `b` menang kalau ia bukan dict.
        let label = match &b_map.label {
            Label::Dict => a_map.label.clone(),
            lain => lain.clone(),
        };
        let sama_tipe = match (&a_map.label, &label) {
            (Label::Dict, Label::Dict) => true,
            (Label::Struct(x), Label::Struct(y)) => x == y,
            _ => false,
        };
        // Isi `a` utuh kalau hasilnya bertipe sama (field privatnya tetap miliknya) atau `a` dict; selain itu cuma yang
        // terbuka: struct bertipe lain tidak membawa field privatnya ke tipe yang tidak mendeklarasikannya.
        let mut merged = if sama_tipe || matches!(a_map.label, Label::Dict) {
            a_map.lock().unwrap().clone()
        } else {
            let g = a_map.lock().unwrap();
            let mut baru = crate::vm::value::IsiPeta::tabel(g.len(), false);
            for (k, v) in g.iter() { if terbuka(a_map, k) { baru.insert(k.clone(), v.clone()); } }
            baru
        };
        let b_struct = matches!(b_map.label, Label::Struct(_));
        for (k, v) in b_map.lock().unwrap().iter() {
            // Field privat milik `b` sendiri ikut terbawa (hasilnya bertipe `b`, jadi tetap terjaga); selain itu field privat
            // tipe hasil tidak ditimpa dari luar (AGI-20261119-05).
            let milik_b = b_struct && !terbuka(b_map, k);
            if !milik_b { if let Label::Struct(t) = &label { crate::vm::visibilitas::periksa(t, k, None)?; } }
            merged.insert(k.clone(), v.clone());
        }
        Ok(Map(Arc::new(crate::vm::value::Peta::dari_isi(label, merged))))
    });
}

// ─── Parser ──────────────────────────────────────────────────────────────

/// Urai lewat pengurai bersama (`json_inti`), lalu jadikan nilai VM. Kunci kembar ditolak `json_inti`.
fn parse_json(s: &str) -> Result<VmValue, String> {
    fn ke_vm(j: crate::json_inti::Json) -> VmValue {
        use crate::json_inti::Json;
        match j {
            Json::Null => VmValue::Nil,
            Json::Bool(b) => VmValue::Bool(b),
            Json::Int(n) => VmValue::Int(n),
            Json::Float(f) => VmValue::Float(f),
            Json::Str(t) => VmValue::str(t),
            Json::Arr(a) => VmValue::array(a.into_iter().map(ke_vm).collect()),
            Json::Obj(o) => {
                let mut map = HashMap::new();
                for (k, v) in o { map.insert(k, ke_vm(v)); }
                VmValue::map(map)
            }
        }
    }
    crate::json_inti::urai(s).map(ke_vm)
}

// ─── Serializer ───────────────────────────────────────────────────────────

/// Pegangan pustaka berwujud struct (`Ptr`, `Future`, `DokDb`, …) dulu tertulis `{"id":1}` — dict yang kehilangan sifat
/// pegangannya dan tidak bisa dibaca kembali, padahal `Mutex` ditolak. Struct program bernama sama tidak terkena.
fn pegangan_pustaka(v: &VmValue) -> Option<String> {
    let VmValue::Map(m) = v else { return None };
    let crate::vm::value::Label::Struct(t) = &m.label else { return None };
    if !crate::interpreter::galat_index::HANDLE_PUSTAKA.contains(&t.as_ref())
        || crate::vm::visibilitas::field_dideklarasikan(t).is_some() { return None; }
    let jalan = match t.as_ref() {
        "Ptr" => "kirim nilai yang ditunjuknya (`ptr::get(p)`), bukan pointernya",
        "Future" | "Task" => "kirim hasilnya (`future::await`, `task::join`), bukan tugasnya",
        _ => "kirim datanya, bukan handle-nya",
    };
    Some(crate::interpreter::galat_index::tidak_bisa_jadi_json(t, jalan))
}

/// Nilai yang tidak punya padanan JSON DITOLAK, bukan dipalsukan jadi teks:
/// `NaN`/`inf` menghasilkan keluaran yang bukan JSON, dan `"<function>"`
/// tampak seperti data di program yang membacanya.
fn stringify(v: &VmValue, _depth: usize, _pretty: bool) -> Result<String, String> {
    let mut keluar = String::new();
    tulis_json(v, &mut keluar)?;
    Ok(keluar)
}

/// Ditulis ke SATU penyangga (dulu string per tingkat, kuadratik), dan stack yang menipis berlanjut di thread baru.
fn tulis_json(v: &VmValue, out: &mut String) -> Result<(), String> {
    if crate::interpreter::stack_menipis() == Some(true) {
        let s = crate::interpreter::di_stack_lega(|| { let mut o = String::new(); tulis_json(v, &mut o).map(|_| o) })?;
        out.push_str(&s);
        return Ok(());
    }
    let tolak = |apa: &str, jalan: &str| -> Result<(), String> {
        Err(crate::interpreter::galat_index::tidak_bisa_jadi_json(apa, jalan))
    };
    match v {
        VmValue::Nil | VmValue::Unit => out.push_str("null"),
        VmValue::Bool(b)      => out.push_str(if *b { "true" } else { "false" }),
        VmValue::Int(n)       => out.push_str(&n.to_string()),
        VmValue::Float(f)     => match crate::json_inti::sandi_pecahan(*f) {
            Some(t) => out.push_str(&t),
            None => return tolak(&format!("{}", f), crate::json_inti::JALAN_PECAHAN),
        },
        VmValue::Str(s)       => out.push_str(&json_escape(s)),
        // Rune di-serialisasi sebagai string 1-karakter, sama seperti JSON
        // tidak punya tipe karakter tersendiri.
        VmValue::Rune(c)      => out.push_str(&json_escape(&c.to_string())),
        VmValue::Array(a)     => {
            out.push('[');
            for (i, x) in a.lock().unwrap().iter().enumerate() { if i > 0 { out.push(','); } tulis_json(x, out)?; }
            out.push(']');
        }
        VmValue::Tuple(t)     => {
            out.push('[');
            for (i, x) in crate::vm::value::isi_tuple(t).iter().enumerate() { if i > 0 { out.push(','); } tulis_json(x, out)?; }
            out.push(']');
        }
        VmValue::Map(m)       => {
            if let Some(e) = pegangan_pustaka(v) { return Err(e); }
            privat_tidak_bocor(m)?;
            if let Some(j) = enum_ke_json_hasil(v)? { out.push_str(&j); return Ok(()); }
            out.push('{');
            for (i, (k, x)) in bagian_json(m).iter().enumerate() {
                if i > 0 { out.push(','); }
                out.push_str(&json_escape(k));
                out.push(':');
                tulis_json(x, out)?;
            }
            out.push('}');
        }
        // Array numerik jadi array JSON biasa — itu satu-satunya bentuk
        // JSON yang punya arti untuknya, dan menuliskannya sebagai
        // `"<wokwok>"` akan membuang datanya tanpa memberi tahu.
        VmValue::Nd(a) => tulis_json(&crate::wokwok::daftar::ke_daftar(a), out)?,
        // Fungsi dan handle tidak punya padanan JSON. Dulu keduanya jadi
        // TEKS (`"<function>"`, `"<canvas>"`) yang tampak seperti data.
        VmValue::Function(_) | VmValue::NativeFn(_) | VmValue::Ktor(_)
        | VmValue::ExternFn(_) | VmValue::Closure(_) =>
            return tolak("fungsi", crate::json_inti::JALAN_FUNGSI),
        VmValue::Channel(_)  => return tolak("channel", crate::json_inti::JALAN_CHANNEL),
        VmValue::Sinkron(p)  => return tolak(p.nama_tipe(), crate::json_inti::JALAN_PEGANGAN),
        VmValue::Asing(a)    => return tolak(&a.nama_tipe(), "ambil nilainya dulu (`py::to_jrg`, `js::to_jrg`, \
                                      `php::to_jrg`), bukan handle-nya"),
        VmValue::Canvas(_)   => return tolak("canvas",
            "simpan gambarnya (`canvas::save_png`) lalu kirim nama berkasnya"),
        VmValue::Ptr(_)      => return tolak("ptr",
            "kirim nilai yang ditunjuknya (`ptr::get(p)`), bukan pointernya"),
        // Sel binding closure tidak pernah sampai ke sini lewat jalur
        // normal, tapi kalau sampai, yang harus di-serialisasi adalah NILAI
        // di dalam binding-nya.
        VmValue::Cell(c)     => tulis_json(&c.lock().unwrap_or_else(|p| p.into_inner()), out)?,
    }
    Ok(())
}

fn stringify_pretty(v: &VmValue, depth: usize, indent: usize) -> Result<String, String> {
    if crate::interpreter::stack_menipis() == Some(true) {
        return crate::interpreter::di_stack_lega(|| stringify_pretty(v, depth, indent));
    }
    let pad   = " ".repeat(depth * indent);
    let inner = " ".repeat((depth + 1) * indent);
    match v {
        VmValue::Array(a) => {
            let g = a.lock().unwrap();
            if g.is_empty() { return Ok("[]".to_string()); }
            let mut items: Vec<String> = Vec::new();
            for x in g.iter() {
                items.push(format!("{}{}", inner, stringify_pretty(x, depth + 1, indent)?));
            }
            Ok(format!("[\n{}\n{}]", items.join(",\n"), pad))
        }
        // Tuple ditulis seperti larik: dulu tetap rapat (`[1,2]`) di tengah keluaran berindentasi.
        VmValue::Tuple(t) => {
            let isi = crate::vm::value::isi_tuple(t);
            if isi.is_empty() { return Ok("[]".to_string()); }
            let mut items: Vec<String> = Vec::new();
            for x in isi.iter() {
                items.push(format!("{}{}", inner, stringify_pretty(x, depth + 1, indent)?));
            }
            Ok(format!("[\n{}\n{}]", items.join(",\n"), pad))
        }
        VmValue::Map(m) => {
            if let Some(e) = pegangan_pustaka(v) { return Err(e); }
            privat_tidak_bocor(m)?;
            // Enum ditulis dengan indentasi yang sama dengan objek lain; memakai
            // `enum_ke_json` di sini akan menaruh pembungkusnya di satu baris
            // sementara isinya multi-baris.
            if let Some((_, varian, payload)) = v.bagian_enum() {
                return match payload {
                    None => Ok(json_escape(varian)),
                    Some(p) => Ok(format!("{{\n{}{}: {}\n{}}}",
                        inner, json_escape(varian),
                        stringify_pretty(p, depth + 1, indent)?, pad)),
                };
            }
            let mut pairs: Vec<String> = Vec::new();
            for (k, val) in bagian_json(m).iter() {
                pairs.push(format!("{}{}: {}",
                    inner, json_escape(k), stringify_pretty(val, depth + 1, indent)?));
            }
            if pairs.is_empty() { return Ok("{}".to_string()); }
            Ok(format!("{{\n{}\n{}}}", pairs.join(",\n"), pad))
        }
        _ => stringify(v, depth, false),
    }
}

fn json_escape(s: &str) -> String { crate::json_inti::sandi_teks(s) }
