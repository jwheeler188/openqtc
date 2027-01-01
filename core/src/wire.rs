//! What goes over the air: frames on the home frequency, records inside a connection, and how long they take.
use crate::{call::Call, text};

// ---------------------------------------------------------------- airtime (Xara / VARA HF, 500 Hz broadcast)
/// The start signal before every broadcast. Measured: PTT to first data 1.36 s.
pub const LEAD_MS: u64 = 1360;
/// (bytes a piece carries, milliseconds) for the three speeds a broadcast can use. From xara's level tables.
pub const PIECES: [(usize, u64); 3] = [(9, 5380), (22, 4950), (43, 4290)];
const MAX_PIECES: usize = 18;

fn pieces(total: usize, field: usize) -> usize {
    (total + 1).saturating_sub(field).div_ceil(field - 1) + 1
}
/// Speed (0-2), number of pieces and time for a broadcast of `n` bytes, chosen as xara does (kiss.rs `choose_level`).
pub fn broadcast(n: usize) -> Option<(usize, usize, u64)> {
    let total = n + 1; // xara's header byte
    let k = (0..2).find(|&k| pieces(total, PIECES[k].0) <= 2).unwrap_or(2);
    let c = if total <= PIECES[k].0 { 1 } else { pieces(total, PIECES[k].0) };
    (c <= MAX_PIECES).then(|| (k, c, LEAD_MS + c as u64 * PIECES[k].1))
}
/// Below 16 bytes xara picks its slowest speed and two pieces (10.8 s); 16 to 21 bytes go as one piece (5 s).
pub const PAD_TO: usize = 16;
/// The largest frame that is one piece.
pub const ONE_PIECE: usize = 21;

// ---------------------------------------------------------------- messages
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash, PartialOrd, Ord)]
pub enum Kind {
    Private = 0,
    /// "Your message n arrived": body = its number.
    Receipt = 1,
    Bulletin = 2,
}

/// Set beside the kind when the text is packed. Programs up to beta 14 don't know such a kind.
const PACKED: u8 = 8;
/// Up to this age in minutes a brief message carries only the low byte of its time. The addressee's clock may then be up to
/// AHEAD minutes behind the author's, or 255 - AHEAD - FRESH ahead of it.
const FRESH: u32 = 200;
const AHEAD: u32 = 28;
/// No packed text is longer than this.
pub const MOST: usize = 4096;

