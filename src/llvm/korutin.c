
// korutin.c — konkurensi biner `--emit-llvm`: korutin SATU utas dan channel di atasnya.
// Tanpa kunci di mana pun; kebuntuan dilaporkan.
#if defined(__unix__) || defined(__APPLE__) || defined(__wasi__)
#if defined(__wasi__)
// WebAssembly: pindah stack lewat Asyncify (`korutin_wasm.c`, satu unit terjemahan dengan berkas ini).
typedef struct { void *sp, *data[2]; char *simpan; int mulai, tidur; } JrgKonteks;
#else
#include <sys/mman.h>
#include <signal.h>
#endif
#if defined(__wasi__)
#elif defined(__ANDROID__) || defined(JRG_BEBAS)
// bionic dan mode `--bebas` tidak punya swapcontext/makecontext: stack ditukar sendiri (register callee-saved).
typedef struct { void *sp; } JrgKonteks;
void jrg_ko_tukar(void **simpan, void *muat);
#if defined(__aarch64__)
__asm__(".text\n.globl jrg_ko_tukar\n.hidden jrg_ko_tukar\n.type jrg_ko_tukar,%function\n.p2align 2\n"
        "jrg_ko_tukar:\n"
        "sub sp, sp, #176\n"
        "stp x19, x20, [sp, #0]\nstp x21, x22, [sp, #16]\nstp x23, x24, [sp, #32]\n"
        "stp x25, x26, [sp, #48]\nstp x27, x28, [sp, #64]\nstp x29, x30, [sp, #80]\n"
        "stp d8, d9, [sp, #96]\nstp d10, d11, [sp, #112]\nstp d12, d13, [sp, #128]\nstp d14, d15, [sp, #144]\n"
        "mov x2, sp\nstr x2, [x0]\nmov sp, x1\n"
        "ldp x19, x20, [sp, #0]\nldp x21, x22, [sp, #16]\nldp x23, x24, [sp, #32]\n"
        "ldp x25, x26, [sp, #48]\nldp x27, x28, [sp, #64]\nldp x29, x30, [sp, #80]\n"
        "ldp d8, d9, [sp, #96]\nldp d10, d11, [sp, #112]\nldp d12, d13, [sp, #128]\nldp d14, d15, [sp, #144]\n"
        "add sp, sp, #176\nret\n.size jrg_ko_tukar, .-jrg_ko_tukar\n");
#define JRG_KO_BINGKAI 176
#define JRG_KO_KEMBALI (88 / 8)
#elif defined(__x86_64__)
__asm__(".text\n.globl jrg_ko_tukar\n.hidden jrg_ko_tukar\n.type jrg_ko_tukar,@function\n.p2align 4\n"
        "jrg_ko_tukar:\n"
        "pushq %rbp\npushq %rbx\npushq %r12\npushq %r13\npushq %r14\npushq %r15\n"
        "movq %rsp, (%rdi)\nmovq %rsi, %rsp\n"
        "popq %r15\npopq %r14\npopq %r13\npopq %r12\npopq %rbx\npopq %rbp\nret\n"
        ".size jrg_ko_tukar, .-jrg_ko_tukar\n");
#define JRG_KO_BINGKAI 64
#define JRG_KO_KEMBALI (48 / 8)
#else
#error "korutin Android: arsitektur ini belum punya penukar stack"
#endif
#else
#include <ucontext.h>
typedef ucontext_t JrgKonteks;
#endif

void jrg_flush(int32_t);

#define JRG_KO_STACK ((size_t)1 << 20)
#define JRG_KO_SELAMAT ((size_t)8 << 20)

// Sama dengan `DaftarTunda` di runtime: tiap korutin punya tumpukan `defer` sendiri.
typedef struct { void *ptr; int64_t len, kap; } JrgTunda;
extern JrgTunda jrg_tunda_kini;

typedef struct JrgKo {
    JrgKonteks ctx;
    void (*fn)(void *);
    void *arg;
    char *stack;
    int64_t bangun;          // tenggat tidur (mikrodetik sejak epoch), 0 = tidak tidur
    JrgTunda tunda;          // tumpukan `defer` miliknya selagi ia tidak jalan
    int masa;                // badan sebuah Future/Task: gagalnya milik yang menunggu hasilnya
    char *selamat;           // stack penyelamat sesudah stack-nya habis (0 = belum)
    int32_t situs;
    int64_t pilih;           // `select` yang tidur di antara putaran: cap kemajuan di awal putarannya (0 = bukan)
    int64_t pilih_awal;
    // Pemilik logis: korutin yang dibuat `tangkap`/`jrg_masa_lindung` bertindak atas nama pemanggilnya (kunci, aktor
    // jembatan), seperti di dua mesin ber-thread yang menjalankannya di thread yang sama (AGI-20261119-13/20261120-17).
    struct JrgKo *wakil;
    int tunggu;              // badan `tangkap` yang sedang menunggu channel/kunci/hasil (ada di `jrg_ko_penunggu`)
    int buntu;               // kebuntuan ditemukan selagi ia menunggu: tunggunya jadi galat
    struct JrgKo *tunggu_next;
    const void *asan_bawah;  // wilayah stack-nya untuk ASan (cuma dipakai biner ber-`-fsanitize=address`)
    size_t asan_ukuran;
    struct JrgKo *next;
} JrgKo;

extern int32_t jrg_situs;
static JrgKo jrg_ko_utama;
static JrgKo *jrg_ko_kini = &jrg_ko_utama;
// Naik tiap korutin yang bukan pemutar `select` jalan dan tiap kirim/terima `select` berhasil (AGI-20261119-52).
static int64_t jrg_ko_jaman = 1;
static JrgKo *jrg_ko_siap, *jrg_ko_siap_ekor;   // antrean yang bisa jalan
static JrgKo *jrg_ko_tidur_daftar;              // yang sedang tidur
static JrgKo *jrg_ko_mayat;                     // selesai, stack-nya belum dilepas
static int64_t jrg_ko_hidup;                    // goroutine yang belum selesai
static int jrg_ko_utama_menunggu;               // `main` sudah habis dan menunggu sisanya

// ASan diberi tahu tiap perpindahan stack, atau ia menilai stack korutin sebagai luapan stack `main`.
#if defined(__has_feature)
#if __has_feature(address_sanitizer)
#define JRG_ASAN 1
#endif
#endif
#ifndef JRG_ASAN
#define JRG_ASAN 0
#endif
#if JRG_ASAN
void __sanitizer_start_switch_fiber(void **simpan, const void *bawah, size_t ukuran);
void __sanitizer_finish_switch_fiber(void *simpan, const void **bawah, size_t *ukuran);
static JrgKo *jrg_ko_asal;                      // yang baru saja menyerahkan stack-nya
#endif

static int64_t jrg_ko_jam(void) {
    struct timespec ts;
    clock_gettime(CLOCK_REALTIME, &ts);
    return (int64_t)ts.tv_sec * 1000000 + ts.tv_nsec / 1000;
}

