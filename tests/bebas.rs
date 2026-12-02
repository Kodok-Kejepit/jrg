// tests/bebas.rs — kernel `jrgc --bebas` (tanpa sistem operasi) boot di QEMU dan menjawab seperti mesin acuan.
// Dilewati dengan catatan kalau `qemu-system-x86_64` tidak ada; CI memasangnya.

use std::process::{Command, Stdio};

fn jrgc() -> &'static str { env!("CARGO_BIN_EXE_jrgc") }

fn ada_qemu() -> bool {
    let ada = Command::new("qemu-system-x86_64").arg("--version").stdout(Stdio::null()).stderr(Stdio::null()).status()
        .map_or(false, |s| s.success());
    // Di CI QEMU dipasang: yang hilang di sana = gagal, bukan tes yang dilewati diam-diam.
    assert!(ada || std::env::var_os("JRG_QEMU_WAJIB").is_none(), "JRG_QEMU_WAJIB diset tapi qemu-system-x86_64 tidak ada");
    ada
}

struct Hasil { keluaran: String, galat: String, kode: i32 }

fn jalankan(src: &str, mode: &[&str]) -> Hasil {
    static URUT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = URUT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("jrg-uji-bebas-{}-{}", std::process::id(), n));
    std::fs::create_dir_all(&dir).unwrap();
    let f = dir.join("kernel.jrg");
    std::fs::write(&f, src).unwrap();
    let out = Command::new(jrgc()).arg(&f).args(mode).args(if mode.is_empty() { vec![] } else {
        vec!["-o".to_string(), dir.join("kernel.elf").display().to_string()] })
        .env("JRG_BAHASA", "id").env("JRG_SOPAN", "1").stdin(Stdio::null()).output().unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    Hasil { keluaran: String::from_utf8_lossy(&out.stdout).into(), galat: String::from_utf8_lossy(&out.stderr).into(),
        kode: out.status.code().unwrap_or(-1) }
}