/// Never repeats: the call it was written at, bulletin or not, and a counter.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
pub struct Key {
    pub origin: Call,
    pub bulletin: bool,
    pub num: u16,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Msg {
    pub kind: Kind,
    /// Raised when the author sends it again after no receipt came: relays treat it as new, the addressee doesn't.
    pub attempt: u8,
    pub origin: Call,
    pub num: u16,
    /// Minutes since the network's epoch.
    pub created: u32,
    pub dst: Call,
    /// Short codes of the stations that have had it, the author first.
    pub path: Vec<u16>,
    pub body: Vec<u8>,
}

impl Msg {
    pub fn key(&self) -> Key {
        Key { origin: self.origin, bulletin: self.kind == Kind::Bulletin, num: self.num }
    }
    /// Names one attempt of one message in receipts of handover.
    pub fn tag(&self) -> [u8; 3] {
        let mut h = 0x811C_9DC5u32;
        for b in self.origin.to_bytes().into_iter().chain(self.num.to_be_bytes()).chain([self.kind as u8, self.attempt]) {
            h = (h ^ u32::from(b)).wrapping_mul(0x0100_0193);
        }
        let h = h ^ h >> 24;
        [h as u8, (h >> 8) as u8, (h >> 16) as u8]
    }
    pub fn encode(&self) -> Vec<u8> {
        self.encode_with(None)
    }
    /// The text as fewer bytes (`text::pack`), if that helps. A receipt has none.
    pub fn packed(&self) -> Option<Vec<u8>> {
        if self.kind == Kind::Receipt || self.body.len() > MOST { None } else { text::pack(&self.body) }
    }
    /// `packed`: what `packed` gave, only for stations that read it.
    pub fn encode_with(&self, packed: Option<&[u8]>) -> Vec<u8> {
        let body = packed.unwrap_or(&self.body);
        let mut o = vec![self.kind as u8 | if packed.is_some() { PACKED } else { 0 } | self.attempt << 4];
        o.extend(self.origin.to_bytes());
        o.extend(self.num.to_be_bytes());
        o.extend(&self.created.to_be_bytes()[1..]);
        if self.kind != Kind::Bulletin {
            o.extend(self.dst.to_bytes());
        }
        o.push(self.path.len() as u8);
        for p in &self.path {
            o.extend(p.to_be_bytes());
        }
        o.extend((body.len() as u16).to_be_bytes());
        o.extend(body);
        o
    }
    /// From its author straight to the addressee, who are both in the frame already: 4 bytes and the text. `minute`: the time
    /// now, for a message that goes at once; without it, or when the message is older than `FRESH`, 2 bytes more. Every try gives
    /// the same bytes, so that a modem can add up copies that failed.
    /// None: this message needs the long form.
    pub fn brief(&self, packed: Option<&[u8]>, minute: Option<u32>) -> Option<Vec<u8>> {
        let receipt = self.kind == Kind::Receipt;
        // zeros at the end can't be told from the filling of a short frame
        if self.kind == Kind::Bulletin || self.path != [self.origin.code()] || self.attempt > 15 || receipt && self.body.len() != 2 || packed.is_none() && !receipt && self.body.last() == Some(&0) {
            return None;
        }
        let fresh = minute.and_then(|m| m.checked_sub(self.created)).is_some_and(|a| a <= FRESH);
        let mut o = vec![u8::from(receipt) | if packed.is_some() { 2 } else { 0 } | if fresh { 0 } else { 4 } | self.attempt << 4];
        o.extend(self.num.to_be_bytes());
        o.extend(&self.created.to_be_bytes()[if fresh { 3 } else { 1 }..]);
        o.extend(packed.unwrap_or(&self.body));
        Some(o)
    }
    pub fn from_brief(b: &[u8], from: Call, to: Call, minute: u32) -> Option<Msg> {
        let mut r = Rd(b);
        let (h, num) = (r.u8()?, r.u16()?);
        let created = if h & 4 != 0 {
            r.u24()?
        } else {
            // the last minute with this low byte, up to AHEAD from now: the author's clock may be ahead of ours
            let end = minute + AHEAD;
            end.saturating_sub(end.wrapping_sub(r.u8()?.into()) & 255)
        };
        let (kind, body) = match h & 11 {
            0 => (Kind::Private, r.0[..r.0.len() - r.0.iter().rev().take_while(|b| **b == 0).count()].to_vec()),
            1 => (Kind::Receipt, r.take(2)?.to_vec()),
            2 => (Kind::Private, text::unpack(r.0, MOST)?),
            _ => return None,
        };
        Some(Msg { kind, attempt: h >> 4, origin: from, num, created, dst: to, path: vec![from.code()], body })
    }
    pub fn from_bytes(b: &[u8]) -> Option<Msg> {
        Msg::decode(&mut Rd(b))
    }
    fn decode(r: &mut Rd) -> Option<Msg> {
        let h = r.u8()?;
        let kind = [Kind::Private, Kind::Receipt, Kind::Bulletin].get(usize::from(h & 15 & !PACKED)).copied()?;
        let origin = r.call()?;
        let num = r.u16()?;
        let created = u32::from(r.u8()?) << 16 | u32::from(r.u16()?);
        let dst = if kind == Kind::Bulletin { Call::NONE } else { r.call()? };
        let path = (0..r.u8()?).map(|_| r.u16()).collect::<Option<_>>()?;
        let n = r.u16()?;
        let b = r.take(n as usize)?;
        let body = if h & PACKED != 0 { text::unpack(b, MOST)? } else { b.to_vec() };
        Some(Msg { kind, attempt: h >> 4, origin, num, created, dst, path, body })
    }
}

pub(crate) struct Rd<'a>(pub &'a [u8]);
impl<'a> Rd<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        if self.0.len() < n {
            return None;
        }
        let (a, b) = self.0.split_at(n);
        self.0 = b;
        Some(a)
    }
    fn u8(&mut self) -> Option<u8> {
        self.take(1).map(|b| b[0])
    }
    fn u16(&mut self) -> Option<u16> {
        self.take(2).map(|b| u16::from_be_bytes([b[0], b[1]]))
    }
    fn u24(&mut self) -> Option<u32> {
        Some(u32::from(self.u8()?) << 16 | u32::from(self.u16()?))
    }
    fn u32(&mut self) -> Option<u32> {
        Some(u32::from(self.u16()?) << 16 | u32::from(self.u16()?))
    }
    fn item(&mut self) -> Option<Item> {
        let (origin, num, created, size, n) = (self.call()?, self.u16()?, self.u24()?, self.u16()?, self.u8()?);
        Some(Item { origin, num, created, size, title: String::from_utf8_lossy(self.take(n.into())?).into_owned() })
    }
    fn call(&mut self) -> Option<Call> {
        self.take(6).and_then(Call::from_bytes)
    }
}

// ---------------------------------------------------------------- frames on the home frequency
/// One entry of a beacon's neighbour list: short code, signal in dB (-16 to 15), age step (0 = under 15 min ... 7).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Heard {
    pub code: u16,
    pub snr: i8,
    pub age: u8,
}

