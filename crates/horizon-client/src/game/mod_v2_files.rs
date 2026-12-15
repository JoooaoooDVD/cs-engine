//! The new-ABI mods' `ConfigFiles`: each mod's own folder under the
//! profile's `config/<id>/`, the bound root every path is relative to —
//! relative components only, no links, a size cap. Errors travel as the
//! vocabulary's `ConfigFileError` cases.

#![cfg(feature = "mods")]

use horizon_mods::wasm2::wire::{Reader, WireError, Writer};
use std::path::{Component, Path, PathBuf};

const INVALID_PATH: u32 = 2;
const INVALID_PAGE: u32 = 4;
const TOO_LARGE: u32 = 5;
const NOT_FOUND: u32 = 6;
const NOT_A_FILE: u32 = 7;
const NOT_A_FOLDER: u32 = 8;
const SYMLINK: u32 = 9;
const IO: u32 = 10;
/// One config file's cap, as upstream's per-file limit.
const FILE_MAX: u64 = 1024 * 1024;

fn err(w: &mut Writer, code: u32) {
    w.u8(1);
    w.u32(code);
}

fn io_err(w: &mut Writer, e: &std::io::Error) {
    if e.kind() == std::io::ErrorKind::NotFound {
        err(w, NOT_FOUND);
    } else {
        err(w, IO);
        w.str(&e.to_string());
    }
}

/// The file inside the mod's bound root a `ConfigPath` names: relative
/// components only (so nothing escapes), no links on the way. An empty path
/// is the root folder itself, which listing and stat accept. `Err` carries
/// the case to answer with.
fn own(root: &Path, id: &str, path: &str) -> Result<PathBuf, u32> {
    let mut out = root.join(id);
    for part in Path::new(path).components() {
        match part {
            Component::Normal(name) => out.push(name),
            _ => return Err(INVALID_PATH),
        }
    }
    // No symlink anywhere on the existing prefix.
    let mut probe = root.to_path_buf();
    probe.push(id);
    for part in Path::new(path).components() {
        if let Component::Normal(name) = part {
            probe.push(name);
            match std::fs::symlink_metadata(&probe) {
                Ok(meta) if meta.file_type().is_symlink() => return Err(SYMLINK),
                Ok(_) => {}
                Err(_) => break,
            }
        }
    }
    Ok(out)
}

fn put_stat(w: &mut Writer, meta: &std::fs::Metadata) {
    let file = meta.is_file();
    w.u32(u32::from(!file)); // ConfigEntryKind: File 0, Folder 1
    w.u64(if file { meta.len() } else { 0 });
    let millis = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_millis() as u64);
    w.u64(millis);
}

/// Serves one `ConfigFiles::*` call; `false` for keys outside the area.
pub(super) fn serve(
    key: &str,
    id: &str,
    root: &Path,
    r: &mut Reader<'_>,
    w: &mut Writer,
) -> Option<bool> {
    let method = key.strip_prefix("ConfigFiles::")?;
    // The area handle (always 0), then the path.
    let handle = r.u8().ok()?;
    if handle != 0 {
        err(w, INVALID_PATH);
        return Some(true);
    }
    let path = r.str().ok()?.to_owned();
    let file = match own(root, id, &path) {
        Ok(file) => file,
        Err(code) => {
            err(w, code);
            return Some(true);
        }
    };
    match method {
        "read" => match std::fs::metadata(&file) {
            Ok(meta) if meta.is_dir() => err(w, NOT_A_FILE),
            Ok(meta) if meta.len() > FILE_MAX => err(w, TOO_LARGE),
            Ok(_) => match std::fs::read(&file) {
                Ok(bytes) => {
                    w.u8(0);
                    w.list(bytes.len());
                    w.0.extend_from_slice(&bytes);
                }
                Err(e) => io_err(w, &e),
            },
            Err(e) => io_err(w, &e),
        },
        "write" => {
            let n = match r.list(1) {
                Ok(n) => n,
                Err(_) => {
                    err(w, INVALID_PATH);
                    return Some(true);
                }
            };
            if n as u64 > FILE_MAX {
                err(w, TOO_LARGE);
                return Some(true);
            }
            let bytes = match read_bytes(r, n) {
                Ok(bytes) => bytes,
                Err(_) => {
                    err(w, INVALID_PATH);
                    return Some(true);
                }
            };
            if let Some(parent) = file.parent()
                && let Err(e) = std::fs::create_dir_all(parent)
            {
                io_err(w, &e);
                return Some(true);
            }
            match std::fs::write(&file, &bytes) {
                Ok(()) => w.u8(0),
                Err(e) => io_err(w, &e),
            }
        }
        "stat" => match std::fs::metadata(&file) {
            Ok(meta) => {
                w.u8(0);
                w.u8(1);
                put_stat(w, &meta);
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                w.u8(0);
                w.u8(0);
            }
            Err(e) => io_err(w, &e),
        },
        "delete" => match std::fs::metadata(&file) {
            Ok(meta) => {
                let gone = if meta.is_dir() {
                    std::fs::remove_dir(&file)
                } else {
                    std::fs::remove_file(&file)
                };
                match gone {
                    Ok(()) => w.u8(0),
                    Err(e) => io_err(w, &e),
                }
            }
            Err(e) => io_err(w, &e),
        },
        "list" => {
            let cursor = match r.opt_str() {
                Ok(c) => c.map(str::to_owned),
                Err(_) => {
                    err(w, INVALID_PAGE);
                    return Some(true);
                }
            };
            let page = r.u32().unwrap_or(0);
            if page == 0 || page > 4096 {
                err(w, INVALID_PAGE);
                return Some(true);
            }
            let meta = match std::fs::metadata(&file) {
                Ok(meta) if meta.is_dir() => meta,
                Ok(_) => {
                    err(w, NOT_A_FOLDER);
                    return Some(true);
                }
                Err(e) => {
                    io_err(w, &e);
                    return Some(true);
                }
            };
            drop(meta);
            let dir = match std::fs::read_dir(&file) {
                Ok(dir) => dir,
                Err(e) => {
                    io_err(w, &e);
                    return Some(true);
                }
            };
            let mut names: Vec<(String, std::fs::Metadata)> = dir
                .flatten()
                .filter_map(|entry| {
                    let meta = entry.metadata().ok()?;
                    Some((entry.file_name().to_string_lossy().into_owned(), meta))
                })
                .filter(|(name, _)| cursor.as_ref().is_none_or(|c| name.as_str() > c.as_str()))
                .collect();
            names.sort_by(|a, b| a.0.cmp(&b.0));
            names.truncate(page as usize);
            w.u8(0);
            w.list(names.len());
            for (name, meta) in names {
                w.str(&name);
                put_stat(w, &meta);
            }
        }
        _ => return None,
    }
    Some(true)
}

fn read_bytes(r: &mut Reader<'_>, n: usize) -> Result<Vec<u8>, WireError> {
    let mut out = Vec::with_capacity(n);
    for _ in 0..n {
        out.push(r.u8()?);
    }
    Ok(out)
}