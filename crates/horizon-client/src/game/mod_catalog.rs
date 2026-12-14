//! Options > Mods > Download mods: the CS Engine registry, the same list CS
//! Launcher X installs from (`horizon_mods::cs_registry`). Downloads are
//! sha256-checked before they are kept, a `.hmod` must pass `Package::read`
//! (and its content fence) before it lands in `horizon-mods/`, and installing
//! a mod writes its `mod.<id>:true` line exactly as the launcher does. A
//! native mod is already compiled into the engine: installing one only turns
//! it on. Resource packs and shaders land in their own folders, to be turned
//! on in their own screens.
use super::Game;
use horizon_client::{
    mod_list::ModList,
    options_ui::{CatalogAction, CatalogItem, OptionsUi},
};
use horizon_mods::cs_registry::{self, Entry, Kind};
use std::{
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::{Arc, mpsc},
    time::Duration,
};

#[derive(Default)]
pub(super) struct Catalog {
    entries: Option<Arc<Vec<Entry>>>,
    pending: Option<mpsc::Receiver<JobResult>>,
    /// The native mods compiled into this build (`Game::native_mod_ids`).
    natives: Vec<String>,
    /// The game folder (beside `options.txt`) the list was built for.
    home: PathBuf,
}
enum JobResult {
    Index(Result<Vec<Entry>, String>),
    Saved(Result<Saved, String>),
}
struct Saved {
    row: usize,
    id: String,
    title: String,
    kind: Kind,
    /// A content mod's registries load at start: it needs a restart.
    restart: bool,
}
/// What the caller does after a finished download.
pub(super) enum Done {
    /// Turn this mod id on in `horizon-mods.txt` and start it.
    Enable(String),
}

// Restrict each hop, not just the initial URL. Disable automatic redirects so a
// compromised mirror cannot be used to request local/private network endpoints.
fn allowed(url: &url::Url, registry: bool) -> bool {
    url.scheme() == "https"
        && url.username().is_empty()
        && url.password().is_none()
        && url.port().is_none()
        && match url.host_str() {
            Some("horizon-rust.github.io") => registry,
            Some(
                "github.com"
                | "release-assets.githubusercontent.com"
                | "objects.githubusercontent.com",
            ) => !registry,
            _ => false,
        }
}
fn fetch(input: &str, limit: usize, registry: bool) -> Result<Vec<u8>, String> {
    let agent = ureq::AgentBuilder::new()
        .redirects(0)
        .timeout_connect(Duration::from_secs(10))
        .timeout_read(Duration::from_secs(30))
        .timeout(Duration::from_secs(180))
        .build();
    let mut url = url::Url::parse(input).map_err(|_| "Invalid URL".to_owned())?;
    for _ in 0..5 {
        if !allowed(&url, registry) {
            return Err("Untrusted download host".into());
        }
        let response = match agent.get(url.as_str()).call() {
            Ok(r) => r,
            Err(ureq::Error::Status(_, r)) => r,
            Err(e) => return Err(format!("Network error: {e}")),
        };
        if (300..400).contains(&response.status()) {
            let location = response
                .header("Location")
                .ok_or("Missing redirect location")?;
            url = url.join(location).map_err(|_| "Invalid redirect")?;
            continue;
        }
        if response.status() != 200 {
            return Err(format!("HTTP {}", response.status()));
        }
        if response
            .header("Content-Length")
            .and_then(|s| s.parse::<u64>().ok())
            .is_some_and(|n| n > limit as u64)
        {
            return Err("Download exceeds size limit".into());
        }
        let mut bytes = Vec::new();
        response
            .into_reader()
            .take((limit as u64) + 1)
            .read_to_end(&mut bytes)
            .map_err(|e| format!("Download failed: {e}"))?;
        if bytes.len() > limit {
            return Err("Download exceeds size limit".into());
        }
        return Ok(bytes);
    }
    Err("Too many redirects".into())
}

