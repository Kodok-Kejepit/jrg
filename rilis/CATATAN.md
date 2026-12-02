JRG 0.6.4 membawa `--bebas` (program JRG sebagai kernel tanpa sistem operasi), backend `--emit-llvm` yang jauh lebih
dekat ke interpreter dan VM, `--jit` yang lebih cepat, dan sekitar seratus perbaikan keamanan dari audit. Beberapa
perubahan bisa membuat program lama berperilaku lain; daftarnya di bagian **Memutus**.

## Memutus

- **`json::stringify`, `json::pretty` dan `dok::json_encode` menolak struct yang punya field privat.** Dulu field
  privat ikut tertulis ke JSON (mis. hash sandi), padahal `json::get`/`keys` menyembunyikannya. Sekarang tidak ada
  yang bocor dan tidak ada yang dibuang diam-diam: pesannya menyebut field-nya dan jalan keluarnya (beri `pub`, atau
  susun dict berisi field yang boleh keluar).
- **`int` lawan `float` dibandingkan tepat.** `9007199254740993 == 9007199254740992.0` dulu `true` (bilangan bulat
  dibulatkan dulu ke `float`), jadi `==` tidak transitif dan `sort` atas angka campur bisa salah urut. Berlaku di
  `==`, `<`/`>`, pola `match`, dan pengurutan.
- **`a |> f(x)` berarti `f(a, x)` di semua mesin, dan `a` dievaluasi lebih dulu.** `--vm`/`--jit` dulu menjalankannya
  sebagai `(f(x))(a)`; argumen bernama dan sebar (`a |> f(b: 1)`, `a |> f(...xs)`) sekarang juga benar.
- **`spawn |x| { .. }` menolak nama yang belum ada**, dan `spawn { .. }` selalu membawa SALINAN variabel, juga
  variabel yang kebetulan ditangkap closure (dulu interpreter berbagi isinya dengan pemanggil).
- **Lebar, panjang dan jumlah negatif disebut apa adanya** (`str::center: lebar tidak boleh negatif`), bukan
  "index tidak boleh negatif".

## Baru

- **`--bebas`: program JRG jadi kernel x86_64 tanpa sistem operasi** (multiboot di QEMU, `--img` untuk image UEFI di
  flashdisk, `--layar` untuk konsol framebuffer, `--berkas` untuk sistem berkas RAM). `asli::` menyentuh port,
  memori, MSR, interupsi, tabel halaman dan layar; papan ketik PS/2 dan USB (xHCI).
- **Urutan atas `Option`**: `None < Some(..)`, dua `Some` dibanding isinya — `<`, `sort`, `min`/`max` jalan.
- **`jrgm lint` memperingatkan SQL yang disusun dari data** (`"SELECT .. " + nama`, templat) **dan perintah lewat
  `sh -c`**, dengan lokasi dan jalan keluarnya (`?` dan argumen terpisah).
- **LSP**: `references`, `documentHighlight`, `prepareRename`, `rename`.
- **Pesan menuntun untuk kebiasaan bahasa lain** (`elif`, `def`, `function`, `for (;;)`, ternary `?:`): satu galat
  yang menyebut padanan JRG.
- Situs: mesin Praktik memakai VM bytecode di WebAssembly, jadi rekursi dalam jalan di peramban.

## Diperbaiki

- **`--emit-llvm` jauh lebih dekat ke dua mesin lain**: sapuan 690 program uji menjawab sama di 651 (dulu 629);
  sisanya ditolak keras dengan alasan yang disebut (terutama `int` 64 bit di sana). Di antaranya `a.fill(v)` yang dulu
  menjawab salah tanpa pesan, `s.parse_int()`, sebar varian ke struct, `defer` dengan argumen bernama, `fn` bersarang
  di `defer`, `~x` atas tak bertanda, dan banyak lagi.
- **`--jit` lebih cepat**: tujuh dari sembilan kernel acuan dalam 1,3x waktu `--emit-llvm`.

## Keamanan

- **Sekitar seratus temuan audit ditutup** sejak 0.6.1, di antaranya:
  - `--emit-llvm` dan `--bebas`: beberapa use-after-free (arena yang dipulihkan di loop, pola alternasi yang
    ditangkap closure, pelepasan handle FFI), nilai `let` yang ikut berubah lewat salinan dangkal, field privat yang
    terbaca lewat wadah campur, dan `var f: fn` belum diisi yang dipanggil.
  - `--bebas`: `asli::` tidak bisa lagi melepas atau memetakan ulang bingkai yang masih dipakai atau halaman penjaga;
    sistem berkas RAM tidak lagi menyimpan penunjuk basi; `--berkas` tidak mengikuti tautan simbolik keluar folder.
  - `dok::serve`/WebSocket: satu koneksi tidak bisa lagi menghabiskan anggaran badan server; `HEAD`/`204` tanpa badan.
  - `dok::render`: tidak bisa diputari lewat `<!-- <script>` di dalam `<script>` atau entitas angka (`&#58`).
  - `re::` tidak lagi beku pada pengulangan bersarang atas pola kosong; `jwt::verify` tidak lagi kuadratik.
  - `wasm::batas_langkah` tidak bisa diputari; LEB128 kepanjangan ditolak.
  - Field privat tidak lagi bisa disalin lewat sebar ke struct atau varian lain, atau lewat `json::stringify`.
  - `let`/`const` tidak bisa lagi ditulis ulang di dalam `select ... default`, kapasitas `make_chan` atau nilai bawaan
    field.