pub const F_ATTENDED: u8 = 1;
pub const F_RELAY: u8 = 2;
/// In a beacon: reads packed text and the brief frames. (In `Frame::Direct` this bit is `F_WIDE`.)
pub const F_BRIEF: u8 = 4;
/// This station stays on its home frequency: it can't meet anybody on a channel.
pub const F_STAYS: u8 = 8;
/// Takes messages in parts (`Frame::Part`).
pub const F_PARTS: u8 = 16;
/// The beacon introduces a station.
const F_INTRO: u8 = 32;

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Frame {
    /// `boards`: a one-byte sum of the bulletins held; different from ours = something to exchange.
    Beacon { from: Call, grid: u16, flags: u8, seq: u8, boards: u8, heard: Vec<Heard>,
        /// Another station in full, call sign and grid: from then on its short code says enough.
        intro: Option<(Call, u16)> },
    Invite { from: Call, to: Call, id: u8, channels: [u8; 3], size: u16 },
    Accept { from: Call, to: Call, id: u8, channel: u8 },
    Decline { from: Call, to: Call, id: u8 },
    Data { from: Call, to: Call, msg: Msg },
    /// `ok` false: "I had that one and passed it on: keep yours, try another station".
    Ack { from: Call, to: Call, tag: [u8; 3], ok: bool },
    Query { from: Call, target: Call, origin: u16, id: u8, hops: u8, cost: u16 },
    Route { from: Call, to: Call, target: u16, origin: u16, id: u8, cost: u16 },
    /// "I'll send new bulletins to everyone on this channel, for about `secs` seconds." `boards` as in the beacon.
    Call { from: Call, channel: u8, secs: u16, boards: u8 },
    /// Part `part` of `parts` of a bulletin, on the announced channel.
    Post { from: Call, tag: [u8; 3], part: u8, parts: u8, body: Vec<u8> },
    /// An operator asks for a direct connection on this frequency (in 100 Hz). Answered by Accept with channel `DIRECT`, or
    /// Decline.
    Direct { from: Call, to: Call, id: u8, freq: u32, flags: u8 },
    /// Part `part` of `parts` of an encoded message, on the home frequency. `ask`: now say what you have.
    Part { from: Call, to: Call, tag: [u8; 3], part: u8, parts: u8, ask: bool, body: Vec<u8> },
    /// The parts of that message that are here, one bit each. With tag 0, as the answer to an invitation: "I stay on this
    /// frequency, send it in parts".
    Got { from: Call, to: Call, tag: [u8; 3], have: u8 },
    /// A message from its author straight to the addressee (`Msg::brief`), who is named by `Call::mark`. Only for stations with
    /// F_BRIEF. `named` makes a `Data` of it.
    Brief { from: Call, to: [u8; 3], msg: Vec<u8> },
    /// The same in parts.
    BriefPart { from: Call, to: [u8; 3], tag: [u8; 3], part: u8, parts: u8, ask: bool, body: Vec<u8> },
}

/// Flag of `Frame::Direct` besides F_ATTENDED: 2300 Hz.
pub const F_WIDE: u8 = 4;
/// Stands for the frequency in a `Frame::Direct` where a channel number is expected.
pub const DIRECT: u8 = 255;

/// Bytes of a bulletin in one Post: six pieces, 27 s, under the 30 s many stations allow for one transmission.
pub const POST_BYTES: usize = 236;
/// The most parts a message on the home frequency may have, and the longest text that surely fits, whoever sends it on.
pub const MAX_PARTS: usize = 8;
pub const PARTS_BODY: usize = 150;
/// The largest frame that is two pieces at the middle speed.
pub const TWO_PIECES: usize = 2 * PIECES[1].0 - 2 - 1;
/// Tag of a `Frame::Got` that answers an invitation.
pub const STAYS: [u8; 3] = [0; 3];
/// Bytes of a message in one part from this station: the frame is two pieces at the middle speed (11.3 s), the longest that
/// still gets through at -8 dB.
pub fn part_bytes(from: Call) -> usize {
    TWO_PIECES - (1 + from.to_text().len() + 6 + 3 + 1)
}
pub fn brief_part_bytes(from: Call) -> usize {
    part_bytes(from) + 3
}

