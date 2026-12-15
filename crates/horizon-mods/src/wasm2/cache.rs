//! Compiled-module cache, so a phone pays a guest's ~minute of compilation
//! once per engine build instead of every start. Artifacts are native code:
//! `Module::deserialize` is only sound on bytes nobody else could have
//! written, so — as upstream's module cache — every directory and file is
//! checked for private ownership and mode before use, and anything that
//! fails the check simply turns the cache off (compile in memory instead).
//! On shared storage, where ownership is meaningless, the cache stays off.

use sha2::{Digest, Sha256};
use std::io::Read;
use std::path::{Path, PathBuf};
use wasmtime::{Engine, Module};

/// The cache under a profile, beside the mods folder.
pub(crate) const DIR: &str = ".horizon-cache/wasm";

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// The process's own uid, from /proc (no libc dependency).
#[cfg(unix)]
fn self_uid() -> Option<u32> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    let line = status.lines().find(|l| l.starts_with("Uid:"))?;
    line.split_whitespace().nth(1)?.parse().ok()
}

/// A directory only this account can write: owned by us, no group/other
/// access, not a link. Shared-storage FUSE mounts fail the ownership half.
#[cfg(unix)]
fn private_dir(meta: &std::fs::Metadata) -> bool {
    use std::os::unix::fs::MetadataExt;
    meta.is_dir()
        && Some(meta.uid()) == self_uid()
        && meta.mode() & 0o077 == 0
        && meta.nlink() >= 1
}

/// Opens the cache root, creating it private; `None` disables the cache
/// (the reason is logged once by the caller).
#[cfg(unix)]
pub(crate) fn root(parent: &Path) -> Result<PathBuf, String> {
    let root = parent.join(DIR);
    std::fs::create_dir_all(&root).map_err(|e| e.to_string())?;
    let meta = std::fs::symlink_metadata(&root).map_err(|e| e.to_string())?;
    if !private_dir(&meta) {
        return Err("not a private directory (shared storage?)".to_owned());
    }
    Ok(root)
}

#[cfg(not(unix))]
pub(crate) fn root(_parent: &Path) -> Result<PathBuf, String> {
    Err("the compiled-module cache is unix-only".to_owned())
}

/// Names entries by engine fingerprint and module bytes, so an engine or mod
/// update never reads the wrong artifact. The fingerprint is the header of a
/// compiled empty module: version, flags and target in one hash.
fn engine_part(engine: &Engine) -> Result<String, String> {
    // The 8-byte binary header alone is a valid empty module — no WAT
    // parser needed (this wasmtime is built without one).
    let empty = engine
        .precompile_module(b"\0asm\x01\0\0\0")
        .map_err(|e| format!("{e:#}"))?;
    Ok(hex(&Sha256::digest(&empty))[..16].to_owned())
}

/// The compiled `wasm`, from the cache when a private root holds it, compiled
/// (and stored) otherwise. `root` `None` always compiles.
pub(crate) fn module(
    engine: &Engine,
    root: Option<&Path>,
    wasm: &[u8],
) -> Result<Module, String> {
    let Some(root) = root else {
        return Module::new(engine, wasm).map_err(|e| format!("{e:#}"));
    };
    let name = format!(
        "v2-{}-{}.cwasm",
        engine_part(engine)?,
        hex(&Sha256::digest(wasm))
    );
    let path = root.join(&name);
    if let Some(module) = load(engine, &path) {
        return Ok(module);
    }
    let module = Module::new(engine, wasm).map_err(|e| format!("{e:#}"))?;
    store(&module, root, &path);
    Ok(module)
}

/// Reads an entry only when the opened file itself is private and unlinked
/// to nothing else; anything else is a miss, never a load.
#[cfg(unix)]
fn load(engine: &Engine, path: &Path) -> Option<Module> {
    use std::os::unix::fs::MetadataExt;
    let mut file = std::fs::File::open(path).ok()?;
    let meta = file.metadata().ok()?;
    if !meta.is_file()
        || Some(meta.uid()) != self_uid()
        || meta.mode() & 0o022 != 0
        || meta.nlink() != 1
    {
        return None;
    }
    let mut bytes = Vec::with_capacity(meta.size() as usize);
    file.read_to_end(&mut bytes).ok()?;
    // SAFETY: the bytes were read from a file this account owns exclusively
    // (checked on the open handle above), through a private directory tree;
    // a version or flag mismatch is rejected by wasmtime itself.
    match unsafe { Module::deserialize(engine, &bytes) } {
        Ok(module) => Some(module),
        Err(e) => {
            log::debug!("wasm2 cache: {} stale: {e:#}", path.display());
            let _ = std::fs::remove_file(path);
            None
        }
    }
}

#[cfg(not(unix))]
fn load(_engine: &Engine, _path: &Path) -> Option<Module> {
    None
}

/// Writes via a temporary and rename, so a crash never leaves half an entry.
fn store(module: &Module, root: &Path, path: &Path) {
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let Ok(bytes) = module.serialize() else { return };
    let seq = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let tmp = root.join(format!(".tmp-{}-{seq}", std::process::id()));
    if std::fs::write(&tmp, &bytes).is_err() {
        return;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600));
    }
    if std::fs::rename(&tmp, path).is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
}