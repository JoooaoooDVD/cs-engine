//! The new-ABI wasm mod host (manifest `api = "0.2"`): a registry `mod.wasm`
//! is a position-independent core module linked against the shared std
//! member (`horizon-wasm-std.wasm`, shipped with the engine), talking to the
//! game over the Wire transport — `horizon_layout` / `horizon_in` /
//! `horizon_hook` exports, `horizon.host` plus one import per API call.
//!
//! This is the second runtime beside `crate::runtime` (the 0.1 component
//! model): `Package::read` picks by the module's marker bytes. The transport,
//! linking convention and call layouts follow Horizon (MIT) at SDK
//! `7ec3f5b46c2cd06bff377e8080bffef3e7edff19` (rust 1.99.1, api 0.2); the
//! per-call layout hash is not recomputed (it is generator-derived upstream),
//! so this host pins itself to the registry builds it was tested with and
//! names every call it does not implement instead of guessing.
//!
//! What runs here is deliberately a HUD host: the hooks and draw calls the
//! registry's client mods need. A call this host lacks is logged once and
//! answers nothing; if the mod needed a value from it, its own decode fails,
//! its panic arrives over `HOST_LOG` and the mod stops with that reason on
//! the Mods page — never a silent wrong answer.

mod cache;
pub mod link;
mod calls;
pub mod wire;

use link::{Group, Member};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use wasmtime::{Caller, Config, Engine, Func, Memory, Module, Store};
use wire::{Reader, Writer};

/// The one engine every guest shares. A failed build (out of memory, an
/// unsupported device) is remembered, not retried per mod.
static SHARED: OnceLock<Result<Engine, String>> = OnceLock::new();
/// The compiled std for the cache root in use, so mods after the first (and
/// runs after the first, with a disk cache) skip its compile.
static STD_CACHED: Mutex<Option<(Option<PathBuf>, Module)>> = Mutex::new(None);

fn shared() -> Result<Engine, String> {
    SHARED
        .get_or_init(|| {
            let mut config = Config::new();
            config.consume_fuel(true);
            // Winch, the baseline compiler: a phone pays seconds instead of
            // cranelift's minute per guest, and a HUD mod's frame is small
            // enough that the slower code never shows.
            config.strategy(wasmtime::Strategy::Winch);
            // Threads and shared memory are compiled out of this wasmtime
            // (the crate enables no `threads` feature), so a guest that wants
            // them is refused at compile — upstream's config refuses them too.
            Engine::new(&config).map_err(|e| format!("{e:#}"))
        })
        .clone()
}

/// The cache root for a load: `CS_WASM2_CACHE` wins (a private directory the
/// player or a test picked), else the profile folder beside the mods.
fn cache_root(parent: Option<&Path>) -> Option<PathBuf> {
    // CS_WASM2_CACHE wins; then beside the mods folder, then the process's
    // private temp root (Android sets TMPDIR inside the app's own cache), so
    // a profile on shared storage still gets a cache the second launch.
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Some(dir) = std::env::var_os("CS_WASM2_CACHE") {
        candidates.push(PathBuf::from(dir));
    } else {
        candidates.extend(parent.map(Path::to_path_buf));
        candidates.extend(std::env::var_os("TMPDIR").map(PathBuf::from));
    }
    let mut why = String::from("no private directory offered");
    for candidate in candidates {
        match cache::root(&candidate) {
            Ok(root) => return Some(root),
            Err(e) => why = e,
        }
    }
    static WARNED: OnceLock<()> = OnceLock::new();
    WARNED.get_or_init(|| {
        log::info!("wasm2: compiled-module cache off: {why}");
    });
    None
}

/// Compiles the std member and every guest's module ahead of the handshakes,
/// guests in parallel: a cold load pays one compile's wall time, not their
/// sum, and a warm one only reads the cache. Failures here are silent — the
/// start that follows reports them properly.
pub fn precompile(guests: &[&[u8]], cache_parent: Option<&Path>) {
    let Ok(engine) = shared() else { return };
    let root = cache_root(cache_parent);
    let _ = std_module(&engine, root.as_deref());
    std::thread::scope(|scope| {
        for wasm in guests {
            let engine = &engine;
            let root = root.as_deref();
            scope.spawn(move || {
                let _ = cache::module(engine, root, wasm);
            });
        }
    });
}

