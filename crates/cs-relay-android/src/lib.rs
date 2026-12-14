//! CS Launcher: the Craft Studio relay tunnel (`libcsrelay.so`), the Rust
//! twin of the launcher's C client. Java side:
//! `com.craftstudio.cslauncher.e4mc.CsRelayNative` — same symbols, same
//! semantics (states, door policy, MOTD, refusal poll), so the launcher's
//! WorldHost works against either library. e4mc (`libcs_e4mc.so`) stays as
//! the alternative/fallback.
//!
//! Native threads never call into Java; Java only polls from its main thread,
//! exactly the contract the C client documents.
use jni::JNIEnv;
use jni::objects::{JClass, JString};
use jni::sys::{jint, jlong, jstring};

fn string_out(env: &mut JNIEnv, text: Option<String>) -> jstring {
    match text {
        Some(text) => env
            .new_string(text)
            .map(|s| s.into_raw())
            .unwrap_or(std::ptr::null_mut()),
        None => std::ptr::null_mut(),
    }
}

/// The tunnel behind a handle; `0` is no handle.
fn tunnel<'a>(handle: jlong) -> Option<&'a horizon_csrelay::Tunnel> {
    if handle == 0 {
        return None;
    }
    // SAFETY: handles come from `nativeStart` (a leaked Box) and are only
    // freed by `nativeStop`, after which the launcher drops them.
    Some(unsafe { &*(handle as *const horizon_csrelay::Tunnel) })
}

fn text(env: &mut JNIEnv, s: &JString) -> Option<String> {
    if s.is_null() {
        None
    } else {
        env.get_string(s).ok().map(Into::into)
    }
}

fn names(list: Option<String>) -> Vec<String> {
    list.map(|list| {
        list.lines()
            .map(str::trim)
            .filter(|n| !n.is_empty())
            .map(str::to_owned)
            .collect()
    })
    .unwrap_or_default()
}

/// Connect in the background (null host: the production relay). Returns the
/// handle, or 0 only when the thread could not be created.
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_craftstudio_cslauncher_e4mc_CsRelayNative_nativeStart(
    mut env: JNIEnv,
    _class: JClass,
    host: JString,
    port: jint,
    local_port: jint,
    player_name: JString,
) -> jlong {
    android_logger::init_once(
        android_logger::Config::default()
            .with_max_level(log::LevelFilter::Info)
            .with_tag("cs-relay"),
    );
    let Ok(port) = u16::try_from(port) else {
        return 0;
    };
    let Ok(local_port) = u16::try_from(local_port) else {
        return 0;
    };
    let host = text(&mut env, &host).unwrap_or_else(|| horizon_csrelay::DEFAULT_HOST.to_owned());
    let player = text(&mut env, &player_name).unwrap_or_default();
    match horizon_csrelay::Tunnel::start(&host, port, local_port, &player) {
        Some(tunnel) => Box::into_raw(Box::new(tunnel)) as jlong,
        None => 0,
    }
}

/// One of the STATE_* values (a zero handle reads STOPPED).
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_craftstudio_cslauncher_e4mc_CsRelayNative_nativeState(
    _env: JNIEnv,
    _class: JClass,
    handle: jlong,
) -> jint {
    tunnel(handle).map_or(3, |t| t.state() as jint)
}

/// The exact join address from the relay's OK line while UP, else null.
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_craftstudio_cslauncher_e4mc_CsRelayNative_nativeJoinAddress(
    mut env: JNIEnv,
    _class: JClass,
    handle: jlong,
) -> jstring {
    let address = tunnel(handle).and_then(|t| t.join_address());
    string_out(&mut env, address)
}

/// Why the tunnel failed, or null.
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_craftstudio_cslauncher_e4mc_CsRelayNative_nativeProblem(
    mut env: JNIEnv,
    _class: JClass,
    handle: jlong,
) -> jstring {
    let problem = tunnel(handle).and_then(|t| t.problem());
    string_out(&mut env, problem)
}

/// Guest streams currently open (status pings included).
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_craftstudio_cslauncher_e4mc_CsRelayNative_nativeStreams(
    _env: JNIEnv,
    _class: JClass,
    handle: jlong,
) -> jint {
    tunnel(handle).map_or(0, |t| t.streams() as jint)
}

