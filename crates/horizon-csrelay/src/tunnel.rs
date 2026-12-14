//! The tunnel threads: one main loop owns the relay socket (handshake, yamux
//! demux, the door, every relay→world write), one ping loop keeps it alive,
//! and one bridge per guest carries world→relay bytes under yamux flow
//! control and splices the MOTD into status answers. Faithful to `csrelay.c`:
//! no retries, states latch at FAILED/STOPPED, refusals never reach the world.
use crate::wire::{self as w, Verdict};
use std::io::{self, Read, Write};
use std::net::{Shutdown, TcpStream, ToSocketAddrs};
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

/// The tunnel's life, as the launcher's STATE_* constants.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Connecting = 0,
    Up = 1,
    Failed = 2,
    Stopped = 3,
}

pub(crate) struct Shared {
    inner: Mutex<Inner>,
    running: AtomicBool,
    /// A write clone of the relay socket; every frame goes out under this lock
    /// so headers and payloads never interleave.
    relay_write: Mutex<Option<TcpStream>>,
    bridges: Mutex<Vec<JoinHandle<()>>>,
}

struct Inner {
    state: State,
    problem: Option<String>,
    join: Option<String>,
    policy: w::Policy,
    motd: String,
    refusals: Vec<(String, String)>,
    streams: Vec<Arc<Stream>>,
}

/// States latch: the first FAILED/STOPPED wins, so the failure reason
/// survives the teardown that follows it.
fn set_state(inner: &mut Inner, state: State, problem: Option<String>) {
    if matches!(inner.state, State::Failed | State::Stopped) {
        return;
    }
    inner.state = state;
    if problem.is_some() {
        inner.problem = problem;
    }
}

struct Stream {
    id: u32,
    /// 0 unknown, 1 status ping, 2 login.
    kind: AtomicU8,
    inspect: AtomicBool,
    name: Mutex<Option<String>>,
    closed: AtomicBool,
    remote_fin: AtomicBool,
    local_eof: AtomicBool,
    recv_unacked: AtomicU32,
    /// The main loop's write half of the world socket.
    local_write: Mutex<TcpStream>,
    window: Mutex<i64>,
    window_cv: Condvar,
    door: Mutex<w::Door>,
}

fn send_frame(shared: &Shared, ty: u8, flags: u16, id: u32, payload: &[u8]) {
    let mut out = Vec::with_capacity(12 + payload.len());
    w::put_header(&mut out, ty, flags, id, payload.len() as u32);
    out.extend_from_slice(payload);
    if let Some(sock) = shared.relay_write.lock().unwrap().as_mut() {
        let _ = sock.write_all(&out);
    }
}

fn close_stream(shared: &Shared, s: &Stream, rst: bool) {
    if s.closed.swap(true, Ordering::SeqCst) {
        return;
    }
    s.window_cv.notify_all();
    let _ = s.local_write.lock().unwrap().shutdown(Shutdown::Both);
    if rst {
        send_frame(shared, w::WINDOW_UPDATE, w::RST, s.id, &[]);
    }
}

/// Read exactly `buf.len()` bytes, waking on the socket's read timeout so a
/// stop is noticed; `false` on EOF or a hard error (clean EOF semantics — the
/// C client's stale-errno quirk is deliberately not copied).
fn read_exact(sock: &mut TcpStream, buf: &mut [u8], running: &AtomicBool) -> bool {
    let mut at = 0;
    while at < buf.len() {
        if !running.load(Ordering::SeqCst) {
            return false;
        }
        match sock.read(&mut buf[at..]) {
            Ok(0) => return false,
            Ok(n) => at += n,
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut | io::ErrorKind::Interrupted
                ) => {}
            Err(_) => return false,
        }
    }
    true
}

