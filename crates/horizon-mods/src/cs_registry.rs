//! The CS Engine mod registry (`index.json`), the list CS Launcher X's Mods
//! browser installs from: native mods built into the engine, `.hmod` mods,
//! resource packs and shaders, each with a sha256-checked download. The
//! in-game catalog (Options > Mods > Download mods) reads the same list, so
//! both installers put the same files in the same folders.
//!
//! This module only parses; downloading and verifying is the catalog's job
//! (`horizon-client`'s `game/mod_catalog.rs`). A registry entry is a claim,
//! not a guarantee: files are checked against `sha256` before they are kept,
//! and `Package::read` must accept a `.hmod` before it is installed.
use serde::Deserialize;

/// The registry index, as CS Launcher X reads it.
pub const INDEX_URL: &str = "https://horizon-rust.github.io/horizon-mods/index.json";
/// Limit memory for the index before parsing it.
pub const MAX_INDEX_BYTES: usize = 16 * 1024 * 1024;
/// The biggest package file the catalog downloads (`index::MAX_FILE`).
pub const MAX_PACKAGE_BYTES: u64 = 64 << 20;

/// What a registry project installs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// Compiled into the engine build; installing one only turns it on.
    Native,
    /// A `.hmod` for `horizon-mods/`.
    Hmod,
    /// A pack for `resourcepacks/`.
    ResourcePack,
    /// A pack for `shaderpacks/`.
    Shader,
}
impl Kind {
    fn of(value: &str) -> Self {
        match value.to_ascii_lowercase().as_str() {
            "native-mod" => Self::Native,
            "resourcepack" => Self::ResourcePack,
            "shader" | "shaderpack" => Self::Shader,
            _ => Self::Hmod,
        }
    }
    /// The folder (beside `options.txt`) this kind installs into; a native
    /// mod has none, it is already in the build.
    pub fn dir(self) -> Option<&'static str> {
        match self {
            Self::Native => None,
            Self::Hmod => Some("horizon-mods"),
            Self::ResourcePack => Some("resourcepacks"),
            Self::Shader => Some("shaderpacks"),
        }
    }
}

/// A registry release file: where it is and what its bytes must hash to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileRef {
    /// A plain file name, safe to join onto the install folder.
    pub name: String,
    /// Always `https://`.
    pub url: String,
    /// 64 lowercase hex digits.
    pub sha256: String,
    /// The declared size in bytes, 1 to [`MAX_PACKAGE_BYTES`].
    pub size: u64,
}

/// One project's newest release, as the catalog lists it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub id: String,
    pub name: String,
    pub summary: String,
    pub authors: String,
    pub version: String,
    pub kind: Kind,
    /// `None` for a native mod, or a download this build must not take
    /// (then `unavailable` says why).
    pub file: Option<FileRef>,
    /// Why the entry cannot be installed as a download, when it cannot.
    /// A native mod's availability is the game's own built list, not this.
    pub unavailable: Option<String>,
}

#[derive(Deserialize)]
struct Index {
    #[serde(default)]
    projects: Vec<Project>,
    #[serde(default)]
    revoked: Vec<Revoked>,
}
#[derive(Deserialize)]
struct Revoked {
    #[serde(default)]
    id: String,
}
#[derive(Deserialize)]
struct Project {
    id: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    summary: String,
    #[serde(default)]
    authors: Vec<String>,
    #[serde(default)]
    kind: String,
    /// Newest first, as the registry writes them (the launcher takes the first).
    #[serde(default)]
    versions: Vec<Version>,
}
#[derive(Deserialize)]
struct Version {
    #[serde(default)]
    version: String,
    file: Option<File>,
}
#[derive(Deserialize)]
struct File {
    #[serde(default)]
    name: String,
    #[serde(default)]
    url: String,
    #[serde(default)]
    sha256: String,
    #[serde(default)]
    size: u64,
}

