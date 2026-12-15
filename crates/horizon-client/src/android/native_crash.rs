//! Async-signal-safe native crash signal capture (`SIGSEGV`, `SIGABRT`, `SIGBUS`, `SIGILL`, `SIGFPE`).
//!
//! Writes bounded crash diagnostics to `performance/last-native-crash.txt`, `android-error.txt`,
//! and `cs-exit.json` before restoring the OS handler (`debuggerd` tombstone) and re-raising.
use std::{
    ffi::CString,
    path::Path,
    sync::{
        OnceLock,
        atomic::{AtomicBool, AtomicU8, AtomicUsize, Ordering},
    },
};

const SIGNALS: [libc::c_int; 5] = [
    libc::SIGSEGV,
    libc::SIGABRT,
    libc::SIGBUS,
    libc::SIGILL,
    libc::SIGFPE,
];

struct Paths {
    native_crash: CString,
    android_error: CString,
    cs_exit: CString,
    version: String,
    commit: String,
}

#[derive(Clone, Copy)]
struct SavedHandler(libc::sigaction);

// Safety: `libc::sigaction` is a plain C struct stored once at initialization and read-only inside `on_signal`.
unsafe impl Sync for SavedHandler {}

static PATHS: OnceLock<Paths> = OnceLock::new();
static OLD_HANDLERS: OnceLock<[SavedHandler; SIGNALS.len()]> = OnceLock::new();
static HANDLING: AtomicBool = AtomicBool::new(false);

const PHASE_CAP: usize = 96;
static PHASE_BUF: [AtomicU8; PHASE_CAP] = [const { AtomicU8::new(0) }; PHASE_CAP];
static PHASE_LEN: AtomicUsize = AtomicUsize::new(0);

/// Records the active lifecycle/startup phase lock-free so signal handlers can report it safely.
pub fn set_phase(phase: &str) {
    let bytes = phase.as_bytes();
    let len = bytes.len().min(PHASE_CAP);
    PHASE_LEN.store(0, Ordering::Release);
    for (i, &b) in bytes[..len].iter().enumerate() {
        let clean = if b.is_ascii_graphic() || b == b' ' { b } else { b'_' };
        PHASE_BUF[i].store(clean, Ordering::Relaxed);
    }
    PHASE_LEN.store(len, Ordering::Release);
}

fn read_phase(out: &mut [u8; PHASE_CAP]) -> usize {
    let len = PHASE_LEN.load(Ordering::Acquire).min(PHASE_CAP);
    for (i, slot) in out[..len].iter_mut().enumerate() {
        *slot = PHASE_BUF[i].load(Ordering::Relaxed);
    }
    len
}

pub fn install(home: &Path) {
    let perf = home.join("performance");
    let _ = std::fs::create_dir_all(&perf);
    let _ = PATHS.get_or_init(|| {
        let to_c = |p: std::path::PathBuf| {
            CString::new(p.to_string_lossy().as_bytes()).unwrap_or_else(|_| CString::new("/dev/null").unwrap())
        };
        Paths {
            native_crash: to_c(perf.join("last-native-crash.txt")),
            android_error: to_c(home.join("android-error.txt")),
            cs_exit: to_c(home.join("cs-exit.json")),
            version: crate::backend::VERSION.to_owned(),
            commit: option_env!("HORIZON_ANDROID_BUILD_COMMIT")
                .unwrap_or("unknown")
                .to_owned(),
        }
    });

    OLD_HANDLERS.get_or_init(|| unsafe {
        let zeroed: libc::sigaction = std::mem::zeroed();
        let mut saved = [SavedHandler(zeroed); SIGNALS.len()];
        let mut action: libc::sigaction = std::mem::zeroed();
        action.sa_sigaction = on_signal as *const () as usize;
        action.sa_flags = libc::SA_SIGINFO | libc::SA_RESETHAND;
        libc::sigemptyset(&mut action.sa_mask);
        for (idx, &sig) in SIGNALS.iter().enumerate() {
            let mut old: libc::sigaction = std::mem::zeroed();
            if libc::sigaction(sig, &action, &mut old) == 0 {
                saved[idx] = SavedHandler(old);
            }
        }
        saved
    });
}