/// The std member, compiled once per root (in memory, or from the disk cache).
fn std_module(engine: &Engine, root: Option<&Path>) -> Result<Module, String> {
    let mut slot = STD_CACHED.lock().map_err(|_| "std cache poisoned")?;
    if let Some((held, module)) = slot.as_ref()
        && held.as_deref() == root
    {
        return Ok(module.clone());
    }
    let t = std::time::Instant::now();
    let module = cache::module(engine, root, STD_WASM).map_err(|e| format!("std member: {e}"))?;
    if std::env::var_os("CS_WASM2_TIMING").is_some() {
        eprintln!("wasm2: std ready in {:?} (cache: {root:?})", t.elapsed());
    }
    *slot = Some((root.map(Path::to_path_buf), module.clone()));
    Ok(module)
}

/// The shared std member, built by upstream's `cargo horizon-mod wasm-std`
/// on the pinned toolchain the registry mods are built with. See
/// `wasm-std/PROVENANCE.md` beside the bytes.
pub const STD_WASM: &[u8] = include_bytes!("../../wasm-std/horizon-wasm-std.wasm");

/// Fuel for one load (compile, relocations, constructors, the handshake).
const LOAD_FUEL: u64 = 8_000_000_000;
/// Fuel for one hook or transport call: a HUD pass measures in the tens of
/// thousands of instructions, so ten million is orders of magnitude of
/// headroom — while a runaway guest burns it in well under a frame instead
/// of freezing the game for seconds.
const CALL_FUEL: u64 = 10_000_000;

/// One thing a mod asked to draw this frame, in GUI pixels, colours
/// `0xAARRGGBB`. The game composites these over its HUD with its own font.
#[derive(Clone, Debug, PartialEq)]
pub enum DrawOp {
    Text {
        text: String,
        x: f32,
        y: f32,
        argb: u32,
        shadow: bool,
        scale: f32,
    },
    Fill {
        rect: [f32; 4],
        argb: u32,
    },
    Gradient {
        rect: [f32; 4],
        top: u32,
        bottom: u32,
    },
    /// Part `src` of sprite `name` (sprite pixels) stretched into `dst`
    /// (GUI pixels), tinted `0xAARRGGBB` when given.
    Sprite {
        name: String,
        src: [f32; 4],
        dst: [f32; 4],
        tint: Option<u32>,
    },
    PushClip([f32; 4]),
    PopClip,
    PushTranslation(f32, f32),
    Translate(f32, f32),
    PopTranslation,
}

/// The game (or a test) as one hook call sees it: where drawing goes, the
/// screen's size, the HUD font's metrics, and the game-state reads the mod's
/// `Backend`/`ClientHost` calls answer from (`read`, by call key).
pub trait Context2 {
    fn draw(&mut self, op: DrawOp);
    fn gui_size(&self) -> [f32; 2];
    fn text_width(&self, text: &str) -> f32;
    fn log(&mut self, line: &str) {
        log::info!("wasm mod: {line}");
    }
    /// A call this crate does not serve itself: the game answers its
    /// snapshot reads here, or `None` for "not implemented".
    fn read(&mut self, _key: &str, _input: &mut Reader<'_>, _reply: &mut Writer) -> Option<bool> {
        None
    }
    /// The pose's cumulative translation (`DrawContext::translation`): what
    /// the context has seen pushed since the hook started. Contexts that
    /// track their own ops answer honestly; zero suits a flat compositor.
    fn translation(&self) -> [f32; 2] {
        [0.0, 0.0]
    }
}

/// The translation a context has seen in its ops, for [`Context2::translation`].
#[derive(Default)]
pub struct PoseTrack {
    x: f32,
    y: f32,
    saved: Vec<(f32, f32)>,
}

impl PoseTrack {
    pub fn see(&mut self, op: &DrawOp) {
        match *op {
            DrawOp::PushTranslation(x, y) => {
                self.saved.push((self.x, self.y));
                self.x += x;
                self.y += y;
            }
            DrawOp::Translate(x, y) => {
                self.x += x;
                self.y += y;
            }
            DrawOp::PopTranslation => {
                if let Some((x, y)) = self.saved.pop() {
                    (self.x, self.y) = (x, y);
                }
            }
            _ => {}
        }
    }
    pub fn now(&self) -> [f32; 2] {
        [self.x, self.y]
    }
}

