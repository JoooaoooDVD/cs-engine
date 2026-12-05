//! Read-only inspection of Sunrise `.smod` packages.
//!
//! This module does not extract, install, execute or declare a package safe.
//! A passing result is **not** CS/Sunrise API compatibility. In particular,
//! the exact Sunrise source revision in a native package is not a CS ABI.
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    io::{Cursor, Read},
};

pub const MAX_ARCHIVE_BYTES: usize = 64 * 1024 * 1024;
const MAX_FILES: usize = 4096;
const MAX_MANIFEST_BYTES: u64 = 128 * 1024;
const MAX_EXPANDED_BYTES: u64 = 64 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Inspection {
    pub id: String,
    pub name: String,
    pub version: String,
    pub api: String,
    pub native: Option<Native>,
    pub files: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Native {
    pub game: String,
    pub sunrise: String,
    #[serde(default)]
    pub mixins: Option<String>,
}

#[derive(Deserialize)]
struct Manifest {
    id: String,
    name: String,
    version: String,
    api: String,
    #[serde(default)]
    native: Option<Native>,
}

fn revision(value: &str) -> bool {
    value.len() == 40
        && value
            .bytes()
            .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
}

fn portable_path(name: &str, dir: bool) -> bool {
    if name.len() > 1024 || name.starts_with('/') || name.contains(['\\', ':', '\0']) {
        return false;
    }
    let normalized = if dir {
        name.strip_suffix('/').unwrap_or(name)
    } else {
        name
    };
    normalized.split('/').all(|s| {
        if s.is_empty()
            || s == "."
            || s == ".."
            || s.ends_with(['.', ' '])
            || s.chars().any(char::is_control)
        {
            return false;
        }
        let stem = s.split('.').next().unwrap_or("").to_ascii_lowercase();
        !matches!(
            stem.as_str(),
            "con"
                | "prn"
                | "aux"
                | "nul"
                | "com1"
                | "com2"
                | "com3"
                | "com4"
                | "com5"
                | "com6"
                | "com7"
                | "com8"
                | "com9"
                | "lpt1"
                | "lpt2"
                | "lpt3"
                | "lpt4"
                | "lpt5"
                | "lpt6"
                | "lpt7"
                | "lpt8"
                | "lpt9"
        )
    })
}

/// Inspect exact package bytes against a separately authenticated size/hash and
/// expected mod identity/version. It never accepts network-provided trust keys.
/// The caller MUST bound the response while downloading, before buffering.
pub fn inspect(
    bytes: &[u8],
    expected_size: u64,
    expected_sha256: &str,
    id: &str,
    version: &str,
) -> Result<Inspection, String> {
    if bytes.len() > MAX_ARCHIVE_BYTES || bytes.len() as u64 != expected_size {
        return Err("package size does not match or exceeds limit".into());
    }
    if expected_sha256.len() != 64
        || !expected_sha256
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        return Err("invalid expected SHA-256".into());
    }
    let actual = format!("{:x}", Sha256::digest(bytes));
    if actual != expected_sha256 {
        return Err("package SHA-256 mismatch".into());
    }
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).map_err(|e| format!("ZIP: {e}"))?;
    if zip.len() == 0 || zip.len() > MAX_FILES {
        return Err("package entry count is invalid".into());
    }
    let mut seen: HashMap<String, bool> = HashMap::new();
    let mut expanded = 0u64;
    let mut manifest = None;
    let mut rust_lib = false;
    let mut cargo_toml = false;
    let mut cargo_lock = false;
    for i in 0..zip.len() {
        let mut entry = zip.by_index(i).map_err(|e| format!("ZIP entry: {e}"))?;
        let name = entry
            .name()
            .map_err(|e| format!("ZIP path: {e}"))?
            .into_owned();
        let directory = entry.is_dir();
        if !portable_path(&name, directory) {
            return Err(format!("invalid package path: {name}"));
        }
        let key = name.trim_end_matches('/').to_ascii_lowercase();
        if seen.contains_key(&key) {
            return Err(format!("duplicate or case-aliased package path: {name}"));
        }
        // Reject files that alias parent directories, in either entry order.
        let mut parent = key.as_str();
        while let Some((prefix, _)) = parent.rsplit_once('/') {
            if seen.get(prefix) == Some(&false) {
                return Err(format!("file/directory package path collision: {name}"));
            }
            parent = prefix;
        }
        if !directory
            && seen.keys().any(|n| {
                n.strip_prefix(&key)
                    .is_some_and(|rest| rest.starts_with('/'))
            })
        {
            return Err(format!("file/directory package path collision: {name}"));
        }
        seen.insert(key, directory);
        if entry.unix_mode().is_some_and(|m| {
            m & 0o170000 != 0 && m & 0o170000 != if directory { 0o040000 } else { 0o100000 }
        }) {
            return Err(format!("non-regular package entry: {name}"));
        }
        if directory {
            continue;
        }
        expanded = expanded
            .checked_add(entry.size())
            .ok_or("package size overflow")?;
        if expanded > MAX_EXPANDED_BYTES {
            return Err("package expands beyond size limit".into());
        }
        if name == "sunrise-mod.toml" {
            if entry.size() > MAX_MANIFEST_BYTES {
                return Err("manifest exceeds size limit".into());
            }
            let mut text = String::new();
            (&mut entry)
                .take(MAX_MANIFEST_BYTES + 1)
                .read_to_string(&mut text)
                .map_err(|e| format!("manifest: {e}"))?;
            manifest =
                Some(toml::from_str::<Manifest>(&text).map_err(|e| format!("manifest TOML: {e}"))?);
        } else {
            // Cap actual decompression even if the directory's size is false.
            let declared = entry.size();
            let copied = std::io::copy(&mut (&mut entry).take(declared + 1), &mut std::io::sink())
                .map_err(|e| format!("ZIP data: {e}"))?;
            if copied != declared {
                return Err(format!("invalid expanded size: {name}"));
            }
        }
        rust_lib |= name == "src/lib.rs";
        cargo_toml |= name == "Cargo.toml";
        cargo_lock |= name == "Cargo.lock";
    }
    let m = manifest.ok_or("missing sunrise-mod.toml")?;
    if m.id != id || m.version != version {
        return Err("package identity/version differs from expected release".into());
    }
    if m.id.is_empty()
        || m.id.len() > 64
        || !m
            .id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
        || m.name.is_empty()
        || m.api.is_empty()
    {
        return Err("invalid package identity or API".into());
    }
    if let Some(native) = &m.native {
        if native.game.is_empty()
            || !revision(&native.sunrise)
            || native.mixins.as_ref().is_some_and(|m| !revision(m))
        {
            return Err("invalid native game or source revision".into());
        }
        if !(rust_lib && cargo_toml && cargo_lock) {
            return Err("native package lacks source or Cargo lockfile".into());
        }
    }
    Ok(Inspection {
        id: m.id,
        name: m.name,
        version: m.version,
        api: m.api,
        native: m.native,
        files: zip.len(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    fn fixture(extra: &[(&str, &str)], native: bool) -> Vec<u8> {
        let mut z = zip::ZipWriter::new(Cursor::new(Vec::new()));
        let opt = zip::write::SimpleFileOptions::default();
        let m = format!(
            "id = \"sample\"\nname = \"Sample\"\nversion = \"1.0.0\"\napi = \"0.2\"\n{}",
            if native {
                format!(
                    "[native]\ngame = \"26.3\"\nsunrise = \"{}\"\nmixins = \"{}\"\n",
                    "a".repeat(40),
                    "b".repeat(40)
                )
            } else {
                String::new()
            }
        );
        for (name, value) in [
            ("sunrise-mod.toml", m.as_str()),
            ("src/lib.rs", "// source"),
            ("Cargo.toml", "[package]"),
            ("Cargo.lock", "version = 4"),
        ]
        .into_iter()
        .chain(extra.iter().copied())
        {
            z.start_file(name, opt).unwrap();
            z.write_all(value.as_bytes()).unwrap();
        }
        z.finish().unwrap().into_inner()
    }
    fn check(bytes: &[u8]) -> Result<Inspection, String> {
        inspect(
            bytes,
            bytes.len() as u64,
            &format!("{:x}", Sha256::digest(bytes)),
            "sample",
            "1.0.0",
        )
    }
    #[test]
    fn inspects_native_and_content_without_approving_execution() {
        assert!(check(&fixture(&[], true)).unwrap().native.is_some());
        assert!(check(&fixture(&[], false)).unwrap().native.is_none());
    }
    #[test]
    fn refuses_tampering_wrong_identity_and_unsafe_paths() {
        let data = fixture(&[], true);
        assert!(inspect(&data, data.len() as u64, &"0".repeat(64), "sample", "1.0.0").is_err());
        assert!(
            inspect(
                &data,
                data.len() as u64 + 1,
                &"0".repeat(64),
                "sample",
                "1.0.0"
            )
            .is_err()
        );
        assert!(
            inspect(
                &data,
                data.len() as u64,
                &format!("{:x}", Sha256::digest(&data)),
                "other",
                "1.0.0"
            )
            .is_err()
        );
        for name in [
            "../x",
            "assets/CON.txt",
            "foo\\bar",
            "x/../y",
            "Assets/a",
            "assets/A",
        ] {
            let extra = if name == "assets/A" {
                vec![("Assets/a", "x"), (name, "y")]
            } else {
                vec![(name, "x")]
            };
            if name == "Assets/a" {
                continue;
            }
            assert!(check(&fixture(&extra, true)).is_err(), "{name}");
        }
    }
    #[test]
    fn refuses_file_directory_collisions() {
        assert!(check(&fixture(&[("one", "x"), ("one/two", "y")], true)).is_err());
        assert!(check(&fixture(&[("one/two", "x"), ("one", "y")], true)).is_err());
    }
    #[test]
    fn registry_binds_package_id_version_kind_and_digest() {
        use crate::sunrise_registry::Index;
        let bytes = fixture(&[], true);
        let registry = serde_json::json!({
            "schema": 2,
            "projects": [{
                "id": "AbCd0123", "mod": "sample", "kind": "native-mod", "name": "Sample",
                "releases": [{"version": "1.0.0", "sunrise": "test-build", "file": {
                    "url": "https://example.invalid/sample.smod", "size": bytes.len(),
                    "sha256": format!("{:x}", Sha256::digest(&bytes))
                }}]
            }]
        });
        // A synthetic index is only for this unit test. Real callers must parse_signed first.
        let mut index: Index = serde_json::from_value(registry).unwrap();
        assert!(
            index
                .inspect_smod("AbCd0123", "1.0.0", &bytes)
                .unwrap()
                .native
                .is_some()
        );
        assert!(!crate::sunrise_registry::cs_installable(
            &index.projects[0],
            &index.projects[0].releases[0]
        ));
        assert!(index.inspect_smod("wrong", "1.0.0", &bytes).is_err());
        assert!(index.inspect_smod("AbCd0123", "1.0.1", &bytes).is_err());
        index.projects[0].kind = "mod".into();
        assert!(index.inspect_smod("AbCd0123", "1.0.0", &bytes).is_err());
        index.projects[0].kind = "native-mod".into();
        index.projects[0].mod_id = Some("wrong".into());
        assert!(index.inspect_smod("AbCd0123", "1.0.0", &bytes).is_err());
    }
    #[test]
    fn signed_registry_release_when_provided() {
        let (Some(index), Some(package)) = (
            std::env::var_os("CS_SMOD_SIGNED_SNAPSHOT"),
            std::env::var_os("CS_SMOD_REGISTRY_PACKAGE"),
        ) else {
            return;
        };
        let index = crate::sunrise_registry::parse_signed(&std::fs::read(index).unwrap()).unwrap();
        let bytes = std::fs::read(package).unwrap();
        let found = index.inspect_smod("j32vhiOj", "0.5.1", &bytes).unwrap();
        assert_eq!(found.id, "clumps");
        assert!(found.native.is_some());
        assert!(!crate::sunrise_registry::cs_installable(
            index.projects.iter().find(|p| p.id == "j32vhiOj").unwrap(),
            index
                .projects
                .iter()
                .find(|p| p.id == "j32vhiOj")
                .unwrap()
                .releases
                .iter()
                .find(|r| r.version == "0.5.1")
                .unwrap(),
        ));
    }
    #[test]
    fn real_release_when_provided() {
        let Some(dir) = std::env::var_os("CS_STARLING_ARTIFACT_DIR") else {
            return;
        };
        for (name, hash, id, version) in [
            (
                "letmein-1.2.1.smod",
                "d379e087433e60628dba7b48be39789c612e5113933612edfaac24d171109feb",
                "autologin",
                "1.2.1",
            ),
            (
                "locator_heads-1.1.1.smod",
                "bc33b6292e4adf52b1ffa55a719d3a710a3a26a53239116eea67923a87b38b79",
                "locator_heads",
                "1.1.1",
            ),
        ] {
            let bytes = std::fs::read(std::path::Path::new(&dir).join(name)).unwrap();
            let found = inspect(&bytes, bytes.len() as u64, hash, id, version).unwrap();
            assert!(found.native.is_some(), "{name}");
        }
    }
}
