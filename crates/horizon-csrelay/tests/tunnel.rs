//! The tunnel against a scripted fake relay and a fake world, over loopback:
//! the handshake, a guest playing through the door, a refused guest who never
//! reaches the world, the MOTD splice, and a relay refusal. No real service
//! is contacted.
use horizon_csrelay::{Policy, State, Tunnel, wire as w};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

fn sock_timeouts(s: &TcpStream) {
    s.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
    s.set_write_timeout(Some(Duration::from_secs(10))).unwrap();
}

fn read_header(s: &mut TcpStream) -> (u8, u16, u32, u32) {
    let mut h = [0u8; 12];
    s.read_exact(&mut h).unwrap();
    w::header(&h).expect("yamux v0")
}

fn send_control(s: &mut TcpStream, ty: u8, flags: u16, id: u32, value: u32) {
    let mut out = Vec::new();
    w::put_header(&mut out, ty, flags, id, value);
    s.write_all(&out).unwrap();
}

fn send_data(s: &mut TcpStream, id: u32, payload: &[u8]) {
    send_control(s, w::DATA, 0, id, payload.len() as u32);
    s.write_all(payload).unwrap();
}

/// The next DATA frame's (stream, payload); control frames are skipped.
fn read_data(s: &mut TcpStream) -> (u32, Vec<u8>) {
    loop {
        let (ty, flags, id, len) = read_header(s);
        match ty {
            w::DATA => {
                let mut payload = vec![0u8; len as usize];
                s.read_exact(&mut payload).unwrap();
                return (id, payload);
            }
            w::GO_AWAY => panic!("tunnel went away"),
            _ => {
                if ty == w::WINDOW_UPDATE && flags & (w::FIN | w::RST) != 0 {
                    // surfaced to the caller as a stream close; tests that
                    // expect data before a close simply never see it here.
                }
            }
        }
    }
}

fn host_line(s: &mut TcpStream) -> String {
    let mut line = Vec::new();
    let mut b = [0u8; 1];
    loop {
        s.read_exact(&mut b).unwrap();
        if b[0] == b'\n' {
            return String::from_utf8(line).unwrap();
        }
        line.push(b[0]);
    }
}

fn handshake(next: u32) -> Vec<u8> {
    let mut body = vec![0x00];
    w::put_varint(&mut body, 777);
    w::put_varint(&mut body, 9);
    body.extend_from_slice(b"localhost");
    body.extend_from_slice(&25565u16.to_be_bytes());
    w::put_varint(&mut body, next);
    w::packet(&body)
}

fn login_start(name: &str) -> Vec<u8> {
    let mut body = vec![0x00];
    w::put_varint(&mut body, name.len() as u32);
    body.extend_from_slice(name.as_bytes());
    w::packet(&body)
}

fn wait_up(t: &Tunnel) {
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(10) {
        match t.state() {
            State::Up => return,
            State::Failed | State::Stopped => panic!("tunnel died: {:?}", t.problem()),
            _ => std::thread::sleep(Duration::from_millis(20)),
        }
    }
    panic!("tunnel never came up");
}

/// A world on loopback: counts the bytes guests actually deliver, runs
/// `serve` per connection. (The door opens the world socket at SYN, like the
/// C client — what must stay zero for a refused guest is the bytes.)
fn world(serve: impl Fn(TcpStream) + Send + Sync + 'static) -> (u16, Arc<AtomicUsize>) {
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let port = listener.local_addr().unwrap().port();
    let bytes = Arc::new(AtomicUsize::new(0));
    let serve = Arc::new(serve);
    std::thread::spawn(move || {
        for conn in listener.incoming() {
            let Ok(conn) = conn else { break };
            sock_timeouts(&conn);
            let serve = Arc::clone(&serve);
            std::thread::spawn(move || serve(conn));
        }
    });
    (port, bytes)
}