static void jrg_ko_antre(JrgKo *k) {
    k->next = 0;
    if (jrg_ko_siap_ekor) jrg_ko_siap_ekor->next = k; else jrg_ko_siap = k;
    jrg_ko_siap_ekor = k;
}

#if defined(__wasi__)
static void jrg_ko_wasm_tukar(JrgKo *dari, JrgKo *ke);
static void jrg_wasm_cek_jembatan(void);
static int jrg_wasm_dalam_jembatan(void);
static char *jrg_ko_wasm_stack(JrgKo *k);
static void jrg_ko_wasm_lepas(JrgKo *k);
#endif

static void jrg_ko_pindah(JrgKo *ke) {
    JrgKo *dari = jrg_ko_kini;
    if (ke == dari) return;
    if (ke->pilih == 0) jrg_ko_jaman++;
    dari->tunda = jrg_tunda_kini;
    jrg_tunda_kini = ke->tunda;
    // Situs panggilan yang sedang ditunggu milik korutin itu sendiri, bukan yang mendapat giliran.
    dari->situs = jrg_situs;
    jrg_situs = ke->situs;
    jrg_ko_kini = ke;
#if JRG_ASAN
    void *palsu = 0;
    jrg_ko_asal = dari;
    __sanitizer_start_switch_fiber(dari == jrg_ko_mayat ? 0 : &palsu, ke->asan_bawah, ke->asan_ukuran);
#endif
#if defined(__wasi__)
    jrg_wasm_cek_jembatan();
    jrg_ko_wasm_tukar(dari, ke);
#elif defined(__ANDROID__) || defined(JRG_BEBAS)
    jrg_ko_tukar(&dari->ctx.sp, ke->ctx.sp);
#else
    swapcontext(&dari->ctx, &ke->ctx);
#endif
#if JRG_ASAN
    __sanitizer_finish_switch_fiber(palsu, &jrg_ko_asal->asan_bawah, &jrg_ko_asal->asan_ukuran);
#endif
}

// Kebuntuan milik seluruh program: panik di goroutine mana pun mengakhiri programnya, bukan cuma goroutine itu
// (dulu goroutine-nya tamat, penjadwal menemukan kebuntuan yang sama lagi, berulang sampai stack habis).
static int jrg_ko_fatal;

static void jrg_ko_buntu(void) {
    static const char pesan[] =
        "kebuntuan: semua goroutine sedang menunggu channel atau kunci dan tidak ada yang bisa melanjutkan";
    jrg_ko_fatal = 1;
    jrg_panic((const unsigned char *)pesan, (int64_t)(sizeof pesan - 1));
}

// Badan `tangkap` (korutin ber-`wakil`) yang sedang menunggu, terbaru di depan (AGI-20261119-41).
static JrgKo *jrg_ko_penunggu;

static void jrg_ko_mulai_tunggu(void) {
    JrgKo *k = jrg_ko_kini;
    if (!k->wakil) return;
    k->tunggu = 1;
    k->tunggu_next = jrg_ko_penunggu;
    jrg_ko_penunggu = k;
}

// 1 kalau tunggunya diakhiri kebuntuan (pemanggil mencabut dirinya dari antrean lalu `jrg_ko_gagal_buntu`).
static int jrg_ko_selesai_tunggu(void) {
    JrgKo *k = jrg_ko_kini;
    if (!k->tunggu) return 0;
    k->tunggu = 0;
    for (JrgKo **p = &jrg_ko_penunggu; *p; p = &(*p)->tunggu_next) if (*p == k) { *p = k->tunggu_next; break; }
    int b = k->buntu;
    k->buntu = 0;
    return b;
}

static void jrg_ko_gagal_buntu(void) {
    static const char pesan[] =
        "kebuntuan: semua goroutine sedang menunggu channel atau kunci dan tidak ada yang bisa melanjutkan";
    jrg_panic((const unsigned char *)pesan, (int64_t)(sizeof pesan - 1));
}

// Yang tenggat tidurnya sudah lewat pindah ke antrean siap.
static void jrg_ko_bangunkan(void) {
    int64_t kini = jrg_ko_jam();
    JrgKo **p = &jrg_ko_tidur_daftar;
    while (*p) {
        JrgKo *k = *p;
        if (k->bangun <= kini) { *p = k->next; k->bangun = 0; jrg_ko_antre(k); } else p = &k->next;
    }
}

// Yang memanggil sudah TIDAK ada di antrean siap (diparkir, tidur, atau selesai).
static void jrg_ko_jadwal(void) {
    for (;;) {
        if (jrg_ko_siap) {
            JrgKo *k = jrg_ko_siap;
            jrg_ko_siap = k->next;
            if (jrg_ko_siap == 0) jrg_ko_siap_ekor = 0;
            jrg_ko_pindah(k);
            return;
        }
        if (jrg_ko_tidur_daftar == 0) {
            // Penunggu channel di dalam `tangkap`: kebuntuannya jadi galatnya, seperti di dua mesin ber-thread.
            // Penunggu terbaru di dalam `tangkap` (di korutin mana pun) yang menerima galatnya, seperti di dua mesin
            // ber-thread; yang lain tetap menunggu dan dilaporkan di akhir kalau tetap buntu.
            if (jrg_ko_penunggu) {
                JrgKo *t = jrg_ko_penunggu;
                t->buntu = 1;
                if (t != jrg_ko_kini) jrg_ko_pindah(t);
                return;
            }
            jrg_ko_buntu();
        }
        // Yang tidur cuma `select` yang putarannya gagal tanpa ada yang berubah sejak putaran itu dimulai: buntu.
        {
            int semua = 1;
            for (JrgKo *k = jrg_ko_tidur_daftar; k; k = k->next) if (k->pilih != jrg_ko_jaman) { semua = 0; break; }
            if (semua) jrg_ko_buntu();
        }
        int64_t awal = jrg_ko_tidur_daftar->bangun;
        for (JrgKo *k = jrg_ko_tidur_daftar; k; k = k->next) if (k->bangun < awal) awal = k->bangun;
        int64_t sisa = awal - jrg_ko_jam();
        if (sisa > 0) {
            struct timespec ts = { (time_t)(sisa / 1000000), (long)(sisa % 1000000) * 1000 };
            while (nanosleep(&ts, &ts) != 0 && errno == EINTR) {}
        }
        jrg_ko_bangunkan();
    }
}

// Akhir hidup sebuah goroutine: bangunkan `main` kalau ia yang terakhir, lalu serahkan giliran.
static void jrg_kunci_tinggal(JrgKo *ko);

// Stack korutin yang sudah selesai dilepas begitu kita tidak berdiri di atasnya lagi.
static void jrg_ko_lepas_mayat(void) {
    if (jrg_ko_mayat && jrg_ko_mayat != jrg_ko_kini) {
#if defined(__wasi__)
        jrg_ko_wasm_lepas(jrg_ko_mayat);
#else
        munmap(jrg_ko_mayat->stack, JRG_KO_STACK);
        if (jrg_ko_mayat->selamat) munmap(jrg_ko_mayat->selamat, JRG_KO_SELAMAT);
#endif
        jrg_ko_mayat = 0;
    }
}