/// Verifies `bytes` against the registry's sha256, stages them beside the
/// destination, makes a `.hmod` pass the loader, then renames over any older
/// copy (an update). Returns whether the install needs a restart (content).
fn save_verified(
    dir: &Path,
    name: &str,
    bytes: &[u8],
    sha256: &str,
    kind: Kind,
) -> Result<bool, String> {
    if horizon_mods::index::sha256(bytes) != sha256 {
        return Err("Download does not match the registry's sha256".into());
    }
    std::fs::create_dir_all(dir).map_err(|e| format!("Cannot create folder: {e}"))?;
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|e| e.to_string())?
        .as_nanos();
    let temp = dir.join(format!(".cs-download-{}-{nonce}.tmp", std::process::id()));
    let mut output = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temp)
        .map_err(|e| format!("Cannot stage package: {e}"))?;
    let result = output.write_all(bytes).and_then(|_| output.sync_all());
    drop(output);
    if let Err(e) = result {
        let _ = std::fs::remove_file(&temp);
        return Err(format!("Cannot save package: {e}"));
    }
    // The game must be able to read what it is about to install.
    let checked = (|| {
        if kind != Kind::Hmod {
            return Ok(false);
        }
        let package = horizon_mods::Package::read(&temp)?;
        if package
            .manifest
            .capabilities
            .contains(&horizon_mods::Capability::Registries)
        {
            horizon_mods::Content::read(&temp, &package.manifest)?;
            return Ok(true);
        }
        Ok(false)
    })();
    let restart = match checked {
        Ok(restart) => restart,
        Err(e) => {
            let _ = std::fs::remove_file(&temp);
            return Err(e);
        }
    };
    if let Err(e) = std::fs::rename(&temp, dir.join(name)) {
        let _ = std::fs::remove_file(&temp);
        return Err(format!("Cannot install package: {e}"));
    }
    Ok(restart)
}

impl Catalog {
    /// Reloads the registry list. `natives` are this build's compiled-in mod
    /// ids; an empty list (the title screen, before a game exists) lists
    /// native mods as unavailable rather than claiming anything.
    pub(super) fn refresh(&mut self, home: &Path, natives: Vec<String>) -> bool {
        if self.pending.is_some() {
            return false;
        }
        self.home = home.to_owned();
        self.natives = natives;
        let (tx, rx) = mpsc::channel();
        self.pending = Some(rx);
        std::thread::spawn(move || {
            let result = fetch(cs_registry::INDEX_URL, cs_registry::MAX_INDEX_BYTES, true)
                .and_then(|bytes| {
                    String::from_utf8(bytes).map_err(|_| "registry index is not UTF-8".to_owned())
                })
                .and_then(|text| cs_registry::parse(&text));
            let _ = tx.send(JobResult::Index(result));
        });
        true
    }
    /// Downloads and installs registry row `row` (never a native mod: those
    /// are turned on without a download).
    pub(super) fn install(&mut self, row: usize) -> bool {
        if self.pending.is_some() {
            return false;
        }
        let Some(entries) = self.entries.clone() else {
            return false;
        };
        let Some(entry) = entries.get(row).cloned() else {
            return false;
        };
        let Some(dir) = entry.kind.dir().map(|d| self.home.join(d)) else {
            return false;
        };
        let (tx, rx) = mpsc::channel();
        self.pending = Some(rx);
        std::thread::spawn(move || {
            let result = (|| {
                let file = entry.file.as_ref().ok_or_else(|| {
                    entry
                        .unavailable
                        .clone()
                        .unwrap_or_else(|| "No download".into())
                })?;
                let bytes = fetch(&file.url, file.size as usize, false)?;
                let restart = save_verified(&dir, &file.name, &bytes, &file.sha256, entry.kind)?;
                Ok(Saved {
                    row,
                    id: entry.id.clone(),
                    title: format!("{} {}", entry.name, entry.version),
                    kind: entry.kind,
                    restart,
                })
            })();
            let _ = tx.send(JobResult::Saved(result));
        });
        true
    }
    /// What a row's button does, with the installed files and switched-on
    /// ids of `home` taken into account.
    fn action(&self, entry: &Entry, list: &ModList) -> CatalogAction {
        match entry.kind {
            Kind::Native => {
                if !self.natives.contains(&entry.id) {
                    CatalogAction::Unavailable("Not in this build".into())
                } else if list.enabled.contains(&entry.id) {
                    CatalogAction::Installed
                } else {
                    CatalogAction::Enable
                }
            }
            _ => {
                let Some(file) = &entry.file else {
                    return CatalogAction::Unavailable("Unavailable".into());
                };
                let present = entry
                    .kind
                    .dir()
                    .is_some_and(|d| self.home.join(d).join(&file.name).is_file());
                if !present {
                    CatalogAction::Install
                } else if entry.kind == Kind::Hmod && !list.enabled.contains(&entry.id) {
                    CatalogAction::Enable
                } else {
                    CatalogAction::Installed
                }
            }
        }
    }
    pub(super) fn poll(&mut self, ui: &mut OptionsUi) -> Option<Done> {
        let rx = self.pending.as_ref()?;
        let result = match rx.try_recv() {
            Ok(r) => r,
            Err(mpsc::TryRecvError::Empty) => return None,
            Err(mpsc::TryRecvError::Disconnected) => {
                self.pending = None;
                ui.catalog_busy = false;
                ui.catalog_status = "Background task failed; retry".into();
                return None;
            }
        };
        self.pending = None;
        ui.catalog_busy = false;
        match result {
            JobResult::Index(Ok(entries)) => {
                let list = ModList::load(&self.home);
                ui.mod_catalog = entries
                    .iter()
                    .map(|entry| CatalogItem {
                        id: entry.id.clone(),
                        title: entry.name.clone(),
                        version: entry.version.clone(),
                        summary: entry.summary.clone(),
                        action: self.action(entry, &list),
                    })
                    .collect();
                ui.catalog_status =
                    format!("{} entries - CS Engine registry", ui.mod_catalog.len());
                self.entries = Some(Arc::new(entries));
            }
            JobResult::Index(Err(e)) | JobResult::Saved(Err(e)) => {
                ui.catalog_status = format!("Error: {e}")
            }
            JobResult::Saved(Ok(saved)) => match saved.kind {
                Kind::Hmod => {
                    ui.catalog_status = if saved.restart {
                        format!(
                            "Installed {}. Restart CS Engine to load its content.",
                            saved.title
                        )
                    } else {
                        format!("Installed {}.", saved.title)
                    };
                    return Some(Done::Enable(saved.id));
                }
                Kind::ResourcePack | Kind::Shader => {
                    if let Some(row) = ui.mod_catalog.get_mut(saved.row) {
                        row.action = CatalogAction::Installed;
                    }
                    let screen = if saved.kind == Kind::Shader {
                        "Shader Packs"
                    } else {
                        "Resource Packs"
                    };
                    ui.catalog_status = format!("Saved {} - turn it on in {screen}.", saved.title);
                }
                Kind::Native => {}
            },
        }
        None
    }
}

