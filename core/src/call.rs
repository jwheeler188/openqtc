use std::fmt;

const ALPHABET: &[u8; 37] = b" ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789";

/// Grid squares, and 0 for none.
const GRIDS: u64 = 32401;

/// A call sign with suffix (up to 7 characters and -0 to -15), packed in 6 bytes: 6 bits a character, then the suffix.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Call(u64);

impl Call {
    pub const NONE: Call = Call(0);

    pub fn parse(s: &str) -> Option<Call> {
        let (base, ssid) = s.split_once('-').unwrap_or((s, "0"));
        let ssid: u64 = ssid.parse().ok().filter(|&n| n <= 15)?;
        if base.is_empty() || base.len() > 7 {
            return None;
        }
        let mut v = 0u64;
        for i in 0..7 {
            let c = base.as_bytes().get(i).copied().unwrap_or(b' ').to_ascii_uppercase();
            if c == b' ' && i < base.len() {
                return None;
            }
            v = v << 6 | ALPHABET.iter().position(|&a| a == c)? as u64;
        }
        Some(Call(v << 4 | ssid))
    }
    /// Nobody's call sign: a bulletin asked for from this author means the list of files. A program that doesn't know files
    /// answers in words that it has no such bulletin.
    pub fn files() -> Call {
        Call::parse("FILES").unwrap()
    }
    /// The same for the HF bulletin board of a station with two radios, asked for on FM.
    pub fn board() -> Call {
        Call::parse("BOARD").unwrap()
    }
    /// The same call sign without its suffix: one operator.
    pub fn base(self) -> Call {
        Call(self.0 & !15)
    }
    pub fn to_bytes(self) -> [u8; 6] {
        self.0.to_be_bytes()[2..].try_into().unwrap()
    }
    /// To identify a station (97.119): the call sign in plain ASCII, then one byte with the top bit set and the suffix.
    pub fn to_text(self) -> Vec<u8> {
        let s = self.to_string();
        let mut o = s.split('-').next().unwrap().as_bytes().to_vec();
        o.push(0x80 | (self.0 & 15) as u8);
        o
    }
    /// The call sign at the start of `b`, and the bytes it took.
    pub fn from_text(b: &[u8]) -> Option<(Call, usize)> {
        let n = b.iter().take(8).position(|x| x & 0x80 != 0)?;
        let s = std::str::from_utf8(&b[..n]).ok()?;
        // must be written as we would
        let c = Call::parse(&format!("{s}-{}", b[n] & 0x7F)).filter(|c| c.to_text() == b[..=n])?;
        Some((c, n + 1))
    }
    /// Call sign and grid square in 7 bytes: digits to base 37, then the suffix, then the grid.
    pub fn with_grid(self, grid: u16) -> [u8; 7] {
        let v = (0..7).rev().fold(0u64, |a, i| a * 37 + (self.0 >> (4 + 6 * i) & 63));
        ((v * 16 + (self.0 & 15)) * GRIDS + u64::from(grid).min(GRIDS - 1)).to_be_bytes()[1..].try_into().unwrap()
    }
    pub fn read_with_grid(b: [u8; 7]) -> Option<(Call, u16)> {
        let mut v = b.iter().fold(0u64, |a, &x| a << 8 | u64::from(x));
        let grid = (v % GRIDS) as u16;
        v /= GRIDS;
        let ssid = v % 16;
        v /= 16;
        let mut o = ssid;
        for i in 0..7 {
            o |= v % 37 << (4 + 6 * i);
            v /= 37;
        }
        (v == 0).then_some(())?;
        Some((Call::from_bytes(&Call(o).to_bytes())?, grid))
    }
    pub fn from_bytes(b: &[u8]) -> Option<Call> {
        let v = b.get(..6)?.iter().fold(0u64, |a, &x| a << 8 | u64::from(x));
        let c = Call(v);
        // must be a call we would write ourselves
        (Call::parse(&c.to_string()) == Some(c)).then_some(c)
    }
    /// Three bytes that stand for a call sign where whoever reads them can check: the short code, and one that has nothing to do
    /// with it. Two calls in 16 million share them.
    pub fn mark(self) -> [u8; 3] {
        let mut h = 0x811C_9DC5u32;
        for b in self.to_bytes() {
            h = (h ^ u32::from(b)).wrapping_mul(0x0100_0193);
        }
        let c = self.code().to_be_bytes();
        [c[0], c[1], (h ^ h >> 8 ^ h >> 16 ^ h >> 24) as u8]
    }
    /// Two-byte short code used in neighbour lists and paths. Two calls can share one.
    pub fn code(self) -> u16 {
        let mut h = 0xFFFFu16;
        for b in self.to_bytes() {
            h ^= u16::from(b) << 8;
            for _ in 0..8 {
                h = if h & 0x8000 != 0 { h << 1 ^ 0x1021 } else { h << 1 };
            }
        }
        h
    }
}

impl fmt::Display for Call {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let mut s = String::new();
        for i in (0..7).rev() {
            let k = (self.0 >> (4 + 6 * i) & 63) as usize;
            s.push(*ALPHABET.get(k).unwrap_or(&b'?') as char);
        }
        write!(f, "{}", s.trim_end())?;
        if self.0 & 15 != 0 { write!(f, "-{}", self.0 & 15) } else { Ok(()) }
    }
}
impl fmt::Debug for Call {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "{self}")
    }
}
