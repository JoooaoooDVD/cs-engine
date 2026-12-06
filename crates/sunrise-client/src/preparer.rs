//! The game files prepared on the device, where no computer does it (Android): once the sign-in
//! has fetched the official files (accounts.rs), the Java runtime (starling_account::java) and
//! the preparer's kit the app carries (`assets/prepare-kit.zip`, build_apk.py), then
//! sunrise-prepare over those files with the app's Java launchers. What it makes becomes the
//! game's resources folder; the runtime goes once it is done.
#[path = "preparer_install.rs"]
mod install;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::Instant;

/// Where the preparing is.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum Stage {
    #[default]
    Idle,
    /// Fetching the Java runtime: bytes so far, and in all.
    Java(u64, u64, Instant),
    /// Unpacking it.
    Unpacking,
    /// sunrise-prepare at work: its last line.
    Preparing(String),
    /// The resources are in place.
    Done,
    Failed(String),
}

fn shared() -> MutexGuard<'static, Stage> {
    static STAGE: OnceLock<Mutex<Stage>> = OnceLock::new();
    STAGE
        .get_or_init(Mutex::default)
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
}

/// Starling (#474): resources an older preparer made lack tables this game reads, and the game
/// stopped halfway through its load ("fluid_state_definitions Missing: re-run sunrise-prepare")
/// with no way back. Their manifest goes aside here, before the load: the load then stops as on a
/// first start, where Android's setup prepares the resources again. True when it went aside.
pub fn set_aside_stale(resources: &Path) -> bool {
    let manifest = resources.join("sunrise-resources.json");
    if !manifest.is_file() {
        return false;
    }
    let made_by = std::fs::read(resources.join(sunrise_prepare::STAMP))
        .ok()
        .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok())
        .and_then(|stamp| stamp["output_version"].as_i64());
    if made_by == Some(i64::from(sunrise_prepare::OUTPUT_VERSION)) {
        return false;
    }
    log::warn!(
        "Sunrise: the resources were prepared by output version {}, this game reads {}: preparing them again",
        made_by.map_or("unknown".into(), |v| v.to_string()),
        sunrise_prepare::OUTPUT_VERSION
    );
    std::fs::rename(&manifest, resources.join("sunrise-resources.json.stale")).is_ok()
}

/// Where the preparing is now.
pub fn stage() -> Stage {
    shared().clone()
}

/// Back to idle once what it made was taken (the game loads it).
pub fn clear() {
    let mut stage = shared();
    if *stage == Stage::Done {
        *stage = Stage::Idle;
    }
}

/// Whether it is under way.
pub fn running() -> bool {
    matches!(
        stage(),
        Stage::Java(..) | Stage::Unpacking | Stage::Preparing(_)
    )
}

/// The runtime, the kit and sunrise-prepare's work files: the app's own folder.
fn home() -> PathBuf {
    crate::logging::private_home().join("preparer")
}

/// Prepare the fetched files into `resources` (the folder the game reads), on a thread of its
/// own; `stage` follows it.
pub fn start(resources: PathBuf) {
    let Some(runtime) = starling_account::java::android_runtime(std::env::consts::ARCH) else {
        *shared() = Stage::Failed("On 32-bit x86, import prepared resources as a .starling file. An Android x86 Java 25 runtime is not available.".into());
        return;
    };
    let started = Instant::now();
    {
        let mut stage = shared();
        if matches!(
            *stage,
            Stage::Java(..) | Stage::Unpacking | Stage::Preparing(_)
        ) {
            return;
        }
        *stage = Stage::Java(0, runtime.size, started);
    }
    let spawned = std::thread::Builder::new()
        .name("preparer".into())
        .spawn(move || {
            let result = run(&resources, started);
            *shared() = match result {
                Ok(()) => {
                    log::info!(
                        "Sunrise: the game files were prepared in {} s",
                        started.elapsed().as_secs()
                    );
                    Stage::Done
                }
                Err(e) => {
                    log::warn!("Sunrise: the game files were not prepared: {e}");
                    Stage::Failed(e)
                }
            };
        });
    if let Err(e) = spawned {
        *shared() = Stage::Failed(e.to_string());
    }
}

