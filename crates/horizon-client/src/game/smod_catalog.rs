//! Signed Sunrise catalog. Native packages remain source-only. One exact,
//! independently tested data-only release can be adapted to CS content.
use std::{io::{Read, Write}, path::PathBuf, sync::{mpsc, Arc}, time::Duration};
use horizon_mods::{sunrise_registry::{self, Index}, smod_inspect::MAX_ARCHIVE_BYTES};
use horizon_client::options_ui::SmodCatalogItem;

#[derive(Default)]
pub(super) struct Catalog {
    index: Option<Arc<Index>>,
    choices: Vec<(usize, usize)>,
    pending: Option<mpsc::Receiver<JobResult>>,
}
enum JobResult {
    Index(Result<Index, String>),
    Saved(Result<Saved, String>),
}
enum Saved { Source, Recipes }


// Restrict each hop, not just the initial URL. Disable automatic redirects so a
// compromised mirror cannot be used to request local/private network endpoints.
fn allowed(url: &url::Url, registry: bool) -> bool {
    url.scheme() == "https" && url.username().is_empty() && url.password().is_none()
        && url.port().is_none() && match url.host_str() {
            Some("sunrise-org.github.io") => registry,
            Some("github.com" | "release-assets.githubusercontent.com" | "objects.githubusercontent.com") => !registry,
            _ => false,
        }
}
fn fetch(input: &str, limit: usize, registry: bool) -> Result<Vec<u8>, String> {
    let agent = ureq::AgentBuilder::new().redirects(0)
        .timeout_connect(Duration::from_secs(10)).timeout_read(Duration::from_secs(30))
        .timeout(Duration::from_secs(90)).build();
    let mut url = url::Url::parse(input).map_err(|_| "Invalid URL".to_owned())?;
    for _ in 0..5 {
        if !allowed(&url, registry) { return Err("Untrusted download host".into()); }
        let response = match agent.get(url.as_str()).call() {
            Ok(r) => r,
            Err(ureq::Error::Status(_, r)) => r,
            Err(e) => return Err(format!("Network error: {e}")),
        };
        if (300..400).contains(&response.status()) {
            let location = response.header("Location").ok_or("Missing redirect location")?;
            url = url.join(location).map_err(|_| "Invalid redirect")?;
            continue;
        }
        if response.status() != 200 { return Err(format!("HTTP {}", response.status())); }
        if response.header("Content-Length").and_then(|s| s.parse::<u64>().ok()).is_some_and(|n| n > limit as u64) {
            return Err("Download exceeds size limit".into());
        }
        let mut bytes = Vec::new();
        response.into_reader().take((limit as u64) + 1).read_to_end(&mut bytes)
            .map_err(|e| format!("Download failed: {e}"))?;
        if bytes.len() > limit { return Err("Download exceeds size limit".into()); }
        return Ok(bytes);
    }
    Err("Too many redirects".into())
}
impl Catalog {
    pub(super) fn refresh(&mut self) -> bool {
        if self.pending.is_some() { return false; }
        let (tx, rx) = mpsc::channel(); self.pending = Some(rx);
        std::thread::spawn(move || {
            let result = fetch(sunrise_registry::INDEX_URL, sunrise_registry::MAX_INDEX_BYTES, true)
                .and_then(|bytes| sunrise_registry::parse_signed(&bytes));
            let _ = tx.send(JobResult::Index(result));
        });
        true
    }
    pub(super) fn download(&mut self, i: usize, dir: PathBuf, mods_dir: PathBuf) -> bool {
        if self.pending.is_some() { return false; }
        let Some(index) = self.index.clone() else { return false; };
        let Some(&(p,r)) = self.choices.get(i) else { return false; };
        let (tx, rx) = mpsc::channel(); self.pending = Some(rx);
        std::thread::spawn(move || {
            let result = (|| {
                let project = &index.projects[p]; let release = &project.releases[r];
                let file = &release.file;
                if file.size == 0 || file.size > MAX_ARCHIVE_BYTES as u64 || file.sha256.len() != 64
                    || !file.sha256.bytes().all(|b| b.is_ascii_hexdigit()) { return Err("Invalid package size or hash".into()); }
                let bytes = fetch(&file.url, file.size as usize, false)?;
                index.inspect_smod(&project.id, &release.version, &bytes)?;
                let adapted = horizon_mods::sunrise_content::candidate(
                    &project.id, project.mod_id.as_deref(), &project.kind, &release.version, &file.sha256);
                let (folder, filename, content, outcome) = if adapted {
                    if horizon_mods::find(&mods_dir).iter().any(|path| horizon_mods::Package::read(path)
                        .is_ok_and(|package| package.manifest.id == horizon_mods::sunrise_content::MOD_ID)) {
                        return Err("A jrftl mod is already installed; remove it before installing".into());
                    }
                    (mods_dir, "sunrise-jrftl-0.1.1.hmod".to_owned(),
                        horizon_mods::sunrise_content::adapt(&index, &bytes)?, Saved::Recipes)
                } else {
                    (dir, format!("{}.smod", file.sha256.to_ascii_lowercase()), bytes, Saved::Source)
                };
                std::fs::create_dir_all(&folder).map_err(|e| format!("Cannot create folder: {e}"))?;
                // Stage beside the destination and use a no-replace hard link:
                // a crash cannot leave a partial file for the mod loader to see.
                let path = folder.join(filename);
                let nonce = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)
                    .map_err(|e| e.to_string())?.as_nanos();
                let temp = folder.join(format!(".cs-download-{}-{nonce}.tmp", std::process::id()));
                let mut output = std::fs::OpenOptions::new().write(true).create_new(true).open(&temp)
                    .map_err(|e| format!("Cannot stage package: {e}"))?;
                let result = output.write_all(&content).and_then(|_| output.sync_all());
                drop(output);
                if let Err(e) = result { let _ = std::fs::remove_file(&temp); return Err(format!("Cannot save package: {e}")); }
                let result = std::fs::hard_link(&temp, &path);
                let _ = std::fs::remove_file(&temp);
                result.map_err(|e| format!("Cannot install or save (already exists?): {e}"))?;
                Ok(outcome)
            })();
            let _ = tx.send(JobResult::Saved(result));
        });
        true
    }
    pub(super) fn poll(&mut self, ui: &mut horizon_client::options_ui::OptionsUi) -> Option<&'static str> {
        let Some(rx) = &self.pending else { return None; };
        let result = match rx.try_recv() {
            Ok(r) => r,
            Err(mpsc::TryRecvError::Empty) => return None,
            Err(mpsc::TryRecvError::Disconnected) => {
                self.pending = None; ui.smod_busy = false; ui.smod_status = "Background task failed; retry".into(); return None;
            }
        };
        self.pending = None; ui.smod_busy = false;
        match result {
            JobResult::Index(Ok(index)) => {
                self.choices.clear(); ui.smod_catalog.clear();
                for (p, project) in index.projects.iter().enumerate() {
                    // The registry lists versions separately. Do not silently select an
                    // old first release or claim any version works with CS.
                    for (r, release) in project.releases.iter().enumerate().rev() {
                        if self.choices.len() >= 5000 { break; }
                        self.choices.push((p, r));
                        ui.smod_catalog.push(SmodCatalogItem { title: project.name.clone(), version: release.version.clone(), summary: project.summary.clone(), recipe_adapter: horizon_mods::sunrise_content::candidate(&project.id, project.mod_id.as_deref(), &project.kind, &release.version, &release.file.sha256) });
                    }
                }
                ui.smod_status = format!("{} signed releases", self.choices.len());
                self.index = Some(Arc::new(index));
            }
            JobResult::Index(Err(e)) | JobResult::Saved(Err(e)) => ui.smod_status = format!("Error: {e}"),
            JobResult::Saved(Ok(Saved::Source)) => ui.smod_status = "Saved in sunrise-downloads; cannot run in CS".into(),
            JobResult::Saved(Ok(Saved::Recipes)) => {
                ui.smod_status = "Recipes installed: restart CS Engine to activate".into();
                return Some(horizon_mods::sunrise_content::MOD_ID);
            }
        }
        None
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn live_signed_clumps_download() {
        if std::env::var_os("CS_CATALOG_LIVE_TEST").is_none() { return; }
        let bytes = fetch(sunrise_registry::INDEX_URL, sunrise_registry::MAX_INDEX_BYTES, true).unwrap();
        let index = sunrise_registry::parse_signed(&bytes).unwrap();
        let project = index.projects.iter().find(|p| p.id == "j32vhiOj").expect("Clumps project");
        let release = project.releases.iter().find(|r| r.version == "0.5.1").expect("Clumps 0.5.1");
        assert_eq!(release.file.sha256, "77a7f8cd49384953d4e2a99f82438c5d903d0617bfb8f19bc35d0754fcee8243");
        let bytes = fetch(&release.file.url, release.file.size as usize, false).unwrap();
        let inspected = index.inspect_smod(&project.id, &release.version, &bytes).unwrap();
        assert!(inspected.native.is_some());
        assert!(!sunrise_registry::cs_installable(project, release));
        let p = index.projects.iter().position(|p| p.id == "j32vhiOj").unwrap();
        let r = index.projects[p].releases.iter().position(|r| r.version == "0.5.1").unwrap();
        let mut catalog = Catalog { index: Some(Arc::new(index)), choices: vec![(p, r)], pending: None };
        let mut ui = horizon_client::options_ui::OptionsUi::default();
        let dir = std::env::temp_dir().join(format!("cs-catalog-live-{}-{}", std::process::id(),
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
        assert!(catalog.download(0, dir.clone(), dir.join("mods")));
        let deadline = std::time::Instant::now() + Duration::from_secs(120);
        while catalog.pending.is_some() && std::time::Instant::now() < deadline {
            catalog.poll(&mut ui);
            std::thread::sleep(Duration::from_millis(100));
        }
        assert!(catalog.pending.is_none(), "download timed out");
        assert!(ui.smod_status.contains("cannot run"), "{}", ui.smod_status);
        let saved = dir.join("77a7f8cd49384953d4e2a99f82438c5d903d0617bfb8f19bc35d0754fcee8243.smod");
        assert_eq!(std::fs::read(saved).unwrap(), bytes);
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// End-to-end *content-only* probe, using real signed package bytes and
    /// the game's resource overlay and cooking recipe loader. No native code.
    #[test]
    fn sunrise_recipe_content_in_real_cs_loader() {
        let Some(root) = std::env::var_os("CS_MOD_TEST_RESOURCES") else { return; };
        let root = std::path::PathBuf::from(root);
        let signed = fetch(sunrise_registry::INDEX_URL, sunrise_registry::MAX_INDEX_BYTES, true).unwrap();
        let index = sunrise_registry::parse_signed(&signed).unwrap();
        let project = index.projects.iter().find(|p| p.id == horizon_mods::sunrise_content::PROJECT).unwrap();
        let release = project.releases.iter().find(|r| r.version == horizon_mods::sunrise_content::VERSION).unwrap();
        let package = fetch(&release.file.url, release.file.size as usize, false).unwrap();
        let hmod = horizon_mods::sunrise_content::adapt(&index, &package).unwrap();
        let mut bad = package.clone(); bad[0] ^= 1;
        assert!(horizon_mods::sunrise_content::adapt(&index, &bad).is_err());
        let scratch = std::env::temp_dir().join(format!("cs-sunrise-content-{}-{}", std::process::id(),
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
        std::fs::create_dir_all(&scratch).unwrap();
        let p = index.projects.iter().position(|p| p.id == horizon_mods::sunrise_content::PROJECT).unwrap();
        let r = index.projects[p].releases.iter().position(|r| r.version == horizon_mods::sunrise_content::VERSION).unwrap();
        let mut catalog = Catalog { index: Some(Arc::new(index)), choices: vec![(p, r)], pending: None };
        let mut ui = horizon_client::options_ui::OptionsUi::default();
        let mods_dir = scratch.join("horizon-mods");
        assert!(catalog.download(0, scratch.join("sunrise-downloads"), mods_dir.clone()));
        let deadline = std::time::Instant::now() + Duration::from_secs(120);
        let mut installed = None;
        while catalog.pending.is_some() && std::time::Instant::now() < deadline {
            installed = catalog.poll(&mut ui).or(installed);
            std::thread::sleep(Duration::from_millis(100));
        }
        assert_eq!(installed, Some("jrftl"), "{}", ui.smod_status);
        let path = mods_dir.join("sunrise-jrftl-0.1.1.hmod");
        assert_eq!(std::fs::read(&path).unwrap(), hmod);
        let parsed = horizon_mods::Package::read(&path).unwrap();
        let content = horizon_mods::Content::read(&path, &parsed.manifest).unwrap();
        let mods = [horizon_client::mod_content::ContentMod { id: parsed.manifest.id.clone(), content }];
        let out = horizon_client::mod_content::resource_root(&root, &mods, &scratch.join("cache")).unwrap();
        let overlay = horizon_world::loot::PackOverlay::NONE;
        let items = horizon_client::items::Items::catalog(&out, &overlay).unwrap();
        let recipes = horizon_client::crafting::Recipes::load(&out, &items, &overlay).unwrap();
        let input = horizon_client::items::ItemStack::new("minecraft:rotten_flesh", 1);
        use horizon_client::furnace::FurnaceCooking;
        let providers = horizon_client::providers::Providers::load(&out);
        for (kind, machine) in [
            ("minecraft:smelting", horizon_client::containers::FurnaceKind::Furnace),
            ("minecraft:smoking", horizon_client::containers::FurnaceKind::Smoker),
        ] {
            let cooked = recipes.cook(kind, &input).expect("real Sunrise recipe loaded");
            assert_eq!(&*cooked.result.item, "minecraft:leather");
            assert_eq!(cooked.time, 200);
            let mut furnace = horizon_client::containers::Furnace {
                kind: machine, items: [Some(input.clone()), None, None], lit_remaining: 300,
                lit_total: 300, cooking_timer: 0, cooking_total: 200, speed: 1.0,
                recipes_used: Default::default(),
            };
            for _ in 0..200 { furnace.tick(&recipes, &items, &providers); }
            let made = furnace.items[2].as_ref().expect("furnace produced an item");
            assert_eq!(&*made.item, "minecraft:leather");
            assert!(furnace.items[0].is_none());
        }
        std::fs::remove_dir_all(scratch).unwrap();
    }

    #[test]
    fn url_restrictions() {
        for value in ["http://github.com/a", "https://localhost/", "https://github.com.evil.test/", "https://user@github.com/", "https://github.com:444/"] {
            assert!(!allowed(&url::Url::parse(value).unwrap(), false));
        }
        assert!(allowed(&url::Url::parse("https://github.com/a").unwrap(), false));
        assert!(!allowed(&url::Url::parse("https://github.com/a").unwrap(), true));
    }
}
