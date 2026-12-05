//! Narrow, independently implemented adapter for one authenticated data-only
//! Sunrise release. This is not a general `.smod` runtime or native-code bridge.
use std::io::{Cursor, Read};
use crate::{Package, sunrise_registry::Index};

pub const PROJECT: &str = "wYVYophG";
pub const VERSION: &str = "0.1.1";
pub const MOD_ID: &str = "jrftl";
pub const SHA256: &str = "ad10de68d2e39099fa670d4dec93c17c8d51bdd85c05e9d43e6bea940f2aca31";
const MANIFEST: &str = "id = \"jrftl\"\nname = \"Just Another Rotten Flesh to Leather\"\nversion = \"0.1.1\"\napi = \"0.2\"\nside = \"both\"\ncapabilities = [\"registries\"]\ndescription = \"Sunrise data-only adapter; furnace and smoker recipes\"\n";
const FILES: [&str; 3] = [
    "data/jrftl/advancement/unlock_leather_cooking.json",
    "data/jrftl/recipe/normal_leather_smelting.json",
    "data/jrftl/recipe/normal_leather_smoking.json",
];

/// Only this exact content-only release has been selected for the probe. Never
/// infer support for other versions, content schemas or native code.
pub fn candidate(project: &str, mod_id: Option<&str>, kind: &str, version: &str, sha256: &str) -> bool {
    project == PROJECT && mod_id == Some(MOD_ID) && kind == "mod" && version == VERSION && sha256 == SHA256
}

/// Verify against the previously signature-checked registry and make a new
/// Horizon content package using only three known data files. No ZIP extraction
/// to disk and no source-code execution. This does not enable the package.
pub fn adapt(index: &Index, bytes: &[u8]) -> Result<Vec<u8>, String> {
    let project = index.projects.iter().find(|p| p.id == PROJECT).ok_or("project missing")?;
    let release = project.releases.iter().find(|r| r.version == VERSION).ok_or("release missing")?;
    if !candidate(&project.id, project.mod_id.as_deref(), &project.kind, &release.version, &release.file.sha256) {
        return Err("unsupported Sunrise content release".into());
    }
    let info = index.inspect_smod(PROJECT, VERSION, bytes)?;
    if info.native.is_some() { return Err("native packages cannot be adapted".into()); }
    let mut archive = zip::ZipArchive::new(Cursor::new(bytes)).map_err(|e| e.to_string())?;
    let mut entries = Vec::new();
    for name in FILES {
        let entry = archive.by_name(name).map_err(|e| format!("{name}: {e}"))?;
        let mut data = Vec::new();
        entry.take(128 * 1024 + 1).read_to_end(&mut data).map_err(|e| e.to_string())?;
        if data.len() > 128 * 1024 { return Err("content file too large".into()); }
        serde_json::from_slice::<serde_json::Value>(&data).map_err(|e| format!("{name}: {e}"))?;
        entries.push((name, data));
    }
    let files: Vec<(&str, &[u8])> = entries.iter().map(|(name, bytes)| (*name, bytes.as_slice())).collect();
    Package::write_files(MANIFEST, None, &files)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_identity_only() {
        assert!(candidate(PROJECT, Some(MOD_ID), "mod", VERSION, SHA256));
        assert!(!candidate(PROJECT, Some(MOD_ID), "native-mod", VERSION, SHA256));
        assert!(!candidate(PROJECT, Some(MOD_ID), "mod", "0.1.2", SHA256));
        assert!(!candidate(PROJECT, Some("other"), "mod", VERSION, SHA256));
        assert!(!candidate(PROJECT, Some(MOD_ID), "mod", VERSION, &"0".repeat(64)));
    }
}