fn signal_name(sig: libc::c_int) -> &'static str {
    match sig {
        libc::SIGSEGV => "SIGSEGV",
        libc::SIGABRT => "SIGABRT",
        libc::SIGBUS => "SIGBUS",
        libc::SIGILL => "SIGILL",
        libc::SIGFPE => "SIGFPE",
        _ => "SIGNAL",
    }
}

struct StackWriter<const N: usize> {
    buf: [u8; N],
    len: usize,
}

impl<const N: usize> StackWriter<N> {
    const fn new() -> Self {
        Self {
            buf: [0; N],
            len: 0,
        }
    }
    fn push_bytes(&mut self, bytes: &[u8]) {
        let avail = N.saturating_sub(self.len);
        let take = bytes.len().min(avail);
        self.buf[self.len..self.len + take].copy_from_slice(&bytes[..take]);
        self.len += take;
    }
    fn push_str(&mut self, s: &str) {
        self.push_bytes(s.as_bytes());
    }
    fn push_u64(&mut self, mut val: u64) {
        if val == 0 {
            self.push_bytes(b"0");
            return;
        }
        let mut tmp = [0u8; 20];
        let mut i = tmp.len();
        while val > 0 && i > 0 {
            i -= 1;
            tmp[i] = b'0' + (val % 10) as u8;
            val /= 10;
        }
        self.push_bytes(&tmp[i..]);
    }
    fn push_i64(&mut self, val: i64) {
        if val < 0 {
            self.push_bytes(b"-");
            self.push_u64(val.wrapping_neg() as u64);
        } else {
            self.push_u64(val as u64);
        }
    }
    fn push_hex(&mut self, mut val: usize) {
        self.push_bytes(b"0x");
        if val == 0 {
            self.push_bytes(b"0");
            return;
        }
        let mut tmp = [0u8; 16];
        let mut i = tmp.len();
        while val > 0 && i > 0 {
            i -= 1;
            let nib = (val & 0xf) as u8;
            tmp[i] = if nib < 10 { b'0' + nib } else { b'a' + nib - 10 };
            val >>= 4;
        }
        self.push_bytes(&tmp[i..]);
    }
    fn as_slice(&self) -> &[u8] {
        &self.buf[..self.len]
    }
}

unsafe fn write_all_raw(path: &CString, data: &[u8]) {
    let fd = unsafe {
        libc::open(
            path.as_ptr(),
            libc::O_WRONLY | libc::O_CREAT | libc::O_TRUNC,
            0o644,
        )
    };
    if fd < 0 {
        return;
    }
    let mut written = 0usize;
    while written < data.len() {
        let rc = unsafe {
            libc::write(
                fd,
                data[written..].as_ptr().cast(),
                data.len() - written,
            )
        };
        if rc <= 0 {
            break;
        }
        written += rc as usize;
    }
    unsafe {
        libc::fsync(fd);
        libc::close(fd);
    }
}

unsafe fn read_statm(out: &mut [u8; 128]) -> usize {
    let fd = unsafe { libc::open(c"/proc/self/statm".as_ptr(), libc::O_RDONLY) };
    if fd < 0 {
        return 0;
    }
    let n = unsafe { libc::read(fd, out.as_mut_ptr().cast(), out.len()) };
    unsafe {
        libc::close(fd);
    }
    if n <= 0 {
        0
    } else {
        let mut len = n as usize;
        while len > 0 && (out[len - 1] == b'\n' || out[len - 1] == b'\r' || out[len - 1] == 0) {
            len -= 1;
        }
        len
    }
}