static void jrg_ko_tamat(JrgKo *k) {
    // Mayat sebelumnya dilepas dulu: dulu cuma satu yang diingat, jadi korutin yang selesai beruntun sebelum `spawn`
    // berikutnya membocorkan stack 1 MiB masing-masing (AGI-20261119-12).
    jrg_ko_lepas_mayat();
    jrg_kunci_tinggal(k);
    jrg_ko_hidup--;
    if (jrg_ko_hidup == 0 && jrg_ko_utama_menunggu) { jrg_ko_utama_menunggu = 0; jrg_ko_antre(&jrg_ko_utama); }
    jrg_ko_mayat = k;
    jrg_ko_jadwal();
}

static void jrg_ko_masuk(void) {
#if JRG_ASAN
    __sanitizer_finish_switch_fiber(0, &jrg_ko_asal->asan_bawah, &jrg_ko_asal->asan_ukuran);
#endif
    JrgKo *k = jrg_ko_kini;
    k->fn(k->arg);
    jrg_ko_tamat(k);
}

// Goroutine `spawn` yang gagal berhenti sendirian, seperti di dua mesin lain; `main` dan
// badan Future/Task tidak (jawab 0). `tanya` bukan nol: cuma bertanya, tidak menghentikan.
int jrg_ko_gugur(int tanya) {
    JrgKo *k = jrg_ko_kini;
    if (k == &jrg_ko_utama || k->masa || jrg_ko_fatal) return 0;
    if (!tanya) jrg_ko_tamat(k);
    return 1;
}

static int jrg_ko_baru_masa;
static JrgKo *jrg_ko_baru_wakil;
static JrgKo *jrg_ko_efektif(void) { return jrg_ko_kini->wakil ? jrg_ko_kini->wakil : jrg_ko_kini; }
// Korutin berikutnya yang dibuat bertindak atas nama korutin yang sedang jalan.
void jrg_ko_wakil_berikut(void) { jrg_ko_baru_wakil = jrg_ko_efektif(); }

