//! The CS relay's wire formats, as pure functions: the yamux v0 frame header,
//! the `HOST`/`OK` handshake lines, Minecraft's VarInt packets, the login-name
//! door and the status-response MOTD splice. Byte-compatible with the C client
//! (`csrelay.c`) the CS Launcher ships, so both talk to the same relay.

/// yamux frame types.
pub const DATA: u8 = 0;
pub const WINDOW_UPDATE: u8 = 1;
pub const PING: u8 = 2;
pub const GO_AWAY: u8 = 3;
/// yamux flags. SYN/ACK/FIN/RST ride on WINDOW_UPDATE frames in the C client.
pub const SYN: u16 = 0x1;
pub const ACK: u16 = 0x2;
pub const FIN: u16 = 0x4;
pub const RST: u16 = 0x8;
pub const INITIAL_WINDOW: i64 = 256 * 1024;
pub const MAX_FRAME: u32 = 4 * 1024 * 1024;
pub const MAX_STREAMS: usize = 64;
/// The door inspects at most this many bytes before giving up (fail open).
pub const DOOR_BUF: usize = 1024;
/// The MOTD splice holds at most this many local bytes.
pub const MOTD_HOLD_MAX: usize = 256 * 1024;

/// The 12-byte big-endian yamux header: version 0, type, flags, stream, length.
pub fn put_header(out: &mut Vec<u8>, ty: u8, flags: u16, id: u32, len: u32) {
    out.push(0);
    out.push(ty);
    out.extend_from_slice(&flags.to_be_bytes());
    out.extend_from_slice(&id.to_be_bytes());
    out.extend_from_slice(&len.to_be_bytes());
}

/// `(type, flags, stream, length)` from a 12-byte header; `None` on a version
/// other than 0.
pub fn header(b: &[u8; 12]) -> Option<(u8, u16, u32, u32)> {
    if b[0] != 0 {
        return None;
    }
    Some((
        b[1],
        u16::from_be_bytes([b[2], b[3]]),
        u32::from_be_bytes([b[4], b[5], b[6], b[7]]),
        u32::from_be_bytes([b[8], b[9], b[10], b[11]]),
    ))
}

/// A VarInt read: value and bytes consumed, more bytes needed, or malformed
/// (a sixth continuation byte — the door then fails open, like the C client).
#[derive(Debug, PartialEq, Eq)]
pub enum Var {
    Ok(u32, usize),
    More,
    Bad,
}
pub fn varint(b: &[u8]) -> Var {
    let mut value = 0u32;
    for (i, &byte) in b.iter().take(5).enumerate() {
        value |= u32::from(byte & 0x7f) << (7 * i);
        if byte & 0x80 == 0 {
            return Var::Ok(value, i + 1);
        }
    }
    if b.len() >= 5 { Var::Bad } else { Var::More }
}

pub fn put_varint(out: &mut Vec<u8>, mut v: u32) {
    loop {
        let byte = (v & 0x7f) as u8;
        v >>= 7;
        if v == 0 {
            out.push(byte);
            return;
        }
        out.push(byte | 0x80);
    }
}

/// The name in `HOST <name>\n`: printable ASCII only (others stripped, not
/// rejected), at most 63 bytes; empty becomes `player`.
pub fn sanitize_player(name: &str) -> String {
    let mut out: String = name
        .bytes()
        .filter(|&c| c > b' ' && c < 127)
        .take(63)
        .map(char::from)
        .collect();
    if out.is_empty() {
        out.push_str("player");
    }
    out
}

/// The relay's answer line → the join address. Trailing `\r` and spaces are
/// stripped; anything but `OK <address>` is the relay's refusal text.
pub fn parse_ok(line: &str) -> Result<String, String> {
    let line = line.trim_end_matches(['\r', ' ']);
    if !line.starts_with("OK ") {
        return Err(if line.is_empty() {
            "Relay: refused".to_owned()
        } else {
            format!("Relay: {line}")
        });
    }
    let address = line[2..].trim_start_matches(' ');
    if address.is_empty()
        || address.len() >= 256
        || address.contains([' ', '\t', '\r', '\n'])
    {
        return Err("Relay returned an invalid join address".to_owned());
    }
    Ok(address.to_owned())
}

/// Who the door lets in. `allowed: None` is open to everyone; `Some(vec![])`
/// refuses everyone (the empty allow-list is explicit).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Policy {
    /// Guests at once, host excluded; 0: no limit.
    pub max_guests: usize,
    pub allowed: Option<Vec<String>>,
    pub reason: String,
    pub blocked: Vec<String>,
}

fn list_has(list: &[String], name: &str) -> bool {
    list.iter().any(|n| n.eq_ignore_ascii_case(name))
}

