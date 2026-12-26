//! Short text in fewer bytes: a fixed table predicts every next letter from the ones before, and an arithmetic coder spends
//! few bits on what was expected. Only whole numbers, so every machine gets the same answer. Not encryption: the method
//! and the table are published with the program, and any copy of it reads any message. docs/TEXT.md describes both.
//!
//! Version 1. The table must never change: a new one needs a new `Kind` marker on the air.
static MODEL: &[u8] = include_bytes!("text.model");

/// Contexts: the last 1 to 6 characters, the word so far, and the word so far with the word before it.
pub const CTX: usize = 8;
pub const SETS: usize = (CTX + 1) * 8;
pub const CONF: usize = 8;
pub const WEIGHTS: usize = SETS * CTX * CONF;
const END: u8 = b'\n';
const NEWLINE: u8 = 0x0B;

/// 256 * ln(p / (1 - p)) to p * 65536.
pub fn squash(x: i32) -> u32 {
    let x = x.clamp(-2047, 2047) + 2048;
    let (i, f) = ((x >> 7) as usize, x & 127);
    ((SQ[i] * (128 - f) + SQ[i + 1] * f + 64) >> 7) as u32
}
/// 65536 / (1 + e^(-x/2)) at x = -16 ... 16, kept inside 16..65520
const SQ: [i32; 33] = [22, 36, 60, 98, 162, 267, 439, 720, 1179, 1921, 3108, 4971, 7812, 11955, 17625, 24743, 32768, 40793, 47911, 53581, 57724, 60565, 62428, 63615, 64357, 64816, 65097, 65269, 65374, 65438, 65476, 65500, 65514];

/// Where the history stands: hashes of the contexts.
#[derive(Clone)]
pub struct Past { last: [u8; 6], word: u32, before: u32, case: u32 }
impl Default for Past {
    fn default() -> Self { Past { last: [END; 6], word: 0, before: 0, case: 0 } }
}
fn mix(h: u32, x: u32) -> u32 {
    let h = (h ^ x).wrapping_mul(0x9E37_79B1);
    h ^ h >> 15
}
impl Past {
    pub fn push(&mut self, c: u8) {
        let f = c.to_ascii_lowercase();
        self.last.copy_within(..5, 1);
        self.last[0] = f;
        if c.is_ascii_alphanumeric() || c == b'\'' || c >= 128 {
            self.word = mix(self.word.wrapping_add(1), f.into());
        } else if self.word != 0 {
            self.before = self.word;
            self.word = 0;
        }
        // upper, lower, or neither: the last three
        self.case = (self.case << 2 | if c.is_ascii_uppercase() { 1 } else if c.is_ascii_lowercase() { 2 } else { 0 }) & 63;
    }
    pub fn hashes(&self) -> [u32; CTX] {
        let mut o = [0; CTX];
        let mut h = 0u32;
        for i in 0..6 {
            h = mix(h.wrapping_add(i as u32 + 1), self.last[i].into());
            o[i] = h;
        }
        o[6] = mix(self.word ^ 0x5555, u32::from(self.last[0]));
        o[7] = mix(mix(self.word ^ 0xAAAA, self.before), u32::from(self.last[0]));
        o
    }
    /// Which question is being asked: the bits of this character so far. Capital or small is asked once, from the case of the
    /// characters before; after that both count as the same letter.
    pub fn node(&self, done: u32, n: u32) -> u32 {
        match n {
            2 if done == 1 << 2 | 1 => 0x100 | self.case,     // 7-bit, letters' half: capital or small?
            3.. if done >> (n - 2) == 0b101 => { let low = n - 3; (0b1010 << low) | done & ((1 << low) - 1) }
            _ => done,
        }
    }
}
/// (slot group, check) of one context's answer to one question
pub fn place(ctx: usize, h: u32, node: u32, bits: u32) -> (usize, u16) {
    let a = mix(mix(h, node), 0x1000 + ctx as u32);
    let b = a.wrapping_mul(0xD6E8_FEB9);
    ((a >> (32 - bits)) as usize, (b >> 26) as u16)
}
/// A table entry: 6 bits check, 3 bits confidence, 7 bits stretched probability (0 = empty)
pub fn entry(check: u16, conf: u16, st: i32) -> u16 { check << 10 | conf << 7 | ((st / 32).clamp(-63, 63) + 64) as u16 }
pub fn read(e: u16) -> (usize, i32) { ((e >> 7 & 7) as usize, ((e & 127) as i32 - 64) * 32) }

