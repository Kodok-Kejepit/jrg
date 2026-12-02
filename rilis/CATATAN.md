JRG 0.6.5 adalah rilis perawatan. Perilaku program tidak berubah: IR LLVM yang dihasilkan untuk 667 program uji sama
persis byte demi byte dengan 0.6.4. Yang berubah adalah arah pengembangan dan fondasinya.

## Diubah

- **Backend `--emit-llvm` menjadi mesin utama JRG.** Pengembangan berikutnya dipusatkan di sana; interpreter, VM, JIT
  dan WebAssembly tetap didukung dan diuji, tapi untuk sementara tidak mendapat fitur baru.
- **Langkah pertama menuju bilangan bulat berlebar pilihan di `--emit-llvm`.** Lebar `int` milik program (anotasi
  `int` dan literal bulat) sekarang diputuskan di satu tempat di dalam kompilator. Ini persiapan untuk `i32` dan
  `i128` di samping `int` 64 bit; untuk sekarang `int` tetap 64 bit di backend itu.

## Diperbaiki

- Repo sumber: tes di salinan publik membaca pesan dalam bahasa sumbernya, jadi `cargo test` di sana tidak lagi gagal
  karena pesan bawaan berbahasa Inggris.

Isi 0.6.4 (`--bebas`, `--emit-llvm` yang lebih dekat ke dua mesin lain, `--jit` lebih cepat, perbaikan keamanan) ada di
[catatan rilis 0.6.4](https://github.com/Kodok-Kejepit/jrg/releases/tag/v0.6.4) dan `CHANGELOG.md`.