/// The refusal reason for `name`, or `None` to let them in. `guests` counts
/// the other named guests already inside. The full-world number includes the
/// host, like the C client's message.
pub fn refusal(name: &str, policy: &Policy, guests: usize) -> Option<String> {
    if list_has(&policy.blocked, name) {
        return Some("You were removed from this world by the host.".to_owned());
    }
    if let Some(allowed) = &policy.allowed
        && !list_has(allowed, name)
    {
        return Some(if policy.reason.is_empty() {
            "This world is not open to you.".to_owned()
        } else {
            policy.reason.clone()
        });
    }
    if policy.max_guests > 0 && guests >= policy.max_guests {
        let total = policy.max_guests + 1;
        return Some(format!(
            "The world is full ({total} player{}).",
            if total == 1 { "" } else { "s" }
        ));
    }
    None
}

/// JSON string escaping for the plain-text component (no `§` parsing).
pub fn json_escape(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            c if (c as u32) < 0x20 => {
                out.push_str(&format!("\\u{:04x}", c as u32));
            }
            c => out.push(c),
        }
    }
    out
}

/// A framed Minecraft packet: VarInt length, then the body.
pub fn packet(body: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(body.len() + 5);
    put_varint(&mut out, body.len() as u32);
    out.extend_from_slice(body);
    out
}

/// The Login Disconnect (login state, id 0) a refused guest reads.
pub fn login_disconnect(reason: &str) -> Vec<u8> {
    let json = format!("{{\"text\":\"{}\"}}", json_escape(reason));
    let mut body = vec![0x00];
    put_varint(&mut body, json.len() as u32);
    body.extend_from_slice(json.as_bytes());
    packet(&body)
}

/// The Status Response (id 0) carrying `json`.
pub fn status_response(json: &[u8]) -> Vec<u8> {
    let mut body = vec![0x00];
    put_varint(&mut body, json.len() as u32);
    body.extend_from_slice(json);
    packet(&body)
}

/// One complete framed packet at the front of `buf`: (header bytes, body len).
pub fn framed_len(buf: &[u8]) -> Option<(usize, usize)> {
    match varint(buf) {
        Var::Ok(len, used) if len >= 1 => Some((used, len as usize)),
        _ => None,
    }
}

/// What the door decided from the bytes buffered so far.
#[derive(Debug, PartialEq, Eq)]
pub enum Verdict {
    /// Keep buffering.
    More,
    /// A status ping: pass everything, splice the MOTD into the answer.
    Status,
    /// The login path. `Some(name)` is the guest; `None` means the bytes
    /// didn't parse as vanilla — accept unfiltered (mods are tolerated).
    Login(Option<String>),
}

/// The login-name door: buffers the handshake and Login Start, then decides.
#[derive(Default)]
pub struct Door {
    pub buf: Vec<u8>,
}

impl Door {
    pub fn feed(&mut self, bytes: &[u8]) -> Verdict {
        if self.buf.len() + bytes.len() > DOOR_BUF {
            return Verdict::Login(None);
        }
        self.buf.extend_from_slice(bytes);
        self.parse()
    }

    fn parse(&self) -> Verdict {
        let Some((hlen, len)) = framed_len(&self.buf) else {
            return Verdict::More;
        };
        if len > 65535 {
            return Verdict::Login(None);
        }
        if self.buf.len() < hlen + len {
            return Verdict::More;
        }
        let body = &self.buf[hlen..hlen + len];
        // Handshake: id 0, protocol (any), address string, port u16, next.
        let Var::Ok(0, mut at) = varint(body) else {
            return Verdict::Login(None);
        };
        let Var::Ok(_proto, used) = varint(&body[at..]) else {
            return Verdict::Login(None);
        };
        at += used;
        let Var::Ok(alen, used) = varint(&body[at..]) else {
            return Verdict::Login(None);
        };
        at += used;
        if at + alen as usize + 2 > body.len() {
            return Verdict::Login(None);
        }
        at += alen as usize + 2;
        let next = match varint(&body[at..]) {
            Var::Ok(next, _) => next,
            _ => return Verdict::Login(None),
        };
        if next == 1 {
            return Verdict::Status;
        }
        // Login Start: id 0, name (1..=16 bytes).
        let rest = &self.buf[hlen + len..];
        let Some((hlen2, len2)) = framed_len(rest) else {
            return Verdict::More;
        };
        if len2 > 65535 {
            return Verdict::Login(None);
        }
        if rest.len() < hlen2 + len2 {
            return Verdict::More;
        }
        let body2 = &rest[hlen2..hlen2 + len2];
        let Var::Ok(0, at2) = varint(body2) else {
            return Verdict::Login(None);
        };
        let Var::Ok(nlen, used2) = varint(&body2[at2..]) else {
            return Verdict::Login(None);
        };
        if nlen < 1 || nlen > 16 {
            return Verdict::Login(None);
        }
        let start = at2 + used2;
        if start + nlen as usize > body2.len() {
            return Verdict::Login(None);
        }
        let name: String = body2[start..start + nlen as usize]
            .iter()
            .map(|&c| if c < 0x20 { b'?' } else { c } as char)
            .collect();
        Verdict::Login(Some(name))
    }
}

