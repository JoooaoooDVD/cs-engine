//! The new ABI's byte transport ("Wire"), the host's half: little-endian
//! fixed-width numbers, `u32`-length-prefixed UTF-8 strings, `u8`-tagged
//! options and results, `u32` cased enums, records in field order, lists as
//! `u32` count then items. The reader trusts nothing: every length is checked
//! against the bytes left, strings are UTF-8, and leftover bytes after the
//! top value are an error, as upstream's reader demands.
//!
//! Layout rules from Horizon (MIT), `crates/horizon-mod-vocab/src/wire/mod.rs`.

/// A buffer values are written to.
#[derive(Default)]
pub struct Writer(pub Vec<u8>);

impl Writer {
    pub fn u8(&mut self, v: u8) {
        self.0.push(v);
    }
    pub fn bool(&mut self, v: bool) {
        self.u8(u8::from(v));
    }
    pub fn u32(&mut self, v: u32) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    pub fn i32(&mut self, v: i32) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    pub fn u64(&mut self, v: u64) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    pub fn i64(&mut self, v: i64) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    pub fn u128(&mut self, v: u128) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    pub fn f32(&mut self, v: f32) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    pub fn f64(&mut self, v: f64) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    pub fn str(&mut self, v: &str) {
        self.u32(v.len() as u32);
        self.0.extend_from_slice(v.as_bytes());
    }
    pub fn opt_str(&mut self, v: Option<&str>) {
        match v {
            Some(v) => {
                self.u8(1);
                self.str(v);
            }
            None => self.u8(0),
        }
    }
    /// A `Vec<T>` header: the count, then the caller writes the items.
    pub fn list(&mut self, count: usize) {
        self.u32(count as u32);
    }
}

/// Why a buffer is not the value it was read as.
#[derive(Debug, PartialEq)]
pub enum WireError {
    Eof,
    Utf8,
    Tag(u32),
    Trailing,
}

impl std::fmt::Display for WireError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Eof => f.write_str("the data ends inside a value"),
            Self::Utf8 => f.write_str("a string is not UTF-8"),
            Self::Tag(t) => write!(f, "case {t} does not exist"),
            Self::Trailing => f.write_str("data left over after the value"),
        }
    }
}

/// A buffer values are read from, checked at every step.
pub struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    pub fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, at: 0 }
    }
    fn take(&mut self, n: usize) -> Result<&'a [u8], WireError> {
        let end = self.at.checked_add(n).ok_or(WireError::Eof)?;
        let slice = self.bytes.get(self.at..end).ok_or(WireError::Eof)?;
        self.at = end;
        Ok(slice)
    }
    pub fn u8(&mut self) -> Result<u8, WireError> {
        Ok(self.take(1)?[0])
    }
    pub fn bool(&mut self) -> Result<bool, WireError> {
        match self.u8()? {
            0 => Ok(false),
            1 => Ok(true),
            t => Err(WireError::Tag(u32::from(t))),
        }
    }
    pub fn u32(&mut self) -> Result<u32, WireError> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }
    pub fn i32(&mut self) -> Result<i32, WireError> {
        Ok(i32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }
    pub fn u64(&mut self) -> Result<u64, WireError> {
        Ok(u64::from_le_bytes(self.take(8)?.try_into().unwrap()))
    }
    pub fn i64(&mut self) -> Result<i64, WireError> {
        Ok(i64::from_le_bytes(self.take(8)?.try_into().unwrap()))
    }
    pub fn f32(&mut self) -> Result<f32, WireError> {
        Ok(f32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }
    pub fn f64(&mut self) -> Result<f64, WireError> {
        Ok(f64::from_le_bytes(self.take(8)?.try_into().unwrap()))
    }
    pub fn u128(&mut self) -> Result<u128, WireError> {
        Ok(u128::from_le_bytes(self.take(16)?.try_into().unwrap()))
    }
    pub fn str(&mut self) -> Result<&'a str, WireError> {
        let n = self.u32()? as usize;
        std::str::from_utf8(self.take(n)?).map_err(|_| WireError::Utf8)
    }
    pub fn opt_str(&mut self) -> Result<Option<&'a str>, WireError> {
        match self.u8()? {
            0 => Ok(None),
            1 => self.str().map(Some),
            t => Err(WireError::Tag(u32::from(t))),
        }
    }
    /// A list header: the count, checked against the smallest size one item
    /// could take so a hostile count cannot make the caller loop for it.
    pub fn list(&mut self, min_item_bytes: usize) -> Result<usize, WireError> {
        let n = self.u32()? as usize;
        if n.saturating_mul(min_item_bytes) > self.bytes.len() - self.at {
            return Err(WireError::Eof);
        }
        Ok(n)
    }
    pub fn rest_is_empty(&self) -> bool {
        self.at == self.bytes.len()
    }
}

/// The transport's reserved call ids (`protocol!` upstream). `RELEASE`
/// (0xFFFFFF01) releases a whole group; dropping the store does that here.
pub(crate) const INIT: u32 = 0xFFFF_FF00;
pub(crate) const HOST_RELEASE: u32 = 0xFFFF_FF02;
pub(crate) const HOST_LOG: u32 = 0xFFFF_FF03;
pub(crate) const CALLS: u32 = 0xFFFF_FF04;
/// A reply length saying the call was refused: the reason, a string, is at
/// the pointer.
pub(crate) const REFUSED: u32 = u32::MAX;

/// `Hooks::<name>` export id: FNV-1a 64 of the key, low 30 bits
/// (`gen-wire-names.rs` upstream — the same in every build).
pub(crate) fn hook_id(name: &str) -> u32 {
    let key = format!("Hooks::{name}");
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    for byte in key.bytes() {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    (hash as u32) & 0x3FFF_FFFF
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hook_ids_match_the_generated_dispatcher() {
        // Ids read from the SDK's generated `hook()` match (api 0.2).
        assert_eq!(hook_id("subscribed"), 0x0093_3253);
        assert_eq!(hook_id("gui_render_post"), 0x1780_24B2);
        assert_eq!(hook_id("tab_list_latency_draw"), 0x0473_06E5);
        assert_eq!(hook_id("tab_list_latency_width"), 0x271B_48A9);
        assert_eq!(hook_id("client_tick_pre"), 0x1239_65DE);
    }

    #[test]
    fn the_codec_round_trips_and_refuses_bad_bytes() {
        let mut w = Writer::default();
        w.str("hello");
        w.i32(-7);
        w.opt_str(None);
        w.bool(true);
        let mut r = Reader::new(&w.0);
        assert_eq!(r.str().unwrap(), "hello");
        assert_eq!(r.i32().unwrap(), -7);
        assert_eq!(r.opt_str().unwrap(), None);
        assert!(r.bool().unwrap());
        assert!(r.rest_is_empty());

        // A length past the buffer, a bad tag, invalid UTF-8, trailing bytes.
        assert_eq!(Reader::new(&[9, 0, 0, 0]).str(), Err(WireError::Eof));
        assert_eq!(Reader::new(&[2]).bool(), Err(WireError::Tag(2)));
        assert_eq!(Reader::new(&[1, 0, 0, 0, 0xff]).str(), Err(WireError::Utf8));
        let mut r = Reader::new(&[0]);
        r.u8().unwrap();
        assert!(r.rest_is_empty());
    }
}