/// Start the CS launcher's resource preparation inside an initialized Android
/// activity process. The caller owns the activity lifecycle and progress UI.
/// The session is consumed once and ownership is checked against Mojang before
/// downloading; existing CS Engine files are never read or replaced.
#[cfg(target_os = "android")]
pub fn start_cs(session_file: PathBuf) -> Result<(), &'static str> {
    if !crate::platform::registered() { return Err("Starling platform is not initialized"); }
    // The setup process sets SUNRISE_PRIVATE to the validated Starling root,
    // so all preparation scratch files, runtime and kit stay under that root.
    let engine = crate::logging::private_home();
    let sessions = engine.join("sessions").canonicalize().map_err(|_| "Starling session directory is unavailable")?;
    let engine_canonical = engine.canonicalize().map_err(|_| "Starling home is unavailable")?;
    if sessions.parent() != Some(engine_canonical.as_path()) { return Err("Invalid Starling session directory"); }
    let session = session_file.canonicalize().map_err(|_| "Launcher session is unavailable")?;
    if session.parent() != Some(sessions.as_path()) || !session.is_file() { return Err("Invalid launcher session"); }
    let Some(runtime) = starling_account::java::android_runtime(std::env::consts::ARCH) else {
        return Err("No Android preparation runtime is available");
    };
    let started = Instant::now();
    {
        let mut stage = shared();
        if matches!(*stage, Stage::Java(..) | Stage::Unpacking | Stage::Preparing(_)) { return Err("Preparation is already running"); }
        *stage = Stage::Preparing("Verifying Minecraft ownership".into());
    }
    let spawned = std::thread::Builder::new().name("cs-starling-preparer".into()).spawn(move || {
        let result = (|| -> Result<(), String> {
            let account = crate::auth::AuthSession::load(&session)
                .map_err(|_| "Could not read the private launcher session".to_owned())?;
            if account.is_ely() { return Err("A Microsoft account owning Minecraft is required".into()); }
            starling_account::verify_launcher_session(account.access_token(), &format!("{:032x}", account.uuid))?;
            drop(account);
            *shared() = Stage::Preparing("Downloading verified game files".into());
            let files_root = engine.join("downloads");
            let files = starling_account::files::download(
                &starling_account::files::Sources::live(),
                &starling_account::files::Pins::starling(),
                &files_root,
                starling_account::files::Wanted { server: true, libraries: true, assets: true },
                &|p| { *shared() = Stage::Preparing(format!("Game files: {} / {}", p.files, p.files_total)); },
                &|| false,
            )?;
            let server = files.server_jar.ok_or("Verified server data is missing")?;
            *shared() = Stage::Java(0, runtime.size, started);
            run_from_files(&engine.join("resources"), started, &files_root, &server)
        })();
        *shared() = match result {
            Ok(()) => Stage::Done,
            Err(e) => Stage::Failed(e),
        };
    });
    if spawned.is_err() {
        *shared() = Stage::Failed("Could not start preparation".into());
        return Err("Could not start preparation");
    }
    Ok(())
}

fn run(resources: &Path, started: Instant) -> Result<(), String> {
    let server_jar = crate::accounts::server_jar()
        .ok_or("The game files are not all there: download them again.")?;
    run_from_files(resources, started, &crate::accounts::files_root(), &server_jar)
}

