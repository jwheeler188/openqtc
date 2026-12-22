//! What must survive a power cut, as bytes. The caller writes it to disk whenever `Node::changes` has moved, and before
//! anything is sent: a receipt may only go out once the message it is for is safe.
use crate::{call::Call, wire::*};

pub(crate) struct Out(pub Vec<u8>);
impl Out {
    pub fn n(&mut self, v: usize) {
        self.0.extend((v as u32).to_be_bytes());
    }
    pub fn t(&mut self, v: u64) {
        self.0.extend(v.to_be_bytes());
    }
    pub fn call(&mut self, c: Call) {
        self.0.extend(c.to_bytes());
    }
    pub fn key(&mut self, k: &Key) {
        self.call(k.origin);
        self.0.push(u8::from(k.bulletin));
        self.0.extend(k.num.to_be_bytes());
    }
    pub fn msg(&mut self, m: &Msg) {
        self.bytes(&m.encode());
    }
    pub fn bytes(&mut self, b: &[u8]) {
        self.n(b.len());
        self.0.extend(b);
    }
}

pub(crate) struct In<'a>(pub &'a [u8]);
impl<'a> In<'a> {
    pub fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let (a, b) = self.0.split_at_checked(n)?;
        self.0 = b;
        Some(a)
    }
    pub fn u8(&mut self) -> Option<u8> {
        self.take(1).map(|b| b[0])
    }
    pub fn u16(&mut self) -> Option<u16> {
        self.take(2).map(|b| u16::from_be_bytes([b[0], b[1]]))
    }
    pub fn n(&mut self) -> Option<usize> {
        self.take(4).map(|b| u32::from_be_bytes(b.try_into().unwrap()) as usize)
    }
    pub fn t(&mut self) -> Option<u64> {
        self.take(8).map(|b| u64::from_be_bytes(b.try_into().unwrap()))
    }
    /// No call is stored as such: Call::NONE never is.
    pub fn call(&mut self) -> Option<Call> {
        self.take(6).and_then(Call::from_bytes)
    }
    pub fn key(&mut self) -> Option<Key> {
        Some(Key { origin: self.call()?, bulletin: self.u8()? != 0, num: self.u16()? })
    }
    pub fn bytes(&mut self) -> Option<&'a [u8]> {
        let n = self.n()?;
        self.take(n)
    }
    pub fn msg(&mut self) -> Option<Msg> {
        self.bytes().and_then(Msg::from_bytes)
    }
}

pub fn crc32(b: &[u8]) -> u32 {
    !b.iter().fold(!0u32, |c, x| (0..8).fold(c ^ u32::from(*x), |c, _| if c & 1 != 0 { c >> 1 ^ 0xEDB8_8320 } else { c >> 1 }))
}