impl Frame {
    /// "Where are you?", answered with an early beacon. A `Route` that belongs to no question: versions before this one drop it.
    pub fn ask_place(from: Call, to: Call) -> Frame {
        Frame::Route { from, to, target: to.code(), origin: 0, id: 0, cost: u16::MAX }
    }
    pub fn asks_place(&self) -> bool {
        matches!(self, Frame::Route { to, target, origin: 0, id: 0, cost: u16::MAX, .. } if *target == to.code())
    }
    pub fn from(&self) -> Call {
        match self {
            Frame::Beacon { from, .. } | Frame::Invite { from, .. } | Frame::Accept { from, .. } | Frame::Decline { from, .. }
            | Frame::Data { from, .. } | Frame::Ack { from, .. } | Frame::Query { from, .. } | Frame::Route { from, .. }
            | Frame::Call { from, .. } | Frame::Post { from, .. } | Frame::Direct { from, .. } | Frame::Part { from, .. }
            | Frame::Got { from, .. } | Frame::Brief { from, .. } | Frame::BriefPart { from, .. } => *from,
        }
    }
    pub fn to(&self) -> Option<Call> {
        match self {
            Frame::Invite { to, .. } | Frame::Accept { to, .. } | Frame::Decline { to, .. } | Frame::Data { to, .. }
            | Frame::Ack { to, .. } | Frame::Route { to, .. } | Frame::Direct { to, .. } | Frame::Part { to, .. }
            | Frame::Got { to, .. } => Some(*to),
            _ => None,
        }
    }
    /// A `Data` frame, with the text packed or not.
    pub fn data(from: Call, to: Call, msg: &Msg, packed: Option<&[u8]>) -> Vec<u8> {
        let mut o = vec![0x24];
        o.extend(from.to_text());
        o.extend(to.to_bytes());
        o.extend(msg.encode_with(packed));
        o
    }
    /// With the addressee of a brief frame in full, if `who` knows whose mark that is. `minute`: the time now.
    pub fn named(self, minute: u32, who: impl Fn([u8; 3]) -> Option<Call>) -> Frame {
        match self {
            Frame::Brief { from, to, msg } => match who(to).and_then(|c| Some((c, Msg::from_brief(&msg, from, c, minute)?))) {
                Some((to, msg)) => Frame::Data { from, to, msg },
                None => Frame::Brief { from, to, msg },
            },
            Frame::BriefPart { from, to, tag, part, parts, ask, body } => match who(to) {
                Some(to) => Frame::Part { from, to, tag, part, parts, ask, body },
                None => Frame::BriefPart { from, to, tag, part, parts, ask, body },
            },
            f => f,
        }
    }
    /// What kind of transmission this is, in a word.
    pub fn what(&self) -> &'static str {
        match self {
            Frame::Beacon { .. } => "beacon",
            Frame::Data { .. } | Frame::Part { .. } | Frame::Brief { .. } | Frame::BriefPart { .. } => "message",
            Frame::Ack { .. } | Frame::Got { .. } => "receipt",
            Frame::Call { .. } | Frame::Post { .. } => "bulletin",
            _ => "call",
        }
    }
    /// Neighbours that fit in a beacon of one piece: three, or two with a call sign of six or seven characters.
    /// An introduction takes the place of two of them.
    pub fn room(me: Call, intro: bool) -> usize {
        ((ONE_PIECE - 6 - me.to_text().len() - if intro { 7 } else { 0 }) / 3).min(3)
    }
    pub fn encode(&self) -> Vec<u8> {
        let mut o = Vec::with_capacity(24);
        let head = |o: &mut Vec<u8>, t: u8, a: &Call| {
            o.push(0x20 | t); // version 2
            // who is sending, readable for everybody
            o.extend(a.to_text());
        };
        match self {
            Frame::Beacon { from, grid, flags, seq, boards, heard, intro } => {
                head(&mut o, 0, from);
                let heard = &heard[..heard.len().min(Frame::room(*from, intro.is_some()))];
                o.extend(grid.to_be_bytes());
                o.extend([flags & 0x1F | if intro.is_some() { F_INTRO } else { 0 } | (heard.len() as u8) << 6, *seq, *boards]);
                for h in heard {
                    o.extend(h.code.to_be_bytes());
                    o.push(((h.snr.clamp(-16, 15) + 16) as u8) << 3 | h.age.min(7));
                }
                if let Some((c, g)) = intro {
                    o.extend(c.with_grid(*g));
                }
            }
            Frame::Invite { from, to, id, channels, size } => {
                head(&mut o, 1, from);
                o.extend(to.to_bytes());
                o.push(*id);
                o.extend(channels);
                o.extend(size.to_be_bytes());
            }
            Frame::Accept { from, to, id, channel } => {
                head(&mut o, 2, from);
                o.extend(to.to_bytes());
                o.extend([*id, *channel]);
            }
            Frame::Decline { from, to, id } => {
                head(&mut o, 3, from);
                o.extend(to.to_bytes());
                o.push(*id);
            }
            Frame::Data { from, to, msg } => {
                head(&mut o, 4, from);
                o.extend(to.to_bytes());
                o.extend(msg.encode());
            }
            Frame::Ack { from, to, tag, ok } => {
                head(&mut o, 5, from);
                o.extend(to.to_bytes());
                o.extend(tag);
                o.push(u8::from(*ok));
            }
            Frame::Query { from, target, origin, id, hops, cost } => {
                head(&mut o, 6, from);
                o.extend(target.to_bytes());
                o.extend(origin.to_be_bytes());
                o.extend([*id, *hops]);
                o.extend(cost.to_be_bytes());
            }
            Frame::Route { from, to, target, origin, id, cost } => {
                head(&mut o, 7, from);
                o.extend(to.to_bytes());
                o.extend(target.to_be_bytes());
                o.extend(origin.to_be_bytes());
                o.push(*id);
                o.extend(cost.to_be_bytes());
            }
            Frame::Call { from, channel, secs, boards } => {
                head(&mut o, 8, from);
                o.push(*channel);
                o.extend(secs.to_be_bytes());
                o.push(*boards);
            }
            Frame::Post { from, tag, part, parts, body } => {
                head(&mut o, 9, from);
                o.extend(tag);
                o.push(part << 4 | parts);
                o.push(body.len() as u8);
                o.extend(body);
            }
            Frame::Direct { from, to, id, freq, flags } => {
                head(&mut o, 10, from);
                o.extend(to.to_bytes());
                o.push(*id);
                o.extend(&freq.to_be_bytes()[1..]);
                o.push(*flags);
            }
            Frame::Part { from, to, tag, part, parts, ask, body } => {
                head(&mut o, 11, from);
                o.extend(to.to_bytes());
                o.extend(tag);
                o.push(u8::from(*ask) << 7 | (part & 7) << 3 | (parts - 1) & 7);
                o.extend(body);
            }
            Frame::Got { from, to, tag, have } => {
                head(&mut o, 12, from);
                o.extend(to.to_bytes());
                o.extend(tag);
                o.push(*have);
            }
            Frame::Brief { from, to, msg } => {
                head(&mut o, 13, from);
                o.extend(to);
                o.extend(msg);
            }
            Frame::BriefPart { from, to, tag, part, parts, ask, body } => {
                head(&mut o, 14, from);
                o.extend(to);
                o.extend(tag);
                o.push(u8::from(*ask) << 7 | (part & 7) << 3 | (parts - 1) & 7);
                o.extend(body);
            }
        }
        while o.len() < PAD_TO {
            o.push(0);
        }
        o
    }
    pub fn decode(b: &[u8]) -> Option<Frame> {
        let mut r = Rd(b);
        let t = r.u8()?;
        if t >> 4 != 2 {
            return None;
        }
        let (from, n) = Call::from_text(r.0)?;
        r.take(n)?;
        Some(match t & 15 {
            0 => {
                let grid = r.u16()?;
                let (f, seq, boards) = (r.u8()?, r.u8()?, r.u8()?);
                let heard = (0..f >> 6)
                    .map(|_| {
                        let (code, x) = (r.u16()?, r.u8()?);
                        Some(Heard { code, snr: (x >> 3) as i8 - 16, age: x & 7 })
                    })
                    .collect::<Option<_>>()?;
                let intro = if f & F_INTRO != 0 { Some(Call::read_with_grid(r.take(7)?.try_into().unwrap())?) } else { None };
                Frame::Beacon { from, grid, flags: f & 0x1F, seq, boards, heard, intro }
            }
            1 => Frame::Invite { from, to: r.call()?, id: r.u8()?, channels: [r.u8()?, r.u8()?, r.u8()?], size: r.u16()? },
            2 => Frame::Accept { from, to: r.call()?, id: r.u8()?, channel: r.u8()? },
            3 => Frame::Decline { from, to: r.call()?, id: r.u8()? },
            4 => Frame::Data { from, to: r.call()?, msg: Msg::decode(&mut r)? },
            5 => Frame::Ack { from, to: r.call()?, tag: [r.u8()?, r.u8()?, r.u8()?], ok: r.u8()? != 0 },
            6 => Frame::Query { from, target: r.call()?, origin: r.u16()?, id: r.u8()?, hops: r.u8()?, cost: r.u16()? },
            8 => Frame::Call { from, channel: r.u8()?, secs: r.u16()?, boards: r.u8()? },
            9 => {
                let tag = [r.u8()?, r.u8()?, r.u8()?];
                let (p, n) = (r.u8()?, r.u8()?);
                Frame::Post { from, tag, part: p >> 4, parts: p & 15, body: r.take(n.into())?.to_vec() }
            }
            10 => Frame::Direct { from, to: r.call()?, id: r.u8()?, freq: r.u24()?, flags: r.u8()? },
            11 => {
                let (to, tag, x) = (r.call()?, [r.u8()?, r.u8()?, r.u8()?], r.u8()?);
                Frame::Part { from, to, tag, part: x >> 3 & 7, parts: (x & 7) + 1, ask: x & 128 != 0, body: r.0.to_vec() }
            }
            12 => Frame::Got { from, to: r.call()?, tag: [r.u8()?, r.u8()?, r.u8()?], have: r.u8()? },
            13 => Frame::Brief { from, to: [r.u8()?, r.u8()?, r.u8()?], msg: r.0.to_vec() },
            14 => {
                let (to, tag, x) = ([r.u8()?, r.u8()?, r.u8()?], [r.u8()?, r.u8()?, r.u8()?], r.u8()?);
                Frame::BriefPart { from, to, tag, part: x >> 3 & 7, parts: (x & 7) + 1, ask: x & 128 != 0, body: r.0.to_vec() }
            }
            7 => Frame::Route { from, to: r.call()?, target: r.u16()?, origin: r.u16()?, id: r.u8()?, cost: r.u16()? },
            _ => return None,
        })
    }
}