unsafe extern "C" fn on_signal(
    sig: libc::c_int,
    info: *mut libc::siginfo_t,
    _ctx: *mut libc::c_void,
) {
    if !HANDLING.swap(true, Ordering::AcqRel)
        && let Some(paths) = PATHS.get()
    {
        let name = signal_name(sig);
        let (code, addr) = if info.is_null() {
            (0i32, 0usize)
        } else {
            unsafe { ((*info).si_code, (*info).si_addr() as usize) }
        };
        let pid = unsafe { libc::getpid() };
        let tid = unsafe { libc::syscall(libc::SYS_gettid) };

        let mut phase_raw = [0u8; PHASE_CAP];
        let phase_len = read_phase(&mut phase_raw);
        let phase = if phase_len == 0 {
            b"unknown".as_slice()
        } else {
            &phase_raw[..phase_len]
        };

        let mut statm_raw = [0u8; 128];
        let statm_len = unsafe { read_statm(&mut statm_raw) };

        // 1. Write detailed native crash report
        let mut report = StackWriter::<1536>::new();
        report.push_str("CS Engine native signal crash\n");
        report.push_str("signal: ");
        report.push_str(name);
        report.push_str(" (");
        report.push_i64(i64::from(sig));
        report.push_str(")\nsi_code: ");
        report.push_i64(i64::from(code));
        report.push_str("\nfault_addr: ");
        report.push_hex(addr);
        report.push_str("\npid: ");
        report.push_i64(i64::from(pid));
        report.push_str("\ntid: ");
        report.push_i64(tid as i64);
        report.push_str("\nphase: ");
        report.push_bytes(phase);
        report.push_str("\nengine: ");
        report.push_str(&paths.version);
        report.push_str("\ncommit: ");
        report.push_str(&paths.commit);
        if statm_len > 0 {
            report.push_str("\nstatm: ");
            report.push_bytes(&statm_raw[..statm_len]);
        }
        report.push_str("\nnote: Restoring default signal handler so Android debuggerd captures full native tombstone.\n");
        unsafe { write_all_raw(&paths.native_crash, report.as_slice()) };

        // 2. Write android-error.txt
        let mut err = StackWriter::<512>::new();
        err.push_str("Native crash ");
        err.push_str(name);
        err.push_str(" (code ");
        err.push_i64(i64::from(code));
        err.push_str(", addr ");
        err.push_hex(addr);
        err.push_str(") during phase ");
        err.push_bytes(phase);
        err.push_str(". See performance/last-native-crash.txt and Android exit history.");
        unsafe { write_all_raw(&paths.android_error, err.as_slice()) };

        // 3. Write cs-exit.json
        let mut exit_json = StackWriter::<768>::new();
        exit_json.push_str("{\"ok\":false,\"clean_exit\":false,\"signal\":");
        exit_json.push_i64(i64::from(sig));
        exit_json.push_str(",\"signal_name\":\"");
        exit_json.push_str(name);
        exit_json.push_str("\",\"fault_addr\":\"");
        exit_json.push_hex(addr);
        exit_json.push_str("\",\"phase\":\"");
        exit_json.push_bytes(phase);
        exit_json.push_str("\",\"engine\":\"");
        exit_json.push_str(&paths.version);
        exit_json.push_str("\",\"commit\":\"");
        exit_json.push_str(&paths.commit);
        exit_json.push_str("\",\"error\":\"");
        exit_json.push_bytes(err.as_slice());
        exit_json.push_str("\"}");
        unsafe { write_all_raw(&paths.cs_exit, exit_json.as_slice()) };
    }

    if let Some(old_set) = OLD_HANDLERS.get()
        && let Some(idx) = SIGNALS.iter().position(|&s| s == sig)
    {
        unsafe {
            libc::sigaction(sig, &old_set[idx].0, std::ptr::null_mut());
        }
    }
    unsafe {
        libc::raise(sig);
    }
}