/// Skip one JSON value from `i` (strings with escapes, balanced brackets,
/// bare tokens); returns the index just past it.
fn json_skip(b: &[u8], mut i: usize) -> Option<usize> {
    while i < b.len() && b[i].is_ascii_whitespace() {
        i += 1;
    }
    let first = *b.get(i)?;
    match first {
        b'"' => {
            i += 1;
            while i < b.len() {
                match b[i] {
                    b'\\' => i += 2,
                    b'"' => return Some(i + 1),
                    _ => i += 1,
                }
            }
            None
        }
        b'{' | b'[' => {
            let mut depth = 0usize;
            while i < b.len() {
                match b[i] {
                    b'"' => {
                        i = json_skip(b, i)?;
                        continue;
                    }
                    b'{' | b'[' => depth += 1,
                    b'}' | b']' => {
                        depth -= 1;
                        if depth == 0 {
                            return Some(i + 1);
                        }
                    }
                    _ => {}
                }
                i += 1;
            }
            None
        }
        _ => {
            while i < b.len() && !matches!(b[i], b',' | b'}' | b']') && !b[i].is_ascii_whitespace()
            {
                i += 1;
            }
            (i > 0).then_some(i)
        }
    }
}

/// Replace the value of the first raw `"description"` key in the status JSON
/// with the plain-text MOTD component. `None` when the shape isn't found —
/// the answer is then forwarded untouched, like the C client.
pub fn splice_motd(json: &[u8], motd: &str) -> Option<Vec<u8>> {
    if motd.is_empty() {
        return None;
    }
    let key = b"\"description\"";
    let at = json.windows(key.len()).position(|w| w == key)?;
    let colon = json[at + key.len()..].iter().position(|&c| c == b':')? + at + key.len();
    let end = json_skip(json, colon + 1)?;
    let mut value_start = colon + 1;
    while value_start < end && json[value_start].is_ascii_whitespace() {
        value_start += 1;
    }
    let mut out = Vec::with_capacity(json.len() + motd.len() + 16);
    out.extend_from_slice(&json[..value_start]);
    out.extend_from_slice(format!("{{\"text\":\"{}\"}}", json_escape(motd)).as_bytes());
    out.extend_from_slice(&json[end..]);
    Some(out)
}