pub struct Table<'a> { pub slots: &'a [u8], pub weights: &'a [u8], pub bits: u32 }
impl<'a> Table<'a> {
    pub fn new(m: &'a [u8]) -> Self {
        let (w, s) = m.split_at(WEIGHTS * 2);
        Table { slots: s, weights: w, bits: (s.len() / 8).trailing_zeros() }
    }
    fn look(&self, ctx: usize, h: u32, node: u32) -> Option<(usize, i32)> {
        let (g, c) = place(ctx, h, node, self.bits);
        (0..4).map(|k| { let i = (g * 4 + k) * 2; u16::from_le_bytes([self.slots[i], self.slots[i + 1]]) }).find(|&e| e & 127 != 0 && e >> 10 == c).map(read)
    }
    /// What the table says about the next bit: per context, confidence and stretched probability; and the set of weights.
    pub fn ask(&self, h: &[u32; CTX], node: u32, n: u32) -> ([Option<(usize, i32)>; CTX], usize) {
        let mut o = [None; CTX];
        let mut best = 0;
        for i in 0..CTX {
            o[i] = self.look(i, h[i], node);
            if o[i].is_some() { best = i + 1; }
        }
        (o, best * 8 + n as usize)
    }
    fn chance(&self, h: &[u32; CTX], node: u32, n: u32) -> u32 {
        let (o, set) = self.ask(h, node, n);
        let mut x = 0i32;
        for (i, v) in o.iter().enumerate() {
            if let Some((c, s)) = v {
                let k = ((set * CTX + i) * CONF + c) * 2;
                x += i32::from(i16::from_le_bytes([self.weights[k], self.weights[k + 1]])) * s;
            }
        }
        squash(x >> 12)
    }
}

/// `bit(chance of a one)` codes or decodes one bit.
fn character(t: &Table, p: &mut Past, mut bit: impl FnMut(u32, u32) -> u32) -> u8 {
    let h = p.hashes();
    let mut done = 1;
    for n in 0..8 {
        done = done << 1 | bit(t.chance(&h, p.node(done, n), n), n);
    }
    p.push(done as u8);
    done as u8
}