/// The `OK`/error line, one byte at a time, capped like the C client.
fn handshake_line(sock: &mut TcpStream, running: &AtomicBool) -> Result<String, String> {
    let mut line = Vec::new();
    let mut byte = [0u8; 1];
    loop {
        if !read_exact(sock, &mut byte, running) {
            return Err(if line.is_empty() {
                "Relay closed before handshake".to_owned()
            } else {
                "Relay closed during handshake".to_owned()
            });
        }
        if byte[0] == b'\n' {
            return Ok(String::from_utf8_lossy(&line).into_owned());
        }
        if line.len() < 299 {
            line.push(byte[0]);
        }
    }
}

fn connect(host: &str, port: u16) -> Result<TcpStream, String> {
    let addrs = (host, port)
        .to_socket_addrs()
        .map_err(|_| format!("Cannot resolve {host}"))?;
    for addr in addrs {
        if let Ok(sock) = TcpStream::connect_timeout(&addr, Duration::from_secs(15)) {
            return Ok(sock);
        }
    }
    Err(format!("Cannot reach {host}:{port}"))
}

fn spawn_main(
    shared: Arc<Shared>,
    host: String,
    port: u16,
    lan: u16,
    player: String,
) -> io::Result<JoinHandle<()>> {
    std::thread::Builder::new()
        .name("csrelay".into())
        .spawn(move || main_loop(&shared, &host, port, lan, &player))
}

fn main_loop(shared: &Arc<Shared>, host: &str, port: u16, lan: u16, player: &str) {
    let running = &shared.running;
    let fail = |shared: &Arc<Shared>, why: String| {
        set_state(&mut shared.inner.lock().unwrap(), State::Failed, Some(why));
    };
    let mut sock = match connect(host, port) {
        Ok(sock) => sock,
        Err(why) => {
            fail(shared, why);
            return teardown(shared);
        }
    };
    let _ = sock.set_nodelay(true);
    // The secure bridge (loopback) does TLS + account checks first: allow it
    // more time, exactly like the C client.
    let handshake_wait = if host == "127.0.0.1" { 45 } else { 15 };
    let _ = sock.set_read_timeout(Some(Duration::from_secs(handshake_wait)));
    let _ = sock.set_write_timeout(Some(Duration::from_secs(15)));
    let hello = format!("HOST {}\n", w::sanitize_player(player));
    if sock.write_all(hello.as_bytes()).is_err() {
        fail(shared, "Relay write failed".into());
        return teardown(shared);
    }
    let address = match handshake_line(&mut sock, running).and_then(|l| w::parse_ok(&l)) {
        Ok(address) => address,
        Err(why) => {
            fail(shared, why);
            return teardown(shared);
        }
    };
    let _ = sock.set_read_timeout(Some(Duration::from_secs(2)));
    if let Ok(write) = sock.try_clone() {
        *shared.relay_write.lock().unwrap() = Some(write);
    }
    {
        let mut inner = shared.inner.lock().unwrap();
        inner.join = Some(address);
        set_state(&mut inner, State::Up, None);
    }
    let ping = std::thread::Builder::new()
        .name("csrelay-ping".into())
        .spawn({
            let shared = Arc::clone(shared);
            move || ping_loop(&shared)
        })
        .ok();

    let mut header = [0u8; 12];
    while running.load(Ordering::SeqCst) {
        if !read_exact(&mut sock, &mut header, running) {
            if running.load(Ordering::SeqCst) {
                fail(shared, "Relay connection lost".into());
            }
            break;
        }
        let Some((ty, flags, id, len)) = w::header(&header) else {
            fail(shared, "Bad yamux version".into());
            break;
        };
        match ty {
            w::PING => {
                if flags & w::SYN != 0 {
                    send_control(shared, w::PING, w::ACK, 0, len);
                }
                continue;
            }
            w::GO_AWAY => {
                fail(shared, "Relay closed the tunnel".into());
                break;
            }
            w::DATA | w::WINDOW_UPDATE => {}
            _ => continue,
        }
        if ty == w::DATA && len > w::MAX_FRAME {
            fail(shared, "Frame too large".into());
            break;
        }
        let mut payload = vec![0u8; len as usize];
        if ty == w::DATA && !read_exact(&mut sock, &mut payload, running) {
            if running.load(Ordering::SeqCst) {
                fail(shared, "Relay connection lost".into());
            }
            break;
        }
        // A new stream: connect the world socket first, ACK, start its bridge.
        if flags & w::SYN != 0 && find(shared, id).is_none() {
            open_stream(shared, id, lan);
        }
        let Some(s) = find(shared, id) else {
            continue;
        };
        if ty == w::WINDOW_UPDATE && len > 0 {
            let mut window = s.window.lock().unwrap();
            *window += i64::from(len);
            s.window_cv.notify_all();
        }
        if ty == w::DATA && !payload.is_empty() && !s.closed.load(Ordering::SeqCst) {
            let unacked = s.recv_unacked.fetch_add(len, Ordering::SeqCst) + len;
            if unacked >= 32 * 1024 {
                s.recv_unacked.fetch_sub(unacked, Ordering::SeqCst);
                // The delta rides in the header's length field, no payload.
                send_control(shared, w::WINDOW_UPDATE, 0, id, unacked);
            }
            relay_data(shared, &s, &payload);
        }
        if flags & w::FIN != 0 {
            s.remote_fin.store(true, Ordering::SeqCst);
            let _ = s.local_write.lock().unwrap().shutdown(Shutdown::Write);
            if s.local_eof.load(Ordering::SeqCst) {
                close_stream(shared, &s, false);
            }
        }
        if flags & w::RST != 0 {
            close_stream(shared, &s, false);
        }
    }
    if let Some(ping) = ping {
        let _ = ping.join();
    }
    teardown(shared)
}