/// Registry file names go into the install folder: no paths, no hidden
/// files (CS Launcher X's `safeFileName`).
pub fn safe_file_name(name: &str) -> Option<String> {
    let name = name.rsplit(['/', '\\']).next().unwrap_or("").trim();
    if name.is_empty() || name.starts_with('.') || name.len() > 120 {
        return None;
    }
    Some(name.to_owned())
}

/// Parses the registry index. Revoked projects and projects without a
/// release are left out (as the launcher does); a download without a
/// verified HTTPS file is listed but marked unavailable. Order is the index's own; a
/// repeated id keeps its first position with the later entry's values.
pub fn parse(text: &str) -> Result<Vec<Entry>, String> {
    if text.len() > MAX_INDEX_BYTES {
        return Err("registry index exceeds size limit".into());
    }
    let index: Index = serde_json::from_str(text).map_err(|e| format!("registry JSON: {e}"))?;
    let revoked: Vec<&str> = index.revoked.iter().map(|r| r.id.as_str()).collect();
    let mut out: Vec<Entry> = Vec::new();
    for project in index.projects {
        if project.id.is_empty() || revoked.contains(&project.id.as_str()) {
            continue;
        }
        let Some(version) = project.versions.into_iter().next() else {
            continue;
        };
        let kind = Kind::of(&project.kind);
        let (file, unavailable) = match (kind, version.file) {
            (Kind::Native, _) => (None, None),
            (_, None) => (None, Some("The registry entry has no file".to_owned())),
            (_, Some(file)) => {
                let sha256 = file.sha256.to_ascii_lowercase();
                let hash_ok = sha256.len() == 64 && sha256.bytes().all(|b| b.is_ascii_hexdigit());
                if !file.url.starts_with("https://") {
                    (None, Some("Download requires HTTPS".to_owned()))
                } else if !hash_ok {
                    (None, Some("Download has no valid sha256".to_owned()))
                } else if file.size == 0 || file.size > MAX_PACKAGE_BYTES {
                    (None, Some("Download size is invalid".to_owned()))
                } else if let Some(name) = safe_file_name(&file.name) {
                    (
                        Some(FileRef {
                            name,
                            url: file.url,
                            sha256,
                            size: file.size,
                        }),
                        None,
                    )
                } else {
                    (None, Some("Download file name is invalid".to_owned()))
                }
            }
        };
        let entry = Entry {
            name: if project.name.is_empty() {
                project.id.clone()
            } else {
                project.name
            },
            id: project.id,
            summary: project.summary,
            authors: project.authors.join(", "),
            version: version.version,
            kind,
            file,
            unavailable,
        };
        if let Some(old) = out.iter_mut().find(|e| e.id == entry.id) {
            *old = entry;
        } else {
            out.push(entry);
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    const INDEX: &str = r#"{
      "schema": 1,
      "projects": [
        {"id": "arsenal", "name": "Arsenal (assets)", "summary": "Items and models",
         "authors": ["stwby"], "kind": "mod",
         "versions": [
           {"version": "0.2.1", "file": {"name": "arsenal-0.2.1.hmod",
             "url": "https://github.com/horizon-rust/horizon-mods/releases/download/arsenal-0.2.1/arsenal-0.2.1.hmod",
             "sha256": "77A7F8CD49384953D4E2A99F82438C5D903D0617BFB8F19BC35D0754FCEE8243", "size": 29102}},
           {"version": "0.1.0", "file": {"name": "arsenal-0.1.0.hmod",
             "url": "https://example.test/old.hmod", "sha256": "aa", "size": 1}}
         ]},
        {"id": "zoom", "name": "Zoom", "kind": "native-mod",
         "versions": [{"version": "1.0", "file": {"name": "zoom.hmod", "url": "https://example.test/z", "sha256": "x", "size": 1}}]},
 {"id": "fares_pack", "kind": "resourcepack"},
        {"id": "plain_pack", "name": "Plain", "kind": "resourcepack",
         "versions": [{"version": "1", "file": {"name": "plain.zip", "url": "https://example.test/p.zip",
           "sha256": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa", "size": 10}}]},
        {"id": "shady", "kind": "shaderpack",
         "versions": [{"version": "1", "file": {"name": "../evil.zip", "url": "https://example.test/e.zip",
           "sha256": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa", "size": 10}}]},
        {"id": "insecure", "kind": "mod",
         "versions": [{"version": "1", "file": {"name": "i.hmod", "url": "http://example.test/i.hmod",
           "sha256": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa", "size": 10}}]},
        {"id": " revoked_one", "kind": "mod"},
        {"id": "revoked_one", "kind": "mod",
         "versions": [{"version": "1", "file": {"name": "r.hmod", "url": "https://example.test/r.hmod",
           "sha256": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa", "size": 10}}]}
      ],
      "revoked": [{"id": "revoked_one", "reason": "malware"}]
    }"#;

    #[test]
    fn parses_the_launcher_contract() {
        let entries = parse(INDEX).unwrap();
        let ids: Vec<&str> = entries.iter().map(|e| e.id.as_str()).collect();
        // fares_pack has no release and revoked_one is revoked: the launcher
        // skips both, so does this.
        assert_eq!(ids, ["arsenal", "zoom", "plain_pack", "shady", "insecure"]);
        let arsenal = &entries[0];
        assert_eq!(arsenal.kind, Kind::Hmod);
        assert_eq!(arsenal.version, "0.2.1");
        assert_eq!(arsenal.authors, "stwby");
        let file = arsenal.file.as_ref().unwrap();
        assert_eq!(file.name, "arsenal-0.2.1.hmod");
        assert_eq!(file.size, 29102);
        // Hashes arrive lowercase whatever the index's case was.
        assert!(file.sha256.bytes().all(|b| !b.is_ascii_uppercase()));
        assert_eq!(arsenal.unavailable, None);
        // A native mod carries no download; the game's built list decides.
        assert_eq!(entries[1].kind, Kind::Native);
        assert_eq!(entries[1].file, None);
        assert_eq!(entries[1].unavailable, None);
        assert_eq!(Kind::Hmod.dir(), Some("horizon-mods"));
        assert_eq!(Kind::ResourcePack.dir(), Some("resourcepacks"));
        assert_eq!(Kind::Shader.dir(), Some("shaderpacks"));
        assert_eq!(Kind::Native.dir(), None);
        assert!(entries[2].file.is_some());
        assert_eq!(entries[2].name, "Plain");
        // A path in a file name is stripped to its last segment, as the
        // launcher does: nothing can escape the install folder.
        assert_eq!(entries[3].file.as_ref().unwrap().name, "evil.zip");
        // Non-HTTPS urls stay out of the install folder.
        assert!(entries[4].file.is_none());
        assert!(entries[4].unavailable.as_deref() == Some("Download requires HTTPS"));
        assert!(!ids.contains(&"revoked_one"));
    }

    #[test]
    fn refuses_bad_json_and_oversize() {
        assert!(parse("not json").is_err());
        assert!(parse(&" ".repeat(MAX_INDEX_BYTES + 1)).is_err());
        assert_eq!(parse("{}").unwrap(), Vec::new());
    }

    #[test]
    fn file_names_are_plain() {
        assert_eq!(safe_file_name("a.hmod").as_deref(), Some("a.hmod"));
        assert_eq!(safe_file_name("dir/a.hmod").as_deref(), Some("a.hmod"));
        assert_eq!(safe_file_name("dir\\a.hmod").as_deref(), Some("a.hmod"));
        assert_eq!(safe_file_name(".hidden"), None);
        assert_eq!(safe_file_name("  "), None);
        assert_eq!(safe_file_name(&"x".repeat(121)), None);
    }
}