/// Turns `id` on in `horizon-mods.txt` and marks its catalog row installed.
/// Shared by both options screens (in game and title).
pub(super) fn enable(ui: &mut OptionsUi, list: &mut ModList, home: &Path, id: &str) {
    list.disabled.remove(id);
    list.enabled.insert(id.to_owned());
    list.save(home);
    if !ModList::load(home).enabled.contains(id) {
        ui.catalog_status = "Installed, but could not save enabled state".into();
        return;
    }
    if let Some(row) = ui.mod_catalog.iter_mut().find(|r| r.id == id) {
        row.action = CatalogAction::Installed;
    }
}

impl Game<'_> {
    /// The home folder `horizon-mods/` sits in (beside `options.txt`).
    pub(super) fn mods_home() -> PathBuf {
        Self::options_path()
            .parent()
            .unwrap_or(Path::new("."))
            .to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use horizon_client::mod_list;

    #[test]
    fn url_restrictions() {
        for value in [
            "http://github.com/a",
            "https://localhost/",
            "https://github.com.evil.test/",
            "https://user@github.com/",
            "https://github.com:444/",
            "https://horizon-rust.github.io.evil.test/",
        ] {
            assert!(!allowed(&url::Url::parse(value).unwrap(), false));
        }
        assert!(allowed(
            &url::Url::parse("https://github.com/a").unwrap(),
            false
        ));
        assert!(!allowed(
            &url::Url::parse("https://github.com/a").unwrap(),
            true
        ));
        assert!(allowed(
            &url::Url::parse("https://horizon-rust.github.io/horizon-mods/index.json").unwrap(),
            true
        ));
        assert!(!allowed(
            &url::Url::parse("https://sunrise-org.github.io/a").unwrap(),
            true
        ));
    }

    const MANIFEST: &str = "id = \"demo\"\nname = \"Demo\"\nversion = \"1\"\napi = \"0.1\"\ncapabilities = [\"game-read\", \"hud\"]\n";
    const CONTENT_MANIFEST: &str = "id = \"demo\"\nname = \"Demo\"\nversion = \"1\"\napi = \"0.2\"\ncapabilities = [\"registries\"]\n";

    fn scratch(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "cs-catalog-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn installs_only_verified_readable_packages() {
        let dir = scratch("verify");
        let hmod = horizon_mods::Package::write(MANIFEST, b"\0asm\x01\0\0\0").unwrap();
        let sha = horizon_mods::index::sha256(&hmod);
        // Wrong hash: refused, nothing installed, no staged file left.
        assert!(save_verified(&dir, "demo.hmod", &hmod, &"0".repeat(64), Kind::Hmod).is_err());
        assert!(!dir.join("demo.hmod").exists());
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
        // Right hash, readable package: installed, no restart for a code mod.
        assert_eq!(
            save_verified(&dir, "demo.hmod", &hmod, &sha, Kind::Hmod),
            Ok(false)
        );
        assert_eq!(std::fs::read(&dir.join("demo.hmod")).unwrap(), hmod);
        // An update replaces the file.
        let updated = horizon_mods::Package::write(
            &MANIFEST.replace("version = \"1\"", "version = \"2\""),
            b"\0asm\x01\0\0\0",
        )
        .unwrap();
        let sha2 = horizon_mods::index::sha256(&updated);
        assert_eq!(
            save_verified(&dir, "demo.hmod", &updated, &sha2, Kind::Hmod),
            Ok(false)
        );
        assert_eq!(std::fs::read(&dir.join("demo.hmod")).unwrap(), updated);
        // A content mod installs and asks for a restart.
        let content = horizon_mods::Package::write_files(
            CONTENT_MANIFEST,
            None,
            &[(
                "data/demo/horizon/item/gem.json",
                br#"{"template": "minecraft:diamond"}"#,
            )],
        )
        .unwrap();
        let sha3 = horizon_mods::index::sha256(&content);
        assert_eq!(
            save_verified(&dir, "content.hmod", &content, &sha3, Kind::Hmod),
            Ok(true)
        );
        // Right hash, broken package: refused, nothing installed.
        let junk = b"not a zip at all";
        let sha4 = horizon_mods::index::sha256(junk);
        assert!(save_verified(&dir, "junk.hmod", junk, &sha4, Kind::Hmod).is_err());
        assert!(!dir.join("junk.hmod").exists());
        // A pack (no loader check) installs by hash alone.
        assert_eq!(
            save_verified(&dir, "pack.zip", junk, &sha4, Kind::ResourcePack),
            Ok(false)
        );
        assert_eq!(std::fs::read(&dir.join("pack.zip")).unwrap(), junk);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn rows_follow_the_folder_and_the_built_list() {
        let home = scratch("rows");
        let entry = |id: &str, kind: Kind, name: &str| Entry {
            id: id.into(),
            name: id.into(),
            summary: String::new(),
            authors: String::new(),
            version: "1".into(),
            kind,
            file: if kind == Kind::Native {
                None
            } else {
                Some(cs_registry::FileRef {
                    name: name.into(),
                    url: "https://github.com/a/b".into(),
                    sha256: "a".repeat(64),
                    size: 1,
                })
            },
            unavailable: None,
        };
        let mut catalog = Catalog {
            home: home.clone(),
            natives: vec!["zoom".into()],
            ..Default::default()
        };
        let entries = vec![
            entry("zoom", Kind::Native, ""),
            entry("other_native", Kind::Native, ""),
            entry("demo", Kind::Hmod, "demo.hmod"),
            entry("pack", Kind::ResourcePack, "pack.zip"),
        ];
        let list = ModList::default();
        assert_eq!(catalog.action(&entries[0], &list), CatalogAction::Enable);
        assert_eq!(
            catalog.action(&entries[1], &list),
            CatalogAction::Unavailable("Not in this build".into())
        );
        assert_eq!(catalog.action(&entries[2], &list), CatalogAction::Install);
        std::fs::create_dir_all(home.join(mod_list::DIR)).unwrap();
        std::fs::write(home.join(mod_list::DIR).join("demo.hmod"), b"x").unwrap();
        // Present but off: turn on, no download.
        assert_eq!(catalog.action(&entries[2], &list), CatalogAction::Enable);
        let mut on = ModList::default();
        on.enabled.insert("demo".into());
        on.enabled.insert("zoom".into());
        assert_eq!(catalog.action(&entries[2], &on), CatalogAction::Installed);
        assert_eq!(catalog.action(&entries[0], &on), CatalogAction::Installed);
        assert_eq!(catalog.action(&entries[3], &list), CatalogAction::Install);
        std::fs::remove_dir_all(&home).unwrap();
    }

    #[test]
    fn live_registry_parses() {
        if std::env::var_os("CS_CATALOG_LIVE_TEST").is_none() {
            return;
        }
        let bytes = fetch(cs_registry::INDEX_URL, cs_registry::MAX_INDEX_BYTES, true).unwrap();
        let entries = cs_registry::parse(&String::from_utf8(bytes).unwrap()).unwrap();
        assert!(entries.len() > 50);
        assert!(
            entries
                .iter()
                .any(|e| e.id == "arsenal" && e.file.is_some())
        );
    }
}