/// A header-only frame whose length field is a value (window delta, ping
/// opaque), not a payload count.
fn send_control(shared: &Shared, ty: u8, flags: u16, id: u32, value: u32) {
    let mut out = Vec::with_capacity(12);
    w::put_header(&mut out, ty, flags, id, value);
    if let Some(sock) = shared.relay_write.lock().unwrap().as_mut() {
        let _ = sock.write_all(&out);
    }
}

fn ping_loop(shared: &Arc<Shared>) {
    let mut opaque = 0u32;
    loop {
        for _ in 0..300 {
            if !shared.running.load(Ordering::SeqCst) {
                return;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        opaque = opaque.wrapping_add(1);
        send_control(shared, w::PING, w::SYN, 0, opaque);
    }
}

fn find(shared: &Shared, id: u32) -> Option<Arc<Stream>> {
    shared
        .inner
        .lock()
        .unwrap()
        .streams
        .iter()
        .find(|s| s.id == id && !s.closed.load(Ordering::SeqCst))
        .cloned()
}

fn open_stream(shared: &Arc<Shared>, id: u32, lan: u16) {
    let local = match TcpStream::connect_timeout(
        &std::net::SocketAddr::from(([127, 0, 0, 1], lan)),
        Duration::from_secs(15),
    ) {
        Ok(local) => local,
        Err(_) => {
            send_frame(shared, w::WINDOW_UPDATE, w::RST, id, &[]);
            return;
        }
    };
    let _ = local.set_nodelay(true);
    let _ = local.set_read_timeout(Some(Duration::from_secs(2)));
    let _ = local.set_write_timeout(Some(Duration::from_secs(15)));
    let Ok(local_write) = local.try_clone() else {
        send_frame(shared, w::WINDOW_UPDATE, w::RST, id, &[]);
        return;
    };
    let s = Arc::new(Stream {
        id,
        kind: AtomicU8::new(0),
        inspect: AtomicBool::new(true),
        name: Mutex::new(None),
        closed: AtomicBool::new(false),
        remote_fin: AtomicBool::new(false),
        local_eof: AtomicBool::new(false),
        recv_unacked: AtomicU32::new(0),
        local_write: Mutex::new(local_write),
        window: Mutex::new(w::INITIAL_WINDOW),
        window_cv: Condvar::new(),
        door: Mutex::new(w::Door::default()),
    });
    {
        let mut inner = shared.inner.lock().unwrap();
        inner.streams.retain(|s| !s.closed.load(Ordering::SeqCst));
        if inner.streams.len() >= w::MAX_STREAMS {
            drop(inner);
            send_frame(shared, w::WINDOW_UPDATE, w::RST, id, &[]);
            return;
        }
        inner.streams.push(Arc::clone(&s));
    }
    send_frame(shared, w::WINDOW_UPDATE, w::ACK, id, &[]);
    match std::thread::Builder::new()
        .name(format!("csrelay-guest-{id}"))
        .spawn({
            let shared = Arc::clone(shared);
            let bridge = Arc::clone(&s);
            move || bridge_loop(&shared, &bridge, local)
        }) {
        Ok(handle) => shared.bridges.lock().unwrap().push(handle),
        Err(_) => close_stream(shared, &s, true),
    }
}

/// Relay→world bytes: through the door first, then straight to the socket.
fn relay_data(shared: &Arc<Shared>, s: &Arc<Stream>, payload: &[u8]) {
    let bytes: Vec<u8>;
    let data: &[u8] = if s.inspect.load(Ordering::SeqCst) {
        let verdict = s.door.lock().unwrap().feed(payload);
        match verdict {
            Verdict::More => return,
            Verdict::Status => {
                s.kind.store(1, Ordering::SeqCst);
                s.inspect.store(false, Ordering::SeqCst);
                bytes = std::mem::take(&mut s.door.lock().unwrap().buf);
                &bytes
            }
            Verdict::Login(name) => {
                s.kind.store(2, Ordering::SeqCst);
                s.inspect.store(false, Ordering::SeqCst);
                if let Some(name) = name {
                    let reason = {
                        let inner = shared.inner.lock().unwrap();
                        let guests = inner
                            .streams
                            .iter()
                            .filter(|o| {
                                o.id != s.id
                                    && !o.closed.load(Ordering::SeqCst)
                                    && o.name.lock().unwrap().is_some()
                            })
                            .count();
                        w::refusal(&name, &inner.policy, guests)
                    };
                    if let Some(reason) = reason {
                        send_frame(shared, w::DATA, 0, s.id, &w::login_disconnect(&reason));
                        send_frame(shared, w::WINDOW_UPDATE, w::FIN, s.id, &[]);
                        shared.inner.lock().unwrap().refusals.push((name, reason));
                        close_stream(shared, s, false);
                        return;
                    }
                    *s.name.lock().unwrap() = Some(name);
                }
                bytes = std::mem::take(&mut s.door.lock().unwrap().buf);
                &bytes
            }
        }
    } else {
        payload
    };
    if s.closed.load(Ordering::SeqCst) {
        return;
    }
    if s.local_write.lock().unwrap().write_all(data).is_err() {
        close_stream(shared, s, true);
    }
}

/// World→relay bytes under the send window, with the MOTD splice on the first
/// status answer.
fn bridge_loop(shared: &Arc<Shared>, s: &Arc<Stream>, mut local: TcpStream) {
    let mut buf = [0u8; 16 * 1024];
    let mut hold: Vec<u8> = Vec::new();
    let mut motd_done = false;
    loop {
        if s.closed.load(Ordering::SeqCst) || !shared.running.load(Ordering::SeqCst) {
            break;
        }
        let n = match local.read(&mut buf) {
            Ok(0) => {
                // Local EOF: flush, FIN, then a bounded wait for the peer's FIN.
                if !hold.is_empty() {
                    bridge_send(shared, s, &hold);
                    hold.clear();
                }
                s.local_eof.store(true, Ordering::SeqCst);
                send_frame(shared, w::WINDOW_UPDATE, w::FIN, s.id, &[]);
                for _ in 0..300 {
                    if s.remote_fin.load(Ordering::SeqCst) || s.closed.load(Ordering::SeqCst) {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(100));
                }
                close_stream(shared, s, !s.remote_fin.load(Ordering::SeqCst));
                break;
            }
            Ok(n) => n,
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut | io::ErrorKind::Interrupted
                ) =>
            {
                continue;
            }
            Err(_) => {
                close_stream(shared, s, true);
                break;
            }
        };
        let motd = shared.inner.lock().unwrap().motd.clone();
        if s.kind.load(Ordering::SeqCst) == 1 && !motd_done && !motd.is_empty() {
            hold.extend_from_slice(&buf[..n]);
            if hold.len() > w::MOTD_HOLD_MAX {
                bridge_send(shared, s, &hold);
                hold.clear();
                motd_done = true;
                continue;
            }
            let Some((hlen, len)) = w::framed_len(&hold) else {
                continue;
            };
            if hold.len() < hlen + len {
                continue;
            }
            let spliced = w::status_json(&hold[hlen..hlen + len])
                .and_then(|json| w::splice_motd(json, &motd))
                .map(|json| w::status_response(&json));
            match spliced {
                Some(packet) => bridge_send(shared, s, &packet),
                None => bridge_send(shared, s, &hold[..hlen + len]),
            }
            if hold.len() > hlen + len {
                bridge_send(shared, s, &hold[hlen + len..]);
            }
            hold.clear();
            motd_done = true;
        } else {
            bridge_send(shared, s, &buf[..n]);
        }
    }
    if !hold.is_empty() && !motd_done {
        bridge_send(shared, s, &hold);
    }
    close_stream(shared, s, false);
}

/// DATA frames of at most the send window each; waits (1s ticks) for
/// WINDOW_UPDATE when the window is spent.
fn bridge_send(shared: &Arc<Shared>, s: &Arc<Stream>, mut data: &[u8]) {
    while !data.is_empty() {
        if s.closed.load(Ordering::SeqCst) || !shared.running.load(Ordering::SeqCst) {
            return;
        }
        let n = {
            let mut window = s.window.lock().unwrap();
            while *window <= 0 {
                let (guard, _) = s
                    .window_cv
                    .wait_timeout(window, Duration::from_secs(1))
                    .unwrap();
                window = guard;
                if s.closed.load(Ordering::SeqCst) || !shared.running.load(Ordering::SeqCst) {
                    return;
                }
            }
            let n = data.len().min(*window as usize).min(w::MAX_FRAME as usize);
            *window -= n as i64;
            n
        };
        send_frame(shared, w::DATA, 0, s.id, &data[..n]);
        data = &data[n..];
    }
}

fn teardown(shared: &Arc<Shared>) {
    send_frame(shared, w::GO_AWAY, 0, 0, &[]);
    if let Some(sock) = shared.relay_write.lock().unwrap().as_mut() {
        let _ = sock.shutdown(Shutdown::Both);
    }
    let streams: Vec<Arc<Stream>> = shared.inner.lock().unwrap().streams.clone();
    for s in &streams {
        close_stream(shared, s, false);
    }
    shared.running.store(false, Ordering::SeqCst);
    let mut inner = shared.inner.lock().unwrap();
    if inner.problem.is_none() {
        inner.problem = Some("Stopped by host".to_owned());
    }
    set_state(&mut inner, State::Stopped, None);
}

/// The host's handle on a running tunnel.
pub struct Tunnel {
    shared: Arc<Shared>,
    main: Mutex<Option<JoinHandle<()>>>,
}

impl Tunnel {
    /// Connect in the background; poll [`Tunnel::state`] for UP or FAILED.
    /// `None` only when the thread could not be created (like the C client's 0).
    pub fn start(host: &str, port: u16, lan: u16, player: &str) -> Option<Tunnel> {
        let shared = Arc::new(Shared {
            inner: Mutex::new(Inner {
                state: State::Connecting,
                problem: None,
                join: None,
                policy: w::Policy::default(),
                motd: String::new(),
                refusals: Vec::new(),
                streams: Vec::new(),
            }),
            running: AtomicBool::new(true),
            relay_write: Mutex::new(None),
            bridges: Mutex::new(Vec::new()),
        });
        let main =
            spawn_main(Arc::clone(&shared), host.to_owned(), port, lan, player.to_owned()).ok()?;
        Some(Tunnel { shared, main: Mutex::new(Some(main)) })
    }

    pub fn state(&self) -> State {
        self.shared.inner.lock().unwrap().state
    }

    /// The relay's join address, only while UP.
    pub fn join_address(&self) -> Option<String> {
        let inner = self.shared.inner.lock().unwrap();
        (inner.state == State::Up).then(|| inner.join.clone())?
    }

    pub fn problem(&self) -> Option<String> {
        self.shared.inner.lock().unwrap().problem.clone()
    }

    /// Guest streams open right now (status pings included).
    pub fn streams(&self) -> usize {
        self.shared
            .inner
            .lock()
            .unwrap()
            .streams
            .iter()
            .filter(|s| !s.closed.load(Ordering::SeqCst))
            .count()
    }

    /// Guests logged in right now, in login order.
    pub fn guest_names(&self) -> Vec<String> {
        self.shared
            .inner
            .lock()
            .unwrap()
            .streams
            .iter()
            .filter(|s| !s.closed.load(Ordering::SeqCst))
            .filter_map(|s| s.name.lock().unwrap().clone())
            .collect()
    }

    /// End the streams of the guest logged in as `name`; how many ended.
    pub fn kick(&self, name: &str) -> usize {
        let streams: Vec<Arc<Stream>> = self.shared.inner.lock().unwrap().streams.clone();
        let mut ended = 0;
        for s in streams {
            let matches = s
                .name
                .lock()
                .unwrap()
                .as_ref()
                .is_some_and(|n| n.eq_ignore_ascii_case(name));
            if matches && !s.closed.load(Ordering::SeqCst) {
                close_stream(&self.shared, &s, true);
                ended += 1;
            }
        }
        ended
    }

    /// Refused guests since the last call: `(name, reason)` pairs, drained.
    pub fn poll(&self) -> Vec<(String, String)> {
        std::mem::take(&mut self.shared.inner.lock().unwrap().refusals)
    }

    pub fn set_policy(&self, policy: w::Policy) {
        self.shared.inner.lock().unwrap().policy = policy;
    }

    pub fn policy(&self) -> w::Policy {
        self.shared.inner.lock().unwrap().policy.clone()
    }

    /// The custom MOTD spliced into status answers (empty: the world's own).
    pub fn set_motd(&self, motd: &str) {
        self.shared.inner.lock().unwrap().motd = motd.chars().take(511).collect();
    }

    /// Close the relay socket and every guest stream, and join the threads.
    /// Idempotent; `Drop` runs it too.
    pub fn stop(&self) {
        self.shared.running.store(false, Ordering::SeqCst);
        // GO_AWAY before the shutdown, like the C client: after it the frame
        // could never reach the relay. The teardown may send a second one.
        send_control(&self.shared, w::GO_AWAY, 0, 0, 0);
        if let Some(sock) = self.shared.relay_write.lock().unwrap().as_mut() {
            let _ = sock.shutdown(Shutdown::Both);
        }
        if let Some(main) = self.main.lock().unwrap().take() {
            let _ = main.join();
        }
        for handle in self.shared.bridges.lock().unwrap().drain(..) {
            let _ = handle.join();
        }
    }
}

impl Drop for Tunnel {
    fn drop(&mut self) {
        self.stop();
    }
}