/// Who the door lets in from now on: `max_guests` at once (0: no limit) and,
/// when `allowed` is not null, only those names (newline separated) — others
/// read `reason`. An empty (non-null) list refuses everyone. The blocked
/// list survives this call.
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_craftstudio_cslauncher_e4mc_CsRelayNative_nativeSetPolicy(
    mut env: JNIEnv,
    _class: JClass,
    handle: jlong,
    max_guests: jint,
    allowed: JString,
    reason: JString,
) {
    let Some(tunnel) = tunnel(handle) else {
        return;
    };
    let allowed = text(&mut env, &allowed).map(|list| {
        list.lines()
            .map(str::trim)
            .filter(|n| !n.is_empty())
            .map(str::to_owned)
            .collect()
    });
    tunnel.set_policy(horizon_csrelay::Policy {
        max_guests: usize::try_from(max_guests).unwrap_or(0),
        allowed,
        reason: text(&mut env, &reason).unwrap_or_default(),
        blocked: tunnel.policy().blocked,
    });
}

/// Names the host removed (newline separated, null: none): refused however
/// open the world is.
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_craftstudio_cslauncher_e4mc_CsRelayNative_nativeSetBlocked(
    mut env: JNIEnv,
    _class: JClass,
    handle: jlong,
    blocked: JString,
) {
    let Some(tunnel) = tunnel(handle) else {
        return;
    };
    let mut policy = tunnel.policy();
    policy.blocked = names(text(&mut env, &blocked));
    tunnel.set_policy(policy);
}

/// The custom MOTD spliced into status pings (empty/null: the world's own).
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_craftstudio_cslauncher_e4mc_CsRelayNative_nativeSetMotd(
    mut env: JNIEnv,
    _class: JClass,
    handle: jlong,
    motd: JString,
) {
    let Some(tunnel) = tunnel(handle) else {
        return;
    };
    tunnel.set_motd(&text(&mut env, &motd).unwrap_or_default());
}

/// Guests logged in right now, one name per line in login order; null when none.
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_craftstudio_cslauncher_e4mc_CsRelayNative_nativeGuestNames(
    mut env: JNIEnv,
    _class: JClass,
    handle: jlong,
) -> jstring {
    let names = tunnel(handle).map(|t| t.guest_names()).unwrap_or_default();
    string_out(&mut env, (!names.is_empty()).then(|| names.join("\n")))
}

/// End the streams of the guest logged in as `name`; how many ended.
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_craftstudio_cslauncher_e4mc_CsRelayNative_nativeKick(
    mut env: JNIEnv,
    _class: JClass,
    handle: jlong,
    name: JString,
) -> jint {
    let Some(tunnel) = tunnel(handle) else {
        return 0;
    };
    let Some(name) = text(&mut env, &name) else {
        return 0;
    };
    jint::try_from(tunnel.kick(&name)).unwrap_or(jint::MAX)
}

/// Refused guests since the last call, one `name\treason` per line; null when
/// none.
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_craftstudio_cslauncher_e4mc_CsRelayNative_nativePoll(
    mut env: JNIEnv,
    _class: JClass,
    handle: jlong,
) -> jstring {
    let lines: Vec<String> = tunnel(handle)
        .map(|t| {
            t.poll()
                .into_iter()
                .map(|(name, reason)| format!("{name}\t{reason}"))
                .collect()
        })
        .unwrap_or_default();
    string_out(&mut env, (!lines.is_empty()).then(|| lines.join("\n")))
}

/// Close the relay socket and every guest stream, and free the handle.
/// Blocks briefly (thread joins), like the C client.
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_craftstudio_cslauncher_e4mc_CsRelayNative_nativeStop(
    _env: JNIEnv,
    _class: JClass,
    handle: jlong,
) {
    if handle == 0 {
        return;
    }
    // SAFETY: the handle came from `nativeStart` and is dropped exactly once
    // here; Drop stops the tunnel and joins its threads.
    let tunnel = unsafe { Box::from_raw(handle as *mut horizon_csrelay::Tunnel) };
    tunnel.stop();
}