/// One package of the load's inventory, as `INIT` hands it to every mod.
#[derive(Clone, Debug, Default)]
pub struct PackageInfo2 {
    pub id: String,
    pub version: String,
    /// `false` for a content package.
    pub code: bool,
    /// 0 client, 1 both, 2 server.
    pub side: u32,
    pub namespaces: Vec<String>,
    pub name: String,
    pub description: String,
    pub authors: Vec<String>,
    pub license: String,
    pub homepage: Option<String>,
    pub issues: Option<String>,
    /// `None` content, `Some(false)` native code, `Some(true)` wasm code.
    pub wasm: Option<bool>,
}

impl PackageInfo2 {
    /// The inventory row for a manifest (`wasm`: `None` content,
    /// `Some(false)` native, `Some(true)` wasm).
    pub fn of(m: &crate::Manifest, wasm: Option<bool>) -> Self {
        Self {
            id: m.id.clone(),
            version: m.version.clone(),
            code: wasm.is_some(),
            side: match m.side {
                crate::Side::Client => 0,
                crate::Side::Both => 1,
                crate::Side::Server => 2,
            },
            namespaces: m.namespaces.clone(),
            name: m.name.clone(),
            description: m.description.clone(),
            authors: m.authors.clone(),
            license: m.license.clone(),
            homepage: m.homepage.clone(),
            issues: m.issues.clone(),
            wasm,
        }
    }
    fn put(&self, w: &mut Writer) {
        w.str(&self.id);
        w.str(&self.version);
        w.u32(u32::from(!self.code)); // PackageKind: Code=0, Content=1
        w.u32(self.side);
        w.list(self.namespaces.len());
        for ns in &self.namespaces {
            w.str(ns);
        }
        w.list(0); // dependencies: this host loads standalone groups only
        // PackageDetails
        w.str(&self.name);
        w.str(&self.description);
        w.list(self.authors.len());
        for a in &self.authors {
            w.str(a);
        }
        w.str(&self.license);
        w.opt_str(self.homepage.as_deref());
        w.opt_str(self.issues.as_deref());
        w.opt_str(None); // icon_path
        match self.wasm {
            None => w.u8(0),
            Some(wasm) => {
                w.u8(1);
                w.u32(u32::from(wasm)); // PackageRuntime: Native=0, Wasm=1
            }
        }
        w.list(0); // properties
    }
}

/// Why a guest call did not answer.
#[derive(Debug)]
pub enum Fault {
    /// The mod refused this one call; it keeps running (upstream semantics).
    Refused(String),
    /// The mod trapped or ran out of fuel; it is stopped.
    Stopped(String),
}

impl std::fmt::Display for Fault {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Refused(why) | Self::Stopped(why) => f.write_str(why),
        }
    }
}

/// What the transport closures share with the guest's wrapper.
struct State {
    id: String,
    /// The context lent for the call in progress.
    cx: Option<Box<dyn Context2>>,
    /// The group memory, bound right after linking, before constructors run.
    memory: Arc<Mutex<Option<Memory>>>,
    /// Replies longer than the guest's spare capacity, by call depth: the
    /// guest grows its buffer and collects with `host_reply`.
    retained: Vec<Vec<u8>>,
    depth: usize,
    /// The last `HOST_LOG` line (a panicking guest sends its text first).
    last_log: Option<String>,
    /// Calls this host does not implement, logged once each.
    unsupported: BTreeSet<String>,
    /// Objects the guest holds by id (this host creates few; releases drop).
    held: BTreeMap<u64, ()>,
}

/// Reads the guest's `ptr..ptr+len`, checked; `None` for a bad range.
fn read_guest(caller: &mut Caller<'_, State>, ptr: i32, len: i32) -> Option<Vec<u8>> {
    let memory = caller.data().memory.lock().ok()?.as_ref().copied()?;
    let (ptr, len) = (ptr as usize, len as usize);
    let data = memory.data(caller);
    data.get(ptr..ptr.checked_add(len)?)?.to_vec().into()
}

/// One running new-ABI mod: its group (std member + the mod) and the hooks
/// it subscribed to.
pub struct Guest2 {
    group: Group<State>,
    id: String,
    /// The layout hash the mod was built with (recorded, not enforced: the
    /// reference value is generator-derived upstream).
    pub layout: u64,
    /// Hook names from `Hooks::subscribed`, with priority and the
    /// receives-cancelled flag.
    pub subscribed: Vec<(String, i32, bool)>,
    /// The `Hooks::*` keys the mod's `CALLS` table says it exports.
    pub exports: BTreeSet<String>,
    /// `client_setup` fires once, on the guest's first tick.
    pub(crate) setup_done: bool,
    stopped: Option<String>,
}