fn counting_echo(bytes: Arc<AtomicUsize>) -> impl Fn(TcpStream) + Send + Sync + 'static {
    move |mut s: TcpStream| {
        let mut buf = [0u8; 4096];
        loop {
            match s.read(&mut buf) {
                Ok(0) | Err(_) => return,
                Ok(n) => {
                    bytes.fetch_add(n, Ordering::SeqCst);
                    if s.write_all(&buf[..n]).is_err() {
                        return;
                    }
                }
            }
        }
    }
}

#[test]
fn guests_play_through_the_door_and_refusals_never_reach_the_world() {
    let received = Arc::new(AtomicUsize::new(0));
    let (lan, _) = world(counting_echo(Arc::clone(&received)));
    let relay = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let relay_port = relay.local_addr().unwrap().port();
    let policy_set = Arc::new(AtomicBool::new(false));
    let relay_done = Arc::clone(&policy_set);
    let scripted = std::thread::spawn(move || {
        let (mut s, _) = relay.accept().unwrap();
        sock_timeouts(&s);
        s.set_nodelay(true).unwrap();
        assert_eq!(host_line(&mut s), "HOST rohit");
        s.write_all(b"OK rohit.cscloud.cyou\n").unwrap();
        // Bob arrives and plays.
        send_control(&mut s, w::WINDOW_UPDATE, w::SYN, 1, 0);
        let (ty, flags, id, _) = read_header(&mut s);
        assert_eq!((ty, flags, id), (w::WINDOW_UPDATE, w::ACK, 1));
        let mut login = handshake(2);
        login.extend_from_slice(&login_start("Bob"));
        send_data(&mut s, 1, &login);
        send_data(&mut s, 1, b"hello world");
        // The world echoes the login bytes too (and TCP may coalesce them
        // with the payload): accumulate until the payload has been round-tripped.
        let mut echoed = Vec::new();
        while !echoed.windows(b"hello world".len()).any(|w| w == b"hello world") {
            let (id, payload) = read_data(&mut s);
            assert_eq!(id, 1);
            echoed.extend_from_slice(&payload);
        }
        // Wait for the host to close the door, then Eve tries to get in.
        while !relay_done.load(Ordering::SeqCst) {
            std::thread::sleep(Duration::from_millis(20));
        }
        send_control(&mut s, w::WINDOW_UPDATE, w::SYN, 3, 0);
        let mut login = handshake(2);
        login.extend_from_slice(&login_start("Eve"));
        send_data(&mut s, 3, &login);
        // Eve reads a Login Disconnect and a FIN — nothing else.
        let mut refused = false;
        let mut fin = false;
        while !(refused && fin) {
            let (ty, flags, id, len) = read_header(&mut s);
            if ty == w::DATA && id == 3 {
                let mut payload = vec![0u8; len as usize];
                s.read_exact(&mut payload).unwrap();
                let text = String::from_utf8_lossy(&payload);
                assert!(text.contains("This world is not open to you."), "{text}");
                refused = true;
            }
            if ty == w::WINDOW_UPDATE && id == 3 && flags & w::FIN != 0 {
                fin = true;
            }
            if ty == w::GO_AWAY {
                panic!("tunnel closed before Eve was refused");
            }
        }
        // The host stops: GO_AWAY.
        loop {
            match read_header(&mut s) {
                (w::GO_AWAY, _, _, _) => return,
                (w::DATA, _, _, len) => {
                    let mut skip = vec![0u8; len as usize];
                    let _ = s.read_exact(&mut skip);
                }
                _ => {}
            }
        }
    });

    let t = Tunnel::start("127.0.0.1", relay_port, lan, "rohit").unwrap();
    wait_up(&t);
    assert_eq!(t.join_address().as_deref(), Some("rohit.cscloud.cyou"));
    // Bob is inside, by name.
    let start = Instant::now();
    while t.guest_names().is_empty() && start.elapsed() < Duration::from_secs(10) {
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(t.guest_names(), vec!["Bob".to_owned()]);
    // Close the door, let Eve try.
    t.set_policy(Policy { allowed: Some(vec![]), ..Policy::default() });
    policy_set.store(true, Ordering::SeqCst);
    let start = Instant::now();
    let mut refusals = Vec::new();
    while refusals.is_empty() && start.elapsed() < Duration::from_secs(10) {
        refusals = t.poll();
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(refusals.len(), 1);
    assert_eq!(refusals[0].0, "Eve");
    assert!(t.poll().is_empty(), "poll drains");
    // Only Bob's bytes ever reached the world: his login plus the payload.
    let mut bobs_login = handshake(2);
    bobs_login.extend_from_slice(&login_start("Bob"));
    assert_eq!(received.load(Ordering::SeqCst), bobs_login.len() + b"hello world".len());
    // Kick Bob: his stream ends with a RST.
    assert_eq!(t.kick("bob"), 1);
    t.stop();
    assert_eq!(t.state(), State::Stopped);
    scripted.join().unwrap();
}

#[test]
fn status_answers_carry_the_custom_motd() {
    let (lan, _) = world(|mut s| {
        let mut buf = [0u8; 4096];
        // Read the request, answer with the world's own status JSON.
        let _ = s.read(&mut buf);
        let _ = s.write_all(&w::status_response(br#"{"description":{"text":"old"}}"#));
        let _ = s.read(&mut buf);
    });
    let relay = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let relay_port = relay.local_addr().unwrap().port();
    let scripted = std::thread::spawn(move || {
        let (mut s, _) = relay.accept().unwrap();
        sock_timeouts(&s);
        assert!(host_line(&mut s).starts_with("HOST "));
        s.write_all(b"OK ping.cscloud.cyou\r\n").unwrap();
        // Give the host a moment to set the MOTD before the ping arrives.
        std::thread::sleep(Duration::from_millis(300));
        send_control(&mut s, w::WINDOW_UPDATE, w::SYN, 1, 0);
        let mut ping = handshake(1);
        ping.extend_from_slice(&w::packet(&[0x00]));
        send_data(&mut s, 1, &ping);
        let (id, payload) = read_data(&mut s);
        assert_eq!(id, 1);
        let (hlen, len) = w::framed_len(&payload).unwrap();
        let json = w::status_json(&payload[hlen..hlen + len]).unwrap();
        let text = String::from_utf8_lossy(json);
        assert!(text.contains(r#""description":{"text":"Craft Studio MOTD"}"#), "{text}");
        loop {
            match read_header(&mut s) {
                (w::GO_AWAY, _, _, _) => return,
                (w::DATA, _, _, len) => {
                    let mut skip = vec![0u8; len as usize];
                    let _ = s.read_exact(&mut skip);
                }
                _ => {}
            }
        }
    });
    let t = Tunnel::start("127.0.0.1", relay_port, lan, "pinger").unwrap();
    wait_up(&t);
    t.set_motd("Craft Studio MOTD");
    // The scripted relay asserts the splice; stopping joins everything.
    std::thread::sleep(Duration::from_millis(500));
    t.stop();
    scripted.join().unwrap();
}

#[test]
fn relay_refusals_surface_verbatim_and_latch() {
    let relay = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let relay_port = relay.local_addr().unwrap().port();
    let scripted = std::thread::spawn(move || {
        let (mut s, _) = relay.accept().unwrap();
        sock_timeouts(&s);
        let _ = host_line(&mut s);
        let _ = s.write_all(b"subdomain already in use\n");
    });
    let t = Tunnel::start("127.0.0.1", relay_port, 1, "locked").unwrap();
    let start = Instant::now();
    while t.state() == State::Connecting && start.elapsed() < Duration::from_secs(10) {
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(t.state(), State::Failed);
    assert_eq!(t.problem().as_deref(), Some("Relay: subdomain already in use"));
    assert_eq!(t.join_address(), None);
    t.stop();
    // The failure reason survives the stop (states latch).
    assert_eq!(t.problem().as_deref(), Some("Relay: subdomain already in use"));
    scripted.join().unwrap();
}