// `fn(arg)` jadi goroutine baru; ia mulai jalan saat yang sekarang menunggu atau selesai.
void jrg_ko_spawn(void (*fn)(void *), void *arg) {
    jrg_ko_lepas_mayat();
    JrgKo *k = jrg_alloc((int64_t)sizeof(JrgKo), 16);
    memset(k, 0, sizeof *k);
    k->fn = fn;
    k->arg = arg;
    k->masa = jrg_ko_baru_masa;
    jrg_ko_baru_masa = 0;
    k->wakil = jrg_ko_baru_wakil;
    jrg_ko_baru_wakil = 0;
#if defined(__wasi__)
    k->stack = jrg_ko_wasm_stack(k);
    if (k->stack == 0) {
#else
    k->stack = mmap(0, JRG_KO_STACK, PROT_READ | PROT_WRITE, MAP_PRIVATE | MAP_ANONYMOUS, -1, 0);
    if (k->stack == MAP_FAILED) {
#endif
        static const char pesan[] = "spawn: tidak bisa memesan stack untuk goroutine baru (memori habis)";
        jrg_panic((const unsigned char *)pesan, (int64_t)(sizeof pesan - 1));
    }
#if defined(__wasi__)
#elif defined(__ANDROID__) || defined(JRG_BEBAS)
    mprotect(k->stack, 4096, PROT_NONE);
    // Bingkai awal: register nol, alamat kembali `jrg_ko_masuk`, puncaknya rata 16 byte.
    uintptr_t puncak = ((uintptr_t)k->stack + JRG_KO_STACK) & ~(uintptr_t)15;
    void **bingkai = (void **)(puncak - JRG_KO_BINGKAI);
    memset(bingkai, 0, JRG_KO_BINGKAI);
    bingkai[JRG_KO_KEMBALI] = (void *)jrg_ko_masuk;
    k->ctx.sp = bingkai;
#else
    mprotect(k->stack, 4096, PROT_NONE);
    getcontext(&k->ctx);
    k->ctx.uc_stack.ss_sp = k->stack;
    k->ctx.uc_stack.ss_size = JRG_KO_STACK;
    k->ctx.uc_link = 0;
    makecontext(&k->ctx, jrg_ko_masuk, 0);
#endif
    k->asan_bawah = k->stack;
    k->asan_ukuran = JRG_KO_STACK;
    jrg_ko_hidup++;
    jrg_ko_antre(k);
}

// Beri giliran ke yang lain, lalu lanjut.
// Goroutine yang belum selesai: selama ada, builtin jembatan dijalankan di thread pembantu.
int64_t jrg_ko_lain(void) { return jrg_ko_hidup; }

// Identitas korutin yang sedang jalan: status panik runtime dicatat per korutin (AGI-20261120-08).
uintptr_t jrg_ko_id(void) { return (uintptr_t)jrg_ko_kini; }
// Masih ada korutin lain yang bisa maju (siap atau tidur)? Jembatan memakainya untuk melihat kebuntuan pada penunggu
// sel `ptr::` di thread pembantunya, yang tidak terlihat penjadwal ini (AGI-20261120-17).
int64_t jrg_ko_siap_lain(void) { return jrg_ko_siap != 0 || jrg_ko_tidur_daftar != 0; }
// Pemilik logis (aktor) korutin yang sedang jalan — dipakai jembatan untuk penanda `ptr::update`.
uintptr_t jrg_ko_aktor(void) { return (uintptr_t)jrg_ko_efektif(); }

void jrg_ko_serah(void) {
    // Yang tidur ikut dibangunkan: penunggu builtin pemblokir memanggil ini berulang-ulang.
    if (jrg_ko_tidur_daftar) jrg_ko_bangunkan();
    if (jrg_ko_siap == 0) return;
    jrg_ko_antre(jrg_ko_kini);
    jrg_ko_jadwal();
}

// Tidur `mikro` mikrodetik; goroutine lain jalan selama itu.
void jrg_ko_tidur(int64_t mikro) {
    if (mikro <= 0) return;
    if (jrg_ko_hidup == 0 && jrg_ko_kini == &jrg_ko_utama) {
        struct timespec ts = { (time_t)(mikro / 1000000), (long)(mikro % 1000000) * 1000 };
        while (nanosleep(&ts, &ts) != 0 && errno == EINTR) {}
        return;
    }
    JrgKo *k = jrg_ko_kini;
    { int64_t j = jrg_ko_jam(); k->bangun = mikro > INT64_MAX - j ? INT64_MAX : j + mikro; }
    k->next = jrg_ko_tidur_daftar;
    jrg_ko_tidur_daftar = k;
    jrg_ko_jadwal();
}

// Putaran `select` tanpa `default`: dicatat di awal, lalu yang gagal tidur sebentar sebagai pemutar.
void jrg_ko_pilih_mulai(void) { jrg_ko_kini->pilih_awal = jrg_ko_jaman; }
void jrg_ko_pilih_tunggu(void) {
    // Tidak ada korutin lain: tidak ada yang bisa mengubah kanalnya.
    if (jrg_ko_hidup == 0 && jrg_ko_kini == &jrg_ko_utama) jrg_ko_buntu();
    jrg_ko_kini->pilih = jrg_ko_kini->pilih_awal;
    jrg_ko_tidur(200);
    jrg_ko_kini->pilih = 0;
}

// Di ujung `main`: goroutine yang belum selesai ditunggu, seperti di dua mesin lain.
void jrg_ko_tunggu_semua(void) {
    if (jrg_ko_hidup > 0) {
        jrg_ko_utama_menunggu = 1;
        jrg_ko_jadwal();
    }
    jrg_flush(0);
}

// Wilayah stack goroutine yang sedang jalan, untuk penjaga stack.
int jrg_ko_di_stack(uintptr_t alamat) {
    JrgKo *k = jrg_ko_kini;
    if (k->selamat && alamat >= (uintptr_t)k->selamat && alamat < (uintptr_t)k->selamat + JRG_KO_SELAMAT) return 1;
    return k->stack != 0 && alamat >= (uintptr_t)k->stack && alamat < (uintptr_t)k->stack + JRG_KO_STACK;
}

// Dari penangan sinyal stack habis: lanjutkan `fn` di stack baru milik korutin ini, supaya
// `defer`-nya bisa jalan. Jawab 0 kalau stack penyelamatnya sendiri yang habis.
int jrg_ko_selamatkan(void (*fn)(void)) {
#if defined(__wasi__)
    (void)fn;
    return 0;
#else
    JrgKo *k = jrg_ko_kini;
    if (k->selamat) return 0;
    char *st = mmap(0, JRG_KO_SELAMAT, PROT_READ | PROT_WRITE, MAP_PRIVATE | MAP_ANONYMOUS, -1, 0);
    if (st == MAP_FAILED) return 0;
    mprotect(st, 4096, PROT_NONE);
    k->selamat = st;
    sigset_t sinyal;
    sigemptyset(&sinyal);
    sigaddset(&sinyal, SIGSEGV);
    sigaddset(&sinyal, SIGBUS);
#if defined(__ANDROID__) || defined(JRG_BEBAS)
    sigprocmask(SIG_UNBLOCK, &sinyal, 0);
    uintptr_t puncak = ((uintptr_t)st + JRG_KO_SELAMAT) & ~(uintptr_t)15;
    void **bingkai = (void **)(puncak - JRG_KO_BINGKAI);
    memset(bingkai, 0, JRG_KO_BINGKAI);
    bingkai[JRG_KO_KEMBALI] = (void *)fn;
    void *buang;
    jrg_ko_tukar(&buang, bingkai);
#else
    static ucontext_t ctx;
    getcontext(&ctx);
    ctx.uc_stack.ss_sp = st;
    ctx.uc_stack.ss_size = JRG_KO_SELAMAT;
    ctx.uc_link = 0;
    sigdelset(&ctx.uc_sigmask, SIGSEGV);
    sigdelset(&ctx.uc_sigmask, SIGBUS);
    makecontext(&ctx, fn, 0);
    setcontext(&ctx);
#endif
    return 0;
#endif
}

// ── channel ──
typedef struct JrgTunggu { JrgKo *k; void *data; int beres; struct JrgTunggu *next; } JrgTunggu;

typedef struct {
    int64_t kap, esize, n, kepala;
    int64_t ruang;   // slot yang sudah dipesan di `buf`; tumbuh sampai `kap`, tidak dipesan di depan
    char *buf;
    int tutup;
    int sekali;      // channel milik sebuah Future (1) atau Task (2): hasilnya diserahkan satu kali
    int diambil;
    char *gagal;     // kalimat galat badan tugasnya; diteruskan ke yang mengambil hasilnya
    int64_t gagal_n;
    JrgTunggu *penerima, *penerima_ekor, *pengirim, *pengirim_ekor;
    struct JrgTawar *tawar;  // `select` yang menunggu menerima dari kanal tanpa penyangga ini
} JrgChan;

// Tawaran terima `select` (AGI-20261119-52): selama terbuka, pengirim boleh menyerahkan nilainya ke slot heap entri
// kanalnya. Dua `select` yang berhadapan di kanal tanpa penyangga dulu tidak pernah bertemu.
typedef struct JrgPilih { int terbuka; JrgChan *dari; void *nilai; } JrgPilih;
typedef struct JrgTawar { JrgPilih *p; void *slot; struct JrgTawar *next; } JrgTawar;

static int jrg_ch_ke_tawaran(JrgChan *c, const void *v);

static void jrg_ch_panik(const char *s) { jrg_panic((const unsigned char *)s, (int64_t)strlen(s)); }

void *jrg_chan_new(int64_t kap, int64_t esize) {
    // Ditolak seperti acuan; dulu diam-diam jadi 0 (AGI-20261119-12).
    if (kap < 0) {
        char pesan[96];
        int n = snprintf(pesan, sizeof pesan, "Chan::new: kapasitas tidak boleh negatif, dapat %lld", (long long)kap);
        jrg_panic((const unsigned char *)pesan, n);
    }
    JrgChan *c = jrg_alloc((int64_t)sizeof(JrgChan), 8);
    memset(c, 0, sizeof *c);
    c->kap = kap;
    c->esize = esize;
    c->ruang = kap < 8 ? kap : 8;
    c->buf = jrg_alloc((c->ruang > 0 ? c->ruang : 1) * (esize > 0 ? esize : 1), 8);
    return c;
}

static void jrg_ch_antre(JrgTunggu **kepala, JrgTunggu **ekor, JrgTunggu *t) {
    t->next = 0;
    if (*ekor) (*ekor)->next = t; else *kepala = t;
    *ekor = t;
}

static JrgTunggu *jrg_ch_ambil(JrgTunggu **kepala, JrgTunggu **ekor) {
    JrgTunggu *t = *kepala;
    if (t) { *kepala = t->next; if (*kepala == 0) *ekor = 0; }
    return t;
}

static void jrg_ch_cabut(JrgTunggu **kepala, JrgTunggu **ekor, JrgTunggu *t) {
    JrgTunggu *sebelum = 0;
    for (JrgTunggu *x = *kepala; x; sebelum = x, x = x->next) {
        if (x != t) continue;
        if (sebelum) sebelum->next = x->next; else *kepala = x->next;
        if (*ekor == x) *ekor = sebelum;
        return;
    }
}

// Tunggu di antrean channel; kebuntuan di dalam `tangkap` mencabut tunggunya lalu gagal (AGI-20261119-41).
static void jrg_ko_tunggu_ch(JrgTunggu **kepala, JrgTunggu **ekor, JrgTunggu *saya) {
    jrg_ko_mulai_tunggu();
    jrg_ko_jadwal();
    if (jrg_ko_selesai_tunggu() && !saya->beres) {
        jrg_ch_cabut(kepala, ekor, saya);
        jrg_ko_gagal_buntu();
    }
}

// Elemen `()` berukuran 0 dan penunjuknya boleh null; `memcpy` atas null tetap UB walau 0 byte.
static void jrg_ch_salin(void *ke, const void *dari, size_t n) { if (n) memcpy(ke, dari, n); }

// Penyangga penuh tapi kapasitas belum: digandakan (paling banyak `kap`), isinya diluruskan dari `kepala`.
static void jrg_ch_tumbuh(JrgChan *c) {
    int64_t baru = c->ruang > c->kap / 2 ? c->kap : c->ruang * 2;
    int64_t es = c->esize > 0 ? c->esize : 1;
    if (baru > INT64_MAX / es) jrg_ch_panik("memori habis: kapasitas channel melebihi alamat yang ada");
    char *b = jrg_alloc(baru * es, 8);
    for (int64_t i = 0; i < c->n; i++)
        jrg_ch_salin(b + i * c->esize, c->buf + ((c->kepala + i) % c->ruang) * c->esize, (size_t)c->esize);
    c->buf = b;
    c->ruang = baru;
    c->kepala = 0;
}

static void jrg_ch_masuk_buf(JrgChan *c, const void *v) {
    if (c->n == c->ruang) jrg_ch_tumbuh(c);
    jrg_ch_salin(c->buf + ((c->kepala + c->n) % c->ruang) * c->esize, v, (size_t)c->esize);
    c->n++;
}

// 1 terkirim tanpa menunggu, 0 harus menunggu, 2 channelnya sudah ditutup.
static int32_t jrg_ch_coba_kirim(JrgChan *c, const void *v) {
    if (c->tutup) return 2;
    JrgTunggu *t = jrg_ch_ambil(&c->penerima, &c->penerima_ekor);
    if (t) {
        jrg_ch_salin(t->data, v, (size_t)c->esize);
        t->beres = 1;
        jrg_ko_antre(t->k);
        return 1;
    }
    if (c->n < c->kap) { jrg_ch_masuk_buf(c, v); return 1; }
    return jrg_ch_ke_tawaran(c, v);
}

static int jrg_ch_ke_tawaran(JrgChan *c, const void *v) {
    for (JrgTawar **e = &c->tawar; *e; e = &(*e)->next) {
        JrgTawar *t = *e;
        if (!t->p->terbuka) continue;
        jrg_ch_salin(t->slot, v, (size_t)c->esize);
        t->p->terbuka = 0;
        t->p->dari = c;
        t->p->nilai = t->slot;
        *e = t->next;
        return 1;
    }
    return 0;
}

void *jrg_pilih_baru(void) { JrgPilih *p = jrg_alloc((int64_t)sizeof(JrgPilih), 8); memset(p, 0, sizeof *p); return p; }
// Awal putaran: tutup; kanal yang sudah menyerahkan nilai (atau 0).
void *jrg_pilih_tutup(JrgPilih *p) { p->terbuka = 0; return p->dari; }
// Akhir putaran tanpa hasil: daftarkan di tiap kanal terima tanpa penyangga, lalu buka.
void jrg_pilih_daftar(JrgPilih *p, JrgChan *c) {
    if (c->kap != 0) return;
    for (JrgTawar *t = c->tawar; t; t = t->next) if (t->p == p) return;
    JrgTawar *t = jrg_alloc((int64_t)sizeof(JrgTawar), 8);
    t->p = p;
    t->slot = jrg_alloc(c->esize > 0 ? c->esize : 1, 8);
    t->next = c->tawar;
    c->tawar = t;
}
void jrg_pilih_buka(JrgPilih *p) { p->terbuka = 1; }
void jrg_pilih_lepas(JrgPilih *p, JrgChan *c) {
    for (JrgTawar **e = &c->tawar; *e;) { if ((*e)->p == p) *e = (*e)->next; else e = &(*e)->next; }
}

// Bentuk yang dipanggil program: jawaban "belum" memberi giliran dulu, lalu dicoba sekali lagi.
int32_t jrg_chan_try_send(JrgChan *c, const void *v, int64_t esize) {
    (void)esize;
    int32_t r = jrg_ch_coba_kirim(c, v);
    if (r == 0) { jrg_ko_serah(); r = jrg_ch_coba_kirim(c, v); }
    if (r == 1) jrg_ko_jaman++;
    return r;
}

void jrg_chan_send(JrgChan *c, const void *v, int64_t esize) {
    if (c->tutup) jrg_ch_panik("channel sudah ditutup: tidak bisa kirim lagi");
    JrgTunggu *t = jrg_ch_ambil(&c->penerima, &c->penerima_ekor);
    if (t) {
        // Penerimanya sudah menunggu: nilainya diserahkan dan IA yang jalan lebih dulu.
        jrg_ch_salin(t->data, v, (size_t)c->esize);
        t->beres = 1;
        jrg_ko_antre(jrg_ko_kini);
        JrgKo *k = t->k;
        jrg_ko_pindah(k);
        return;
    }
    if (c->n < c->kap) { jrg_ch_masuk_buf(c, v); return; }
    if (jrg_ch_ke_tawaran(c, v)) { jrg_ko_jaman++; return; }
    (void)esize;
    JrgTunggu saya = { jrg_ko_kini, (void *)v, 0, 0 };
    jrg_ch_antre(&c->pengirim, &c->pengirim_ekor, &saya);
    jrg_ko_tunggu_ch(&c->pengirim, &c->pengirim_ekor, &saya);
    if (!saya.beres) jrg_ch_panik("channel sudah ditutup: tidak bisa kirim lagi");
}

// 1 ada nilai yang langsung diambil, 0 harus menunggu, 2 tertutup dan kosong.
static int32_t jrg_ch_coba_terima(JrgChan *c, void *out) {
    if (c->n > 0) {
        jrg_ch_salin(out, c->buf + c->kepala * c->esize, (size_t)c->esize);
        c->kepala = (c->kepala + 1) % c->ruang;
        c->n--;
        JrgTunggu *t = jrg_ch_ambil(&c->pengirim, &c->pengirim_ekor);
        if (t) { jrg_ch_masuk_buf(c, t->data); t->beres = 1; jrg_ko_antre(t->k); }
        return 1;
    }
    JrgTunggu *t = jrg_ch_ambil(&c->pengirim, &c->pengirim_ekor);
    if (t) {
        jrg_ch_salin(out, t->data, (size_t)c->esize);
        t->beres = 1;
        jrg_ko_antre(t->k);
        return 1;
    }
    return c->tutup ? 2 : 0;
}

// Lengan `select` bertawaran: nilai yang sudah masuk milik lengan kanalnya saja, lengan lain tidak jalan.
int32_t jrg_chan_try_recv(JrgChan *c, void *out, int64_t esize);
int32_t jrg_pilih_terima(JrgPilih *p, JrgChan *dari, JrgChan *c, void *out, int64_t esize) {
    if (dari == 0) return jrg_chan_try_recv(c, out, esize);
    if (dari != c) return 0;
    jrg_ch_salin(out, p->nilai, (size_t)c->esize);
    p->dari = 0;
    jrg_ko_jaman++;
    return 1;
}
int32_t jrg_pilih_kirim(JrgPilih *p, JrgChan *dari, JrgChan *c, const void *v, int64_t esize) {
    (void)p;
    return dari == 0 ? jrg_chan_try_send(c, v, esize) : 0;
}

int32_t jrg_chan_try_recv(JrgChan *c, void *out, int64_t esize) {
    (void)esize;
    int32_t r = jrg_ch_coba_terima(c, out);
    if (r == 0) { jrg_ko_serah(); r = jrg_ch_coba_terima(c, out); }
    if (r == 1) jrg_ko_jaman++;
    return r;
}

void jrg_chan_recv(JrgChan *c, void *out, int64_t esize) {
    (void)esize;
    int32_t r = jrg_ch_coba_terima(c, out);
    if (r == 1) return;
    if (r == 2) jrg_ch_panik("channel sudah ditutup dan kosong: tidak akan ada nilai lagi");
    JrgTunggu saya = { jrg_ko_kini, out, 0, 0 };
    jrg_ch_antre(&c->penerima, &c->penerima_ekor, &saya);
    jrg_ko_tunggu_ch(&c->penerima, &c->penerima_ekor, &saya);
    if (!saya.beres) jrg_ch_panik("channel sudah ditutup dan kosong: tidak akan ada nilai lagi");
}

void jrg_chan_close(JrgChan *c) {
    c->tutup = 1;
    JrgTunggu *t;
    while ((t = jrg_ch_ambil(&c->penerima, &c->penerima_ekor)) != 0) jrg_ko_antre(t->k);
    while ((t = jrg_ch_ambil(&c->pengirim, &c->pengirim_ekor)) != 0) jrg_ko_antre(t->k);
}

// 0 panjang, 1 kapasitas, 2 sudah ditutup, 3 ada nilai yang bisa diambil; 4/5 = 2/0 tanpa memberi giliran (`select`).
int64_t jrg_chan_info(const JrgChan *c, int32_t apa) {
    if (apa == 4) return c->tutup;
    if (apa == 5) return c->n;
    // Pertanyaan yang jawabannya "belum" memberi giliran dulu: loop yang cuma BERTANYA
    // (`while !c.is_closed() { .. }`) tidak pernah menunggu, jadi tanpa ini pengirimnya tak jalan.
    if (apa == 1) return c->kap;
    int64_t r = apa == 0 ? c->n : apa == 2 ? c->tutup : (c->n > 0 || c->pengirim != 0);
    if (r != 0) return r;
    jrg_ko_serah();
    return apa == 0 ? c->n : apa == 2 ? c->tutup : (c->n > 0 || c->pengirim != 0);
}
// ── Future/Task: channel berkapasitas satu yang hasilnya diserahkan SEKALI ──
void *jrg_masa_baru(void (*jalan)(void *), void *env, void *kode, int64_t esize, int32_t tugas) {
    JrgChan *c = jrg_chan_new(1, esize);
    c->sekali = tugas ? 2 : 1;
    void **paket = jrg_alloc(24, 8);
    paket[0] = env;
    paket[1] = c;
    paket[2] = kode;
    jrg_ko_baru_masa = 1;
    jrg_ko_spawn(jalan, paket);
    return c;
}

static void jrg_masa_sudah(const JrgChan *c, const char *nama, int64_t nl) {
    if (!c->diambil) return;
    static const char ekor[] = ": hasilnya sudah diambil sebelumnya — sebuah Future/Task menyerahkan hasilnya "
        "SEKALI. Simpan nilainya di sebuah variabel kalau perlu dipakai berkali-kali, atau bikin tugas baru";
    char pesan[320];
    int64_t n = nl < 60 ? nl : 60;
    memcpy(pesan, nama, (size_t)n);
    memcpy(pesan + n, ekor, sizeof ekor - 1);
    jrg_panic((const unsigned char *)pesan, n + (int64_t)(sizeof ekor - 1));
}

// Badan Future/Task yang gagal: galatnya dititipkan di channel-nya, goroutine-nya berhenti.
// Jawab 0 kalau yang sedang jalan bukan badan sebuah tugas.
int jrg_masa_gagal(const char *s, int64_t n) {
    JrgKo *k = jrg_ko_kini;
    if (k == &jrg_ko_utama || !k->masa || jrg_ko_fatal) return 0;
    JrgChan *c = ((void **)k->arg)[1];
    c->gagal = jrg_alloc(n > 0 ? n : 1, 1);
    memcpy(c->gagal, s, (size_t)n);
    c->gagal_n = n;
    // Kunci dan sel `ptr::` dilepas SEBELUM pemanggilnya dibangunkan: ia bisa langsung memakainya lagi.
    jrg_kunci_tinggal(k);
    char *nol = jrg_alloc(c->esize > 0 ? c->esize : 1, 8);
    memset(nol, 0, (size_t)(c->esize > 0 ? c->esize : 1));
    jrg_chan_send(c, nol, c->esize);
    jrg_ko_tamat(k);
    return 1;
}

// Hasil yang baru diambil ternyata galat: gagal di titik pengambilannya, seperti dua mesin lain.
static void jrg_masa_periksa(JrgChan *c) {
    c->diambil = 1;
    // Penunggu lain atas hasil yang sama dibangunkan tanpa nilai: mereka gagal "sudah diambil", seperti dua mesin lain —
    // dulu tertidur selamanya dan program dinyatakan buntu (AGI-20261119-38).
    JrgTunggu *t;
    while ((t = jrg_ch_ambil(&c->penerima, &c->penerima_ekor)) != 0) jrg_ko_antre(t->k);
    if (!c->gagal) return;
    const char *awal = c->sekali == 2 ? "Task gagal: " : "Future gagal: ";
    int64_t na = (int64_t)strlen(awal);
    char *pesan = jrg_alloc(na + c->gagal_n + 1, 1);
    memcpy(pesan, awal, (size_t)na);
    memcpy(pesan + na, c->gagal, (size_t)c->gagal_n);
    jrg_panic((const unsigned char *)pesan, na + c->gagal_n);
}

// Tunggu hasilnya (`future::await`, `task::join`).
void jrg_masa_ambil(JrgChan *c, void *out, const char *nama, int64_t nl) {
    jrg_masa_sudah(c, nama, nl);
    if (jrg_ch_coba_terima(c, out) != 1) {
        JrgTunggu saya = { jrg_ko_kini, out, 0, 0 };
        jrg_ch_antre(&c->penerima, &c->penerima_ekor, &saya);
        jrg_ko_tunggu_ch(&c->penerima, &c->penerima_ekor, &saya);
        if (!saya.beres) {
            jrg_masa_sudah(c, nama, nl);
            jrg_ch_panik("channel sudah ditutup dan kosong: tidak akan ada nilai lagi");
        }
    }
    jrg_masa_periksa(c);
}

// Hasilnya kalau sudah ada dalam `mikro` mikrodetik (0 = tanpa menunggu): 1 diambil, 0 belum.
int32_t jrg_masa_coba(JrgChan *c, void *out, int64_t mikro, const char *nama, int64_t nl) {
    jrg_masa_sudah(c, nama, nl);
    // Jenuh, bukan meluap: tenggat raksasa dulu jadi negatif dan menjawab `None` seketika (AGI-20261120-08).
    int64_t kini_jam = jrg_ko_jam();
    int64_t tenggat = mikro > INT64_MAX - kini_jam ? INT64_MAX : kini_jam + mikro;
    for (;;) {
        if (c->n > 0) { jrg_chan_recv(c, out, c->esize); jrg_masa_periksa(c); return 1; }
        // Diambil penunggu lain selama menunggu: gagal "sudah diambil", bukan `None` (AGI-20261119-38).
        jrg_masa_sudah(c, nama, nl);
        if (mikro <= 0 || jrg_ko_jam() >= tenggat) {
            // Jawabannya keadaan SAAT ditanya, seperti mesin acuan; giliran sesudahnya membuat
            // tugas lain maju, jadi pertanyaan berikutnya bisa menemukan hasilnya.
            if (mikro <= 0) jrg_ko_serah();
            return 0;
        }
        jrg_ko_tidur(200);
    }
}

// Fungsi milik program yang dipanggil balik dari `jrgc`: jalan sebagai badan tugas, dan kalau gagal
// galatnya DIKEMBALIKAN (-1, kalimatnya di `pesan`), tidak menghentikan proses.
int32_t jrg_masa_lindung(void (*jalan)(void *), void *env, const char **pesan, int64_t *n) {
#if defined(__wasi__)
    // Dari dalam jembatan (`--emit-wasm`) tidak boleh berganti korutin: jalan di sini, galatnya menghentikan program.
    if (jrg_wasm_dalam_jembatan()) {
        JrgChan *c = jrg_chan_new(1, 0);
        c->sekali = 2;
        void **paket = jrg_alloc(24, 8);
        paket[0] = env;
        paket[1] = c;
        paket[2] = NULL;
        jalan(paket);
        return 0;
    }
#endif
    jrg_ko_wakil_berikut();
    JrgChan *c = jrg_masa_baru(jalan, env, NULL, 0, 1);
    char nol[8];
    jrg_chan_recv(c, nol, 0);
    if (!c->gagal) return 0;
    *pesan = c->gagal;
    *n = c->gagal_n;
    return -1;
}

// `tangkap(f)`: hasil tugasnya ke `out` (1), atau galatnya direkam ke `galat` lewat runtime (0) — tidak melempar.
void jrg_tangkap_rekam(const char *pesan, int64_t n, void *galat);
int32_t jrg_tangkap_ambil(JrgChan *c, void *out, void *galat) {
    jrg_chan_recv(c, out, c->esize);
    c->diambil = 1;
    if (!c->gagal) return 1;
    jrg_tangkap_rekam(c->gagal, c->gagal_n, galat);
    return 0;
}

int32_t jrg_masa_selesai(JrgChan *c) {
    int32_t siap = c->n > 0 || c->diambil;
    if (!siap) jrg_ko_serah();
    return siap;
}

// Indeks tugas pertama yang hasilnya siap, dari `n` penunjuk channel.
int64_t jrg_masa_balap(JrgChan **daftar, int64_t n) {
    // Array kosong dan tugas yang hasilnya sudah diambil tidak akan pernah siap: ditolak seperti acuan, dulu
    // berputar selamanya (AGI-20261119-12).
    if (n == 0) jrg_ch_panik("future::race: arraynya kosong — tidak ada yang bisa dibalap, dan menunggu tidak akan pernah "
        "menghasilkan apa pun");
    for (;;) {
        for (int64_t i = 0; i < n; i++) if (daftar[i]->diambil) {
            char pesan[64];
            int m = snprintf(pesan, sizeof pesan, "future::race: elemen ke-%lld", (long long)i);
            jrg_masa_sudah(daftar[i], pesan, m);
        }
        for (int64_t i = 0; i < n; i++) if (daftar[i]->n > 0) return i;
        jrg_ko_tidur(200);
    }
}
#endif

// ── Atomic: satu `int64_t` di heap; satu utas, jadi baca-ubah-tulisnya tidak bisa disela ──
void *jrg_atom_baru(int64_t awal) {
    int64_t *a = jrg_alloc(8, 8);
    *a = awal;
    return a;
}

// ── Mutex: kunci berpemilik; yang menunggu diparkir sampai kuncinya lepas ──
// `ko`: korutin yang benar-benar mengunci (badan `tangkap` mengunci atas nama pemanggilnya, `pemilik`).
typedef struct JrgKunci { JrgKo *pemilik; JrgKo *ko; JrgKo *antre; int ditinggal; int dijaga; struct JrgKunci *next; } JrgKunci;
static JrgKunci *jrg_kunci_semua;

void *jrg_kunci_baru(void) {
    JrgKunci *k = jrg_alloc((int64_t)sizeof(JrgKunci), 8);
    memset(k, 0, sizeof *k);
    k->next = jrg_kunci_semua;
    jrg_kunci_semua = k;
    return k;
}

static void jrg_kunci_panik(const char *nama, int64_t nl, const char *ekor) {
    char pesan[400];
    int64_t n = nl < 60 ? nl : 60;
    size_t ne = strlen(ekor);
    memcpy(pesan, nama, (size_t)n);
    memcpy(pesan + n, ekor, ne);
    jrg_panic((const unsigned char *)pesan, n + (int64_t)ne);
}

static void jrg_kunci_bangun(JrgKunci *k) {
    JrgKo *w = k->antre;
    k->antre = 0;
    while (w) { JrgKo *n = w->next; jrg_ko_antre(w); w = n; }
}

static const char jrg_kunci_ditinggal[] = ": kunci ini ditinggal terkunci oleh goroutine yang sudah selesai — "
    "yang mengunci harus melepasnya (`mutex::unlock`), atau pakai `mutex::with_lock(m, f)` yang melepas sendiri";

// `dijaga` bukan nol: dikunci `mutex::with_lock`, jadi dilepas juga kalau goroutine-nya gagal.
void jrg_kunci_kunci(JrgKunci *k, int32_t dijaga, const char *nama, int64_t nl) {
    for (;;) {
        if (k->ditinggal) jrg_kunci_panik(nama, nl, jrg_kunci_ditinggal);
        if (!k->pemilik) break;
        if (k->pemilik == jrg_ko_efektif()) jrg_kunci_panik(nama, nl, ": kunci ini sudah kamu pegang di goroutine yang sama — "
            "mengunci lagi berarti menunggu dirimu sendiri selamanya. Lepas dulu dengan `mutex::unlock`");
        jrg_ko_kini->next = k->antre;
        k->antre = jrg_ko_kini;
        jrg_ko_mulai_tunggu();
        jrg_ko_jadwal();
        if (jrg_ko_selesai_tunggu()) {
            // Masih di antrean kunci: dicabut dulu, supaya `unlock` berikutnya tidak membangunkan korutin yang sudah pergi.
            for (JrgKo **p = &k->antre; *p; p = &(*p)->next) if (*p == jrg_ko_kini) { *p = jrg_ko_kini->next; break; }
            jrg_ko_gagal_buntu();
        }
    }
    k->pemilik = jrg_ko_efektif();
    k->ko = jrg_ko_kini;
    k->dijaga = dijaga;
}

void jrg_kunci_lepas(JrgKunci *k, const char *nama, int64_t nl) {
    if (k->ditinggal) jrg_kunci_panik(nama, nl, jrg_kunci_ditinggal);
    if (!k->pemilik) jrg_kunci_panik(nama, nl, ": kunci ini tidak sedang terkunci — tiap `mutex::unlock` butuh satu "
        "`mutex::lock` sebelumnya");
    if (k->pemilik != jrg_ko_efektif()) jrg_kunci_panik(nama, nl, ": kunci ini dipegang goroutine lain — cuma yang mengunci "
        "yang boleh melepas");
    k->pemilik = 0;
    k->ko = 0;
    jrg_kunci_bangun(k);
}

// Goroutine yang selesai sambil memegang kunci: yang dijaga dilepas, sisanya ditandai ditinggal.
// Badan `tangkap` yang gagal di tengah `mutex::with_lock` melepas kunci pemanggilnya (dulu tertinggal terkunci).
static void jrg_ptr_tinggal(JrgKo *ko);
static void jrg_kunci_tinggal(JrgKo *ko) {
    for (JrgKunci *k = jrg_kunci_semua; k; k = k->next) {
        if (!k->pemilik || (k->pemilik != ko && !(k->ko == ko && k->dijaga))) continue;
        k->pemilik = 0;
        k->ko = 0;
        if (!k->dijaga) k->ditinggal = 1;
        jrg_kunci_bangun(k);
    }
    jrg_ptr_tinggal(ko);
}

// ── ptr::: sel bersama; `ptr::update` memegangnya selama fungsinya jalan, yang lain menunggu ──
typedef struct { JrgAny isi; JrgKo *pemilik, *ko, *antre; int32_t hidup; } JrgSelPtr;
static JrgSelPtr **jrg_ptr_sel;
static int64_t jrg_ptr_n, jrg_ptr_kap;

int64_t jrg_ptr_baru(JrgAny *v) {
    if (jrg_ptr_n == jrg_ptr_kap) {
        int64_t kap = jrg_ptr_kap ? jrg_ptr_kap * 2 : 16;
        JrgSelPtr **baru = jrg_alloc(kap * (int64_t)sizeof(JrgSelPtr *), 8);
        if (jrg_ptr_n) memcpy(baru, jrg_ptr_sel, (size_t)jrg_ptr_n * sizeof(JrgSelPtr *));
        jrg_ptr_sel = baru;
        jrg_ptr_kap = kap;
    }
    JrgSelPtr *s = jrg_alloc((int64_t)sizeof(JrgSelPtr), 8);
    memset(s, 0, sizeof *s);
    s->isi = *v;
    jrg_any_salin(&s->isi);
    s->hidup = 1;
    jrg_ptr_sel[jrg_ptr_n++] = s;
    return jrg_ptr_n;
}

static JrgSelPtr *jrg_ptr_cari(int64_t id) { return id >= 1 && id <= jrg_ptr_n ? jrg_ptr_sel[id - 1] : 0; }

// 0 siap; 1 null; 2 tidak valid (di-free); 3 sedang diperbarui `ptr::update` aktor ini. Urutannya acuan.
int32_t jrg_ptr_buka(int64_t id) {
    for (;;) {
        if (id == 0) return 1;
        JrgSelPtr *s = jrg_ptr_cari(id);
        if (s && s->pemilik == jrg_ko_efektif()) return 3;
        if (!s || !s->hidup) return 2;
        if (!s->pemilik) return 0;
        jrg_ko_kini->next = s->antre;
        s->antre = jrg_ko_kini;
        /* Penunggu `tangkap` seperti kunci: kebuntuan di sini jadi `Err`-nya, bukan menghentikan proses (AGI-20261201-08). */
        jrg_ko_mulai_tunggu();
        jrg_ko_jadwal();
        if (jrg_ko_selesai_tunggu()) {
            for (JrgKo **p = &s->antre; *p; p = &(*p)->next) if (*p == jrg_ko_kini) { *p = jrg_ko_kini->next; break; }
            jrg_ko_gagal_buntu();
        }
    }
}

void jrg_ptr_baca(int64_t id, JrgAny *keluar) {
    *keluar = jrg_ptr_cari(id)->isi;
    jrg_any_salin(keluar);
}

// Sel yang di-free di tengah `ptr::update` tetap ditulis, seperti acuan (selnya sudah di tangan).
void jrg_ptr_tulis(int64_t id, JrgAny *v) {
    JrgSelPtr *s = jrg_ptr_cari(id);
    s->isi = *v;
    jrg_any_salin(&s->isi);
}

void jrg_ptr_free(int64_t id) {
    JrgSelPtr *s = jrg_ptr_cari(id);
    if (s) s->hidup = 0;
}

void jrg_ptr_pegang(int64_t id) {
    JrgSelPtr *s = jrg_ptr_cari(id);
    s->pemilik = jrg_ko_efektif();
    s->ko = jrg_ko_kini;
}

static void jrg_ptr_lepas_sel(JrgSelPtr *s) {
    JrgKo *w = s->antre;
    s->pemilik = 0;
    s->ko = 0;
    s->antre = 0;
    while (w) { JrgKo *n = w->next; jrg_ko_antre(w); w = n; }
}

void jrg_ptr_lepas(int64_t id) { jrg_ptr_lepas_sel(jrg_ptr_cari(id)); }

// `ptr::inc`/`dec` atas isi bulat atau pecahan; 4 bukan angka (`keluar` = isinya), 5 meluap (`keluar` = isinya).
int32_t jrg_ptr_langkah(int64_t id, int64_t d, JrgAny *keluar) {
    JrgSelPtr *s = jrg_ptr_cari(id);
    *keluar = s->isi;
    if (s->isi.tag == 2) {
        int64_t h;
        if (__builtin_add_overflow(s->isi.isi.i, d, &h)) return 5;
        s->isi.isi.i = h;
    } else if (s->isi.tag == 3) {
        s->isi.isi.f += (double)d;
    } else {
        jrg_any_salin(keluar);
        return 4;
    }
    *keluar = s->isi;
    return 0;
}

// Pemegang yang mati (badan `tangkap` yang gagal di dalam fungsi `ptr::update`) melepas selnya.
static void jrg_ptr_tinggal(JrgKo *ko) {
    for (int64_t i = 0; i < jrg_ptr_n; i++)
        if (jrg_ptr_sel[i]->pemilik && (jrg_ptr_sel[i]->ko == ko || jrg_ptr_sel[i]->pemilik == ko))
            jrg_ptr_lepas_sel(jrg_ptr_sel[i]);
}