impl Guest2 {
    /// An engine configured as upstream runs its guests: core modules only,
    /// fuel-bounded, no threads and no shared memory.
    pub fn engine() -> Result<Engine, String> {
        shared()
    }

    /// Links the mod against the shared std and runs the load handshake:
    /// layout (recorded), `CALLS`, `subscribed`, `INIT`, constructors after.
    /// One engine and one compiled std serve every guest; `cache_parent`
    /// (the profile folder) lets a private disk cache skip compiles on
    /// later runs — a guest's first compile costs about a minute on a phone.
    pub fn start(
        id: &str,
        wasm: &[u8],
        inventory: &[PackageInfo2],
        cache_parent: Option<&Path>,
    ) -> Result<Self, String> {
        let engine = shared()?;
        let timing = std::env::var_os("CS_WASM2_TIMING").is_some();
        let t0 = std::time::Instant::now();
        let root = cache_root(cache_parent);
        let std = std_module(&engine, root.as_deref())?;
        let module = cache::module(&engine, root.as_deref(), wasm)?;
        let memory_slot: Arc<Mutex<Option<Memory>>> = Arc::new(Mutex::new(None));
        let mut store = Store::new(
            &engine,
            State {
                id: id.to_owned(),
                cx: None,
                memory: memory_slot.clone(),
                retained: Vec::new(),
                depth: 0,
                last_log: None,
                unsupported: BTreeSet::new(),
                held: BTreeMap::new(),
            },
        );
        store.set_fuel(LOAD_FUEL).map_err(|e| format!("{e:#}"))?;
        let member_name = format!("lib{id}.so");
        let members = [
            Member {
                name: "libstd.so",
                module: STD_WASM,
                compiled: Some(std),
            },
            Member {
                name: &member_name,
                module: wasm,
                compiled: Some(module),
            },
        ];
        let mut group = Group::link_with(store, &members, |store, module, name| {
            if module != "horizon" {
                return None;
            }
            Some(match name {
                "host" => Func::wrap(
                    store,
                    |mut caller: Caller<'_, State>,
                     id: i32,
                     in_ptr: i32,
                     in_len: i32,
                     out_ptr: i32,
                     out_cap: i32| { control(&mut caller, id as u32, in_ptr, in_len, out_ptr, out_cap) },
                )
                .into(),
                "host_reply" => Func::wrap(
                    store,
                    |mut caller: Caller<'_, State>, out_ptr: i32| {
                        // `serve` restored the depth on its way out, so the
                        // guest's current 0-based call depth is `depth` —
                        // the same index its retained reply was kept under.
                        let depth = caller.data().depth;
                        let reply = caller
                            .data_mut()
                            .retained
                            .get(depth)
                            .cloned()
                            .unwrap_or_default();
                        write_guest(&mut caller, out_ptr, &reply);
                    },
                )
                .into(),
                key => {
                    let key = key.to_owned();
                    Func::wrap(
                        store,
                        move |mut caller: Caller<'_, State>,
                              in_ptr: i32,
                              in_len: i32,
                              out_ptr: i32,
                              out_cap: i32| {
                            serve(&mut caller, &key, in_ptr, in_len, out_ptr, out_cap)
                        },
                    )
                    .into()
                }
            })
        })
        .map_err(|e| e.to_string())?;
        if timing {
            eprintln!("wasm2 {id}: compile+link in {:?}", t0.elapsed());
        }
        *memory_slot.lock().map_err(|_| "memory slot poisoned")? = Some(group.memory);
        group.run_ctors().map_err(|e| e.to_string())?;
        if timing {
            eprintln!("wasm2 {id}: constructors in {:?}", t0.elapsed());
        }