/// Shared actual preparation after the official files have been verified.
fn run_from_files(resources: &Path, started: Instant, files_root: &Path, server_jar: &Path) -> Result<(), String> {
    let runtime = starling_account::java::android_runtime(std::env::consts::ARCH)
        .ok_or("No Java runtime is available for this architecture.")?;
    let library = crate::platform::library_dir().ok_or("Starling cannot find its own files.")?;
    let home = home();
    let kit = home.join("kit");
    unpack_kit(&kit)?;
    if !sunrise_prepare::exporters::available(&kit) {
        return Err("The app's exporter bundle is missing, outdated or damaged. Install the current APK again.".into());
    }
    let jre = home.join("jre25");
    starling_account::java::install(
        runtime,
        &jre,
        &|done, total| {
            *shared() = if done >= total {
                Stage::Unpacking
            } else {
                Stage::Java(done, total, started)
            };
        },
        &|| false,
    )?;
    let temp = home.join("tmp");
    std::fs::create_dir_all(&temp).map_err(|e| format!("{}: {e}", temp.display()))?;
    let env = |path: &Path| path.display().to_string();
    sunrise_prepare::java::supply(sunrise_prepare::java::Supplied {
        java: library.join("libstarling_java.so"),
        javac: library.join("libstarling_javac.so"),
        env: vec![
            ("STARLING_JAVA_HOME".into(), env(&jre)),
            // The runtime's libraries need one another by name (libnio.so libnet.so): Android's
            // linker finds them on this path only. Not lib/server, libjvm.so's (loaded by its
            // path): with that on it the launcher runs the runtime's bin/java again, which an
            // app may not.
            (
                "LD_LIBRARY_PATH".into(),
                format!("{}:{}", env(&jre.join("lib")), env(&library)),
            ),
            ("JAVA_HOME".into(), env(&jre)),
            ("TMPDIR".into(), env(&temp)),
            (
                "JAVA_TOOL_OPTIONS".into(),
                format!("-Djava.io.tmpdir={}", env(&temp)),
            ),
        ],
    });
    if let Some(limit) = sunrise_prepare::java::max_heap_mib() {
        log::info!("Sunrise: 32-bit preparation Java heap limit: {limit} MiB");
    }
    *shared() = Stage::Preparing("Starting Java".into());
    let made = sunrise_prepare::prepare(
        &sunrise_prepare::Options {
            root: kit.clone(),
            import: true,
            minecraft_dir: Some(files_root.to_path_buf()),
            server_jar: Some(server_jar.to_path_buf()),
            java_home: None,
            inputs: Default::default(),
            output: None,
        },
        &|line| {
            log::info!("Sunrise: preparing: {line}");
            *shared() = Stage::Preparing(line.to_owned());
        },
    )?;
    // The sounds: `prepare` leaves them out (the desktop launcher copies them after it,
    // backend.rs). Without them the game plays, silent.
    copy_sounds(&kit, files_root)?;
    let missing = sunrise_prepare::check(&kit, &made)?;
    if !missing.is_empty() {
        return Err(format!(
            "Prepared resources are incomplete: {}",
            missing.join("; ")
        ));
    }
    install::activate(&made, resources)?;
    // Bedrock's touch buttons, from Mojang too, so the first game already has them.
    crate::bedrock_touch::fetch_logged(resources);
    // Preparation replaces the resource directory. Fetch the original control
    // overlay afterwards so the first game, not just a restart, receives it.
    crate::android_control_assets::fetch(resources, |done, total| {
        *shared() = Stage::Preparing(format!("Control textures: {done}/{total}"));
    })
    .map_err(|e| format!("Control textures: {e}"))?;
    // Everything the game reads is in the resources now: the runtime and the work files go.
    for done in [&jre, &kit.join(".local"), &temp] {
        let _ = std::fs::remove_dir_all(done);
    }
    Ok(())
}

/// The fetched files' sounds into `kit`'s prepared folder (sunrise-prepare's `sounds`).
fn copy_sounds(kit: &Path, files_root: &Path) -> Result<(), String> {
    sunrise_prepare::sounds(kit, Some(files_root), &|line| {
        log::info!("Sunrise: preparing: {line}");
        *shared() = Stage::Preparing(line.to_owned());
    })
    .map(drop)
}

/// Starling before 0.1.6 prepared the game without its sounds: once the fetched files are
/// there, they are added to the prepared `resources`, before the game reads its sounds.
pub fn complete_sounds(resources: &Path) {
    if !crate::platform::registered()
        || !resources.is_dir()
        || resources.join("assets/minecraft/sounds.json").is_file()
        || crate::accounts::files() != crate::accounts::Files::Ready
    {
        return;
    }
    match add_sounds(resources) {
        Ok(()) => log::info!(
            "Sunrise: the game's sounds were added to {}",
            resources.display()
        ),
        Err(e) => log::warn!("Sunrise: the game's sounds were not added: {e}"),
    }
}

/// Once the game has loaded the prepared `resources`, the official files they were prepared
/// from go (accounts::drop_files), on a thread of their own: thousands of files to delete. Not
/// while the resources lack their sounds, which `complete_sounds` still takes from them.
pub fn drop_downloads(resources: &Path) {
    let root = crate::accounts::files_root();
    if !crate::platform::registered()
        || !resources.join("assets/minecraft/sounds.json").is_file()
        || !(root.exists() || root.with_file_name("minecraft.dropped").exists())
    {
        return;
    }
    if let Err(e) = std::thread::Builder::new()
        .name("drop-downloads".into())
        .spawn(crate::accounts::drop_files)
    {
        log::warn!("Sunrise: the fetched game files stay: {e}");
    }
}

/// sunrise-prepare copies into the kit's prepared folder: a link to `resources` stands in for
/// it while it does.
#[cfg(unix)]
fn add_sounds(resources: &Path) -> Result<(), String> {
    let kit = home().join("kit");
    unpack_kit(&kit)?;
    let version = sunrise_prepare::artifacts::Lock::read(&kit)?.version;
    let target = kit.join(".local/sunrise-client").join(&version);
    // A link left by a stop midway, or the work of a preparation cut short.
    let _ = std::fs::remove_file(&target);
    let _ = std::fs::remove_dir_all(&target);
    if let Some(parent) = target.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    }
    std::os::unix::fs::symlink(resources, &target)
        .map_err(|e| format!("{}: {e}", target.display()))?;
    let copied = sunrise_prepare::sounds(&kit, Some(&crate::accounts::files_root()), &|line| {
        log::info!("Sunrise: adding the sounds: {line}")
    });
    let _ = std::fs::remove_file(&target);
    copied.map(drop)
}

