// src/vm/channel.rs
// VmChannel — Go-style channels untuk Bytecode VM

use super::value::VmValue;

// ─── VmChannel ───────────────────────────────────────────────────────────

/// Channel VM: `Antrean` dengan muatan `VmValue`.
pub type VmChannel = crate::antrean::Antrean<VmValue>;

/// Ejaan lama (`send`/`recv`/…) dipertahankan sebagai pembungkus satu baris,
/// bukan sebagai implementasi kedua.
impl VmChannel {
    pub fn send(&self, val: VmValue) -> Result<(), String> { self.kirim(val) }
    pub fn try_send(&self, val: VmValue) -> Result<bool, String> { self.coba_kirim(val) }
    /// `Err` = kebuntuan yang terlihat (`antrean::PESAN_BUNTU`, cuma di thread utama).
    pub fn recv(&self) -> Result<Option<VmValue>, String> { self.terima_cek() }
    pub fn try_recv(&self) -> Result<Option<VmValue>, String> {
        match self.coba_terima() {
            Ok(v) => Ok(Some(v)),
            Err(_) => Ok(None),
        }
    }
    pub fn close(&self) { self.tutup() }
    pub fn is_closed(&self) -> bool { self.tertutup() }
    pub fn len(&self) -> usize { self.panjang() }
    pub fn capacity(&self) -> usize { self.kapasitas() }
    pub fn has_value(&self) -> bool { self.ada_isi() }
}

// ─── SpawnTask ────────────────────────────────────────────────────────────

pub struct SpawnTask {
    pub fn_val:  VmValue,
    pub args:    Vec<VmValue>,
    pub globals: crate::hash_cepat::PetaCepat<String, VmValue>,
}

unsafe impl Send for SpawnTask {}

/// Handle setiap goroutine yang masih berjalan.
static HANDLE_GOROUTINE: std::sync::Mutex<Vec<std::thread::JoinHandle<()>>> =
    std::sync::Mutex::new(Vec::new());

/// Tunggu semua goroutine, sama seperti `Interpreter::join_all_goroutines`: `Err(PESAN_BUNTU)` kalau yang
/// ditunggu terblokir selamanya (`antrean::buntu`).
pub fn join_all_goroutines() -> Result<(), String> {
    use crate::antrean::buntu;
    loop {
        let h = {
            let mut g = HANDLE_GOROUTINE.lock().unwrap_or_else(|p| p.into_inner());
            g.pop()
        };
        let Some(h) = h else { break };
        if buntu::aktif() && buntu::utama() {
            let (mut gen, mut stabil) = (buntu::generasi(), 0u32);
            while !h.is_finished() {
                std::thread::sleep(buntu::TIAP);
                if buntu::sisanya_buntu(&mut gen, &mut stabil) { return Err(crate::antrean::PESAN_BUNTU.to_string()); }
            }
        }
        let _ = h.join();
    }
    Ok(())
}

/// `Err` membawa kalimat galatnya: program tidak boleh jalan terus tanpa goroutine yang dimintanya.
pub fn spawn_goroutine(task: SpawnTask) -> Result<(), String> {
    // Didaftarkan SEBELUM utasnya lahir: kalau sesudah, laporan bisa
    // terlanjur dicetak sebelum penghitungnya naik.
    crate::profiler::utas_baru();
    // Dihitung SEBELUM utasnya lahir: main yang langsung `<-c` tidak boleh melihat dirinya sendirian.
    let aktor = crate::antrean::buntu::lahir();
    let h = std::thread::Builder::new()
        .stack_size(crate::interpreter::Interpreter::INTERPRETER_STACK_SIZE)
        .spawn(move || {
        let _aktor = aktor;
        crate::interpreter::catat_puncak_stack();
        let mut vm = super::vm::Vm::new();
        // Goroutine mewarisi keadaan profiler dari proses, bukan dari VM induknya —
        // `Vm::new()` selalu lahir dengan profiling mati, jadi tanpa baris ini …
        if crate::profiler::sedang_aktif() { vm.enable_profiling(); }
        for (k, v) in task.globals {
            vm.globals.insert(k, v);
        }
        match vm.call_value_immediate(task.fn_val, task.args) {
            Ok(_)  => {}
            Err(e) => crate::host::galat_baris(&format!("goroutine error: {}", crate::terjemah::t(&e.msg))),
        }
        // Sama seperti goroutine interpreter: setor hasil profiler
        // thread ini sebelum ia selesai.
        crate::profiler::flush();
    });
    let h = match h {
        Ok(h) => h,
        Err(e) => return Err(crate::interpreter::pesan_goroutine_tak_dibuat(&e)),
    };
    HANDLE_GOROUTINE.lock().unwrap_or_else(|p| p.into_inner()).push(h);
    Ok(())
}