        let mut guest = Self {
            group,
            id: id.to_owned(),
            layout: 0,
            subscribed: Vec::new(),
            exports: BTreeSet::new(),
            setup_done: false,
            stopped: None,
        };
        // The layout hash: recorded for reports, not enforced (see module doc).
        let member = format!("lib{id}.so");
        guest.layout = guest
            .group
            .instance(&member)
            .and_then(|i| {
                i.get_typed_func::<(), i64>(&mut guest.group.store, "horizon_layout")
                    .ok()
            })
            .and_then(|f| f.call(&mut guest.group.store, ()).ok())
            .unwrap_or(0) as u64;
        let answer = guest.invoke_raw(wire::CALLS, &[]).map_err(|e| e.to_string())?;
        let mut r = Reader::new(&answer);
        let count = r.list(13).map_err(|e| format!("CALLS: {e}"))?;
        for _ in 0..count {
            let key = r.str().map_err(|e| format!("CALLS: {e}"))?;
            let _hash = r.u64().map_err(|e| format!("CALLS: {e}"))?;
            let export = r.bool().map_err(|e| format!("CALLS: {e}"))?;
            if export {
                guest.exports.insert(key.to_owned());
            }
        }
        let answer = guest
            .invoke_raw(wire::hook_id("subscribed"), &[])
            .map_err(|e| e.to_string())?;
        let mut r = Reader::new(&answer);
        let count = r.list(10).map_err(|e| format!("subscribed: {e}"))?;
        for _ in 0..count {
            let name = r.str().map_err(|e| format!("subscribed: {e}"))?.to_owned();
            let priority = r.i32().map_err(|e| format!("subscribed: {e}"))?;
            let cancelled = r.bool().map_err(|e| format!("subscribed: {e}"))?;
            guest.subscribed.push((name, priority, cancelled));
        }
        let mut init = Writer::default();
        init.list(inventory.len());
        for package in inventory {
            package.put(&mut init);
        }
        guest
            .invoke_raw(wire::INIT, &init.0)
            .map_err(|e| e.to_string())?;
        if timing {
            eprintln!("wasm2 {id}: handshake done in {:?}", t0.elapsed());
        }
        Ok(guest)
    }

    /// Whether the mod subscribed to `hook`.
    pub fn wants(&self, hook: &str) -> bool {
        self.subscribed.iter().any(|(name, _, _)| name == hook)
    }

    /// Why the mod stopped, if it did.
    pub fn stopped(&self) -> Option<&str> {
        self.stopped.as_deref()
    }

    /// Runs one subscribed hook with the game lent as `cx`. Drawing and
    /// reads go to `cx` while the call runs; the reply comes back decoded no
    /// further than bytes (each hook's reply is small and checked by the
    /// caller).
    pub fn invoke(
        &mut self,
        hook: &str,
        input: &[u8],
        cx: Box<dyn Context2>,
    ) -> Result<Vec<u8>, Fault> {
        if let Some(why) = &self.stopped {
            return Err(Fault::Stopped(why.clone()));
        }
        self.group.store.data_mut().cx = Some(cx);
        let result = self.invoke_raw(wire::hook_id(hook), input);
        // The context comes back whatever happened, drawing already on it.
        self.group.store.data_mut().cx = None;
        match result {
            Ok(reply) => Ok(reply),
            Err(why) => {
                if let Some(fault) = why.strip_prefix("refused: ") {
                    Err(Fault::Refused(fault.to_owned()))
                } else {
                    let log = self.group.store.data().last_log.clone();
                    let reason = log.map_or(why.clone(), |log| format!("{log} ({why})"));
                    self.stopped = Some(reason.clone());
                    Err(Fault::Stopped(reason))
                }
            }
        }
    }

    /// `horizon_in(len)` → write the input → `horizon_hook(id)` → copy the
    /// reply out. `Err` is `refused: …` for a refusal (the mod lives), any
    /// other text for a trap or fuel-out (the mod stops).
    fn invoke_raw(&mut self, id: u32, input: &[u8]) -> Result<Vec<u8>, String> {
        let member = format!("lib{}.so", self.id);
        let instance = self
            .group
            .instance(&member)
            .ok_or_else(|| "the mod member is gone".to_owned())?;
        if self.group.store.get_fuel().unwrap_or(0) < CALL_FUEL {
            self.group
                .store
                .set_fuel(CALL_FUEL)
                .map_err(|e| format!("{e:#}"))?;
        }
        let memory = self.group.memory;
        let horizon_in = instance
            .get_typed_func::<i32, i32>(&mut self.group.store, "horizon_in")
            .map_err(|e| format!("horizon_in: {e:#}"))?;
        let ptr = horizon_in
            .call(&mut self.group.store, input.len() as i32)
            .map_err(|e| format!("horizon_in: {e:#}"))?;
        memory
            .write(&mut self.group.store, ptr as usize, input)
            .map_err(|e| format!("writing the call input: {e:#}"))?;
        let horizon_hook = instance
            .get_typed_func::<i32, i64>(&mut self.group.store, "horizon_hook")
            .map_err(|e| format!("horizon_hook: {e:#}"))?;
        let answer = horizon_hook
            .call(&mut self.group.store, id as i32)
            .map_err(|e| format!("horizon_hook: {e:#}"))? as u64;
        let (ptr, len) = ((answer >> 32) as usize, answer as u32);
        let data = memory.data(&self.group.store);
        if len == wire::REFUSED {
            let mut r = Reader::new(data.get(ptr..).ok_or("refusal outside memory")?);
            let why = r.str().map_err(|e| format!("refusal: {e}"))?;
            return Err(format!("refused: {why}"));
        }
        data.get(ptr..ptr.checked_add(len as usize).ok_or("reply length overflow")?)
            .ok_or_else(|| "reply outside memory".to_owned())
            .map(<[u8]>::to_vec)
    }
}