// ---------------------------------------------------------------- records inside a connection
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Rec {
    /// The newest bulletin number held from each author.
    Boards(Vec<(Call, u16)>),
    Msg(Msg),
    Ack { tag: [u8; 3], ok: bool },
    /// Your turn.
    Over,
    Bye,
    // the rest only in a direct connection, where both sides send whenever they like
    /// Who is sending, in plain text: at least every ten minutes.
    Id(Call),
    Say(String),
    /// Which bulletins do you have?
    List,
    Listing(Vec<Item>),
    Get { origin: Call, num: u16 },
    /// A bulletin that was asked for.
    Page(Msg),
    Offer { name: String, size: u32, sum: u32 },
    /// Answer to an offer.
    Take(bool),
    Chunk { at: u32, data: Vec<u8> },
    /// The whole file is here and undamaged, or not.
    Done(bool),
    /// Some of the files that can be fetched, and whether there are more. Only as the answer to `Get` of `Call::files()`:
    /// programs up to beta 19 would take it, and `Fetch`, for another language and hang up.
    Files { more: bool, files: Vec<File> },
    /// Send me this file, from `at` on if its sum is this one: the rest of what I have. The answer is an `Offer` that needs
    /// no `Take`, then the pieces.
    Fetch { num: u16, at: u32, sum: u32 },
    /// Please put this on your HF bulletin board. Only to a station that has listed that board (`Get` of `Call::board()`): others would
    /// take it for another language.
    Post(String),
}

/// A file that can be fetched.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct File {
    pub num: u16,
    pub size: u32,
    pub name: String,
}

/// A line of a bulletin board's contents.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Item {
    pub origin: Call,
    pub num: u16,
    pub created: u32,
    pub size: u16,
    pub title: String,
}