/// None: send it as it is, this wouldn't be shorter (or has a vertical tab in it).
pub fn pack(text: &[u8]) -> Option<Vec<u8>> { pack_with(&Table::new(MODEL), text).filter(|p| p.len() < text.len()) }
pub fn pack_with(t: &Table, text: &[u8]) -> Option<Vec<u8>> {
    if text.iter().any(|&c| c == NEWLINE) { return None; }
    let (mut lo, mut hi, mut out, mut p) = (0u32, u32::MAX, vec![], Past::default());
    for c in text.iter().map(|&c| if c == END { NEWLINE } else { c }).chain([END]) {
        character(t, &mut p, |one, n| {
            let b = u32::from(c >> (7 - n) & 1);
            let mid = lo + ((u64::from(hi - lo) * u64::from(one)) >> 16) as u32;
            if b == 1 { hi = mid } else { lo = mid + 1 }
            while (lo ^ hi) >> 24 == 0 {
                out.push((hi >> 24) as u8);
                (lo, hi) = (lo << 8, hi << 8 | 255);
            }
            b
        });
    }
    // the fewest bytes that land inside lo..=hi when zeros follow
    for n in 0..=4 {
        let keep = if n == 0 { 0 } else { u32::MAX << (32 - 8 * n) };
        let v = if lo & !keep == 0 { lo } else { (lo & keep).wrapping_add(if n == 0 { 0 } else { 1 << (32 - 8 * n) }) };
        if v >= lo && v <= hi {
            out.extend(&v.to_be_bytes()[..n]);
            break;
        }
    }
    while out.last() == Some(&0) { out.pop(); }
    Some(out)
}
/// None: this isn't a packed text, or it is longer than `most` bytes.
pub fn unpack(b: &[u8], most: usize) -> Option<Vec<u8>> { unpack_with(&Table::new(MODEL), b, most) }
pub fn unpack_with(t: &Table, b: &[u8], most: usize) -> Option<Vec<u8>> {
    let mut it = b.iter().copied();
    let mut next = || u32::from(it.next().unwrap_or(0));
    let (mut lo, mut hi, mut x) = (0u32, u32::MAX, 0u32);
    for _ in 0..4 { x = x << 8 | next(); }
    let (mut out, mut p) = (vec![], Past::default());
    loop {
        let c = character(t, &mut p, |one, _| {
            let mid = lo + ((u64::from(hi - lo) * u64::from(one)) >> 16) as u32;
            let b = u32::from(x <= mid);
            if b == 1 { hi = mid } else { lo = mid + 1 }
            while (lo ^ hi) >> 24 == 0 {
                (lo, hi, x) = (lo << 8, hi << 8 | 255, x << 8 | next());
            }
            b
        });
        match c {
            END => return Some(out),
            _ if out.len() >= most => return None,
            NEWLINE => out.push(END),
            c => out.push(c),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn there_and_back(t: &[u8]) -> usize {
        let p = pack_with(&Table::new(MODEL), t).unwrap();
        assert_eq!(unpack(&p, t.len()).as_deref(), Some(t), "{:?}", String::from_utf8_lossy(t));
        p.len()
    }
    #[test]
    fn the_table_is_the_published_one() {
        // stations in the field have this table: these bytes must never change
        let mut h = 0xCBF2_9CE4_8422_2325u64;
        for &b in MODEL { h = (h ^ u64::from(b)).wrapping_mul(0x100_0000_01B3); }
        assert_eq!((MODEL.len(), h), (1057792, 0xb4ef8d98eefd423b));
        for (t, hex) in [("Hello!", "c2799109"), ("Good morning, QSL and 73 de N0CALL", "c625cd6f223cf06d97f8532d6c57982e"), ("Two lines\nGrüße", "48d7e84b4a87f9b76705aa6c2bd475")] {
            assert_eq!(pack(t.as_bytes()).unwrap().iter().map(|b| format!("{b:02x}")).collect::<String>(), hex, "{t}");
        }
    }
    #[test]
    fn plain_talk_takes_under_half() {
        for t in ["Hope to see you on the air soon", "Power is out here, running on battery", "PLEASE CALL ME WHEN YOU GET THIS", "What antenna are you using?"] {
            assert!(there_and_back(t.as_bytes()) * 2 < t.len(), "{t}");
        }
    }
    #[test]
    fn every_text_survives() {
        let mut r = crate::rng::Rng::new(3);
        for t in ["", " ", "\n", "\n\n", "a", "\0", "é", "日本語", "🙂🙂", "CQ CQ DE N0CALL"] { there_and_back(t.as_bytes()); }
        for i in 0..3000 {
            let n = r.below(120) as usize;
            let t: Vec<u8> = (0..n).map(|_| match i % 3 { 0 => r.next() as u8, 1 => b" etaoinshr\nETA.,7"[r.below(17) as usize], _ => 32 + (r.next() % 95) as u8 }).map(|c| if c == NEWLINE { b'x' } else { c }).collect();
            there_and_back(&t);
        }
        assert!(there_and_back("the radio is on ".repeat(200).as_bytes()) < 1600);
        assert_eq!(pack(b"a\x0bb"), None);
    }
    #[test]
    fn damaged_bytes_never_panic_or_run_away() {
        let mut r = crate::rng::Rng::new(4);
        for _ in 0..3000 {
            let b: Vec<u8> = (0..r.below(40)).map(|_| r.next() as u8).collect();
            assert!(unpack(&b, 300).map_or(true, |t| t.len() <= 300));
        }
        assert_eq!(unpack(&pack(b"a fairly long message").unwrap(), 5), None);
    }
}