#[cfg(not(unix))]
fn add_sounds(_: &Path) -> Result<(), String> {
    Err("only a phone's setup prepares on the device".into())
}

/// The low-budget skin the setup draws the game's menus with while their own resources are not
/// there (packaging/lowbudget, the APK's `assets/lowbudget.zip`): a resource folder, unpacked
/// into the app's own folder once for each skin the app carries.
pub fn skin() -> Option<PathBuf> {
    let bytes = crate::platform::asset("lowbudget.zip")?;
    let stamp = format!("{}-{:08x}", bytes.len(), crc32(&bytes));
    let dir = home().join("lowbudget");
    let marker = dir.join(".starling-skin");
    if std::fs::read_to_string(&marker).ok().as_deref() == Some(&stamp) {
        return Some(dir);
    }
    let _ = std::fs::remove_dir_all(&dir);
    match unpack(&bytes, &dir)
        .and_then(|()| std::fs::write(&marker, &stamp).map_err(|e| e.to_string()))
    {
        Ok(()) => Some(dir),
        Err(e) => {
            log::warn!("Sunrise: the setup's skin did not unpack: {e}");
            None
        }
    }
}

/// Starling Visuals, the shader pack the app carries (packaging/shaderpacks/starling-visuals, the
/// APK's `assets/StarlingVisuals.zip`), put in `shaderpacks/` of the game folder: again only when
/// the app carries another one than it put there last, so a pack the player deleted stays deleted
/// until an update brings a new one. Each folder keeps its own mark: a profile (`profiles/
/// profile-N`) is a game folder of its own, and one mark for the app put the pack only in the
/// first folder that started.
pub fn put_shader_pack(game_folder: &Path) {
    let Some(bytes) = crate::platform::asset("StarlingVisuals.zip") else {
        return;
    };
    let stamp = format!("{}-{:08x}", bytes.len(), crc32(&bytes));
    let marker = game_folder.join(".starling-visuals");
    if std::fs::read_to_string(&marker).ok().as_deref() == Some(&stamp) {
        return;
    }
    let dir = game_folder.join("shaderpacks");
    match std::fs::create_dir_all(&dir)
        .and_then(|()| std::fs::write(dir.join("StarlingVisuals.zip"), &bytes))
        .and_then(|()| std::fs::write(&marker, &stamp))
    {
        Ok(()) => log::info!("Sunrise: Starling Visuals put in {}", dir.display()),
        Err(e) => log::warn!(
            "Sunrise: Starling Visuals could not be put in {}: {e}",
            dir.display()
        ),
    }
}

/// The std the wasm mods linked against, which earlier versions put in the app's own files: gone
/// with the wasm mods (Starling runs none since 2026-11-20).
pub fn remove_wasm_std() {
    let _ = std::fs::remove_file(crate::logging::private_home().join("sunrise-wasm-std.wasm"));
}

/// CRC-32 (IEEE), to tell one skin from the next.
fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = !0u32;
    for &b in bytes {
        crc ^= u32::from(b);
        for _ in 0..8 {
            crc = if crc & 1 != 0 {
                (crc >> 1) ^ 0xedb8_8320
            } else {
                crc >> 1
            };
        }
    }
    !crc
}

/// The kit the app carries, over `dir` (its sources replaced, sunrise-prepare's work kept).
fn unpack_kit(dir: &Path) -> Result<(), String> {
    let bytes = crate::platform::asset("prepare-kit.zip")
        .ok_or("Starling's preparer is missing from the app: install it again.")?;
    install::reset_kit_sources(dir)?;
    unpack(&bytes, dir)
}

/// A zip the app carries over `dir`, its entries kept inside it.
fn unpack(bytes: &[u8], dir: &Path) -> Result<(), String> {
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes)).map_err(|e| e.to_string())?;
    for i in 0..zip.len() {
        let mut entry = zip.by_index(i).map_err(|e| e.to_string())?;
        let Some(name) = entry.enclosed_name() else {
            return Err(format!(
                "The app's archive names {}",
                entry
                    .name()
                    .map_or_else(|e| e.to_string(), |n| n.into_owned())
            ));
        };
        let path = dir.join(name);
        if entry.is_dir() {
            continue;
        }
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
        }
        let mut file =
            std::fs::File::create(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        std::io::copy(&mut entry, &mut file).map_err(|e| format!("{}: {e}", path.display()))?;
    }
    Ok(())
}