/// The JSON inside a Status Response body: id must be 0, one string, and
/// nothing else in the packet.
pub fn status_json(body: &[u8]) -> Option<&[u8]> {
    let Var::Ok(0, at) = varint(body) else {
        return None;
    };
    let Var::Ok(jlen, used) = varint(&body[at..]) else {
        return None;
    };
    if jlen == 0 || at + used + jlen as usize != body.len() {
        return None;
    }
    Some(&body[at + used..])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn varints_round_trip_and_bound_at_five_bytes() {
        for v in [0u32, 1, 127, 128, 300, 65535, 2_097_151, u32::MAX] {
            let mut out = Vec::new();
            put_varint(&mut out, v);
            assert_eq!(varint(&out), Var::Ok(v, out.len()));
        }
        assert_eq!(varint(&[0x80]), Var::More);
        assert_eq!(varint(&[0x80; 5]), Var::Bad);
    }

    #[test]
    fn headers_round_trip_and_reject_other_versions() {
        let mut out = Vec::new();
        put_header(&mut out, WINDOW_UPDATE, SYN | FIN, 7, 0);
        let b: [u8; 12] = out[..].try_into().unwrap();
        assert_eq!(header(&b), Some((WINDOW_UPDATE, SYN | FIN, 7, 0)));
        let mut bad = b;
        bad[0] = 1;
        assert_eq!(header(&bad), None);
    }

    #[test]
    fn ok_lines_give_the_address_and_errors_stay_readable() {
        assert_eq!(parse_ok("OK rohit.cscloud.cyou\r\n".trim_end_matches('\n')), Ok("rohit.cscloud.cyou".into()));
        assert_eq!(parse_ok("OK host:19100  "), Ok("host:19100".into()));
        assert_eq!(parse_ok("subdomain already in use"), Err("Relay: subdomain already in use".into()));
        assert_eq!(parse_ok(""), Err("Relay: refused".into()));
        assert!(parse_ok("OK ").is_err());
        assert!(parse_ok("OK a b").is_err());
    }

    #[test]
    fn player_names_are_stripped_not_rejected() {
        assert_eq!(sanitize_player("ro hit\t!"), "rohit!");
        assert_eq!(sanitize_player("  "), "player");
        assert_eq!(sanitize_player(&"x".repeat(100)).len(), 63);
        // The secure bridge's nonce:label form survives whole.
        assert_eq!(sanitize_player("abc123:world"), "abc123:world");
    }

    fn handshake(next: u32) -> Vec<u8> {
        let mut body = vec![0x00];
        put_varint(&mut body, 777);
        put_varint(&mut body, 9);
        body.extend_from_slice(b"localhost");
        body.extend_from_slice(&25565u16.to_be_bytes());
        put_varint(&mut body, next);
        packet(&body)
    }
    fn login_start(name: &str) -> Vec<u8> {
        let mut body = vec![0x00];
        put_varint(&mut body, name.len() as u32);
        body.extend_from_slice(name.as_bytes());
        body
    }

    #[test]
    fn the_door_names_guests_and_fails_open_on_odd_bytes() {
        let mut door = Door::default();
        let hs = handshake(2);
        assert_eq!(door.feed(&hs), Verdict::More);
        assert_eq!(door.feed(&packet(&login_start("Alex"))), Verdict::Login(Some("Alex".into())));
        // Status pings are known from the handshake alone.
        let mut door = Door::default();
        assert_eq!(door.feed(&handshake(1)), Verdict::Status);
        // Garbage, over-long names and buffer overflow all accept unfiltered.
        let mut door = Door::default();
        assert_eq!(door.feed(b"\x05\x7fboom"), Verdict::Login(None));
        let mut door = Door::default();
        door.feed(&handshake(2));
        assert_eq!(door.feed(&packet(&login_start(&"n".repeat(17)))), Verdict::Login(None));
        let mut door = Door::default();
        assert_eq!(door.feed(&vec![0x41; DOOR_BUF + 1]), Verdict::Login(None));
    }

    #[test]
    fn the_policy_refuses_in_order_and_counts_the_host() {
        let mut policy = Policy::default();
        assert_eq!(refusal("Bob", &policy, 5), None);
        policy.blocked = vec!["bob".into()];
        assert_eq!(refusal("Bob", &policy, 0).unwrap(), "You were removed from this world by the host.");
        policy.blocked.clear();
        policy.allowed = Some(vec!["Alex".into()]);
        assert_eq!(refusal("alex", &policy, 0), None);
        assert_eq!(refusal("Bob", &policy, 0).unwrap(), "This world is not open to you.");
        policy.reason = "Friends only".into();
        assert_eq!(refusal("Bob", &policy, 0).unwrap(), "Friends only");
        // The empty allow-list refuses everyone.
        policy.allowed = Some(vec![]);
        assert!(refusal("Alex", &policy, 0).is_some());
        policy.allowed = None;
        policy.max_guests = 3;
        assert_eq!(refusal("Bob", &policy, 2), None);
        assert_eq!(refusal("Bob", &policy, 3).unwrap(), "The world is full (4 players).");
    }

    #[test]
    fn disconnects_and_status_answers_are_framed_packets() {
        let bytes = login_disconnect("no\nway\"");
        let (hlen, len) = framed_len(&bytes).unwrap();
        assert_eq!(hlen + len, bytes.len());
        let json = status_json(&bytes[hlen..]).unwrap();
        assert_eq!(json, b"{\"text\":\"no\\nway\\\"\"}");
        let answer = status_response(b"{\"description\":\"hi\"}");
        let (hlen, len) = framed_len(&answer).unwrap();
        assert_eq!(status_json(&answer[hlen..hlen + len]).unwrap(), b"{\"description\":\"hi\"}");
    }

    #[test]
    fn the_motd_splice_replaces_any_description_shape() {
        let motd = "Craft Studio \"world\"\nline2";
        for json in [
            &br#"{"version":{"name":"26.3"},"description":{"text":"old","extra":[1,2]},"players":{"max":20}}"#[..],
            &br#"{"description":"plain old"}"#[..],
        ] {
            let out = splice_motd(json, motd).unwrap();
            let text = String::from_utf8(out.clone()).unwrap();
            assert!(text.contains(r#""description":{"text":"Craft Studio \"world\"\nline2"}"#), "{text}");
            assert!(text.ends_with('}'));
        }
        assert_eq!(splice_motd(br#"{"players":{}}"#, "x"), None);
        assert_eq!(splice_motd(br#"{"description":"x"}"#, ""), None);
    }
}