/// Program biasa: keluaran dan kode keluar kernel sama dengan interpreter.
const SAMA: &[(&str, &str)] = &[
    ("angka, teks, struct, closure, dict", r#"struct Titik { pub x: int, pub y: int }
fn fib(n: int) -> int { if n < 2 { n } else { fib(n - 1) + fib(n - 2) } }
fn main() {
  wok("Halo dari JRG tanpa OS!")
  var s = 0
  for i in 0..10 { s = s + i * i }
  wok("jumlah kuadrat:", s, "fib(20) =", fib(20))
  let t = Titik { x: 3, y: 4 }
  wok(t, [1, 2, 3].map(|x| x * 10), 3.14159, 1.0 / 3.0)
  var d = {"a": 1}
  d["b"] = 2
  wok(d, str::upper("besar"), len("héllo"), "日本".chars())
}
"#),
    ("enum, match, Option, Result dan ?", r#"enum Bentuk { Kotak(int), Lingkaran(float) }
fn luas(b: Bentuk) -> float { match b { Bentuk::Kotak(s) => (s * s) as float, Bentuk::Lingkaran(r) => 3.0 * r * r } }
fn bagi(a: int, b: int) -> Result<int, string> { if b == 0 { Err("nol") } else { Ok(a / b) } }
fn dua(a: int) -> Result<int, string> { let x = bagi(a, 2)?; Ok(x * 2) }
fn main() {
  wok(luas(Bentuk::Kotak(3)), luas(Bentuk::Lingkaran(2.0)))
  wok(bagi(7, 0), dua(9), [1, 2, 3].find(|x| x > 5))
}
"#),
    ("goroutine, channel, select dan defer", r#"fn main() {
  let c = make_chan(int)
  let selesai = make_chan(bool)
  spawn { for i in 0..5 { c <- i * i }; selesai <- true }
  var jumlah = 0
  var jalan = true
  while jalan {
    select {
      case v := <-c: jumlah = jumlah + v
      case <-selesai: jalan = false
    }
  }
  defer wok("defer terakhir")
  wok("jumlah", jumlah)
}
"#),
    ("galat saat jalan berlokasi dan kode keluar", r#"fn main() {
  wok("sebelum")
  let a = [1, 2, 3]
  wok(a[5])
}
"#),
    // libm glibc statis dengan varian IFUNC yang sama dengan proses biasa: hasil pecahan sama sampai bit terakhir.
    ("fungsi matematika atas nilai saat jalan", r#"fn main() {
  let x = 0.001 * (len(env::args()) as float)
  for i in 0..400 {
    let v = x * (i as float) * 13.7 + 0.01
    wok(math::ln(v), math::exp(v / 50.0), math::sin(v), math::cos(v), math::tan(v), math::pow(v, 1.7),
      math::atan2(v, 3.0), math::sqrt(v), math::log10(v), math::asin(math::sin(v)), math::atan(v), math::hypot(v, 2.0))
  }
}
"#),
    ("exit dengan kode", "fn main() {\n  wok(\"keluar 3\")\n  exit(3)\n}\n"),
    // Jembatan mini runtime (`numerik_inti` bersama): `dok::` numerik tanpa pustaka jembatan.
    ("dok:: numerik lewat jembatan mini", r#"fn coba(f) { match tangkap(f) { Result::Ok(v) => wok("ok", v), Result::Err(g) => wok("err", g.pesan) } }
fn main() {
  let m = [[2, 1], [1, 3]]
  wok(dok::vec_dot([1.5, 2], [2, 4]), dok::vec_norm([3, 4]), dok::vec_cross([1, 0, 0], [0, 1, 0]))
  wok(dok::mat_mul(m, dok::mat_identity(2)), dok::mat_det(m), dok::mat_inverse(m), dok::mat_transpose([[1, 2, 3]]))
  wok(dok::stat_percentile([5, 1, 3, 2], 50), dok::stat_zscore([1, 2, 3]), dok::stat_normal_cdf(1.0))
  wok(dok::num_prime_factors(600851475143), dok::num_is_prime(1000003), dok::num_mod_pow(3, 200, 1000007))
  wok(dok::num_to_base(255, 16), dok::num_from_base("-ff", 16), dok::num_next_prime(100))
  coba(|| dok::vec_add([1, 2], [1]))
  coba(|| dok::mat_inverse([[1, 2], [2, 4]]))
}
"#),
    ("dok::/http:: url lewat jembatan mini", r#"fn coba(f) { match tangkap(f) { Result::Ok(v) => wok("ok", v), Result::Err(g) => wok("err", g.pesan) } }
fn main() {
  let s = dok::url_encode("a b&c=é/~")
  wok(s, dok::url_decode(s), http::url_encode("x y"), http::url_decode("%41%zz%4+1"))
  coba(|| dok::url_decode("%ff"))
  coba(|| http::url_decode("%c3"))
}
"#),
    ("semver:: dan d.k atas dict lewat jembatan mini", r#"fn coba(f) { match tangkap(f) { Result::Ok(v) => wok("ok", v), Result::Err(g) => wok("err", g.pesan) } }
fn main() {
  wok(semver::parse("1.2.3-rc.1+b.5"), semver::parse("v1.2.3"))
  let d = semver::parse("2.0.0").unwrap()
  wok(d["mayor"] + 1, d.pra, len(d.build), d.minor)
  wok(semver::compare("1.0.0-alpha", "1.0.0"), semver::compare("x", "1.0.0"))
  wok(semver::satisfies("1.9.9", "^1.2.3"), semver::satisfies("2.0.0-rc.1", "<2.0.0"), semver::satisfies("1.2.3", "1.2.3"))
  coba(|| semver::parse(5))
  coba(|| d.zz)
}
"#),
    ("gzip:: lewat jembatan mini", r#"fn coba(f) { match tangkap(f) { Result::Ok(v) => wok("ok", v), Result::Err(g) => wok("err", g.pesan) } }
fn main() {
  let z = gzip::compress("halo halo halo gzip ✓")
  wok(len(z), z[0], z[1], arr::take(z, 12))
  wok(gzip::decompress_text(z), gzip::decompress(gzip::compress([1, 2, 3, 255])))
  wok(gzip::decompress([80, 75, 3, 4]), gzip::decompress([]))
  wok(gzip::decompress_text(gzip::compress([255, 254])))
  var r = z
  r[len(r) - 6] = (r[len(r) - 6] + 1) % 256
  wok(gzip::decompress(r))
  coba(|| gzip::compress(5))
  coba(|| gzip::decompress([1, 300]))
  coba(|| gzip::decompress("teks"))
}
"#),
    ("xml:: lewat jembatan mini", r#"fn coba(f) { match tangkap(f) { Result::Ok(v) => wok("ok", v), Result::Err(g) => wok("err", g.pesan) } }
fn main() {
  let d = xml::parse("<?xml version=\"1.0\"?><a x='1' y=\"&lt;&#x41;\">t<b/><![CDATA[<i>]]>&amp;</a>").unwrap()
  wok(d)
  wok(d.nama, d.atribut["y"], len(d.anak))
  wok(xml::stringify(d))
  wok(xml::parse("<!DOCTYPE r [<!ENTITY x SYSTEM \"file:///etc/passwd\">]><r>&x;</r>"), xml::parse("<a x='1' x='2'/>"))
  wok(xml::escape("\"<&>\n"))
  wok(xml::stringify({"nama": "p", "atribut": {"n": 5, "f": 1.5, "b": true}, "anak": ["hai & <x>"]}))
  wok(xml::stringify({"nama": "a onload=x"}), xml::stringify(5), xml::stringify({"nama": "q", "anak": 3}))
  coba(|| xml::parse(5))
}
"#),
    ("url:: lewat jembatan mini", r#"fn coba(f) { match tangkap(f) { Result::Ok(v) => wok("ok", v), Result::Err(g) => wok("err", g.pesan) } }
fn main() {
  let u = url::parse("HTTPS://Pak:rahasia@Contoh.ID:443/a/./b/../c?x=1&y#f").unwrap()
  wok(u)
  wok(u.host, u.port, u.jalur)
  wok(url::parse("http://[0:0::1]:81/%2e%2E/x"), url::parse("http://a b/"), url::parse("http://0x7f.1/"))
  wok(url::build({"skema": "https", "host": "contoh.id", "port": 8080, "jalur": "/x", "query": "a=1"}))
  wok(url::build({"skema": "http", "host": "a:6379"}))
  coba(|| url::build({"skema": "http", "zz": 1, "aa": 2}))
  wok(url::join("http://a/b/c/d;p?q", "../g"), url::join("http://a/b/c/d;p?q", "//g"))
  wok(url::query_parse("a=1&b=%20x&a=2&c"), url::query_parse("%zz"))
  wok(url::query_build({"b": "x y", "a": 1}), url::query_build([["k", "é&"], ["k", 2]]))
  coba(|| url::parse(5))
  coba(|| url::query_build([1]))
  coba(|| url::build("x"))
}
"#),
    ("toml:: lewat jembatan mini", r#"fn coba(f) { match tangkap(f) { Result::Ok(v) => wok("ok", v), Result::Err(g) => wok("err", g.pesan) } }
fn main() {
  let src = "judul = \"a\\tb\"\nx.y = 1_000\n[t]\nf = -1.5e3\nh = 0xff\nw = 1979-05-27 07:32:00Z\n[[l]]\nn = 1\n[[l]]\n[a.b]\n[a]\nc = [1, \"x\", [true], {k = 2},]\n"
  let d = toml::parse(src).unwrap()
  wok(d)
  wok(d.t.h, d["x"]["y"], len(d.l))
  wok(toml::stringify(d))
  wok(toml::parse("a = 1\na = 2"), toml::parse("a = 9223372036854775808"), toml::parse("a = 2023-02-29"))
  wok(toml::stringify({"b": [1, 2.5], "a": "x\"y", "s": {"k": true}, "l": [{"n": 1}, {"n": 2}]}))
  wok(toml::stringify(5), toml::stringify({"a": [1, [2]]}))
  coba(|| toml::parse(5))
}
"#),
    ("dok::json_encode native, dok::json_decode tanpa objek lewat jembatan mini", r#"struct T { a: int, b: string }
enum E { A, B(int) }
fn coba(f) { match tangkap(f) { Result::Ok(v) => wok("ok", v), Result::Err(g) => wok("err", g.pesan) } }
fn main() {
  wok(dok::json_encode({"a": 1, "b": [1, 2]}), dok::json_encode([1, 2.5, nil, "x"]), dok::json_encode(T { a: 1, b: "x" }))
  wok(dok::json_encode(Some(3)), dok::json_encode(E::B(2)), dok::json_encode((1, "a")), dok::json_encode(()))
  coba(|| dok::json_encode(1.0 / 0.0))
  wok(dok::json_decode("[1, 2.5, null, \"é\", [true]]"), dok::json_decode("3"), dok::json_decode("\"x\""))
  wok(dok::json_decode("{\"admin\": false, \"adm\\u0069n\": true}"), dok::json_decode("tidak"), dok::json_decode("1 2"))
  wok(dok::json_decode("-1e999"), dok::json_decode("[1,"))
  coba(|| dok::json_decode(5))
}
"#),
    ("struct/tuple/enum milik program sebagai argumen jembatan mini", r#"struct Base { pub rahasia: int = 7, pub nama: string = "b", pub anak: Option<int> = None }
struct T { pub a: int, pub b: string }
fn main() {
  let f = |x| x.rahasia
  let g = |x| x.nama
  wok(f(Base { rahasia: 5 }), g(Base {}))
  let h = |x| x.anak
  wok(h(Base {}))
  let t = |x| x.1
  wok(t((1, "dua")))
  wok(toml::stringify(dict { a: (1, 2) }), toml::stringify({"x": T { a: 1, b: "q" }}))
  wok(xml::stringify(T { a: 1, b: "q" }), semver::parse("1.0.0").is_ok())
}
"#),
    ("field struct lewat closure tanpa tipe (::field atas struct buram)", r#"struct Base { rahasia: int = 7 }
impl Base { fn intip(self, o) { let g = || o.rahasia
 return g() }
fn lewat(self, o) { let f = |x| x.rahasia
 return f(o) }
fn buka(self) { return |o| o.rahasia } }
let b = Base {}
wok(b.intip(Base { rahasia: 3 }), b.lewat(Base { rahasia: 5 }))
let g = b.buka()
wok(g(Base { rahasia: 4 }))
"#),
    ("dok::host_check/multipart/berkas_aman lewat jembatan mini", r#"fn req(hs, b) { return dict { headers: hs, body: b } }
fn coba(f) { match tangkap(f) { Result::Ok(v) => wok("ok", v), Result::Err(g) => wok("err", g.pesan) } }
fn main() {
  let izin = ["contoh.id", ".jrg.web.id", "127.0.0.1:8080", "[::1]:8080"]
  for _, h in ["contoh.id", "CONTOH.id.", "a.jrg.web.id:443", "evil-jrg.web.id", "127.0.0.1:9090", "[0::1]:8080", "0x7f.0.0.1:8080", "contoh.id@evil"] {
    wok(h, dok::host_check(req([("Host", h)], ""), izin))
  }
  wok(dok::host_check(req([], ""), izin), dok::host_check(req([("host", "a"), ("Host", "b")], ""), izin))
  coba(|| dok::host_check(req([("Host", "a")], ""), ["*"]))
  coba(|| dok::host_check(req([("Host", "a")], ""), []))
  coba(|| dok::host_check(5, izin))
  let mp = "--XyZ\r\nContent-Disposition: form-data; name=\"a\"\r\n\r\nsatu\r\n--XyZ\r\nContent-Disposition: form-data; name=\"f\"; filename=\"../../x.txt\"\r\nContent-Type: text/plain\r\n\r\nhalo\r\n--XyZ--\r\n"
  let bs = dok::multipart(req([("Content-Type", "multipart/form-data; boundary=XyZ")], mp)).unwrap()
  wok(len(bs), bs[0].nama, bs[0].isi, bs[1].berkas, bs[1].tipe)
  wok(dok::multipart(req([("Content-Type", "text/plain")], "")), dok::multipart(req([("Content-Type", "multipart/form-data; boundary=\"a\\\"\"")], "")))
  wok(dok::form(req([("Content-Type", "text/plain")], "a=1")), dok::form(req([], "a=1")))
  wok(dok::berkas_aman("../../etc/passwd"), dok::berkas_aman("..."), dok::berkas_aman("CON.txt"), dok::berkas_aman("é x.png"))
  coba(|| dok::berkas_aman(5))
}
"#),
    ("stack habis di main, defer tetap jalan", r#"fn turun(n: int) -> int { return turun(n + 1) + 1 }
fn main() {
  defer wok("defer jalan")
  wok(turun(0))
}
"#),
    ("stack habis di goroutine dan di tangkap", r#"fn turun(n: int) -> int { return turun(n + 1) + 1 }
fn main() {
  match tangkap(|| turun(0)) { Err(g) => wok("tertangkap:", str::substr(g.pesan, 0, 21)), Ok(_) => wok("?") }
  let c = make_chan(int)
  spawn { c <- turun(0) }
  wok("main lanjut")
}
"#),
];

#[test]
fn kernel_bebas_menjawab_seperti_acuan() {
    if !ada_qemu() { eprintln!("dilewati: qemu-system-x86_64 tidak ada"); return; }
    let mut gagal = Vec::new();
    for (nama, src) in SAMA {
        let a = jalankan(src, &[]);
        let b = jalankan(src, &["--bebas"]);
        // Kalimat stack habis LLVM tidak menyebut fungsinya (biner tidak menghitung kedalaman); sisanya sama persis.
        let galat_sama = if nama.contains("stack habis") { b.galat.contains("rekursi terlalu dalam") }
            else { a.galat.lines().next() == b.galat.lines().next() };
        if (a.keluaran.as_str(), a.kode) != (b.keluaran.as_str(), b.kode) || !galat_sama {
            gagal.push(format!("{nama}\n  acuan: {:?} {} {:?}\n  bebas: {:?} {} {:?}", a.keluaran, a.kode,
                a.galat.lines().next(), b.keluaran, b.kode, b.galat.lines().next()));
        }
    }
    assert!(gagal.is_empty(), "kernel --bebas berbeda dari acuan:\n{}", gagal.join("\n"));
}

/// `asli::`: perangkat keras dari JRG — port, memori VGA, CPUID, MSR, interupsi timer.
#[test]
fn asli_menyentuh_perangkat_keras() {
    if !ada_qemu() { eprintln!("dilewati: qemu-system-x86_64 tidak ada"); return; }
    let src = r#"package main
var DETAK = 0
fn teks_reg(r: int) -> string {
  var s = ""
  for i in 0..4 { s = s + str(rune((r >> (i * 8)) & 255)) }
  s
}
pub fn main() {
  let (_, b, c, d) = asli::cpuid(0, 0)
  wok("vendor ada:", len(teks_reg(b) + teks_reg(d) + teks_reg(c)) == 12)
  asli::tulis16(0xB8000 + 160 * 10, 0x1F4A)
  wok("vga:", asli::baca16(0xB8000 + 160 * 10))
  wok("paging:", (asli::cr0() >> 31) & 1, "LME:", (asli::rdmsr(0xC0000080) >> 8) & 1)
  asli::interupsi(32, |v| { DETAK = DETAK + v - 31; asli::outb(0x20, 0x20) })
  for _, p in [[0x20, 0x11], [0xA0, 0x11], [0x21, 32], [0xA1, 40], [0x21, 4], [0xA1, 2], [0x21, 1], [0xA1, 1], [0x21, 0xFE], [0xA1, 0xFF]] {
    asli::outb(p[0], p[1])
  }
  asli::outb(0x43, 0x36)
  asli::outb(0x40, 11932 & 255)
  asli::outb(0x40, 11932 >> 8)
  asli::sti()
  while DETAK < 10 { asli::hlt() }
  asli::cli()
  wok("detak timer:", DETAK)
  asli::outb(0x3F8, 256)
}
"#;
    let b = jalankan(src, &["--bebas"]);
    assert_eq!(b.keluaran, "vendor ada: true\nvga: 8010\npaging: 1 LME: 1\ndetak timer: 10\n", "galat: {}", b.galat);
    assert!(b.galat.contains("`asli::outb`: nilai 256 di luar rentang 0..=255"), "{}", b.galat);
    assert_eq!(b.kode, 1);
    // Di luar kernel: ditolak dengan alasannya, di ketiga mesin.
    for mode in [&[][..], &["--vm"][..], &["--emit-llvm"][..]] {
        let h = jalankan("fn main() {\n  asli::hlt()\n}\n", mode);
        assert!(h.galat.contains("cuma ada di kernel `jrgc --bebas`"), "{:?}: {}", mode, h.galat);
    }
}

/// Pengecualian CPU dilaporkan, bukan reset diam-diam.
#[test]
fn pengecualian_cpu_dilaporkan() {
    if !ada_qemu() { eprintln!("dilewati: qemu-system-x86_64 tidak ada"); return; }
    let b = jalankan("fn main() {\n  wok(\"a\")\n  wok(asli::baca64(0x7000000000))\n}\n", &["--bebas"]);
    assert_eq!(b.keluaran, "a\n");
    assert!(b.galat.contains("pengecualian CPU #PF page fault") && b.galat.contains("alamat 0x7000000000"), "{}", b.galat);
    assert_eq!(b.kode, 1);
}

/// Peta memori multiboot dan tabel halaman dari JRG; halaman yang dilepas program sendiri bukan "stack habis".
#[test]
fn memori_dan_tabel_halaman_dari_jrg() {
    if !ada_qemu() { eprintln!("dilewati: qemu-system-x86_64 tidak ada"); return; }
    let src = r#"fn main() {
  var total = 0
  for i in 0..asli::memori_n() {
    let (awal, panjang, jenis) = asli::memori(i)
    if jenis == 1 { total = total + panjang }
  }
  wok("RAM cukup:", total > 256 * 1048576)
  let f = asli::bingkai_baru()
  asli::petakan(0x200000000, f, 2)
  asli::tulis64(0x200000008, 0x1234567890)
  wok("lewat fisik:", asli::baca64(f + 8) == 0x1234567890)
  asli::lepas_peta(0x200000000)
  wok(asli::baca64(0x200000000))
}
"#;
    let b = jalankan(src, &["--bebas"]);
    assert_eq!(b.keluaran, "RAM cukup: true\nlewat fisik: true\n", "{}", b.galat);
    assert!(b.galat.contains("#PF page fault") && b.galat.contains("alamat 0x200000000"), "{}", b.galat);
}

/// stdin kernel = serial; akhir masukan sampai ke program seperti di proses biasa.
#[test]
fn masukan_lewat_serial_sampai_akhir() {
    if !ada_qemu() { eprintln!("dilewati: qemu-system-x86_64 tidak ada"); return; }
    let src = "fn main() {\n  wok(\"nama?\")\n  wok(\"halo\", tok())\n  let m = tok()\n  wok(\"habis:\", len(m))\n}\n";
    let dir = std::env::temp_dir().join(format!("jrg-uji-bebas-masuk-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("k.jrg"), src).unwrap();
    let mut anak = Command::new(jrgc()).arg(dir.join("k.jrg")).arg("--bebas").arg("-o").arg(dir.join("k.elf"))
        .env("JRG_BAHASA", "id").env("JRG_SOPAN", "1").stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
    use std::io::Write;
    anak.stdin.take().unwrap().write_all(b"Budi\n").unwrap();
    let out = anak.wait_with_output().unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(String::from_utf8_lossy(&out.stdout), "nama?\nhalo Budi\nhabis: 0\n");
}

/// Contoh `examples_bebas/` tetap jalan: cangkang interaktif dan grafik framebuffer (BGA lewat PCI).
#[test]
fn contoh_kernel_tetap_jalan() {
    if !ada_qemu() { eprintln!("dilewati: qemu-system-x86_64 tidak ada"); return; }
    let akar = env!("CARGO_MANIFEST_DIR");
    let mut anak = Command::new(jrgc()).arg(format!("{akar}/examples_bebas/cangkang.jrg")).arg("--bebas")
        .arg("-o").arg(std::env::temp_dir().join(format!("jrg-cangkang-{}.elf", std::process::id())))
        .env("JRG_BAHASA", "id").env("JRG_SOPAN", "1").stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
    use std::io::Write;
    anak.stdin.take().unwrap().write_all("ketik (1+2)*(10-4)/3\nketik 5/0\nulang café\nterbang\nkeluar\n".as_bytes()).unwrap();
    let out = String::from_utf8_lossy(&anak.wait_with_output().unwrap().stdout).to_string();
    assert!(out.contains("jrg> = 6\njrg> galat: pembagian dengan nol\njrg> café\njrg> perintah tidak dikenal: terbang\n\
        jrg> sampai jumpa"), "{out}");
    let g = jalankan(&std::fs::read_to_string(format!("{akar}/examples_bebas/grafik.jrg")).unwrap(), &["--bebas"]);
    assert!(g.keluaran.contains("piksel bingkai putih: 11200 (harusnya 11200 )") && g.keluaran.contains("piksel (0,0): 64"),
        "{} {}", g.keluaran, g.galat);
    let h = jalankan(&std::fs::read_to_string(format!("{akar}/examples_bebas/halo.jrg")).unwrap(), &["--bebas"]);
    assert!(h.keluaran.starts_with("Halo dari kernel JRG! CPU:"), "{} {}", h.keluaran, h.galat);
}

/// `--berkas`: isi folder jadi sistem berkas RAM kernel; `fs::` menjawab sama dengan proses biasa di folder itu.
#[test]
fn sistem_berkas_ram_seperti_proses_biasa() {
    if !ada_qemu() { eprintln!("dilewati: qemu-system-x86_64 tidak ada"); return; }
    let src = r#"fn main() {
  wok(fs::read("salam.txt"))
  wok(fs::ls("."), fs::ls("data"))
  fs::write("catatan.txt", "ditulis kernel\n")
  fs::append("catatan.txt", "lagi\n")
  wok(fs::read("catatan.txt"), fs::size("catatan.txt"), fs::exists("tak_ada"))
  fs::mkdir("baru")
  fs::write("baru/x.txt", "x")
  wok(fs::ls("baru"), fs::is_dir("baru"))
  fs::delete("baru/x.txt")
  wok(fs::ls("baru"))
  wok(fs::read("hilang.txt"))
}
"#;
    let siapkan = |d: &std::path::Path| {
        std::fs::create_dir_all(d.join("data")).unwrap();
        std::fs::write(d.join("salam.txt"), "halo dari initramfs\n").unwrap();
        std::fs::write(d.join("data/setelan.json"), "{}").unwrap();
        std::fs::write(d.join("prog.jrg"), src).unwrap();
    };
    let dasar = std::env::temp_dir().join(format!("jrg-uji-berkas-{}", std::process::id()));
    let (a, b) = (dasar.join("host"), dasar.join("kernel"));
    siapkan(&a);
    siapkan(&b);
    let prog = dasar.join("prog.jrg");
    std::fs::write(&prog, src).unwrap();
    std::fs::remove_file(b.join("prog.jrg")).unwrap();
    std::fs::remove_file(a.join("prog.jrg")).unwrap();
    let host = Command::new(jrgc()).arg(&prog).current_dir(&a).env("JRG_BAHASA", "id").env("JRG_SOPAN", "1").output().unwrap();
    let kern = Command::new(jrgc()).arg(&prog).args(["--bebas", "--berkas"]).arg(&b).arg("-o").arg(dasar.join("k.elf"))
        .env("JRG_BAHASA", "id").env("JRG_SOPAN", "1").stdin(Stdio::null()).output().unwrap();
    let _ = std::fs::remove_dir_all(&dasar);
    assert_eq!(String::from_utf8_lossy(&host.stdout), String::from_utf8_lossy(&kern.stdout));
    assert_eq!(host.status.code(), kern.status.code());
    assert_eq!(String::from_utf8_lossy(&host.stderr).lines().next(), String::from_utf8_lossy(&kern.stderr).lines().next());
}

/// AGI-20261201-03: VFS RAM — `rename` atas penunjuk basi, induk yang tidak ada, akar, dan jalur dalam (dulu dipotong
/// di komponen ke-257 dan menimpa berkas lain). Jawabannya seperti OS biasa.
#[test]
fn berkas_ram_rename_dan_jalur_dalam() {
    if !ada_qemu() { eprintln!("dilewati: qemu-system-x86_64 tidak ada"); return; }
    let src = r#"fn main() {
  fs::write("/dst", "LAMA")
  for i in 0..62 { fs::write("/f" + str(i), "x") }
  var n = 0
  let r = fs::rename("/tmp", "/dst")
  for _, x in fs::ls("/") { if x == "dst" { n = n + 1 } }
  wok(r, n, fs::read("/dst"))
  fs::write("/a.txt", "halo")
  wok(fs::rename("/a.txt", "/tak_ada/b.txt"), fs::exists("/tak_ada/b.txt"), fs::exists("/a.txt"))
  wok(fs::rmdir("/"), fs::exists("/"))
  fs::mkdir("/x")
  wok(fs::rename("/x", "/x/y"), fs::is_dir("/x"))
  var p = ""
  for i in 0..257 { p = p + "/d"
    fs::mkdir(p) }
  fs::write(p + "/t", "ASLI")
  wok(tangkap(|| fs::write(p + "/t/e", "TIMPA")).is_err(), fs::read(p + "/t"))
}
"#;
    let b = jalankan(src, &["--bebas"]);
    assert_eq!(b.keluaran, "false 1 LAMA\nfalse false true\nfalse true\nfalse true\ntrue ASLI\n", "{}", b.galat);
}

/// AGI-20261201-04: `asli::lepas_peta` di luar wilayah 4 KiB dan `asli::bingkai_lepas` atas yang bukan bingkai ditolak
/// berkalimat (dulu menimpa memori kernel / merusak daftar bingkai), dan pemetaan di ujung 512 GiB tidak mematikan `mmap`.
#[test]
fn asli_memori_dijaga() {
    if !ada_qemu() { eprintln!("dilewati: qemu-system-x86_64 tidak ada"); return; }
    let src = r#"fn coba(f) { match tangkap(f) { Result::Ok(_) => wok("ok"), Result::Err(g) => wok("err", g.pesan) } }
fn main() {
  asli::tulis64(0x2000000, 99)
  coba(|| asli::lepas_peta(0x2000000))
  coba(|| asli::lepas_peta(549755813888 + 0x2200000))
  wok(asli::baca64(0x2000000))
  coba(|| asli::bingkai_lepas(0))
  coba(|| asli::bingkai_lepas(-4096))
  let f = asli::bingkai_baru()
  asli::petakan(549755813888 - 4096, f, 3)
  let ch = Chan::new(1)
  spawn { ch <- "anak" }
  wok(<-ch)
  let g = asli::bingkai_baru()
  asli::bingkai_lepas(g)
  wok(asli::bingkai_baru() == g)
  let h = asli::bingkai_baru()
  asli::bingkai_lepas(h)
  coba(|| asli::bingkai_lepas(h))
  let s = str::repeat("A", 1100000)
  coba(|| asli::petakan(0x100000000, asli::bingkai_baru(), 3))
  coba(|| asli::lepas_peta(0x100000000))
  wok(str::sub(s, 0, 4))
}
"#;
    let b = jalankan(src, &["--bebas"]);
    let lepas = "err `asli::lepas_peta`: alamat virtual harus kelipatan 4096, di wilayah halaman 4 KiB (0x100000000 sampai 512 GiB), dan halaman yang dipetakan `asli::petakan`";
    let bingkai = "err `asli::bingkai_lepas`: alamat bingkai harus kelipatan 4096 dan bingkai dari `asli::bingkai_baru` yang belum dilepas dan tidak sedang dipetakan `asli::petakan`";
    let petakan = "err `asli::petakan`: alamat virtual dan fisik harus kelipatan 4096, alamat virtualnya di wilayah halaman 4 KiB (0x100000000 sampai 512 GiB), dan bukan halaman yang sedang dipakai kernel (`mmap`)";
    assert_eq!(b.keluaran, format!("{lepas}\n{lepas}\n99\n{bingkai}\n{bingkai}\nanak\ntrue\n{bingkai}\n{petakan}\n{lepas}\nAAAA\n"),
        "{}", b.galat);
}

/// AGI-20261201-18: bingkai yang masih dipetakan `asli::petakan` tidak bisa dilepas, dan halaman penjaga stack korutin
/// (tak hadir di tabel halaman) bukan tempat kosong untuk `asli::petakan`.
#[test]
fn asli_pemetaan_dan_penjaga_dijaga() {
    if !ada_qemu() { eprintln!("dilewati: qemu-system-x86_64 tidak ada"); return; }
    let src = r#"fn coba(f) { match tangkap(f) { Result::Ok(_) => wok("ok"), Result::Err(g) => wok("err") } }
fn main() {
  let g = asli::bingkai_baru()
  let ch = make_chan(int)
  spawn { let _ = <-ch }
  var celah = 0
  var i = 0
  while i < 2000 && celah == 0 {
    let a = 0x100000000 + i * 4096
    if str::contains(str(tangkap(|| asli::petakan(a, g, 3))), "Ok") { asli::lepas_peta(a)  celah = a }
    i += 1
  }
  coba(|| asli::petakan(celah + 4096, g, 3))
  coba(|| asli::lepas_peta(celah + 4096))
  ch <- 1
  let f = asli::bingkai_baru()
  asli::petakan(0x200000000, f, 3)
  coba(|| asli::bingkai_lepas(f))
  asli::lepas_peta(0x200000000)
  coba(|| asli::bingkai_lepas(f))
  wok("selesai")
}
"#;
    let b = jalankan(src, &["--bebas"]);
    assert_eq!(b.keluaran, "err\nerr\nerr\nok\nselesai\n", "{}", b.galat);
}

/// AGI-20261201-05: CPU tanpa RDRAND (`-cpu qemu64`, perintah boot yang dicetak `--no-run`) tetap boot — dulu `#UD`
/// sebelum `main` — dan `crypto::` gagal berkalimat alih-alih memakai acak dari jam.
#[test]
fn boot_tanpa_rdrand() {
    if !ada_qemu() { eprintln!("dilewati: qemu-system-x86_64 tidak ada"); return; }
    let dir = std::env::temp_dir().join(format!("jrg-uji-rdrand-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("k.jrg"), "fn main() {\n  wok(\"boot\")\n  wok(len(crypto::random_hex(4)))\n}\n").unwrap();
    let susun = Command::new(jrgc()).arg(dir.join("k.jrg")).args(["--bebas", "--no-run", "-o"]).arg(dir.join("k.elf"))
        .env("JRG_BAHASA", "id").env("JRG_SOPAN", "1").stdin(Stdio::null()).output().unwrap();
    assert!(susun.status.success(), "{}", String::from_utf8_lossy(&susun.stderr));
    let jalan = |cpu: &str| Command::new("timeout").arg("30").arg("qemu-system-x86_64").arg("-kernel").arg(dir.join("k.elf"))
        .args(["-cpu", cpu, "-monitor", "none", "-serial", "stdio", "-chardev", "file,id=galat,path=/dev/stderr,append=on",
               "-serial", "chardev:galat", "-device", "isa-debug-exit,iobase=0xf4,iosize=0x04",
               "-no-reboot", "-display", "none"]).stdin(Stdio::null()).output().unwrap();
    let (tanpa, dengan) = (jalan("qemu64"), jalan("qemu64,+rdrand"));
    let _ = std::fs::remove_dir_all(&dir);
    let teks = |o: &std::process::Output| String::from_utf8_lossy(&o.stdout).into_owned();
    let galat = String::from_utf8_lossy(&tanpa.stderr);
    assert!(teks(&tanpa) == "boot\n" && galat.contains("crypto::random_hex") && galat.contains("`/dev/urandom`"), "{}{}", teks(&tanpa), galat);
    assert_eq!(teks(&dengan), "boot\n8\n");
}

/// AGI-20261201-02: tautan simbolik di folder `--berkas` ditolak sebelum menanam apa pun (dulu berkas di luar folder
/// ikut tertanam). Galatnya saat kompilasi, jadi tanpa QEMU.
#[test]
fn berkas_symlink_tidak_ditanam() {
    let dasar = std::env::temp_dir().join(format!("jrg-uji-sym-{}", std::process::id()));
    std::fs::create_dir_all(dasar.join("isi")).unwrap();
    std::fs::write(dasar.join("rahasia.txt"), "RAHASIA_HOST").unwrap();
    std::os::unix::fs::symlink("../rahasia.txt", dasar.join("isi/bocor.txt")).unwrap();
    std::fs::write(dasar.join("k.jrg"), "fn main() { wok(fs::ls(\"/\")) }\n").unwrap();
    let out = Command::new(jrgc()).arg(dasar.join("k.jrg")).args(["--bebas", "--berkas"]).arg(dasar.join("isi"))
        .arg("-o").arg(dasar.join("k.elf")).env("JRG_BAHASA", "id").env("JRG_SOPAN", "1").stdin(Stdio::null())
        .output().unwrap();
    let elf = std::fs::read(dasar.join("k.elf")).unwrap_or_default();
    let _ = std::fs::remove_dir_all(&dasar);
    let galat = String::from_utf8_lossy(&out.stderr);
    assert!(galat.contains("`/bocor.txt` adalah tautan simbolik"), "{}", galat);
    assert_ne!(out.status.code(), Some(0));
    assert!(!elf.windows(12).any(|w| w == b"RAHASIA_HOST"), "isi berkas host tertanam");
}

/// `--img`: image disk UEFI (MBR + partisi EFI FAT16 + GRUB) boot di QEMU lewat OVMF seperti flashdisk sungguhan.
#[test]
fn image_uefi_boot_lewat_ovmf() {
    if !ada_qemu() { eprintln!("dilewati: qemu-system-x86_64 tidak ada"); return; }
    let alat = std::path::Path::new("/usr/share/ovmf/OVMF.fd").is_file()
        && std::path::Path::new("/usr/lib/grub/x86_64-efi").is_dir()
        && Command::new("grub-mkstandalone").arg("--version").output().is_ok();
    assert!(alat || std::env::var_os("JRG_IMG_WAJIB").is_none(), "JRG_IMG_WAJIB diset tapi OVMF/GRUB EFI tidak ada");
    if !alat { eprintln!("dilewati: OVMF atau GRUB x86_64-efi tidak ada"); return; }
    let dir = std::env::temp_dir().join(format!("jrg-uji-img-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("k.jrg"), "fn main() {\n  let (fb, l, t, p) = asli::layar()\n  wok(\"boot UEFI:\", 6 * 7, \"layar:\", fb > 0 && l > 0 && p >= l * 4)\n  exit(5)\n}\n").unwrap();
    let out = Command::new(jrgc()).arg(dir.join("k.jrg")).args(["--bebas", "-o"]).arg(dir.join("k.elf"))
        .arg("--img").arg(dir.join("k.img")).env("JRG_SOPAN", "1").stdin(Stdio::null()).output().unwrap();
    let img = std::fs::read(dir.join("k.img")).unwrap_or_default();
    let _ = std::fs::remove_dir_all(&dir);
    assert!(String::from_utf8_lossy(&out.stdout).contains("boot UEFI: 42 layar: true"), "{}{}",
        String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    assert_eq!(out.status.code(), Some(5));
    assert_eq!(&img[510..512], &[0x55, 0xAA]);
    assert_eq!(img[446 + 4], 0xEF, "partisi pertama harus Sistem EFI");
}

/// `jrgm new nama --bebas` lalu `jrgm run --bebas`: kerangka kernel langsung boot, folder `berkas/` ikut tertanam.
#[test]
fn kerangka_proyek_kernel_langsung_boot() {
    if !ada_qemu() { eprintln!("dilewati: qemu-system-x86_64 tidak ada"); return; }
    let dasar = std::env::temp_dir().join(format!("jrg-uji-rangka-bebas-{}", std::process::id()));
    std::fs::create_dir_all(&dasar).unwrap();
    let buat = Command::new(jrgc()).args(["--jrgm", "new", "osku", "--bebas"]).current_dir(&dasar)
        .env("JRG_BAHASA", "id").output().unwrap();
    assert!(buat.status.success(), "{}", String::from_utf8_lossy(&buat.stderr));
    let mut anak = Command::new(jrgc()).args(["--jrgm", "run", "--bebas"]).current_dir(dasar.join("osku"))
        .env("JRG_BAHASA", "id").env("JRG_SOPAN", "1").env("JRGC_BIN", jrgc())
        .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
    use std::io::Write;
    anak.stdin.take().unwrap().write_all(b"berkas\nbaca salam.txt\nkeluar\n").unwrap();
    let out = anak.wait_with_output().unwrap();
    let _ = std::fs::remove_dir_all(&dasar);
    let teks = String::from_utf8_lossy(&out.stdout);
    assert!(teks.contains("> [salam.txt]") && teks.contains("Halo dari sistem berkas RAM kernel JRG."),
        "{}{}", teks, String::from_utf8_lossy(&out.stderr));
}

/// Papan ketik USB (xHCI, `src/bebas/usb_xhci.c`): PS/2 dimatikan, jadi ketikan cuma bisa sampai lewat USB. Lewat
/// `-kernel` (BAR di bawah 4 GiB, juga di balik hub) dan, kalau OVMF ada, image UEFI (serah terima firmware, BAR di
/// atas 4 GiB).
#[test]
fn papan_ketik_usb_lewat_xhci() {
    use std::io::{BufRead, Write};
    if !ada_qemu() { eprintln!("dilewati: qemu-system-x86_64 tidak ada"); return; }
    let dir = std::env::temp_dir().join(format!("jrg-uji-usb-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("k.jrg"), "fn main() {\n  wok(\"siap\")\n  wok(\"[\" + tok() + \"]\")\n  wok(\"[\" + tok() + \"]\")\n}\n").unwrap();
    let ovmf = std::path::Path::new("/usr/share/ovmf/OVMF.fd");
    let img = ovmf.is_file() && Command::new("grub-mkstandalone").arg("--version").output().is_ok();
    let mut susun = Command::new(jrgc());
    susun.arg(dir.join("k.jrg")).args(["--bebas", "--no-run", "-o"]).arg(dir.join("k.elf"));
    if img { susun.arg("--img").arg(dir.join("k.img")); }
    let out = susun.env("JRG_SOPAN", "1").stdin(Stdio::null()).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let kernel: Vec<String> = vec!["-kernel".into(), dir.join("k.elf").display().to_string()];
    let langsung = "usb-kbd,bus=x.0";
    // Di balik hub (QEMU `usb-hub`, full-speed): langsung, sesudah perangkat lain di port hub, dan hub di dalam hub.
    let mut jalur: Vec<(Vec<String>, Vec<&str>)> = vec![
        (kernel.clone(), vec![langsung]),
        (kernel.clone(), vec!["usb-hub,bus=x.0,port=1", "usb-kbd,bus=x.0,port=1.1"]),
        (kernel.clone(), vec!["usb-hub,bus=x.0,port=1", "usb-mouse,bus=x.0,port=1.1", "usb-kbd,bus=x.0,port=1.3"]),
        (kernel.clone(), vec!["usb-hub,bus=x.0,port=1", "usb-hub,bus=x.0,port=1.2", "usb-kbd,bus=x.0,port=1.2.4"]),
    ];
    if img {
        jalur.push((vec!["-bios".into(), ovmf.display().to_string(), "-drive".into(),
            format!("file={},format=raw", dir.join("k.img").display())], vec![langsung]));
    }
    for (boot, perangkat) in jalur {
        let sok = std::env::temp_dir().join(format!("jrg-usb-{}.sock", std::process::id()));
        let _ = std::fs::remove_file(&sok);
        let mut q = Command::new("qemu-system-x86_64").args(&boot)
            .args(["-display", "none", "-serial", "stdio", "-device", "isa-debug-exit,iobase=0xf4,iosize=0x04",
                   "-no-reboot", "-m", "512", "-cpu", "max", "-machine", "q35,accel=tcg,i8042=off",
                   "-device", "qemu-xhci,id=x"])
            .args(perangkat.iter().flat_map(|d| ["-device", d]))
            .arg("-monitor")
            .arg(format!("unix:{},server,nowait", sok.display()))
            .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().unwrap();
        let (kirim, terima) = std::sync::mpsc::channel();
        let keluar = q.stdout.take().unwrap();
        std::thread::spawn(move || for b in std::io::BufReader::new(keluar).lines().map_while(Result::ok) {
            let _ = kirim.send(b.replace('\r', ""));
        });
        let mut baris = Vec::new();
        let batas = std::time::Instant::now() + std::time::Duration::from_secs(180);
        while !baris.iter().any(|b: &String| b.ends_with("siap")) && std::time::Instant::now() < batas {
            if let Ok(b) = terima.recv_timeout(std::time::Duration::from_secs(1)) { baris.push(b); }
        }
        let mut mon = std::os::unix::net::UnixStream::connect(&sok).expect("monitor QEMU");
        for k in ["h", "a", "l", "o", "spc", "shift-a", "1", "ret", "x", "backspace", "y", "shift-slash", "ret"] {
            mon.write_all(format!("sendkey {}\n", k).as_bytes()).unwrap();
            std::thread::sleep(std::time::Duration::from_millis(200));
        }
        while baris.iter().filter(|b| b.starts_with('[')).count() < 2 && std::time::Instant::now() < batas {
            if let Ok(b) = terima.recv_timeout(std::time::Duration::from_secs(1)) { baris.push(b); }
        }
        let _ = q.kill();
        let _ = q.wait();
        let _ = std::fs::remove_file(&sok);
        let jawab: Vec<&String> = baris.iter().filter(|b| b.starts_with('[')).collect();
        assert_eq!(jawab, ["[halo A1]", "[y?]"], "boot {:?} {:?}:\n{}", boot[0], perangkat, baris.join("\n"));
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// AGI-20261202-15: `asli::konsol_layar` atas `bool` dari variabel dulu memancarkan IR tidak sah (`zext i1` atas `i8`).
#[test]
fn konsol_layar_atas_variabel_bool() {
    if !ada_qemu() { eprintln!("dilewati: qemu-system-x86_64 tidak ada"); return; }
    let h = jalankan("package main\npub fn main() {\n    let b = true\n    asli::konsol_layar(b)\n    asli::konsol_layar(!b)\n    wok(\"ok\")\n}\n", &["--bebas"]);
    assert!(h.keluaran.contains("ok"), "{}{}", h.keluaran, h.galat);
}