impl Rec {
    /// For a station that reads packed text.
    pub fn encode_packed(&self) -> Vec<u8> {
        let (t, body) = match self {
            Rec::Msg(m) => (2, m.encode_with(m.packed().as_deref())),
            Rec::Page(m) => (11, m.encode_with(m.packed().as_deref())),
            Rec::Say(s) if s.len() <= MOST => match text::pack(s.as_bytes()) {
                Some(p) => (16, p),
                None => return self.encode(),
            },
            _ => return self.encode(),
        };
        [&[t][..], &(body.len() as u16).to_be_bytes(), &body].concat()
    }
    pub fn encode(&self) -> Vec<u8> {
        let (t, body) = match self {
            Rec::Boards(v) => (1, v.iter().flat_map(|(c, n)| c.to_bytes().into_iter().chain(n.to_be_bytes())).collect()),
            Rec::Msg(m) => (2, m.encode()),
            Rec::Ack { tag, ok } => (3, [&tag[..], &[u8::from(*ok)]].concat()),
            Rec::Over => (4, vec![]),
            Rec::Bye => (5, vec![]),
            Rec::Id(c) => (6, format!("DE {c}").into_bytes()),
            Rec::Say(s) => (7, s.as_bytes().to_vec()),
            Rec::List => (8, vec![]),
            Rec::Listing(v) => (9, v.iter().flat_map(|i| {
                let t = i.title.as_bytes();
                [&i.origin.to_bytes()[..], &i.num.to_be_bytes(), &i.created.to_be_bytes()[1..], &i.size.to_be_bytes(), &[t.len() as u8], t].concat()
            }).collect()),
            Rec::Get { origin, num } => (10, [&origin.to_bytes()[..], &num.to_be_bytes()].concat()),
            Rec::Page(m) => (11, m.encode()),
            Rec::Offer { name, size, sum } => (12, [&size.to_be_bytes()[..], &sum.to_be_bytes(), name.as_bytes()].concat()),
            Rec::Take(ok) => (13, vec![u8::from(*ok)]),
            Rec::Chunk { at, data } => (14, [&at.to_be_bytes()[..], data].concat()),
            Rec::Done(ok) => (15, vec![u8::from(*ok)]),
            Rec::Files { more, files } => (17, std::iter::once(u8::from(*more)).chain(files.iter().flat_map(|f| {
                let n = f.name.as_bytes();
                [&f.num.to_be_bytes()[..], &f.size.to_be_bytes()[1..], &[n.len() as u8], n].concat()
            })).collect()),
            Rec::Post(s) => (19, s.as_bytes().to_vec()),
            Rec::Fetch { num, at, sum } => (18, [&num.to_be_bytes()[..], &at.to_be_bytes(), &sum.to_be_bytes()].concat()),
        };
        let mut o = vec![t];
        o.extend((body.len() as u16).to_be_bytes());
        o.extend(body);
        o
    }
    /// Takes one whole record off the front of `buf`. Err: this isn't our protocol.
    pub fn take(buf: &mut Vec<u8>) -> Result<Option<Rec>, ()> {
        if buf.len() < 3 {
            return Ok(None);
        }
        let n = usize::from(u16::from_be_bytes([buf[1], buf[2]]));
        if buf.len() < 3 + n {
            return Ok(None);
        }
        let all: Vec<u8> = buf.drain(..3 + n).collect();
        let mut r = Rd(&all[3..]);
        let rec = match all[0] {
            1 => {
                let mut v = vec![];
                while !r.0.is_empty() {
                    v.push((r.call().ok_or(())?, r.u16().ok_or(())?));
                }
                Rec::Boards(v)
            }
            2 => Rec::Msg(Msg::decode(&mut r).ok_or(())?),
            3 => {
                let b = r.take(4).ok_or(())?;
                Rec::Ack { tag: [b[0], b[1], b[2]], ok: b[3] != 0 }
            }
            4 => Rec::Over,
            5 => Rec::Bye,
            6 => Rec::Id(std::str::from_utf8(r.0).ok().and_then(|s| s.strip_prefix("DE ")).and_then(Call::parse).ok_or(())?),
            7 => Rec::Say(String::from_utf8_lossy(r.0).into_owned()),
            8 => Rec::List,
            9 => {
                let mut v = vec![];
                while !r.0.is_empty() {
                    v.push(r.item().ok_or(())?);
                }
                Rec::Listing(v)
            }
            10 => Rec::Get { origin: r.call().ok_or(())?, num: r.u16().ok_or(())? },
            11 => Rec::Page(Msg::decode(&mut r).ok_or(())?),
            12 => Rec::Offer { size: r.u32().ok_or(())?, sum: r.u32().ok_or(())?, name: String::from_utf8_lossy(r.0).into_owned() },
            13 => Rec::Take(r.u8().ok_or(())? != 0),
            14 => Rec::Chunk { at: r.u32().ok_or(())?, data: r.0.to_vec() },
            15 => Rec::Done(r.u8().ok_or(())? != 0),
            16 => Rec::Say(String::from_utf8_lossy(&text::unpack(r.0, MOST).ok_or(())?).into_owned()),
            17 => {
                let (more, mut files) = (r.u8().ok_or(())? != 0, vec![]);
                while !r.0.is_empty() {
                    let (num, s) = (r.u16().ok_or(())?, r.take(3).ok_or(())?);
                    let size = u32::from_be_bytes([0, s[0], s[1], s[2]]);
                    let n = usize::from(r.u8().ok_or(())?);
                    files.push(File { num, size, name: String::from_utf8_lossy(r.take(n).ok_or(())?).into_owned() });
                }
                Rec::Files { more, files }
            }
            19 => Rec::Post(String::from_utf8_lossy(r.0).into_owned()),
            18 => Rec::Fetch { num: r.u16().ok_or(())?, at: r.u32().ok_or(())?, sum: r.u32().ok_or(())? },
            _ => return Err(()),
        };
        Ok(Some(rec))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn c(s: &str) -> Call {
        Call::parse(s).unwrap()
    }
    #[test]
    fn airtime_matches_xara() {
        // (bytes given to xara incl. its header, speed, pieces) as printed by xara's own tables on 2026-12-21
        for (total, l, n) in [(14, 0, 2), (16, 0, 2), (17, 1, 1), (22, 1, 1), (23, 1, 2), (40, 1, 2), (60, 2, 2), (100, 2, 3), (150, 2, 4), (200, 2, 5), (256, 2, 7), (280, 2, 7)] {
            let (k, p, _) = broadcast(total - 1).unwrap();
            assert_eq!((k, p), (l, n), "{total} bytes");
        }
        assert!(broadcast(2000).is_none());
    }
    #[test]
    fn calls() {
        for s in ["W5PL", "W5PL-6", "Q0LEG-10", "AB1CDEF-15", "K1A"] {
            assert_eq!(c(s).to_string(), s);
            assert_eq!(Call::from_bytes(&c(s).to_bytes()), Some(c(s)));
            assert_eq!(Call::from_text(&c(s).to_text()), Some((c(s), c(s).to_text().len())));
        }
        for s in ["", "W5PL-16", "TOOLONG1", "W5 PL", "W5@L"] {
            assert_eq!(Call::parse(s), None, "{s}");
        }
        assert_eq!(Call::from_bytes(&[0xFF; 6]), None);
        assert_eq!(c("W5PL-6").to_text(), *b"W5PL\x86");
        for b in [&b""[..], b"W5PL", b"\x80", b"w5pl\x80", b"W5PL\x90", b"W5-1\x80", b"TOOLONG1\x80"] {
            assert_eq!(Call::from_text(b), None, "{b:?}");
        }
    }
    #[test]
    fn files_round_trip() {
        let v = vec![File { num: 65535, size: 200_000, name: "Plan für 40 m.txt".into() }, File { num: 0, size: 1, name: "a".into() }];
        for r in [Rec::Files { more: true, files: v }, Rec::Files { more: false, files: vec![] }, Rec::Fetch { num: 7, at: 199_999, sum: u32::MAX }] {
            let mut b = r.encode();
            assert_eq!(Rec::take(&mut b), Ok(Some(r)));
            assert!(b.is_empty());
        }
        // cut short inside
        assert_eq!(Rec::take(&mut vec![17, 0, 3, 0, 0, 1]), Err(()));
        assert_eq!(Rec::take(&mut vec![17, 0, 0]), Err(()));
    }
    #[test]
    fn frames_round_trip_and_control_frames_are_one_piece() {
        let (a, b) = (c("KD5ABC-15"), c("Q0LEG-10"));
        let m = Msg { kind: Kind::Private, attempt: 3, origin: a, num: 65535, created: 0xABCDEF, dst: b, path: vec![1, 0xFFFF], body: (0..=255).collect() };
        let long = c("AB1CDEF-15");
        let small = [
            Frame::Beacon { from: a, grid: 4567, flags: 3, seq: 9, boards: 200, heard: vec![Heard { code: 65535, snr: -16, age: 7 }, Heard { code: 1, snr: 15, age: 0 }], intro: None },
            Frame::Beacon { from: long, grid: 32400, flags: 3, seq: 9, boards: 200, heard: vec![], intro: Some((long, 32400)) },
            Frame::Beacon { from: c("W5PL-15"), grid: 1, flags: 0, seq: 9, boards: 200, heard: vec![Heard { code: 1, snr: 15, age: 0 }], intro: Some((c("K1A"), 0)) },
            Frame::Beacon { from: b, grid: 4567, flags: 3, seq: 9, boards: 200, heard: vec![Heard { code: 1, snr: 15, age: 0 }; 3], intro: None },
            Frame::Beacon { from: a, grid: 0, flags: 0, seq: 0, boards: 0, heard: vec![], intro: None },
            Frame::Invite { from: a, to: b, id: 7, channels: [1, 2, 3], size: 60000 },
            Frame::Accept { from: a, to: b, id: 7, channel: 3 },
            Frame::Decline { from: a, to: b, id: 7 },
            Frame::Ack { from: a, to: b, tag: m.tag(), ok: true },
            Frame::Query { from: a, target: b, origin: 77, id: 1, hops: 3, cost: 999 },
            Frame::Route { from: a, to: b, target: 5, origin: 77, id: 1, cost: 999 },
            Frame::Call { from: a, channel: 7, secs: 300, boards: 9 },
            Frame::Direct { from: a, to: b, id: 9, freq: 1_455_700, flags: 5 },
        ];
        for f in small {
            let e = f.encode();
            assert_eq!(Frame::decode(&e), Some(f.clone()));
            // 97.119: the sender's call sign in plain ASCII, in every frame
            let plain = f.from().to_string();
            assert!(e[1..].starts_with(plain.split('-').next().unwrap().as_bytes()), "{f:?}");
            assert_eq!(broadcast(e.len()).unwrap().1, 1, "{f:?} is {} bytes", e.len());
            assert_eq!(broadcast(e.len()).unwrap().0, 1);
        }
        assert_eq!([a, b, long].map(|c| (Frame::room(c, false), Frame::room(c, true))), [(2, 0), (3, 0), (2, 0)]);
        assert_eq!(Frame::room(c("W5PL"), true), 1);
        let p = Frame::Post { from: long, tag: [1, 2, 3], part: 14, parts: 15, body: vec![7; POST_BYTES] };
        assert_eq!(Frame::decode(&p.encode()), Some(p.clone()));
        assert_eq!(broadcast(p.encode().len()).unwrap().1, 6);
        let f = Frame::Data { from: a, to: b, msg: m };
        assert_eq!(Frame::decode(&f.encode()), Some(f));
    }
    #[test]
    fn brief_messages_come_back_whole() {
        let mut r = crate::rng::Rng::new(5);
        for i in 0..4000u32 {
            let (a, b) = (c(["K1A", "W5PL", "AB1CDEF-15"][i as usize % 3]), c("Q2BB"));
            let kind = if i % 7 == 0 { Kind::Receipt } else { Kind::Private };
            let n = if kind == Kind::Receipt { 2 } else { r.below(60) as usize };
            let body: Vec<u8> = (0..n).map(|_| if i % 2 == 0 { b" etaoin srhl"[r.below(12) as usize] } else { r.next() as u8 }).collect();
            let created = 1_000_000 - [0, 1, 200, 201, 256, 30_000][r.below(6) as usize];
            let m = Msg { kind, attempt: r.below(16) as u8, origin: a, num: r.next() as u16, created, dst: b, path: vec![a.code()], body };
            let p = m.packed();
            for minute in [None, Some(1_000_000)] {
                let Some(msg) = m.brief(p.as_deref(), minute) else {
                    assert!(p.is_none() && m.body.last() == Some(&0));
                    continue;
                };
                let e = Frame::Brief { from: a, to: b.mark(), msg }.encode();
                assert!(e[1..].starts_with(a.to_string().split('-').next().unwrap().as_bytes()));
                let f = Frame::decode(&e).unwrap();
                assert_eq!(f.encode(), e);
                // clocks that differ, and the minutes it took
                for off in [0, 1, 20] {
                    for there in [1_000_000 - off, 1_000_000 + off] {
                        assert_eq!(f.clone().named(there, |k| (k == b.mark()).then_some(b)), Frame::Data { from: a, to: b, msg: m.clone() });
                    }
                }
            }
            assert_eq!(Msg::from_bytes(&m.encode_with(p.as_deref())), Some(m.clone()));
            for rec in [Rec::Msg(m.clone()), Rec::Page(m.clone())] {
                assert_eq!(Rec::take(&mut rec.encode_packed()), Ok(Some(rec)));
            }
        }
        for s in ["", "ok", "Good morning, how are you today?", "Grüße\nfrom here"] {
            assert_eq!(Rec::take(&mut Rec::Say(s.into()).encode_packed()), Ok(Some(Rec::Say(s.into()))));
        }
        // another version's marks: not ours
        assert_eq!(Msg::from_brief(&[8, 0, 1, 0, 65], c("K1A"), c("Q2BB"), 9), None);
    }
    #[test]
    fn damaged_frames_never_panic() {
        let mut r = crate::rng::Rng::new(1);
        for _ in 0..200_000 {
            let n = r.below(60) as usize;
            let mut b: Vec<u8> = (0..n).map(|_| r.next() as u8).collect();
            if n > 0 {
                b[0] = 0x20 | b[0] % 16;
            }
            let _ = Frame::decode(&b).map(|f| f.named(9, |_| Some(c("Q1AA"))));
            let _ = Rec::take(&mut b);
        }
    }
    #[test]
    fn records_split_anywhere() {
        let recs = [Rec::Boards(vec![(c("W5PL"), 4), (c("K1A-3"), 9)]), Rec::Ack { tag: [1, 2, 3], ok: false }, Rec::Over, Rec::Bye,
            Rec::Id(c("K1A-3")), Rec::Say("Grüße".into()), Rec::Post("Grüße\nan alle".into()), Rec::List, Rec::Get { origin: c("K1A"), num: 7 },
            Rec::Listing(vec![Item { origin: c("K1A"), num: 7, created: 0xABCDEF, size: 900, title: "Net on Friday".into() }, Item { origin: c("W5PL"), num: 1, created: 0, size: 0, title: String::new() }]),
            Rec::Offer { name: "a b.txt".into(), size: 100_000, sum: 0xDEADBEEF }, Rec::Take(true), Rec::Chunk { at: 70_000, data: vec![0, 255] }, Rec::Done(false)];
        let all: Vec<u8> = recs.iter().flat_map(Rec::encode).collect();
        let (mut buf, mut got) = (vec![], vec![]);
        for b in all {
            buf.push(b);
            while let Some(r) = Rec::take(&mut buf).unwrap() {
                got.push(r);
            }
        }
        assert_eq!(got, recs);
    }
}