/// Writes to guest memory, refusing a bad range by trapping the call (the
/// guest gave the pointer; a wrong one is its own fault).
fn write_guest(caller: &mut Caller<'_, State>, ptr: i32, bytes: &[u8]) {
    let Ok(slot) = caller.data().memory.lock() else {
        return;
    };
    let Some(memory) = slot.as_ref().copied() else {
        return;
    };
    drop(slot);
    let _ = memory.write(caller, ptr as usize, bytes);
}

/// `horizon.host`: the reserved ids only.
fn control(
    caller: &mut Caller<'_, State>,
    id: u32,
    in_ptr: i32,
    in_len: i32,
    out_ptr: i32,
    out_cap: i32,
) -> i32 {
    let Some(input) = read_guest(caller, in_ptr, in_len) else {
        return 0;
    };
    match id {
        wire::HOST_LOG => {
            let mut r = Reader::new(&input);
            if let Ok(line) = r.str() {
                let line = line.chars().take(4096).collect::<String>();
                let state = caller.data_mut();
                if let Some(cx) = &mut state.cx {
                    cx.log(&line);
                } else {
                    log::info!("wasm mod {}: {line}", state.id);
                }
                state.last_log = Some(line);
            }
            0
        }
        wire::HOST_RELEASE => {
            let mut r = Reader::new(&input);
            if let Ok(id) = r.u64() {
                caller.data_mut().held.remove(&id);
            }
            0
        }
        _ => {
            let _ = (out_ptr, out_cap);
            log::warn!("wasm mod {}: unknown control id {id:#x}", caller.data().id);
            0
        }
    }
}

/// One typed API import (`Owner::method#sighash`): decode, serve, reply by
/// the retained-reply protocol.
fn serve(
    caller: &mut Caller<'_, State>,
    key: &str,
    in_ptr: i32,
    in_len: i32,
    out_ptr: i32,
    out_cap: i32,
) -> i32 {
    let Some(input) = read_guest(caller, in_ptr, in_len) else {
        return 0;
    };
    let short = key.split('#').next().unwrap_or(key);
    caller.data_mut().depth += 1;
    let mut reply = Writer::default();
    let served = calls::serve(caller, short, &input, &mut reply);
    if !served {
        let state = caller.data_mut();
        if state.unsupported.insert(short.to_owned()) {
            let line = format!("call {short} is not implemented by this CS Engine host yet");
            if let Some(cx) = &mut state.cx {
                cx.log(&line);
            } else {
                log::warn!("wasm mod {}: {line}", state.id);
            }
        }
    }
    let reply = reply.0;
    let depth = caller.data().depth - 1;
    caller.data_mut().depth = depth;
    let cap = out_cap.max(0) as usize;
    let len = reply.len();
    if len <= cap {
        write_guest(caller, out_ptr, &reply);
    } else {
        // Longer than the guest's spare capacity: keep it; the guest grows
        // its buffer and collects with `host_reply`.
        let state = caller.data_mut();
        if state.retained.len() <= depth {
            state.retained.resize(depth + 1, Vec::new());
        }
        state.retained[depth] = reply;
    }
    len as i32
}