//! One station's logic. The caller owns the modem, the radio and the clock:
//!   * `heard`          a broadcast arrived on the home frequency
//!   * `poll`           call often; returns things to do (tune, connect, ...)
//!   * `take_frame`     the home channel is clear and the modem is free: what should be sent, if anything
//!   * `linked`, `bytes`, `unlinked`, `scanned`   progress of a connection or a channel check
use crate::call::Call;
use crate::phy;
use crate::rng::Rng;
use crate::rules::{self, Sig};
use crate::store::{In, Out};
use crate::wire::*;
use std::collections::{HashMap, HashSet, VecDeque};

mod pair;
pub use pair::{join, pack, restore, Joint};

pub const SEC: u64 = 1000;
pub const MIN: u64 = 60 * SEC;
pub const HOUR: u64 = 60 * MIN;

#[derive(Clone, Debug)]
pub struct Config {
    pub call: Call,
    pub grid: u16,
    /// The home frequency in Hz, and whether it is FM. Direct connections stay on the same band.
    pub home: u32,
    pub fm: bool,
    /// The operator has an Extra class license; otherwise General is assumed.
    pub extra: bool,
    /// Nobody is at the controls. Change it with `attend`.
    pub unattended: bool,
    /// Whether a station may transmit on its own on the home frequency, and on each channel (see `rules`).
    pub home_auto: bool,
    pub channel_auto: Vec<bool>,
    /// While alone, answer an operator's call outside the segments for automatic stations too. Off unless the owner decides
    /// otherwise: see docs/RULES.md.
    pub outside: bool,
    /// Pass on other stations' messages.
    pub relay: bool,
    /// What these wrote isn't passed on, whatever their suffix. Change it with `block`.
    pub blocked: Vec<Call>,
    /// Carry and exchange bulletins.
    pub boards: bool,
    /// The radio can't change its frequency by itself: no channels, longer messages go in parts on the home frequency.
    pub stays: bool,
    pub channels: u8,
    /// Time between beacons: an hour; 15 minutes in test mode. Longer when the frequency is busy.
    pub beacon: u64,
    /// Stations that have had a message, the author included, before it may go no further than its addressee.
    pub max_hops: usize,
    pub query_hops: u8,
    /// An own message without a receipt is given up after this long, 14 days at most.
    pub expiry: u64,
    /// Another station's message is no longer kept after this long.
    pub relay_expiry: u64,
    /// The author sends again after this long without a receipt; from the third copy on after three times as long. That is
    /// three copies on the first day and one on each of the following 13: the number of a copy has 4 bits.
    pub resend: u64,
    /// A broadcast longer than this goes to another channel.
    pub move_over: u64,
    pub max_body: usize,
    pub max_held: usize,
    /// Call everyone for new bulletins when at least this many neighbours seem to lack some.
    pub party: usize,
    /// Bytes sent in one direction in one connection.
    pub visit_bytes: usize,
    pub visit_max: u64,
    /// How often another station is asked to change to a channel for a long message before that counts as failed.
    pub asks: u8,
    /// How often the answer to that is given when nobody comes to the channel.
    pub agrees: u8,
}

/// The answer reached the other station if it calls on the channel within this time: it calls every 3 seconds.
const COMES: u64 = 10 * SEC;
/// The same station isn't asked for its place more often than this.
const ASK_AGAIN: u64 = 10 * MIN;
/// It goes on calling this long after the answer.
const CALLS: u64 = 45 * SEC;
/// By then the station asked has given its answer three times, looked for us each time, and is home again.
const ANSWERS: u64 = 59 * SEC;

impl Config {
    pub fn new(call: Call) -> Self {
        Config {
            call,
            grid: 0,
            home: 10_143_000,
            fm: false,
            extra: false,
            unattended: false,
            home_auto: true,
            channel_auto: vec![true; 8],
            outside: false,
            relay: true,
            blocked: vec![],
            boards: true,
            stays: false,
            channels: 8,
            beacon: 60 * MIN,
            max_hops: 5,
            query_hops: 3,
            expiry: LIMIT,
            relay_expiry: LIMIT,
            resend: 8 * HOUR,
            move_over: 25 * SEC,
            max_body: 4000,
            max_held: 200,
            party: 3,
            visit_bytes: 6000,
            visit_max: 10 * MIN,
            asks: 3,
            agrees: 3,
        }
    }
}

#[derive(Clone, PartialEq, Debug)]
pub enum Do {
    /// Listen on each of these channels, then call `scanned`.
    Scan([u8; 3]),
    /// Some(channel) or None = home.
    Tune(Option<u8>),
    /// From now on channel `DIRECT` means this frequency in Hz, with a 2300 Hz signal or not.
    Direct { hz: u32, wide: bool },
    Connect(Call),
    Write(Vec<u8>),
    Disconnect,
}

/// For the operator's screen (and the simulator's bookkeeping).
#[derive(Clone, PartialEq, Debug)]
pub enum Note {
    Arrived(Msg),
    /// One of our own went out, at least in part; nobody has answered yet.
    Aired(Key),
    HandedTo(Key, Call),
    /// The author knows it arrived.
    Confirmed(Key),
    /// The author has given up.
    Expired(Key),
    /// A bulletin came in, from this station.
    Bulletin(Msg, Call),
    /// This station has the bulletin: its list says so, or it read on after we wrote it (`tell`: news for the operator,
    /// because we gave it or it is our own).
    Has { who: Call, key: Key, tell: bool },
    /// A held message was discarded: too old, or someone else's and no room.
    Dropped(Key, u8),
    /// About a direct connection.
    Direct(Call, Talk),
    /// No connection came about on this channel; true = we were the one to call.
    NotMet(Call, u8, bool),
}

#[derive(Clone, PartialEq, Debug)]
pub enum Talk {
    /// They want a wide connection: the operator must answer (`answer_direct`).
    Asked { hz: u32, wide: bool },
    Up { hz: u32, wide: bool },
    Got(Rec),
    /// It ended or never came about.
    Down(&'static str),
}

#[derive(Clone, Debug)]
struct Nb {
    /// Their signal here, smoothed.
    snr: f64,
    last: u64,
    /// The last thing heard from them: its signal, and what it was (`Frame::what`; empty when no longer known).
    latest: (f64, &'static str),
    /// Our signal there, as they reported it, and when.
    out: Option<(f64, u64)>,
    /// How much better it hears us than we hear it, by its last report: power and noise, which change slowly.
    gap: Option<f64>,
    /// They addressed us or confirmed something: they hear us.
    proven: u64,
    lists: HashMap<u16, (f64, u64)>,
    boards: Option<u8>,
    grid: u16,
    relay: bool,
    attended: bool,
    /// Stays on the home frequency; takes messages in parts.
    stays: bool,
    parts: bool,
    /// Reads packed text and brief frames.
    brief: bool,
    beacons: u32,
    /// Share of handovers that worked lately.
    luck: f64,
    away: u64,
    reported: u64,
    synced: u64,
}

/// A station we don't hear ourselves, only through a neighbour.
#[derive(Clone, Debug)]
pub struct Far {
    /// None while only its short code is known.
    pub call: Option<Call>,
    pub code: u16,
    /// The neighbour a message would go through first.
    pub via: Call,
    /// Its signal there. None: further away, `via` only answered that it has a way.
    pub snr: Option<f64>,
    pub last: u64,
    /// Where it was when we last heard it ourselves, 0 = unknown.
    pub grid: u16,
}

/// A neighbour as the operator sees it.
#[derive(Clone, Debug)]
pub struct Seen {
    pub call: Call,
    pub snr: f64,
    pub last: u64,
    /// The signal of the last thing heard, and what it was: "" when no longer known.
    pub latest: (f64, &'static str),
    /// Our signal there, as reported.
    pub hears_us: Option<f64>,
    pub two_way: bool,
    pub grid: u16,
    pub relay: bool,
    pub attended: bool,
    /// Never leaves the home frequency.
    pub stays: bool,
    pub away: bool,
    /// Which of our neighbours it hears, and how well.
    pub hears: Vec<(Call, f64)>,
    /// When we asked it where it is.
    pub asked: Option<u64>,
}

#[derive(Clone, Debug)]
struct Held {
    msg: Msg,
    next: u64,
    /// Stations it was offered to, so that a late receipt still counts.
    offered: Vec<Call>,
    /// Stations not to offer it to before the given time.
    avoid: Vec<(Call, u64)>,
    /// The same on the other radio.
    aside: Vec<(Call, u64)>,
    /// Broadcast tries that failed in a row; a connection is tried next.
    fails: u32,
    /// Changing to a channel with this station didn't work out: on the home frequency next.
    stay: Option<Call>,
    /// Which of its parts a station has, as it told us; parts of the brief form or not.
    have: Option<(Call, bool, u8)>,
    /// The packed text, once it was needed.
    packed: std::cell::OnceCell<Option<Vec<u8>>>,
}

impl Held {
    fn packed(&self) -> Option<&[u8]> {
        self.packed.get_or_init(|| self.msg.packed()).as_deref()
    }
    /// Bytes of text on the air.
    fn text(&self, packed: bool) -> usize {
        self.packed().filter(|_| packed).unwrap_or(&self.msg.body).len()
    }
}

/// A message coming in in parts.
#[derive(Clone, Debug)]
struct Pieces {
    at: u64,
    parts: Vec<Option<Vec<u8>>>,
    /// Complete: our answer, for when it gets lost.
    done: Option<bool>,
}

/// "Not known" in the file of neighbours.
const NO_GAP: f64 = 999.0;

/// How a message can get to a neighbour.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Way {
    Whole,
    Parts,
    Channel,
}

#[derive(Clone, Debug)]
struct Sent {
    msg: Msg,
    resend: u64,
}

#[derive(Clone, Debug)]
struct Asked {
    target: Call,
    back: Call,
    at: u64,
    answered: bool,
    /// Others heard passing it on.
    echoes: u8,
}

#[derive(Clone, PartialEq, Debug)]
enum State {
    Idle,
    /// A message was broadcast to `peer`; waiting for the receipt.
    WaitAck { peer: Call, tag: [u8; 3], until: u64, tries: u8 },
    /// Sending a message in parts on the home frequency: `todo` before `peer` is asked what it has, the next one not before
    /// `next`. `until`: no answer came; `end`: long enough, whatever happened. `tries` without progress, `sent` parts in all.
    Parting { peer: Call, tag: [u8; 3], brief: bool, parts: Vec<Vec<u8>>, have: u8, todo: VecDeque<u8>, next: u64, until: u64, end: u64, tries: u8, sent: u8 },
    Inviting { peer: Call, id: u8, channels: [u8; 3], until: u64, tries: u8, size: u16, sync: bool },
    /// Checking the channels in `peer`'s invitation.
    Checking { peer: Call, id: u8, until: u64, direct: Option<(u32, bool)> },
    /// Asked for a direct connection (Hz, wide).
    Asking { peer: Call, id: u8, hz: u32, wide: bool, until: u64, tries: u8 },
    /// Our Accept is queued or on the air. `left`: how often it may be sent again after this; `end` of the waiting on the
    /// channel, 0 before the first one is out.
    Accepting { peer: Call, id: u8, channel: u8, until: u64, direct: Option<(u32, bool)>, left: u8, end: u64 },
    /// On another channel, not connected yet. `again`: our Accept seems lost if nobody has called by `until`: how often it may
    /// still be sent again, its id, and the end of it all.
    Meeting { peer: Call, channel: u8, until: u64, caller: bool, direct: Option<(u32, bool)>, again: Option<(u8, u8, u64)> },
    /// A direct connection. `until`: ends if nothing happens; `end`: ends anyway; `id`: when to say who we are. `mail`: the
    /// messages given to them here and whether they have answered; None as long as they haven't said that they take any. `last`: when
    /// something was sent or came in.
    Direct { peer: Call, caller: bool, hz: u32, wide: bool, until: u64, end: u64, id: u64, buf: Vec<u8>, told: bool, mail: Option<Vec<([u8; 3], bool)>>, last: u64 },
    Linked { peer: Call, caller: bool, turn: u8, until: u64, buf: Vec<u8>, acks: Vec<Rec>, theirs: Option<HashMap<Call, u16>>,
        /// Bulletins we wrote that the other side hasn't answered yet.
        gave: Vec<Key> },
    /// Sending bulletins to everyone who came to the channel; before `start` the call is still going out on home.
    Posting { channel: u8, queue: VecDeque<Frame>, start: u64, until: u64 },
    /// Listening to someone else's bulletins.
    Gathering { peer: Call, until: u64, parts: HashMap<[u8; 3], Vec<Option<Vec<u8>>>> },
    /// Goodbye was said, by either side.
    Closing { until: u64 },
}

pub struct Node {
    pub cfg: Config,
    /// Nothing waits in the modem to be sent over the connection: told by the runner.
    pub modem_empty: bool,
    rng: Rng,
    state: State,
    nbs: HashMap<Call, Nb>,
    routes: HashMap<Call, (Call, f64, u64)>,
    /// Whose short code it is, as far as we've read, when, and the grid if we heard its beacon. Only for the screen.
    names: HashMap<u16, (Call, u64, u16)>,
    /// Stations introduced in a beacon here, by anyone: when, in which grid, how many times.
    introduced: HashMap<Call, (u64, u16, u8)>,
    asked: HashMap<(u16, u8), Asked>,
    queries: HashMap<Call, (u64, u32)>,
    /// Whom we asked for its place, and when.
    places: HashMap<Call, u64>,
    /// Mail from before a change of band waits for these: nobody is asked about them until they are heard here.
    waits: HashSet<Call>,
    /// Stations that share their `Call::mark` with another one: never named by it. With our own call sign among them we take no
    /// brief frames, and say so.
    twins: HashSet<Call>,
    query_id: u8,
    held: Vec<Held>,
    /// By sender, message, and whether it is the brief form: parts of the two don't fit together.
    pieces: HashMap<(Call, [u8; 3], bool), Pieces>,
    sent: HashMap<Key, Sent>,
    /// Every attempt of a message seen, and who gave it to us.
    seen: HashMap<(Key, Kind, u8), (Call, u64)>,
    delivered: HashMap<Key, u64>,
    /// Messages between others that have arrived: the number of the addressee's receipt, and when we read it.
    proofs: HashMap<Key, (u16, u64)>,
    num: u16,
    bnum: u16,
    newest: HashMap<Call, u16>,
    bulletins: Vec<Msg>,
    /// Bulletins that came in lately and that we haven't called others for.
    fresh: Vec<(Key, u64)>,
    /// Frames ready to go: (not before, frame, urgent).
    out: VecDeque<(u64, Frame, bool)>,
    /// What is being sent, and its bytes.
    on_air: Option<(Frame, usize)>,
    acts: Vec<Do>,
    pub notes: Vec<Note>,
    /// Messages and bulletins that changed hands, for statistics.
    pub moved: u64,
    /// Stay silent: someone is waiting for an answer.
    hold: u64,
    next_beacon: u64,
    /// When the last one went out.
    beaconed: Option<u64>,
    next_sync: u64,
    seq: u8,
    /// Share of time the home channel was in use, smoothed over about half an hour, and when it was last updated.
    load: f64,
    load_at: u64,
    invite_id: u8,
    /// Tries in a row with a station that hasn't answered yet.
    retry: HashMap<Call, u8>,
    changes: u64,
    /// The transmitter is off: only listen.
    silent: bool,
    /// Someone waits for our operator's answer: who, number, Hz, until when.
    guest: Option<(Call, u8, u32, u64)>,
    /// This station has a second radio.
    other: Option<pair::Other>,
}

/// A neighbour is remembered this long at least; longer with rarer beacons, so that a lost one or two don't count.
const LONG: u64 = 2 * HOUR;
/// No message is kept longer than this, whatever a station is set to. What has been seen is remembered twice as long.
pub const LIMIT: u64 = 14 * 24 * HOUR;
/// A second copy of a message this soon after the first came by another way; later it means that our receipt was lost.
const ECHO: u64 = HOUR;
/// A station is introduced twice, an hour apart since one can get lost, then again after this long or when it has moved.
const INTRO: u64 = 6 * HOUR;
/// Size field of an invitation that is only about bulletins; the low byte is our board sum.
const SYNC: u16 = 0xFF00;
/// Number in a Decline that means "my bulletins are the same as yours". Never used for an invitation.
const SAME: u8 = 0;
/// Parts sent before asking which ones arrived.
const BUNCH: usize = 3;

/// The next parts to send. One left over goes along: a round of its own would cost more.
fn bunch(n: usize, have: u8) -> VecDeque<u8> {
    let k = lacking(n, have).count();
    lacking(n, have).take(if k == BUNCH + 1 { k } else { BUNCH }).collect()
}
/// The parts out of `n` that aren't there; all there but no receipt: the last one once more.
fn lacking(n: usize, have: u8) -> impl Iterator<Item = u8> {
    let all = (0..n as u8).all(|i| have >> i & 1 == 1);
    (0..n as u8).filter(move |i| have >> i & 1 == 0 || all && usize::from(*i) == n - 1)
}

impl Node {
    pub fn new(cfg: Config, seed: u64, now: u64) -> Node {
        let mut rng = Rng::new(seed);
        let first = now + rng.below(cfg.beacon);
        Node {
            modem_empty: true,
            state: State::Idle,
            nbs: HashMap::new(),
            routes: HashMap::new(),
            names: HashMap::new(),
            introduced: HashMap::new(),
            asked: HashMap::new(),
            places: HashMap::new(),
            queries: HashMap::new(),
            waits: HashSet::new(),
            twins: HashSet::new(),
            query_id: rng.next() as u8,
            held: vec![],
            pieces: HashMap::new(),
            sent: HashMap::new(),
            seen: HashMap::new(),
            delivered: HashMap::new(),
            proofs: HashMap::new(),
            num: 0,
            bnum: 0,
            newest: HashMap::new(),
            bulletins: vec![],
            fresh: vec![],
            out: VecDeque::new(),
            on_air: None,
            acts: vec![],
            notes: vec![],
            moved: 0,
            hold: 0,
            next_beacon: first,
            beaconed: None,
            next_sync: now + 5 * MIN,
            seq: 0,
            load: 0.0,
            load_at: now,
            invite_id: rng.next() as u8,
            retry: HashMap::new(),
            changes: 0,
            silent: false,
            guest: None,
            other: None,
            cfg,
            rng,
        }
    }

    // ------------------------------------------------------------ on disk
    /// Moves whenever something changed that must survive a power cut.
    pub fn changes(&self) -> u64 {
        self.changes
    }

    pub fn snapshot(&self) -> Vec<u8> {
        let mut o = Out(vec![2]);
        o.call(self.cfg.call);
        o.0.extend(self.num.to_be_bytes());
        o.0.extend(self.bnum.to_be_bytes());
        o.n(self.held.len());
        self.held.iter().for_each(|h| o.msg(&h.msg));
        o.n(self.sent.len());
        for s in self.sent.values() {
            o.msg(&s.msg);
            o.t(s.resend);
        }
        o.n(self.seen.len());
        for ((k, kind, attempt), (who, t)) in &self.seen {
            o.key(k);
            o.0.extend([*kind as u8, *attempt]);
            o.call(*who);
            o.t(*t);
        }
        o.n(self.delivered.len());
        for (k, t) in &self.delivered {
            o.key(k);
            o.t(*t);
        }
        o.n(self.newest.len());
        for (c, n) in &self.newest {
            o.call(*c);
            o.0.extend(n.to_be_bytes());
        }
        o.n(self.bulletins.len());
        self.bulletins.iter().for_each(|m| o.msg(m));
        o.n(self.proofs.len());
        for (k, (num, t)) in &self.proofs {
            o.key(k);
            o.0.extend(num.to_be_bytes());
            o.t(*t);
        }
        o.0
    }

    /// A new Node that carries on from a snapshot. None: damaged, or another station's.
    pub fn from_snapshot(cfg: Config, seed: u64, now: u64, b: &[u8]) -> Option<Node> {
        // written with two radios, and now there is one
        if let Some((_, fm, hf)) = pair::unpack(b) {
            return Node::alone(cfg, seed, now, fm, hf);
        }
        let mut n = Node::new(cfg, seed, now);
        let mut r = In(b);
        let version = r.u8()?;
        if !(1..=2).contains(&version) || r.call()? != n.cfg.call {
            return None;
        }
        (n.num, n.bnum) = (r.u16()?, r.u16()?);
        for _ in 0..r.n()? {
            let m = r.msg()?;
            n.keep(now, m);
        }
        for _ in 0..r.n()? {
            let msg = r.msg()?;
            n.sent.insert(msg.key(), Sent { msg, resend: r.t()? });
        }
        for _ in 0..r.n()? {
            let k = r.key()?;
            let kind = [Kind::Private, Kind::Receipt, Kind::Bulletin].get(usize::from(r.u8()?)).copied()?;
            n.seen.insert((k, kind, r.u8()?), (r.call()?, r.t()?));
        }
        for _ in 0..r.n()? {
            n.delivered.insert(r.key()?, r.t()?);
        }
        for _ in 0..r.n()? {
            n.newest.insert(r.call()?, r.u16()?);
        }
        for _ in 0..r.n()? {
            n.bulletins.push(r.msg()?);
        }
        for _ in 0..if version > 1 { r.n()? } else { 0 } {
            n.proofs.insert(r.key()?, (r.u16()?, r.t()?));
        }
        n.changes = 0;
        // others are talking: listen first
        n.hold = now + 30 * SEC;
        n.next_beacon = now + 30 * SEC + n.rng.below(2 * MIN);
        r.0.is_empty().then_some(n)
    }

    /// Who was heard here, for after a restart. Losing it does no harm, so it is kept apart from the messages.
    pub fn neighbourhood(&self) -> Vec<u8> {
        let mut o = Out(vec![2]);
        o.call(self.cfg.call);
        o.n(self.cfg.home as usize);
        let db = |o: &mut Out, v: f64| o.0.extend(((v * 10.0) as i16).to_be_bytes());
        // sorted, so that the same knowledge gives the same bytes
        let mut v: Vec<_> = self.nbs.iter().collect();
        v.sort_by_key(|(c, _)| **c);
        o.n(v.len());
        for (c, n) in v {
            o.call(*c);
            o.t(n.last);
            o.t(n.proven);
            o.t(n.out.map_or(0, |x| x.1));
            db(&mut o, n.snr);
            db(&mut o, n.out.map_or(0.0, |x| x.0));
            db(&mut o, n.gap.unwrap_or(NO_GAP));
            o.0.extend(n.grid.to_be_bytes());
            o.0.extend([u8::from(n.relay) | u8::from(n.attended) << 1 | u8::from(n.stays) << 2 | u8::from(n.parts) << 3 | u8::from(n.brief) << 4, n.beacons.min(255) as u8, (n.luck * 20.0) as u8]);
            let mut l: Vec<_> = n.lists.iter().collect();
            l.sort_by_key(|(k, _)| **k);
            o.n(l.len());
            for (k, (snr, t)) in l {
                o.0.extend(k.to_be_bytes());
                db(&mut o, *snr);
                o.t(*t);
            }
        }
        let mut v: Vec<_> = self.names.values().collect();
        v.sort_by_key(|x| x.0);
        o.n(v.len());
        for (c, t, grid) in v {
            o.call(*c);
            o.t(*t);
            o.0.extend(grid.to_be_bytes());
        }
        o.0
    }

    /// Takes over what `neighbourhood` gave, each entry as old as it is by now. False: not usable, for instance from
    /// another band; then nothing changes.
    pub fn remember(&mut self, now: u64, b: &[u8]) -> bool {
        let Some((nbs, names)) = self.recall(now, b) else { return false };
        (self.nbs, self.names) = (nbs, names);
        true
    }
    #[allow(clippy::type_complexity)]
    fn recall(&self, now: u64, b: &[u8]) -> Option<(HashMap<Call, Nb>, HashMap<u16, (Call, u64, u16)>)> {
        let mut r = In(b);
        let version = r.u8()?;
        if !(1..=2).contains(&version) || r.call()? != self.cfg.call || r.n()? != self.cfg.home as usize {
            return None;
        }
        let (mut nbs, mut names) = (HashMap::new(), HashMap::new());
        let db = |r: &mut In| r.u16().map(|v| f64::from(v as i16) / 10.0);
        for _ in 0..r.n()? {
            let call = r.call()?;
            let (last, proven, told) = (r.t()?, r.t()?, r.t()?);
            let (snr, out) = (db(&mut r)?, db(&mut r)?);
            let gap = if version > 1 { Some(db(&mut r)?).filter(|g| *g != NO_GAP) } else { (told > 0).then_some(out - snr) };
            let (grid, flags, beacons, luck) = (r.u16()?, r.u8()?, r.u8()?, r.u8()?);
            let mut lists = HashMap::new();
            for _ in 0..r.n()? {
                let (k, snr, t) = (r.u16()?, db(&mut r)?, r.t()?);
                if t <= now {
                    lists.insert(k, (snr, t));
                }
            }
            // from the future: the computer's clock was wrong then or is now
            if last <= now && last + 12 * HOUR > now && call != self.cfg.call {
                let nb = Nb { snr, last, latest: (snr, ""), out: (told > 0 && told <= now).then_some((out, told)), gap, proven: if proven <= now { proven } else { 0 }, lists, boards: None, grid, relay: flags & 1 > 0, attended: flags & 2 > 0, stays: flags & 4 > 0, parts: flags & 8 > 0, brief: flags & 16 > 0, beacons: beacons.into(), luck: f64::from(luck.min(20)) / 20.0, away: 0, reported: 0, synced: 0 };
                nbs.insert(call, nb);
            }
        }
        for _ in 0..r.n()? {
            let (c, t, grid) = (r.call()?, r.t()?, r.u16()?);
            if t <= now && t + 48 * HOUR > now {
                names.insert(c.code(), (c, t, grid));
            }
        }
        r.0.is_empty().then_some((nbs, names))
    }

    // ------------------------------------------------------------ for the screen
    pub fn stations(&self, now: u64) -> Vec<Seen> {
        let mut v: Vec<Seen> = self
            .nbs
            .iter()
            .map(|(c, n)| Seen {
                call: *c,
                snr: n.snr,
                last: n.last,
                latest: n.latest,
                hears_us: n.out.filter(|(_, t)| t + self.long() > now).map(|o| o.0),
                two_way: self.hears_us(n, now),
                grid: n.grid,
                relay: n.relay,
                attended: n.attended,
                stays: n.stays,
                away: n.away > now,
                hears: n.lists.iter().filter(|(_, (_, t))| t + self.long() > now).filter_map(|(k, (s, _))| Some((self.name(*k)?, *s))).collect(),
                asked: self.places.get(c).copied(),
            })
            .collect();
        v.sort_by(|a, b| b.last.cmp(&a.last).then(a.call.cmp(&b.call)));
        v
    }
    /// Whose short code this is.
    fn name(&self, code: u16) -> Option<Call> {
        let here = self.nbs.keys().copied().find(|c| c.code() == code);
        here.or_else(|| self.names.get(&code).map(|n| n.0))
            .or_else(|| self.bulletins.iter().map(|b| b.origin).chain(self.held.iter().flat_map(|h| [h.msg.origin, h.msg.dst])).find(|c| c.code() == code))
    }
    fn introduced_now(&mut self, now: u64, c: Call, grid: u16) {
        let n = self.introduced.get(&c).filter(|i| i.1 == grid).map_or(0, |i| i.2);
        self.introduced.insert(c, (now, grid, n.saturating_add(1)));
    }
    fn note_name(&mut self, now: u64, call: Call, grid: u16) {
        let me = self.cfg.call;
        for other in [me].into_iter().chain(self.names.get(&call.code()).map(|n| n.0)) {
            if other != call && other.mark() == call.mark() && (self.twins.insert(call) | self.twins.insert(other)) && other == me {
                // whoever has a message for us must know soon
                self.next_beacon = self.next_beacon.min(now + 5 * SEC + self.rng.below(20 * SEC));
            }
        }
        let n = self.names.entry(call.code()).or_insert((call, now, 0));
        let old = if n.0 == call { n.2 } else { 0 };
        *n = (call, now, if grid > 0 { grid } else { old });
    }
    /// Whose mark is this? None: nobody's we know, or more than one's.
    fn marked(&self, mark: [u8; 3]) -> Option<Call> {
        let me = self.cfg.call;
        let c = if me.mark() == mark { me } else { self.names.get(&u16::from_be_bytes([mark[0], mark[1]])).map(|n| n.0).filter(|c| c.mark() == mark)? };
        (!self.twins.contains(&c)).then_some(c)
    }
    /// A frame as heard or sent, with the call signs that go with it.
    pub fn named(&self, now: u64, f: Frame) -> Frame {
        f.named((now / MIN) as u32, |m| self.marked(m))
    }
    /// Stations that only our neighbours hear, each with the neighbour that would take a message there.
    pub fn far(&self, now: u64) -> Vec<Far> {
        let mut best: HashMap<u16, ((bool, f64, Call), Far)> = HashMap::new();
        let mut add = |cost: (bool, f64, Call), f: Far| {
            let near = self.nbs.iter().any(|(c, n)| c.code() == f.code && n.last + self.long() > now);
            if !near && f.code != self.cfg.call.code() && best.get(&f.code).is_none_or(|b| cost.partial_cmp(&b.0) == Some(std::cmp::Ordering::Less)) {
                best.insert(f.code, (cost, f));
            }
        };
        for (&via, nb) in self.nbs.iter().filter(|(_, n)| n.last + self.long() > now) {
            let first = self.link(via, now).unwrap_or(1e5);
            for (&code, &(snr, t)) in nb.lists.iter().filter(|(_, (_, t))| t + self.long() > now) {
                let call = self.name(code);
                let grid = self.names.get(&code).map_or(0, |n| n.2);
                add((!nb.relay, first + phy::hop_seconds(snr, snr, self.cfg.fm).unwrap_or(1e5), via), Far { call, code, via, snr: Some(snr), last: t, grid });
            }
            for (&to, &(_, cost, until)) in self.routes.iter().filter(|(_, r)| r.0 == via && r.2 > now) {
                let grid = self.names.get(&to.code()).map_or(0, |n| n.2);
                add((!nb.relay, first + cost, via), Far { call: Some(to), code: to.code(), via, snr: nb.lists.get(&to.code()).filter(|l| l.1 + self.long() > now).map(|l| l.0), last: until - self.long(), grid });
            }
        }
        let mut v: Vec<Far> = best.into_values().map(|b| b.1).collect();
        v.sort_by(|a, b| b.last.cmp(&a.last).then(a.code.cmp(&b.code)));
        v
    }
    pub fn bulletins(&self) -> &[Msg] {
        &self.bulletins
    }
    pub fn messages_held(&self) -> impl Iterator<Item = &Msg> {
        self.held.iter().map(|h| &h.msg)
    }
    /// Where a waiting message would go next.
    pub fn plan(&self, k: &Key, now: u64) -> Option<Call> {
        self.held.iter().find(|h| h.msg.key() == *k).and_then(|h| self.next_hop(h, now)).map(|n| n.0)
    }

    // ------------------------------------------------------------ the operator
    pub fn send(&mut self, now: u64, dst: Call, body: Vec<u8>) -> Option<Key> {
        if body.len() > self.longest(dst) || dst == self.cfg.call {
            return None;
        }
        self.num = self.num.wrapping_add(1);
        let msg = Msg {
            kind: Kind::Private,
            attempt: 0,
            origin: self.cfg.call,
            num: self.num,
            created: (now / MIN) as u32,
            dst,
            path: vec![self.cfg.call.code()],
            body,
        };
        let key = msg.key();
        self.changes += 1;
        self.sent.insert(key, Sent { msg: msg.clone(), resend: now + self.cfg.resend });
        // the operator expects something to happen: ask for a way at once, however often that was in vain before
        self.queries.retain(|c, q| *c != dst || q.0 + 20 * MIN > now);
        self.waits.remove(&dst);
        self.keep(now, msg);
        Some(key)
    }

    /// The longest text that can get there from here, as far as known.
    pub fn longest(&self, dst: Call) -> usize {
        if self.apart(dst) { self.cfg.max_body.min(PARTS_BODY) } else { self.cfg.max_body }
    }
    /// One of us can't leave the home frequency: we never meet on a channel.
    fn apart(&self, peer: Call) -> bool {
        self.cfg.stays || self.nbs.get(&peer).is_some_and(|n| n.stays)
    }

    fn is_blocked(&self, who: Call) -> bool {
        self.cfg.blocked.contains(&who.base())
    }
    /// Whose messages and bulletins aren't passed on. What waits here from them is dropped; their receipts, and what is for our
    /// own operator, are not touched. Gives the number of messages dropped.
    pub fn block(&mut self, who: &[Call]) -> usize {
        self.cfg.blocked = who.iter().map(|c| c.base()).filter(|c| *c != self.cfg.call.base()).collect();
        let b = &self.cfg.blocked;
        let (held, boards) = (self.held.len(), self.bulletins.len());
        self.held.retain(|h| h.msg.kind == Kind::Receipt || !b.contains(&h.msg.origin.base()));
        // their numbers stay in `newest`: neighbours would offer the bulletins again and again otherwise
        self.bulletins.retain(|m| !b.contains(&m.origin.base()));
        self.fresh.retain(|(k, _)| !b.contains(&k.origin.base()));
        let n = held - self.held.len();
        if n > 0 || boards != self.bulletins.len() {
            self.changes += 1;
        }
        n
    }

    /// The author's operator doesn't want it delivered any more. Copies already passed on may still arrive.
    pub fn cancel(&mut self, k: &Key) -> bool {
        if self.sent.remove(k).is_none() {
            return false;
        }
        self.held.retain(|h| h.msg.key() != *k);
        self.changes += 1;
        true
    }

    pub fn post(&mut self, now: u64, body: Vec<u8>) -> Key {
        self.bnum = self.bnum.saturating_add(1);
        self.changes += 1;
        let me = self.cfg.call;
        let msg = Msg { kind: Kind::Bulletin, attempt: 0, origin: me, num: self.bnum, created: (now / MIN) as u32, dst: Call::NONE, path: vec![me.code()], body };
        self.newest.insert(me, self.bnum);
        self.bulletins.push(msg.clone());
        self.fresh.push((msg.key(), now));
        self.next_sync = self.next_sync.min(now + 5 * SEC + self.rng.below(20 * SEC));
        msg.key()
    }

    /// Takes back one of our own bulletins. An empty one stays under its number: without it, neighbours who lack the
    /// number would ask for it again and again. Who has the text already keeps it. Nobody is called only to hear of it:
    /// a station that lacks the number gets the empty one with its next comparison of bulletins.
    pub fn withdraw(&mut self, k: &Key) -> bool {
        let me = self.cfg.call;
        let Some(m) = self.bulletins.iter_mut().find(|m| m.key() == *k && m.origin == me && !m.body.is_empty()) else { return false };
        m.body.clear();
        self.fresh.retain(|(f, _)| f != k);
        self.changes += 1;
        true
    }

    pub fn holds(&self, k: &Key) -> bool {
        self.held.iter().any(|h| h.msg.key() == *k)
    }
    pub fn held(&self) -> usize {
        self.held.len()
    }
    pub fn has_bulletin(&self, k: &Key) -> bool {
        self.bulletins.iter().any(|m| m.key() == *k)
    }
    pub fn newest(&self) -> Vec<(Call, u16)> {
        let mut v: Vec<_> = self.newest.iter().map(|(c, n)| (*c, *n)).collect();
        v.sort();
        v
    }
    pub fn at_home(&self) -> bool {
        matches!(self.state, State::Idle | State::WaitAck { .. } | State::Parting { .. } | State::Inviting { .. } | State::Accepting { .. } | State::Asking { .. } | State::Posting { start: u64::MAX, .. })
    }
    /// Is a connection with this station agreed?
    pub fn expects(&self, who: Call) -> bool {
        matches!(self.state, State::Meeting { peer, .. } if peer == who)
    }
    /// Should the modem answer a call now? Only from a station we agreed to meet, and only when it is the one to call.
    pub fn awaits_call(&self) -> bool {
        matches!(self.state, State::Meeting { caller: false, .. })
    }
    /// The transmitter was switched off, or on again. While it is off we learn who is there, but take no messages: a
    /// message taken must be confirmed.
    pub fn silence(&mut self, now: u64, on: bool) {
        if on && !self.silent {
            if let State::Meeting { peer, direct: None, .. } = self.state {
                self.put_off(now, peer, 3 * MIN, false);
                self.state = State::Idle;
            }
            self.unlinked(now);
            self.out.clear();
            self.on_air = None;
            self.acts.clear();
            self.retry.clear();
            self.guest = None;
            self.go_home(now);
        }
        if !on && self.silent {
            self.hold = now + 10 * SEC;
            self.next_beacon = now + 10 * SEC + self.rng.below(MIN);
        }
        self.silent = on;
    }
    /// For a station without a saved state: numbers no earlier message of this call sign had. Others ignore numbers they
    /// know, so starting at 1 again after a disk was lost would make our messages vanish.
    pub fn fresh_numbers(&mut self, now: u64) {
        self.num = (now / MIN) as u16;
        self.bnum = (now / HOUR).min(60000) as u16;
    }
    /// Broadcasts heard on the present channel are for us, although it isn't the home frequency.
    pub fn gathering(&self) -> bool {
        matches!(self.state, State::Gathering { .. })
    }
    /// Our broadcasts go out on the present channel, not on the home frequency.
    pub fn posting(&self) -> bool {
        matches!(self.state, State::Posting { start, .. } if start != u64::MAX)
    }
    pub fn load(&self) -> f64 {
        self.load
    }
    /// The transmitter is off.
    pub fn is_silent(&self) -> bool {
        self.silent
    }
    /// Heard here itself, not only through others.
    pub fn hears(&self, who: Call) -> bool {
        self.nbs.contains_key(&who)
    }

    // ------------------------------------------------------------ who may transmit
    /// May we transmit on the home frequency without being asked?
    fn may_start(&self) -> bool {
        !self.cfg.unattended || self.cfg.home_auto
    }
    /// May we answer this station there? Unknown counts as unattended.
    fn may_answer(&self, who: Call) -> bool {
        self.may_start() || self.cfg.outside && self.nbs.get(&who).is_some_and(|n| n.attended)
    }
    fn channel_ok(&self, c: u8) -> bool {
        c < self.cfg.channels && (!self.cfg.unattended || self.cfg.channel_auto.get(usize::from(c)) == Some(&true))
    }
    /// Channels we may call on.
    fn usable(&self) -> Vec<u8> {
        (0..self.cfg.channels).filter(|c| !self.cfg.stays && self.channel_ok(*c)).collect()
    }

    /// Busy arranging to meet this station, on the home frequency.
    fn arranging(&self, who: Call) -> bool {
        matches!(self.state, State::Inviting { peer, .. } | State::Accepting { peer, direct: None, .. } if peer == who)
    }

    /// Another band: everything known about who hears whom no longer counts. Only while the transmitter is off.
    pub fn move_to(&mut self, now: u64, home: u32, home_auto: bool, channel_auto: Vec<bool>) {
        (self.cfg.home, self.cfg.home_auto) = (home, home_auto);
        self.cfg.channels = channel_auto.len() as u8;
        self.cfg.channel_auto = channel_auto;
        self.nbs.clear();
        self.routes.clear();
        self.asked.clear();
        self.places.clear();
        self.queries.clear();
        self.retry.clear();
        self.waits = self.held.iter().map(|h| h.msg.dst).chain(self.sent.values().map(|s| s.msg.dst)).collect();
        (self.load, self.load_at) = (0.0, now);
        for h in &mut self.held {
            h.offered.clear();
            h.avoid.clear();
            (h.fails, h.stay, h.next) = (0, None, now);
        }
    }

    // ------------------------------------------------------------ operator there or not
    /// The operator wants a beacon now. It still waits for a clear channel, and for a minute after the last one.
    pub fn beacon_now(&mut self, now: u64) -> Result<(), &'static str> {
        if self.silent {
            return Err("transmitting is off");
        }
        if self.cfg.unattended {
            return Err("only an operator at the station can do that");
        }
        if self.beacon_wait(now) > 0 {
            return Err("the last beacon was less than a minute ago");
        }
        self.next_beacon = self.next_beacon.min(now);
        Ok(())
    }
    /// The operator asks a station heard here, but not its beacon, where it is.
    pub fn ask_place(&mut self, now: u64, who: Call) -> Result<(), &'static str> {
        if self.silent {
            return Err("transmitting is off");
        }
        if self.cfg.unattended {
            return Err("only an operator at the station can do that");
        }
        match self.nbs.get(&who) {
            None => return Err("that station isn't heard here"),
            Some(n) if n.grid > 0 => return Err("its location is known"),
            _ => {}
        }
        if self.places.get(&who).is_some_and(|t| t + ASK_AGAIN > now) {
            return Err("it was asked less than 10 minutes ago");
        }
        self.places.insert(who, now);
        self.out.push_back((now, Frame::ask_place(self.cfg.call, who), false));
        Ok(())
    }
    /// How long until `beacon_now` is allowed again.
    pub fn beacon_wait(&self, now: u64) -> u64 {
        self.beaconed.map_or(0, |t| (t + MIN).saturating_sub(now))
    }
    /// When the next beacon is due.
    pub fn beacon_due(&self) -> u64 {
        self.next_beacon
    }

    /// When the last one went out, since the program started.
    pub fn beaconed(&self) -> Option<u64> {
        self.beaconed
    }

    /// The operator left, or is back.
    pub fn attend(&mut self, now: u64, there: bool) {
        if self.cfg.unattended != there {
            return;
        }
        self.cfg.unattended = !there;
        // others need to know
        self.next_beacon = self.next_beacon.min(now + 10 * SEC + self.rng.below(MIN));
        if there {
            return;
        }
        self.answer_direct(now, false);
        // what may not go on without an operator ends now: anything wide, and what we started outside the segments
        let far = self.cfg.channel_auto.iter().take(self.cfg.channels.into()).any(|a| !a);
        let sig = self.sig(false);
        let stop = match self.state {
            State::Direct { caller, hz, wide, .. } => wide || caller && !rules::may_alone(sig, hz),
            State::Checking { direct: Some((_, w)), .. } | State::Accepting { direct: Some((_, w)), .. } => w,
            State::Meeting { direct: Some((hz, w)), caller, .. } => w || caller && !rules::may_alone(sig, hz),
            State::Asking { .. } => true,
            State::Inviting { .. } | State::Posting { .. } | State::Linked { caller: true, .. } | State::Meeting { caller: true, .. } => far,
            _ => false,
        };
        if stop {
            self.out.retain(|(_, f, _)| !matches!(f, Frame::Direct { .. }));
            match self.state {
                State::Asking { peer, .. } | State::Direct { peer, .. } => self.notes.push(Note::Direct(peer, Talk::Down("nobody is at the radio here"))),
                _ => self.unlinked(now),
            }
            self.go_home(now);
        }
    }

    // ------------------------------------------------------------ direct connections
    fn sig(&self, wide: bool) -> Sig {
        match (self.cfg.fm, wide) {
            (true, _) => Sig::Fm,
            (_, true) => Sig::Wide,
            _ => Sig::Narrow,
        }
    }
    /// May the two of us be connected there? `theirs`: they have an operator.
    fn direct_ok(&self, hz: u32, wide: bool, theirs: bool, caller: bool) -> Result<(), &'static str> {
        let sig = self.sig(wide);
        let ours = !self.cfg.unattended;
        // who answers may be alone anywhere if the caller isn't, but never with a wide signal
        let alone = |other: bool, calls: bool| !wide && (rules::may_alone(sig, hz) || !calls && other && (ours || self.cfg.outside));
        if !rules::may_send(sig, hz, self.cfg.extra) {
            Err("that signal isn't allowed on that frequency")
        } else if rules::band(sig, hz) != rules::band(self.sig(false), self.cfg.home) {
            Err("that is on another band")
        } else if !ours && !alone(theirs, caller) || !theirs && !alone(ours, !caller) {
            Err(if wide { "a wide connection needs an operator at both stations" } else { "that frequency needs an operator at the calling station" })
        } else {
            Ok(())
        }
    }

    /// The operator asks `peer` for a direct connection.
    pub fn direct(&mut self, now: u64, peer: Call, hz: u32, wide: bool) -> Result<(), &'static str> {
        let theirs = self.nbs.get(&peer).is_none_or(|n| n.beacons == 0 || n.attended);
        if peer == self.cfg.call {
            return Err("that is this station");
        }
        if self.apart(peer) {
            return Err(if self.cfg.stays { "this radio stays on its frequency (tune = no)" } else { "that station can't change its frequency" });
        }
        if self.cfg.unattended || self.silent {
            return Err("transmitting is off");
        }
        if self.state != State::Idle || self.on_air.is_some() {
            return Err("the station is busy, try again in a moment");
        }
        // over the air it goes in steps of 100 Hz
        let hz = hz / 100 * 100;
        self.direct_ok(hz, wide, theirs, true)?;
        self.invite_id = self.invite_id.wrapping_add(1).max(1);
        self.state = State::Asking { peer, id: self.invite_id, hz, wide, until: u64::MAX, tries: 0 };
        self.ask(now);
        Ok(())
    }
    fn ask(&mut self, now: u64) {
        if let State::Asking { peer, id, hz, wide, .. } = self.state {
            let flags = F_ATTENDED | if wide { F_WIDE } else { 0 };
            self.reply(now, Frame::Direct { from: self.cfg.call, to: peer, id, freq: hz / 100, flags });
        }
    }
    fn asked(&mut self, now: u64, peer: Call, id: u8, hz: u32, flags: u8) {
        let (wide, theirs) = (flags & F_WIDE != 0, flags & F_ATTENDED != 0);
        if self.direct_ok(hz, wide, theirs, false).is_err() || self.state != State::Idle || self.on_air.is_some() {
            self.reply(now, Frame::Decline { from: self.cfg.call, to: peer, id });
        } else if wide {
            if self.guest.is_none_or(|g| (g.0, g.1) != (peer, id)) {
                self.notes.push(Note::Direct(peer, Talk::Asked { hz, wide }));
            }
            self.guest = Some((peer, id, hz, now + 80 * SEC));
        } else {
            self.look(now, peer, id, hz, false);
        }
    }
    fn look(&mut self, now: u64, peer: Call, id: u8, hz: u32, wide: bool) {
        self.state = State::Checking { peer, id, until: now + 40 * SEC, direct: Some((hz, wide)) };
        self.acts.push(Do::Direct { hz, wide });
        self.acts.push(Do::Scan([DIRECT; 3]));
    }
    /// The operator's answer to `Talk::Asked`.
    pub fn answer_direct(&mut self, now: u64, yes: bool) {
        let Some((peer, id, hz, until)) = self.guest.take() else { return };
        if yes && now < until && self.state == State::Idle && self.on_air.is_none() && !self.silent {
            self.look(now, peer, id, hz, true);
        } else {
            self.reply(now, Frame::Decline { from: self.cfg.call, to: peer, id });
            self.notes.push(Note::Direct(peer, Talk::Down(if yes { "the station was busy" } else { "declined" })));
        }
    }
    /// Did we start the connection, or call for one?
    pub fn is_caller(&self) -> bool {
        matches!(self.state, State::Meeting { caller: true, .. } | State::Linked { caller: true, .. } | State::Direct { caller: true, .. })
    }
    pub fn direct_with(&self) -> Option<Call> {
        if let State::Direct { peer, .. } = self.state { Some(peer) } else { None }
    }
    /// Bytes of something not complete yet that have come in over a direct connection.
    pub fn direct_partial(&self) -> usize {
        if let State::Direct { buf, .. } = &self.state { buf.len() } else { 0 }
    }
    /// Sends something in a direct connection.
    pub fn say(&mut self, now: u64, r: Rec) -> bool {
        let State::Direct { until, last, .. } = &mut self.state else { return false };
        (*until, *last) = (now + 10 * MIN, now);
        self.write(&[r]);
        true
    }
    /// Ends a direct connection, or stops asking for one.
    pub fn hang_up(&mut self, now: u64, why: &'static str) {
        match self.state {
            State::Direct { peer, .. } => {
                self.write(&[Rec::Id(self.cfg.call), Rec::Bye]);
                self.acts.push(Do::Disconnect);
                self.state = State::Closing { until: now + MIN };
                self.notes.push(Note::Direct(peer, Talk::Down(why)));
            }
            State::Asking { peer, .. } => {
                self.out.retain(|(_, f, _)| !matches!(f, Frame::Direct { .. }));
                self.state = State::Idle;
                self.notes.push(Note::Direct(peer, Talk::Down(why)));
            }
            State::Meeting { direct: Some(_), .. } => {
                self.acts.push(Do::Disconnect);
                self.unlinked(now);
            }
            _ => {}
        }
    }
    /// The bulletins here, the newest first, as another station gets them listed.
    pub fn listing(&self) -> Vec<Item> {
        let mut v: Vec<&Msg> = self.bulletins.iter().filter(|m| !m.body.is_empty()).collect();
        v.sort_by_key(|m| (std::cmp::Reverse(m.created), m.origin, m.num));
        v.into_iter()
            .take(40)
            .map(|m| Item { origin: m.origin, num: m.num, created: m.created, size: m.body.len() as u16, title: String::from_utf8_lossy(&m.body).lines().next().unwrap_or("").chars().take(40).collect() })
            .collect()
    }
    fn direct_bytes(&mut self, now: u64, data: &[u8]) {
        let State::Direct { peer, buf, last, .. } = &mut self.state else { return };
        let peer = *peer;
        *last = now;
        buf.extend(data);
        let mut buf = std::mem::take(buf);
        loop {
            let r = Rec::take(&mut buf);
            // a call sign only keeps the modems connected: nobody is doing anything
            if let (State::Direct { until, .. }, false) = (&mut self.state, matches!(r, Ok(Some(Rec::Id(_)))) || r == Ok(None) && buf.is_empty()) {
                *until = now + 10 * MIN;
            }
            match r {
                Ok(None) => break,
                Err(()) => return self.hang_up(now, "the other program speaks another language"),
                Ok(Some(Rec::Bye)) => {
                    self.acts.push(Do::Disconnect);
                    self.state = State::Closing { until: now + 30 * SEC };
                    self.notes.push(Note::Direct(peer, Talk::Down("the other station ended it")));
                    return;
                }
                Ok(Some(Rec::Over)) => {
                    if let State::Direct { caller, mail: mail @ None, .. } = &mut self.state {
                        *mail = Some(vec![]);
                        if !*caller {
                            self.write(&[Rec::Over]);
                        }
                    }
                }
                Ok(Some(Rec::Msg(m))) if m.kind != Kind::Bulletin => {
                    let tag = m.tag();
                    let ok = self.take(now, peer, m);
                    self.write(&[Rec::Ack { tag, ok }]);
                }
                Ok(Some(Rec::Ack { tag, ok })) => {
                    if let State::Direct { mail: Some(v), .. } = &mut self.state {
                        v.iter_mut().filter(|x| x.0 == tag).for_each(|x| x.1 = true);
                    }
                    self.handed(now, peer, tag, ok);
                }
                Ok(Some(Rec::List)) => {
                    let v = self.listing();
                    self.write(&[Rec::Listing(v)]);
                }
                Ok(Some(Rec::Get { origin, num })) if origin != Call::files() && (origin != Call::board() || !self.cfg.fm || self.other.is_none()) => {
                    // a removed one: the empty bulletin, which says just that; one never seen: in words
                    let m = self.bulletins.iter().find(|m| m.origin == origin && m.num == num).cloned();
                    self.write(&[m.map_or(Rec::Say(format!("Bulletin {origin}/{num} isn't here.")), Rec::Page)]);
                }
                Ok(Some(r)) => {
                    if self.cfg.unattended {
                        match r {
                            Rec::Offer { .. } => self.write(&[Rec::Take(false)]),
                            Rec::Say(_) => {
                                if let State::Direct { told, .. } = &mut self.state {
                                    if !std::mem::replace(told, true) {
                                        self.write(&[Rec::Say("Nobody is at the radio here. You can read the bulletins or leave a message.".into())]);
                                    }
                                }
                            }
                            _ => {}
                        }
                    }
                    self.notes.push(Note::Direct(peer, Talk::Got(r)));
                }
            }
        }
        if let State::Direct { buf: b, .. } = &mut self.state {
            *b = buf;
        }
    }
    /// What waits for the other station, or for others that it can reach, goes over the direct connection: a few at a time, so
    /// that chat needn't wait long, and each one only once.
    fn direct_mail(&mut self, now: u64) {
        const AT_ONCE: usize = 300;
        let State::Direct { peer, mail: Some(given), .. } = &self.state else { return };
        if self.held.is_empty() || given.iter().any(|g| !g.1) {
            return;
        }
        let peer = *peer;
        let go: Vec<usize> = (0..self.held.len()).filter(|&i| !given.iter().any(|g| g.0 == self.held[i].msg.tag()) && self.goes_to(&self.held[i], peer, now)).collect();
        let (mut recs, mut tags, mut used) = (vec![], vec![], 0);
        for i in go {
            let h = &mut self.held[i];
            used += h.msg.body.len() + 25;
            if used > AT_ONCE && !recs.is_empty() {
                break;
            }
            h.offered.retain(|c| *c != peer);
            h.offered.push(peer);
            tags.push((h.msg.tag(), false));
            recs.push(Rec::Msg(h.msg.clone()));
        }
        if let (false, State::Direct { mail: Some(given), until, last, .. }) = (recs.is_empty(), &mut self.state) {
            given.extend(&tags);
            (*until, *last) = (now + 10 * MIN, now);
            self.write(&recs);
            self.went_out(&tags.iter().map(|t| t.0).collect::<Vec<_>>());
        }
    }
    /// In a direct connection: how many messages are on their way to the other station, and how many it has answered.
    pub fn direct_given(&self) -> (usize, usize) {
        let State::Direct { mail: Some(v), .. } = &self.state else { return (0, 0) };
        let done = v.iter().filter(|x| x.1).count();
        (v.len() - done, done)
    }

    // ------------------------------------------------------------ neighbours
    fn hears_us(&self, nb: &Nb, now: u64) -> bool {
        nb.proven + self.long() > now && nb.proven > 0 || nb.out.is_some_and(|(_, t)| t + self.long() > now)
    }

    /// How well it hears us, and we it. Without a fresh report the first is guessed from the last one and what we hear now.
    fn path(&self, call: Call, now: u64) -> (f64, f64) {
        let nb = &self.nbs[&call];
        let told = nb.out.filter(|(_, t)| t + self.long() > now).map(|o| o.0);
        (told.unwrap_or(nb.snr + nb.gap.unwrap_or(0.0)), nb.snr)
    }

    /// Seconds of airtime to get one message over to a neighbour, None if it's hopeless.
    fn link(&self, call: Call, now: u64) -> Option<f64> {
        let nb = self.nbs.get(&call)?;
        if nb.last + self.long() < now {
            return None;
        }
        let (there, back) = self.path(call, now);
        let mut c = phy::hop_seconds(there, back, self.cfg.fm)? / nb.luck.max(0.08);
        if !self.hears_us(nb, now) {
            // not heard to hear us: worse the longer we have listened
            c *= if nb.beacons < 4 { 3.0 } else { 8.0 };
        }
        Some(c)
    }

    /// Two or more hops: neighbour `via` said it hears `target`, or answered a query.
    fn beyond(&self, via: Call, target: Call, now: u64) -> Option<f64> {
        let nb = &self.nbs[&via];
        let listed = nb.lists.get(&target.code()).filter(|(_, t)| t + self.long() > now).and_then(|(s, t)| {
            let age = now.saturating_sub(*t) as f64 / (30 * MIN) as f64;
            phy::hop_seconds(*s, *s, self.cfg.fm).map(|c| c * 1.5 * (1.0 + age * age))
        });
        let route = self.routes.get(&target).filter(|(v, _, until)| *v == via && *until > now).map(|r| r.1);
        match (listed, route) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        }
    }

    /// How to hand `h` to this neighbour. None: neither of the ways would work.
    fn way(&self, h: &Held, peer: Call, now: u64) -> Option<Way> {
        let n = self.whole(now, h, peer).len();
        let (cut, brief) = self.to_cut(h, peer);
        let small = phy::air_ms(n, self.cfg.fm).is_some_and(|b| b <= self.cfg.move_over);
        // long broadcasts need a stronger signal than an invitation and the connection after it
        let (there, back) = self.path(peer, now);
        let (long, short) = (phy::frame_ok(n, there, self.cfg.fm), phy::frame_ok(ONE_PIECE, there, self.cfg.fm));
        let good = small && (long >= 0.6 || long >= 0.75 * short);
        // a connection needs a signal of its own, and both on the channel
        let rate = if self.apart(peer) { 0.0 } else { phy::link_rate(there.min(back), self.cfg.fm) };
        let stay = h.stay == Some(peer);
        let parts = cut.len().div_ceil(self.cut_size(brief)) <= MAX_PARTS;
        if good && (h.fails == 0 || stay || rate > phy::LINK_MIN) {
            Some(Way::Whole)
        } else if stay && parts {
            // it may never have told us that it knows parts
            Some(Way::Parts)
        } else if rate > phy::LINK_MIN {
            Some(Way::Channel)
        } else if self.nbs[&peer].parts && parts {
            Some(Way::Parts)
        } else {
            (small && long >= 0.15).then_some(Way::Whole)
        }
    }

    /// The best neighbour to hand `h` to.
    fn next_hop(&self, h: &Held, now: u64) -> Option<(Call, f64)> {
        let m = &h.msg;
        let ok = |c: Call| !h.avoid.iter().any(|(a, t)| *a == c && *t > now) && self.nbs.contains_key(&c) && self.way(h, c, now).is_some();
        let direct = Some(m.dst).filter(|&d| ok(d)).and_then(|d| self.link(d, now)).map(|c| (m.dst, c));
        let relayed = self
            .nbs
            .iter()
            .filter(|(c, nb)| **c != m.dst && nb.relay && ok(**c) && !m.path.contains(&c.code()) && m.path.len() < self.cfg.max_hops)
            .filter_map(|(&c, _)| Some((c, self.link(c, now)? + self.beyond(c, m.dst, now)? + 5.0)))
            .min_by(|a, b| a.1.total_cmp(&b.1).then(a.0.cmp(&b.0)));
        match (direct, relayed) {
            (Some(d), Some(r)) => Some(if d.1 <= r.1 { d } else { r }),
            (d, r) => d.or(r),
        }
    }

    fn nb(&mut self, now: u64, call: Call, snr: f64) -> &mut Nb {
        let nb = self.nbs.entry(call).or_insert(Nb {
            snr,
            last: now,
            latest: (snr, ""),
            out: None,
            gap: None,
            proven: 0,
            lists: HashMap::new(),
            boards: None,
            grid: 0,
            relay: true,
            attended: false,
            stays: false,
            parts: false,
            brief: false,
            beacons: 0,
            luck: 1.0,
            away: 0,
            reported: 0,
            synced: 0,
        });
        // a long gap means the band has changed
        let k = if nb.last + 30 * MIN < now { 0.8 } else { 0.35 };
        nb.snr += k * (snr - nb.snr);
        nb.last = now;
        nb.away = 0;
        nb
    }

    fn worked(&mut self, now: u64, peer: Call, ok: bool) {
        self.retry.remove(&peer);
        if let Some(nb) = self.nbs.get_mut(&peer) {
            nb.luck += 0.35 * (f64::from(u8::from(ok)) - nb.luck);
            if ok {
                nb.proven = now;
            }
        }
    }

    // ------------------------------------------------------------ the home frequency
    fn tally(&mut self, now: u64, busy_ms: u64) {
        let dt = now.saturating_sub(self.load_at).max(busy_ms).max(1) as f64;
        let k = 1.0 - (-dt / (30.0 * MIN as f64)).exp();
        self.load += k * (busy_ms as f64 / dt - self.load);
        self.load_at = now;
    }

    pub fn heard(&mut self, now: u64, bytes: &[u8], snr: f64) {
        let Some(f) = Frame::decode(bytes) else { return };
        let (from, me) = (f.from(), self.cfg.call);
        if from == me {
            return;
        }
        let brief = matches!(f, Frame::Brief { .. } | Frame::BriefPart { .. });
        let f = self.named(now, f);
        if !self.at_home() {
            if let Frame::Post { tag, part, parts, body, .. } = f {
                self.gather(now, tag, part, parts, body);
            }
            return;
        }
        self.tally(now, phy::air_ms(bytes.len(), self.cfg.fm).unwrap_or(0));
        let known = f.to().is_some_and(|t| t == me);
        self.note_name(now, from, if let Frame::Beacon { grid, .. } = f { grid } else { 0 });
        for c in f.to().into_iter().chain(match &f { Frame::Query { target, .. } => Some(*target), _ => None }).chain(match &f { Frame::Data { msg, .. } => vec![msg.origin, msg.dst], _ => vec![] }) {
            if c != Call::NONE {
                self.note_name(now, c, 0);
            }
        }
        let nb = self.nb(now, from, snr);
        nb.latest = (snr, f.what());
        if self.waits.remove(&from) {
            for h in self.held.iter_mut().filter(|h| h.msg.dst == from) {
                h.next = h.next.min(now + 3 * SEC + self.rng.below(25 * SEC));
            }
        }
        let nb = self.nbs.get_mut(&from).unwrap();
        nb.brief |= brief;
        if let Frame::Brief { .. } | Frame::BriefPart { ask: true, .. } = f {
            // for somebody we don't know: leave the air free for the answer
            self.hold = self.hold.max(now + 9 * SEC);
        }
        if let Frame::Direct { flags, .. } = f {
            nb.attended = flags & F_ATTENDED != 0;
        }
        if known {
            nb.proven = now;
            if !self.may_answer(from) {
                return;
            }
        } else if let Some(to) = f.to() {
            match &f {
                Frame::Data { msg, .. } => self.overheard(now, msg),
                Frame::Ack { tag, ok: true, .. } => self.overheard_ack(from, tag),
                _ => {}
            }
            // leave the air free for the answer
            let wait = match f {
                _ if f.asks_place() => 15 * SEC,
                Frame::Invite { .. } => 22 * SEC,
                Frame::Direct { flags, .. } => if flags & F_WIDE != 0 { 40 * SEC } else { 22 * SEC },
                Frame::Data { .. } | Frame::Part { ask: true, .. } => 9 * SEC,
                _ => 0,
            };
            self.hold = self.hold.max(now + wait);
            if let Frame::Accept { channel, .. } = f {
                for c in [from, to] {
                    if let Some(n) = self.nbs.get_mut(&c) {
                        n.away = now + if channel == DIRECT { 10 * MIN } else { 2 * MIN };
                    }
                }
            }
            return;
        }
        if self.silent && !matches!(f, Frame::Beacon { .. } | Frame::Ack { .. }) {
            return;
        }
        match f {
            Frame::Beacon { flags, boards, heard, grid, intro, .. } => {
                if let Some((c, g)) = intro.filter(|i| i.0 != me) {
                    self.introduced_now(now, c, g);
                    // what we heard from itself counts for more
                    if self.nbs.get(&c).is_none_or(|n| n.beacons == 0) {
                        self.note_name(now, c, g);
                    }
                }
                let mine = me.code();
                let known = self.hears_us(&self.nbs[&from], now);
                let nb = self.nbs.get_mut(&from).unwrap();
                nb.relay = flags & F_RELAY != 0;
                nb.attended = flags & F_ATTENDED != 0;
                (nb.stays, nb.parts, nb.brief) = (flags & F_STAYS != 0, flags & F_PARTS != 0, flags & F_BRIEF != 0);
                nb.boards = Some(boards);
                nb.grid = grid;
                nb.beacons += 1;
                for h in heard {
                    let t = now.saturating_sub(u64::from(h.age) * 15 * MIN);
                    if h.code == mine {
                        nb.out = Some((f64::from(h.snr), t));
                        nb.gap = Some(f64::from(h.snr) - nb.snr);
                    } else {
                        nb.lists.insert(h.code, (f64::from(h.snr), t));
                    }
                }
                if !known && self.hears_us(&self.nbs[&from], now) {
                    // a new way out: don't let mail wait for its next turn
                    for i in 0..self.held.len() {
                        if self.held[i].next > now + 30 * SEC && self.next_hop(&self.held[i], now).is_some() {
                            self.held[i].next = now + 3 * SEC + self.rng.below(25 * SEC);
                        }
                    }
                }
                if boards != self.board_sum() {
                    // who has something new calls first; who may lack something leaves time for that
                    let (least, spread) = if self.fresh.is_empty() { (90 * SEC, 4 * MIN) } else { (10 * SEC, MIN) };
                    let soon = now + least + self.rng.below(spread);
                    self.next_sync = self.next_sync.min(soon);
                }
            }
            // one that doesn't know this answer yet gives up for a while, as if there were none
            Frame::Invite { .. } if self.cfg.stays => self.reply(now, Frame::Got { from: me, to: from, tag: STAYS, have: 0 }),
            Frame::Invite { from: peer, id, channels, size, .. } => {
                if size == SYNC | u16::from(self.board_sum()) {
                    let nb = self.nbs.get_mut(&peer).unwrap();
                    (nb.synced, nb.boards) = (now, None);
                    self.reply(now, Frame::Decline { from: me, to: peer, id: SAME });
                } else if self.on_air.is_none() && (self.state == State::Idle || self.arranging(peer)) {
                    // asked again, or both asked at once: the last one counts
                    self.out.retain(|(_, f, _)| !matches!(f, Frame::Invite { .. } | Frame::Accept { .. }));
                    self.state = State::Idle;
                    // with an operator over there we may answer anywhere on the list
                    let theirs = self.nbs[&peer].attended && (self.cfg.outside || !self.cfg.unattended);
                    let ok = |c: u8| if theirs { c < self.cfg.channels } else { self.channel_ok(c) };
                    if let Some(good) = channels.into_iter().find(|c| ok(*c)) {
                        let list = channels.map(|c| if ok(c) { c } else { good });
                        self.state = State::Checking { peer, id, until: now + 40 * SEC, direct: None };
                        self.acts.push(Do::Scan(list));
                    } else {
                        self.reply(now, Frame::Decline { from: me, to: peer, id });
                    }
                } else {
                    self.reply(now, Frame::Decline { from: me, to: peer, id });
                }
            }
            Frame::Direct { id, .. } if self.cfg.stays => self.reply(now, Frame::Decline { from: me, to: from, id }),
            Frame::Direct { id, freq, flags, .. } => self.asked(now, from, id, freq.saturating_mul(100), flags),
            Frame::Accept { from: who, id, channel, .. } => {
                if let State::Asking { peer, id: want, hz, wide, .. } = self.state {
                    if peer == who && id == want && channel == DIRECT {
                        self.acts.extend([Do::Direct { hz, wide }, Do::Tune(Some(DIRECT)), Do::Connect(peer)]);
                        self.state = State::Meeting { peer, channel, until: now + MIN, caller: true, direct: Some((hz, wide)), again: None };
                    }
                    return;
                }
                if let State::Inviting { peer, id: want, channels, .. } = self.state {
                    if peer == who && id == want && channels.contains(&channel) {
                        self.acts.push(Do::Tune(Some(channel)));
                        self.acts.push(Do::Connect(peer));
                        self.state = State::Meeting { peer, channel, until: now + CALLS, caller: true, direct: None, again: None };
                    }
                }
            }
            Frame::Decline { from: who, id, .. } => {
                if let State::Asking { peer, id: want, .. } = self.state {
                    if peer == who && id == want {
                        self.hang_up(now, "they can't just now, or the frequency is in use");
                    }
                    return;
                }
                if let State::Inviting { peer, sync: true, .. } = self.state {
                    if peer == who && id == SAME {
                        let nb = self.nbs.get_mut(&peer).unwrap();
                        (nb.synced, nb.boards) = (now, None);
                        self.retry.remove(&peer);
                        self.state = State::Idle;
                        self.next_sync = now + MIN + self.rng.below(3 * MIN);
                        return;
                    }
                }
                if let State::Inviting { peer, id: want, .. } = self.state {
                    if peer == who && id == want {
                        // it hears us, it's only busy
                        self.state = State::Idle;
                        self.put_off(now, peer, 2 * MIN, false);
                        self.next_sync = now + 3 * MIN + self.rng.below(5 * MIN);
                    }
                }
            }
            Frame::Data { msg, .. } => {
                let tag = msg.tag();
                let ok = self.take(now, from, msg);
                self.reply(now, Frame::Ack { from: me, to: from, tag, ok });
            }
            Frame::Ack { tag, ok, .. } => {
                if matches!(self.state, State::WaitAck { peer, tag: t, .. } if peer == from && t == tag) {
                    self.state = State::Idle;
                }
                if matches!(self.state, State::Parting { peer, tag: t, .. } if peer == from && t == tag) {
                    self.state = State::Idle;
                    // that took a while: others first
                    self.hold = self.hold.max(now + 5 * SEC + self.rng.below(10 * SEC));
                }
                self.handed(now, from, tag, ok);
            }
            Frame::Part { tag, part, parts, ask, body, .. } => self.part(now, from, tag, brief, part, parts, ask, body),
            Frame::Got { tag, have, .. } => self.got(now, from, tag, have),
            Frame::Call { channel, secs, boards, .. } => {
                if self.cfg.boards && !self.cfg.stays && boards != self.board_sum() && self.state == State::Idle && self.on_air.is_none() {
                    self.state = State::Gathering { peer: from, until: now + u64::from(secs) * SEC + MIN, parts: HashMap::new() };
                    self.acts.push(Do::Tune(Some(channel)));
                } else if let Some(nb) = self.nbs.get_mut(&from) {
                    nb.away = now + u64::from(secs) * SEC;
                }
            }
            Frame::Post { .. } | Frame::Brief { .. } | Frame::BriefPart { .. } => {}
            Frame::Query { target, origin, id, hops, cost, .. } => self.query(now, from, target, origin, id, hops, cost),
            Frame::Route { .. } if f.asks_place() => {
                // the beacon has the grid square, for everyone; not again right after one
                let t = (now + 2 * SEC + self.rng.below(3 * SEC)).max(self.beaconed.map_or(0, |t| t + 5 * MIN));
                self.next_beacon = self.next_beacon.min(t);
            }
            Frame::Route { target, origin, id, cost, .. } => self.route(now, from, target, origin, id, cost),
        }
    }

    fn reply(&mut self, now: u64, f: Frame) {
        self.out.push_back((now, f, true));
    }

    // ------------------------------------------------------------ messages in parts
    #[allow(clippy::too_many_arguments)]
    fn part(&mut self, now: u64, from: Call, tag: [u8; 3], brief: bool, part: u8, parts: u8, ask: bool, body: Vec<u8>) {
        let me = self.cfg.call;
        self.nbs.get_mut(&from).unwrap().parts = true;
        let (k, n) = ((from, tag, brief), usize::from(parts));
        if !self.pieces.contains_key(&k) && self.pieces.len() >= 30 {
            let old = self.pieces.iter().min_by_key(|(k, p)| (p.at, **k)).map(|(k, _)| *k);
            self.pieces.remove(&old.unwrap());
        }
        let p = self.pieces.entry(k).or_insert_with(|| Pieces { at: now, parts: vec![None; n], done: None });
        if p.parts.len() != n {
            *p = Pieces { at: now, parts: vec![None; n], done: None };
        }
        p.at = now;
        if let Some(x) = p.parts.get_mut(usize::from(part)) {
            *x = Some(body);
        }
        let mut whole = false;
        if p.done.is_none() && p.parts.iter().all(Option::is_some) {
            let b: Vec<u8> = p.parts.iter().flatten().flatten().copied().collect();
            let m = if brief { Msg::from_brief(&b, from, me, (now / MIN) as u32) } else { Msg::from_bytes(&b) };
            match m.filter(|m| m.kind != Kind::Bulletin && m.tag() == tag) {
                Some(m) => {
                    let ok = self.take(now, from, m);
                    self.pieces.get_mut(&k).unwrap().done = Some(ok);
                    whole = true;
                }
                None => p.parts.iter_mut().for_each(|x| *x = None),
            }
        }
        let p = &self.pieces[&k];
        if !ask && !whole {
            // the next one is on its way
            self.hold = self.hold.max(now + 10 * SEC);
            return;
        }
        let have = p.parts.iter().enumerate().fold(0, |a, (i, x)| a | u8::from(x.is_some()) << i);
        let f = match p.done {
            Some(ok) => Frame::Ack { from: me, to: from, tag, ok },
            None => Frame::Got { from: me, to: from, tag, have },
        };
        self.reply(now, f);
    }

    /// `from` says which parts it has, or that it doesn't change its frequency.
    fn got(&mut self, now: u64, from: Call, tag: [u8; 3], now_there: u8) {
        self.nbs.get_mut(&from).unwrap().parts = true;
        if tag == STAYS {
            self.nbs.get_mut(&from).unwrap().stays = true;
            if matches!(self.state, State::Inviting { peer, .. } if peer == from) {
                self.state = State::Idle;
                self.retry.remove(&from);
                for h in self.held.iter_mut().filter(|h| h.offered.last() == Some(&from)) {
                    h.next = now + 2 * SEC;
                }
            }
            return;
        }
        let pause = now + SEC + self.rng.below(2 * SEC);
        let State::Parting { peer, tag: t, brief, parts, have, todo, next, until, tries, sent, .. } = &mut self.state else { return };
        if *peer != from || *t != tag {
            return;
        }
        *tries = if now_there.count_ones() > have.count_ones() { 0 } else { *tries + 1 };
        *have = now_there;
        let lost = usize::from(*sent) > 3 * parts.len() + 3 || *tries >= 3;
        *todo = bunch(parts.len(), *have);
        let brief = *brief;
        (*next, *until) = (pause, u64::MAX);
        if let Some(h) = self.held.iter_mut().find(|h| h.msg.tag() == tag) {
            h.have = Some((from, brief, now_there));
        }
        if lost {
            self.state = State::Idle;
            self.put_off(now, from, 3 * MIN, true);
        }
    }

    /// Starts sending a held message in parts.
    fn in_parts(&mut self, now: u64, i: usize, peer: Call) -> Option<Frame> {
        let h = &self.held[i];
        let (bytes, brief) = self.to_cut(h, peer);
        let parts: Vec<Vec<u8>> = bytes.chunks(self.cut_size(brief)).map(<[u8]>::to_vec).collect();
        let have = h.have.filter(|x| (x.0, x.1) == (peer, brief)).map_or(0, |x| x.2);
        // after a failure one part first, to see whether anybody is there
        let todo = if h.fails > 0 { lacking(parts.len(), have).take(1).collect() } else { bunch(parts.len(), have) };
        self.state = State::Parting { peer, tag: h.msg.tag(), brief, parts, have, todo, next: now, until: u64::MAX, end: now + 10 * MIN, tries: 0, sent: 0 };
        self.next_part()
    }

    fn next_part(&mut self) -> Option<Frame> {
        let from = self.cfg.call;
        let State::Parting { peer, tag, brief, parts, todo, sent, .. } = &mut self.state else { return None };
        let part = todo.pop_front()?;
        *sent += 1;
        let (tag, parts, ask, body) = (*tag, parts.len() as u8, todo.is_empty(), parts[usize::from(part)].clone());
        Some(if *brief { Frame::BriefPart { from, to: peer.mark(), tag, part, parts, ask, body } } else { Frame::Part { from, to: *peer, tag, part, parts, ask, body } })
    }

    fn query(&mut self, now: u64, from: Call, target: Call, origin: u16, id: u8, hops: u8, cost: u16) {
        let me = self.cfg.call;
        if origin == me.code() {
            return;
        }
        if let Some(a) = self.asked.get_mut(&(origin, id)) {
            a.echoes += 1;
            if a.echoes >= 2 {
                // enough others have passed it on
                self.out.retain(|(_, f, _)| !matches!(f, Frame::Query { origin: o, id: i, .. } if *o == origin && *i == id));
            }
            return;
        }
        if !self.may_answer(from) {
            return;
        }
        let Some(back) = self.link(from, now) else { return };
        let cost = cost.saturating_add(back.min(3000.0) as u16);
        self.asked.insert((origin, id), Asked { target, back: from, at: now, answered: false, echoes: 0 });
        let known = if target == me {
            Some(0.0)
        } else if !self.cfg.relay {
            None
        } else {
            let here = self.link(target, now).filter(|_| self.hears_us(&self.nbs[&target], now));
            // over our other radio; from FM also when we would have to look for it first
            let there = self.other.as_ref().and_then(|o| o.reach.get(&target).map(|c| c + 5.0).or((self.cfg.fm && o.looks).then_some(pair::LOOK)));
            here.into_iter().chain(there).min_by(f64::total_cmp)
        };
        if let Some(c) = known {
            // the better the path, the sooner the answer
            let wait = SEC + (c * 40.0) as u64 + self.rng.below(12 * SEC);
            let f = Frame::Route { from: me, to: from, target: target.code(), origin, id, cost: c as u16 };
            self.out.push_back((now + wait, f, false));
        } else if self.cfg.relay && hops > 0 && self.may_start() {
            let f = Frame::Query { from: me, target, origin, id, hops: hops - 1, cost };
            self.out.push_back((now + 15 * SEC + self.rng.below(45 * SEC), f, false));
        }
    }

    fn route(&mut self, now: u64, from: Call, target: u16, origin: u16, id: u8, cost: u16) {
        let me = self.cfg.call;
        let Some(link) = self.link(from, now) else { return };
        let total = f64::from(cost) + link;
        if origin == me.code() {
            let Some(&t) = self.queries.keys().find(|c| c.code() == target) else { return };
            self.learn(now, t, from, total);
            if let Some(q) = self.queries.get_mut(&t) {
                q.1 = q.1.min(2);
            }
            for h in &mut self.held {
                if h.msg.dst == t {
                    if from == t {
                        // it answers: no reason to stay away from it any longer
                        h.avoid.retain(|a| a.0 != t);
                    }
                    h.next = h.next.min(now + 5 * SEC);
                }
            }
        } else if let Some(a) = self.asked.get_mut(&(origin, id)) {
            let (t, back, first) = (a.target, a.back, !a.answered);
            a.answered = true;
            if t.code() == target {
                self.learn(now, t, from, total);
                if first && back != from && self.may_answer(back) {
                    let f = Frame::Route { from: me, to: back, target, origin, id, cost: total.min(60000.0) as u16 };
                    self.out.push_back((now + SEC, f, false));
                }
            }
        }
    }

    fn learn(&mut self, now: u64, target: Call, via: Call, cost: f64) {
        let old = self.routes.get(&target).filter(|(_, _, until)| *until > now).map(|r| r.1);
        if old.is_none_or(|o| cost < o) {
            self.routes.insert(target, (via, cost, now + self.long()));
        }
    }

    // ------------------------------------------------------------ messages
    fn keep(&mut self, now: u64, msg: Msg) {
        self.changes += 1;
        self.held.push(Held { msg, next: now, offered: vec![], avoid: vec![], aside: vec![], fails: 0, stay: None, have: None, packed: Default::default() });
    }

    fn too_old(&self, now: u64, m: &Msg) -> bool {
        u64::from(m.created) * MIN + if m.origin == self.cfg.call { self.cfg.expiry } else { self.cfg.relay_expiry } < now
    }

    /// A receipt passes by, for us or not: that message has arrived, and nobody needs to carry it any further.
    fn overheard(&mut self, now: u64, r: &Msg) {
        let (Kind::Receipt, &[a, b]) = (r.kind, &r.body[..]) else { return };
        let k = Key { origin: r.dst, bulletin: false, num: u16::from_be_bytes([a, b]) };
        // only the addressee can tell
        let ours = self.held.iter().map(|h| &h.msg).chain(self.sent.get(&k).map(|s| &s.msg)).find(|m| m.key() == k);
        if ours.is_some_and(|m| m.dst != r.origin) {
            return;
        }
        if k.origin != self.cfg.call && self.proofs.insert(k, (r.num, now)).is_none() {
            self.changes += 1;
        }
        if ours.is_some() {
            self.confirmed(k);
        } else if let Some(o) = self.other.as_mut().filter(|_| k.origin == self.cfg.call) {
            o.done.push((k, r.origin));
            self.changes += 1;
        }
    }

    /// `from` tells someone else that it got a message. If it's the addressee of one that we hold, ours isn't needed.
    fn overheard_ack(&mut self, from: Call, tag: &[u8; 3]) {
        let same = |m: &Msg| m.dst == from && (0..16).any(|attempt| Msg { attempt, path: vec![], body: vec![], ..*m }.tag() == *tag);
        let k = self.held.iter().map(|h| &h.msg).chain(self.sent.values().map(|s| &s.msg)).find(|m| same(m)).map(Msg::key);
        if let Some(k) = k {
            self.confirmed(k);
        }
    }

    /// The addressee's receipt for `m`. As a copy of our own making it carries the number of the message's attempt, so that
    /// others don't take it for one they have passed on already.
    fn receipt(&self, now: u64, m: &Msg, num: u16, attempt: u8) -> Msg {
        Msg { kind: Kind::Receipt, attempt, origin: m.dst, num, created: (now / MIN) as u32, dst: m.origin, path: vec![self.cfg.call.code()], body: m.num.to_be_bytes().to_vec() }
    }

    /// A message was handed to us. True: we have it now and are responsible for it.
    fn take(&mut self, now: u64, from: Call, mut m: Msg) -> bool {
        let me = self.cfg.call;
        let (key, id) = (m.key(), (m.key(), m.kind, m.attempt));
        if m.dst != me {
            self.overheard(now, &m);
            if self.too_old(now, &m) {
                return false;
            }
            if let Some((who, _)) = self.seen.get(&id) {
                return *who == from; // the same handover again: our receipt was lost
            }
            if m.kind == Kind::Private && self.is_blocked(m.origin) {
                return false;
            }
            if !self.cfg.relay || m.body.len() > self.longest(m.dst) || self.held.len() >= self.cfg.max_held || m.origin == me {
                return false;
            }
        }
        self.changes += 1;
        let before = self.seen.insert(id, (from, now)).map(|s| s.1);
        if m.dst != me {
            if let Some(&(num, _)) = self.proofs.get(&key).filter(|_| m.kind == Kind::Private) {
                // It has arrived long ago. A new attempt means that the author doesn't know: the receipt was lost on its
                // way back. It goes back from here once more, instead of the message going all the way again.
                if m.attempt > 0 && !self.held.iter().any(|h| h.msg.kind == Kind::Receipt && h.msg.origin == m.dst && h.msg.num == num) {
                    let r = self.receipt(now, &m, num, m.attempt);
                    self.seen.insert((r.key(), r.kind, r.attempt), (me, now));
                    self.keep(now, r);
                }
                return true;
            }
            m.path.push(me.code());
            // one copy is enough, the newest
            if let Some(h) = self.held.iter_mut().find(|h| h.msg.key() == key) {
                if m.attempt > h.msg.attempt {
                    h.msg = m;
                    (h.have, h.packed) = (None, Default::default());
                }
                return true;
            }
            self.keep(now, m);
            return true;
        }
        if m.kind == Kind::Receipt {
            self.overheard(now, &m);
            return true;
        }
        // Handed over by the author itself: our answer is all it needs. Through others a receipt goes back, and again when
        // the message comes again: the first one was lost. Not for an echo, and not while one is still waiting here.
        let waiting = self.held.iter().any(|h| h.msg.kind == Kind::Receipt && h.msg.origin == me && h.msg.dst == m.origin && h.msg.body == key.num.to_be_bytes());
        if m.path.len() > 1 && !waiting && before.is_none_or(|t| t + ECHO < now) {
            self.num = self.num.wrapping_add(1);
            let r = self.receipt(now, &m, self.num, 0);
            self.keep(now, r);
        }
        if self.delivered.insert(key, now).is_none() {
            self.notes.push(Note::Arrived(m));
        }
        true
    }

    fn confirmed(&mut self, k: Key) {
        self.changes += 1;
        self.held.retain(|h| h.msg.key() != k);
        if self.sent.remove(&k).is_some() {
            self.notes.push(Note::Confirmed(k));
        }
    }
    /// The addressee itself has it.
    fn given(&mut self, k: Key, by: Call) {
        if let Some(o) = self.other.as_mut().filter(|_| !self.sent.contains_key(&k)) {
            o.done.push((k, by));
        }
        self.confirmed(k);
    }

    /// `peer` answered an offer.
    fn handed(&mut self, now: u64, peer: Call, tag: [u8; 3], ok: bool) {
        self.worked(now, peer, true);
        let Some(i) = self.held.iter().position(|h| h.msg.tag() == tag && h.offered.contains(&peer)) else { return };
        if ok {
            self.moved += 1;
            self.changes += 1;
            let h = self.held.swap_remove(i);
            let key = h.msg.key();
            self.notes.push(Note::HandedTo(key, peer));
            if peer == h.msg.dst && h.msg.origin == self.cfg.call && h.msg.kind == Kind::Private {
                self.given(key, peer);
            }
        } else {
            let h = &mut self.held[i];
            h.avoid.push((peer, now + 6 * HOUR));
            h.next = now + 10 * SEC;
        }
    }

    /// An offer to `peer` came to nothing.
    fn put_off(&mut self, now: u64, peer: Call, wait: u64, failed: bool) {
        if failed {
            self.worked(now, peer, false);
        }
        let extra = self.rng.below(wait);
        for h in &mut self.held {
            if h.offered.last() == Some(&peer) {
                h.next = h.next.max(now + wait + extra);
                if failed {
                    h.fails += 1;
                    h.avoid.retain(|(c, t)| *c != peer && *t > now);
                    h.avoid.push((peer, now + (4 * MIN << (h.fails - 1).min(5))));
                }
            }
        }
    }

    // ------------------------------------------------------------ bulletins
    fn board_sum(&self) -> u8 {
        let x = self.newest.iter().fold(0u32, |a, (c, n)| {
            let mut h = u32::from(c.code()) << 16 | u32::from(*n);
            h = (h ^ h >> 15).wrapping_mul(0x2C1B_3C6D);
            h = (h ^ h >> 12).wrapping_mul(0x297A_2D39);
            a.wrapping_add(h ^ h >> 15)
        });
        (x >> 24) as u8
    }

    /// Bulletins `theirs` lacks, oldest first for every author, up to `room` bytes.
    fn missing(&self, theirs: &HashMap<Call, u16>, room: usize) -> Vec<Msg> {
        let mut v: Vec<&Msg> = self.bulletins.iter().filter(|m| m.num > theirs.get(&m.origin).copied().unwrap_or(0)).collect();
        v.sort_by_key(|m| (m.created, m.origin, m.num));
        let mut used = 0;
        v.into_iter()
            .take_while(|m| {
                used += m.body.len() + 20;
                used <= room
            })
            .cloned()
            .collect()
    }

    fn gather(&mut self, now: u64, tag: [u8; 3], part: u8, parts: u8, body: Vec<u8>) {
        let State::Gathering { peer, parts: all, .. } = &mut self.state else { return };
        let peer = *peer;
        // zero parts: that was everything
        let last = parts == 0;
        if !last {
            let v = all.entry(tag).or_insert_with(|| vec![None; parts.into()]);
            if let Some(x) = v.get_mut(usize::from(part)) {
                *x = Some(body);
            }
            if v.iter().all(Option::is_some) {
                let whole: Vec<u8> = v.iter().flatten().flatten().copied().collect();
                all.remove(&tag);
                if let Some(m) = Msg::from_bytes(&whole).filter(|m| m.kind == Kind::Bulletin) {
                    // only the next one in line: a gap must stay visible, a connection fills it later
                    if m.num == self.newest.get(&m.origin).copied().unwrap_or(0) + 1 {
                        self.take_bulletin(now, m, peer);
                    }
                }
            }
            return;
        }
        // the others there have them too by now: wait for their next beacons
        self.nbs.values_mut().for_each(|n| n.boards = None);
        if let Some(n) = self.nbs.get_mut(&peer) {
            n.last = now;
        }
        self.go_home(now);
    }

    /// Enough neighbours lack something new: call them all together.
    fn call_out(&mut self, now: u64, sum: u8) -> Option<Frame> {
        self.fresh.retain(|(_, t)| *t + 3 * HOUR > now);
        let lacking = self.nbs.values().filter(|n| n.boards.is_some_and(|b| b != sum) && !n.stays && n.away < now && self.hears_us(n, now) && n.last + self.long() > now).count();
        let pool = self.usable();
        if self.cfg.party == 0 || lacking < self.cfg.party || pool.is_empty() {
            return None;
        }
        let (mut queue, mut ms) = (VecDeque::new(), 0);
        let me = self.cfg.call;
        for (k, _) in &self.fresh {
            let Some(m) = self.bulletins.iter().find(|m| m.key() == *k && !m.body.is_empty()) else { continue };
            let b = m.encode();
            let parts = b.len().div_ceil(POST_BYTES);
            if parts > 15 {
                continue;
            }
            for (i, c) in b.chunks(POST_BYTES).enumerate() {
                let f = Frame::Post { from: me, tag: m.tag(), part: i as u8, parts: parts as u8, body: c.to_vec() };
                ms += phy::air_ms(f.encode().len(), self.cfg.fm).unwrap() + 2 * SEC;
                queue.push_back(f);
            }
            if ms > 4 * MIN {
                break;
            }
        }
        if queue.is_empty() {
            return None;
        }
        let end = Frame::Post { from: me, tag: [0; 3], part: 0, parts: 0, body: vec![] };
        queue.extend([end.clone(), end]);
        ms += 20 * SEC;
        let channel = pool[self.rng.below(pool.len() as u64) as usize];
        self.state = State::Posting { channel, queue, start: u64::MAX, until: now + 2 * ms + 2 * MIN };
        Some(Frame::Call { from: me, channel, secs: (ms / SEC) as u16, boards: sum })
    }

    /// `who` has these bulletins. One taken back by its author, and an author's own, are not worth telling.
    fn has(&mut self, who: Call, keys: Vec<Key>, gave: bool) {
        for key in keys {
            if key.origin != who && self.bulletins.iter().any(|m| m.key() == key && !m.body.is_empty()) {
                self.changes += 1;
                self.notes.push(Note::Has { who, key, tell: gave || key.origin == self.cfg.call });
            }
        }
    }
    /// Stations whose last beacon had the same sum as our bulletins: they most likely have all of them. The sum is one
    /// byte, so it isn't certain.
    pub fn same_boards(&self) -> Vec<Call> {
        let sum = self.board_sum();
        let mut v: Vec<Call> = self.nbs.iter().filter(|(_, n)| n.boards == Some(sum)).map(|(c, _)| *c).collect();
        v.sort();
        v
    }

    fn take_bulletin(&mut self, now: u64, mut m: Msg, from: Call) {
        if m.num > self.newest.get(&m.origin).copied().unwrap_or(0) {
            self.moved += 1;
            self.changes += 1;
            self.newest.insert(m.origin, m.num);
            m.path.push(self.cfg.call.code());
            self.notes.push(Note::Bulletin(m.clone(), from));
            if self.is_blocked(m.origin) {
                return;
            }
            // an empty one, taken back by its author, is no reason to call anybody
            if !m.body.is_empty() {
                self.fresh.push((m.key(), now));
                self.next_sync = self.next_sync.min(now + 30 * SEC + self.rng.below(2 * MIN));
            }
            self.bulletins.push(m);
        }
    }

    // ------------------------------------------------------------ connections
    pub fn scanned(&mut self, now: u64, clear: [bool; 3], channels: [u8; 3]) {
        let State::Checking { peer, id, direct, .. } = self.state else { return };
        let me = self.cfg.call;
        match (0..3).find(|&i| clear[i]) {
            Some(i) => {
                self.state = State::Accepting { peer, id, channel: channels[i], until: now + 40 * SEC, direct, left: self.cfg.agrees.saturating_sub(1), end: 0 };
                self.reply(now, Frame::Accept { from: me, to: peer, id, channel: channels[i] });
            }
            None => {
                self.state = State::Idle;
                self.reply(now, Frame::Decline { from: me, to: peer, id });
            }
        }
    }

    fn write(&mut self, recs: &[Rec]) {
        let peer = match self.state {
            State::Linked { peer, .. } | State::Direct { peer, .. } => Some(peer),
            _ => None,
        };
        let packs = peer.is_some_and(|p| self.packs(p, 0));
        let b: Vec<u8> = recs.iter().flat_map(|r| if packs { r.encode_packed() } else { r.encode() }).collect();
        self.acts.push(Do::Write(b));
    }

    /// Connected with `peer`: is this one for it, or best passed on through it?
    fn goes_to(&self, h: &Held, peer: Call, now: u64) -> bool {
        h.msg.dst == peer || self.next_hop(h, now).is_some_and(|n| n.0 == peer)
    }
    fn mail_for(&mut self, now: u64, peer: Call) -> Vec<Rec> {
        let mut used = 0;
        let mut v = vec![];
        let next: Vec<bool> = self.held.iter().map(|h| self.goes_to(h, peer, now)).collect();
        for (h, go) in self.held.iter_mut().zip(next) {
            used += if go { h.msg.body.len() + 25 } else { 0 };
            if go && used <= self.cfg.visit_bytes.max(h.msg.body.len() + 25) {
                h.offered.retain(|c| *c != peer);
                h.offered.push(peer);
                v.push(Rec::Msg(h.msg.clone()));
                if h.msg.origin == self.cfg.call {
                    self.notes.push(Note::Aired(h.msg.key()));
                }
            }
        }
        v
    }

    pub fn linked(&mut self, now: u64, peer: Call, caller: bool) {
        if let State::Meeting { direct: Some((hz, wide)), .. } = self.state {
            let end = now + if self.cfg.unattended { 20 * MIN } else { 2 * HOUR };
            self.state = State::Direct { peer, caller, hz, wide, until: now + 10 * MIN, end, id: now + 9 * MIN, buf: vec![], told: false, mail: None, last: now };
            if caller {
                // "messages are welcome here": programs up to beta 13 don't answer this, and get none
                self.write(&[Rec::Over]);
            }
            self.worked(now, peer, true);
            self.notes.push(Note::Direct(peer, Talk::Up { hz, wide }));
            return;
        }
        self.state = State::Linked { peer, caller, turn: 0, until: now + self.cfg.visit_max, buf: vec![], acks: vec![], theirs: None, gave: vec![] };
        self.worked(now, peer, true);
        if caller {
            let mut v = vec![];
            if self.cfg.boards {
                v.push(Rec::Boards(self.newest.iter().map(|(c, n)| (*c, *n)).collect()));
            }
            v.extend(self.mail_for(now, peer));
            v.push(Rec::Over);
            self.write(&v);
        }
    }

    pub fn bytes(&mut self, now: u64, data: &[u8]) {
        if matches!(self.state, State::Direct { .. }) {
            return self.direct_bytes(now, data);
        }
        let State::Linked { peer, caller, mut turn, until, mut buf, mut acks, mut theirs, mut gave } = self.state.clone() else { return };
        buf.extend(data);
        let (mut bye, mut said_bye) = (false, false);
        loop {
            match Rec::take(&mut buf) {
                Ok(None) => break,
                Err(()) => {
                    bye = true;
                    break;
                }
                Ok(Some(r)) => match r {
                    Rec::Boards(v) => {
                        let v: HashMap<Call, u16> = v.into_iter().collect();
                        let there = self.bulletins.iter().filter(|m| v.get(&m.origin).is_some_and(|n| *n >= m.num)).map(Msg::key).collect();
                        self.has(peer, there, false);
                        theirs = Some(v);
                    }
                    Rec::Msg(m) if m.kind == Kind::Bulletin => self.take_bulletin(now, m, peer),
                    Rec::Msg(m) => {
                        let tag = m.tag();
                        acks.push(Rec::Ack { tag, ok: self.take(now, peer, m) });
                    }
                    Rec::Ack { tag, ok } => self.handed(now, peer, tag, ok),
                    Rec::Over => {
                        // it answers only after reading what we wrote before
                        self.has(peer, std::mem::take(&mut gave), true);
                        turn += 1;
                        let mut v = std::mem::take(&mut acks);
                        // caller: lists+mail | answerer: receipts, lists, bulletins, mail | caller: receipts, bulletins
                        // | answerer: goodbye
                        if turn == 1 {
                            if let Some(t) = theirs.as_ref().filter(|_| self.cfg.boards) {
                                let new = self.missing(t, self.cfg.visit_bytes);
                                gave = new.iter().map(Msg::key).collect();
                                v.extend(new.into_iter().map(Rec::Msg));
                                if !caller {
                                    v.push(Rec::Boards(self.newest.iter().map(|(c, n)| (*c, *n)).collect()));
                                }
                            }
                            if !caller {
                                v.extend(self.mail_for(now, peer));
                            }
                        }
                        let last = !caller && turn == 2 || turn > 2;
                        if self.cfg.fm {
                            // on HF xara ends every connection with the call sign in Morse, on FM it doesn't
                            v.push(Rec::Id(self.cfg.call));
                        }
                        v.push(if last { Rec::Bye } else { Rec::Over });
                        self.write(&v);
                        said_bye = last;
                    }
                    Rec::Bye => {
                        self.has(peer, std::mem::take(&mut gave), true);
                        bye = true;
                    }
                    _ => {} // belongs to direct connections
                },
            }
        }
        if bye {
            if let Some(nb) = self.nbs.get_mut(&peer) {
                nb.synced = now;
                nb.boards = None; // until its next beacon
            }
            self.acts.push(Do::Disconnect);
            self.state = State::Closing { until: now + 30 * SEC };
        } else if said_bye {
            // all done here; the other side hangs up when it has read everything
            if let Some(nb) = self.nbs.get_mut(&peer) {
                (nb.synced, nb.boards) = (now, None);
            }
            self.state = State::Closing { until: until.max(now + MIN).min(now + 5 * MIN) };
        } else {
            self.state = State::Linked { peer, caller, turn, until, buf, acks, theirs, gave };
        }
    }

    /// The connection ended or never came about.
    pub fn unlinked(&mut self, now: u64) {
        // it may have gone back to a version that couldn't read what we wrote: the old way until its next beacon
        if let State::Linked { peer, caller: true, turn: 0, .. } | State::Direct { peer, .. } = self.state {
            if let Some(nb) = self.nbs.get_mut(&peer) {
                nb.brief = false;
            }
        }
        match self.state {
            State::Linked { peer, .. } => self.broken(now, peer),
            State::Direct { peer, .. } => self.notes.push(Note::Direct(peer, Talk::Down("the connection was lost"))),
            State::Meeting { peer, direct: Some(_), .. } => self.notes.push(Note::Direct(peer, Talk::Down("no connection came about"))),
            State::Meeting { peer, channel, caller, .. } => {
                self.notes.push(Note::NotMet(peer, channel, caller));
                self.not_met(now, peer);
                if let Some(nb) = self.nbs.get_mut(&peer) {
                    nb.synced = now;
                }
            }
            State::Closing { .. } => {}
            _ => return,
        }
        self.go_home(now);
    }

    /// The home frequency didn't work either: a channel may be tried again.
    fn home_failed(&mut self, peer: Call, failed: bool) {
        for h in self.held.iter_mut().filter(|h| failed && h.offered.last() == Some(&peer)) {
            h.stay = None;
        }
    }

    /// Is there something for `peer` that could go out on the home frequency instead of a channel?
    fn fits_home(&self, now: u64, peer: Call) -> bool {
        self.held.iter().any(|h| h.offered.last() == Some(&peer) && h.stay != Some(peer) && self.at_home_way(h, peer, now))
    }
    fn at_home_way(&self, h: &Held, peer: Call, now: u64) -> bool {
        let h = Held { stay: Some(peer), ..h.clone() };
        matches!(self.way(&h, peer, now), Some(Way::Whole | Way::Parts))
    }

    /// Changing to a channel with `peer` came to nothing. What is short enough goes out on the home frequency next.
    fn not_met(&mut self, now: u64, peer: Call) {
        self.put_off(now, peer, 3 * MIN, true);
        for i in 0..self.held.len() {
            if self.held[i].offered.last() != Some(&peer) || self.held[i].stay == Some(peer) {
                continue;
            }
            self.held[i].stay = Some(peer);
            if self.at_home_way(&self.held[i], peer, now) {
                let t = now + 15 * SEC + self.rng.below(20 * SEC);
                let h = &mut self.held[i];
                h.avoid.retain(|a| a.0 != peer);
                h.next = t;
            }
        }
    }

    /// The modem answers a call on the channel: we are not going back to repeat our answer.
    pub fn called(&mut self) {
        if let State::Meeting { until, again, .. } = &mut self.state {
            if let Some((.., end)) = again.take() {
                *until = end;
            }
        }
    }

    /// A connection broke off. Maybe the other station only restarted: it then knows nobody, and could be waiting for a sign
    /// of us. One short signal is enough: the next try if we have mail for it, otherwise our beacon, early.
    fn broken(&mut self, now: u64, peer: Call) {
        self.put_off(now, peer, 3 * MIN, true);
        let mut mail = false;
        for h in self.held.iter_mut().filter(|h| h.offered.last() == Some(&peer)) {
            mail = true;
            if h.fails < 3 {
                h.next = now + 40 * SEC + self.rng.below(40 * SEC);
                h.avoid.retain(|a| a.0 != peer);
            }
        }
        if !mail {
            self.next_beacon = self.next_beacon.min(now + 5 * SEC + self.rng.below(20 * SEC));
            if let Some(nb) = self.nbs.get_mut(&peer) {
                // named first
                nb.reported = 0;
            }
        }
    }

    fn go_home(&mut self, now: u64) {
        self.state = State::Idle;
        self.acts.push(Do::Tune(None));
        // everyone else has been talking meanwhile: listen first
        self.hold = self.hold.max(now + 3 * SEC + self.rng.below(5 * SEC));
        self.load_at = now;
        self.next_sync = self.next_sync.max(now + MIN + self.rng.below(3 * MIN));
    }

    // ------------------------------------------------------------ time
    pub fn poll(&mut self, now: u64) -> Vec<Do> {
        self.direct_mail(now);
        match self.state.clone() {
            State::WaitAck { peer, until, tries, .. } if now >= until => {
                self.state = State::Idle;
                let again = tries < 2;
                self.home_failed(peer, !again);
                self.put_off(now, peer, if again { 20 * SEC } else { 3 * MIN }, !again);
                if again {
                    // same station, once more
                    if let Some(h) = self.held.iter_mut().find(|h| h.offered.last() == Some(&peer)) {
                        h.next = now + 5 * SEC + self.rng.below(15 * SEC);
                    }
                }
            }
            State::Parting { peer, end, .. } if now >= end => {
                self.state = State::Idle;
                self.home_failed(peer, true);
                self.put_off(now, peer, 3 * MIN, true);
            }
            State::Parting { peer, until, tries, .. } if now >= until => {
                if tries >= 2 {
                    self.state = State::Idle;
                    self.home_failed(peer, true);
                    self.put_off(now, peer, 3 * MIN, true);
                } else {
                    let pause = now + 3 * SEC + self.rng.below(12 * SEC);
                    if let State::Parting { parts, have, todo, next, until, tries, .. } = &mut self.state {
                        *tries += 1;
                        *todo = lacking(parts.len(), *have).take(1).collect();
                        (*next, *until) = (pause, u64::MAX);
                    }
                }
            }
            State::Inviting { peer, id, mut channels, until, tries, size, sync } if now >= until => {
                // what is short enough does better on the home frequency than with more questions
                let most = if sync { self.cfg.asks.min(2) } else if self.fits_home(now, peer) { 1 } else { self.cfg.asks };
                if tries < most {
                    // the same question, another channel first
                    channels.rotate_left(1);
                    self.state = State::Inviting { peer, id, channels, until: u64::MAX, tries, size, sync };
                    self.out.push_back((now + SEC + self.rng.below(4 * SEC), Frame::Invite { from: self.cfg.call, to: peer, id, channels, size }, true));
                } else {
                    self.state = State::Idle;
                    self.not_met(now, peer);
                    if let Some(nb) = self.nbs.get_mut(&peer) {
                        nb.synced = now;
                    }
                }
            }
            State::Asking { peer, until, tries, wide, .. } if now >= until => {
                if tries < if wide { 2 } else { 3 } {
                    if let State::Asking { until, .. } = &mut self.state {
                        *until = u64::MAX;
                    }
                    self.ask(now);
                } else {
                    self.worked(now, peer, false);
                    self.hang_up(now, "no answer");
                }
            }
            // the modem ends a connection after about 90 seconds without data; the caller speaks up first
            State::Direct { until, end, id, last, caller, .. } if now >= until || now >= end || now >= id || self.modem_empty && now >= last + if caller { MIN } else { 75 * SEC } => {
                if now >= end || now >= until {
                    self.hang_up(now, if now >= end { "it lasted long enough" } else { "nothing happened for ten minutes" });
                } else {
                    self.write(&[Rec::Id(self.cfg.call)]);
                    if let State::Direct { id, last, .. } = &mut self.state {
                        (*id, *last) = (now + 9 * MIN, now);
                    }
                }
            }
            State::Meeting { peer, channel, until, direct, again: Some((left, id, end)), .. } if now >= until => {
                // nobody calls: our answer must have been lost
                self.acts.push(Do::Tune(None));
                self.state = State::Accepting { peer, id, channel, until: now + 40 * SEC, direct, left, end };
                self.reply(now, Frame::Accept { from: self.cfg.call, to: peer, id, channel });
            }
            State::Checking { until, .. } | State::Posting { until, .. } | State::Gathering { until, .. } | State::Accepting { until, .. } if now >= until => self.go_home(now),
            State::Meeting { until, .. } | State::Linked { until, .. } | State::Closing { until } if now >= until => {
                self.acts.push(Do::Disconnect);
                self.unlinked(now);
            }
            _ => {}
        }
        // decided meanwhile
        let (asking, accepting) = (matches!(self.state, State::Inviting { .. }), matches!(self.state, State::Accepting { .. }));
        self.out.retain(|(_, f, _)| match f {
            Frame::Invite { .. } => asking,
            Frame::Accept { .. } => accepting,
            _ => true,
        });
        if self.guest.is_some_and(|g| now >= g.3) {
            self.answer_direct(now, false);
        }
        std::mem::take(&mut self.acts)
    }

    /// Housekeeping, about once a minute.
    pub fn tidy(&mut self, now: u64) {
        self.tally(now, 0);
        let mut i = 0;
        while i < self.held.len() {
            if self.too_old(now, &self.held[i].msg) {
                self.changes += 1;
                let h = self.held.swap_remove(i);
                self.notes.push(Note::Dropped(h.msg.key(), h.msg.attempt));
            } else {
                i += 1;
            }
        }
        let due: Vec<Key> = self.sent.iter().filter(|(_, s)| s.resend <= now || self.too_old(now, &s.msg)).map(|(k, _)| *k).collect();
        for k in due {
            self.changes += 1;
            if self.too_old(now, &self.sent[&k].msg) {
                self.sent.remove(&k);
                self.notes.push(Note::Expired(k));
                continue;
            }
            let still_here = self.holds(&k) || self.other.as_ref().is_some_and(|o| o.holds.contains(&k));
            let wait = self.cfg.resend;
            let s = self.sent.get_mut(&k).unwrap();
            s.resend = now + wait;
            if !still_here && s.msg.attempt < 15 {
                s.msg.attempt += 1;
                s.resend = now + if s.msg.attempt < 3 { wait } else { 3 * wait };
                let m = s.msg.clone();
                self.keep(now, m);
            }
        }
        let keep = 2 * LIMIT;
        self.proofs.retain(|_, (_, t)| *t + keep > now);
        self.seen.retain(|_, (_, t)| *t + keep > now);
        self.delivered.retain(|_, t| *t + keep > now);
        self.asked.retain(|_, a| a.at + 10 * MIN > now);
        self.pieces.retain(|_, p| p.at + 6 * HOUR > now);
        self.nbs.retain(|_, n| n.last + 12 * HOUR > now);
        self.introduced.retain(|_, i| i.0 + 2 * INTRO > now);
        self.names.retain(|_, n| n.1 + 48 * HOUR > now);
        let long = self.long();
        for n in self.nbs.values_mut() {
            n.luck += (0.8 - n.luck) * 0.005; // forget slowly
            n.lists.retain(|_, (_, t)| *t + 2 * long > now);
        }
    }

    /// Something to send on the home frequency right now?
    pub fn wants_air(&mut self, now: u64) -> bool {
        if self.on_air.is_some() || self.silent {
            return false;
        }
        if let State::Posting { start, .. } = self.state {
            return now >= start;
        }
        if !self.at_home() {
            return false;
        }
        // answers go at once, everything else waits for others' answers
        if self.out.iter().any(|(t, _, urgent)| *urgent && *t <= now) {
            return true;
        }
        if let State::Parting { todo, next, .. } = &self.state {
            return now >= self.hold.max(*next) && !todo.is_empty() && self.may_start();
        }
        if now < self.hold || self.state != State::Idle {
            return false;
        }
        if !self.may_start() {
            return self.out.iter().any(|(t, _, _)| *t <= now);
        }
        self.out.iter().any(|(t, _, _)| *t <= now)
            || self.held.iter().any(|h| h.next <= now)
            || self.other.as_ref().is_some_and(|o| o.seek.values().any(|t| *t <= now))
            || self.cfg.boards && !self.cfg.stays && self.next_sync <= now
            || self.next_beacon <= now
    }

    /// Whether the next frame answers someone who is waiting.
    pub fn urgent(&self, now: u64) -> bool {
        self.posting() || self.out.iter().any(|(t, _, u)| *u && *t <= now)
    }

    /// The channel is clear: the frame to send. The caller must report its end with `frame_sent`.
    pub fn take_frame(&mut self, now: u64) -> Option<Vec<u8>> {
        let f = self.choose(now)?;
        let b = self.coded(now, &f);
        self.on_air = Some((f, b.len()));
        Some(b)
    }

    /// Does this neighbour get packed text and brief frames? One that went back to an old version can't tell us at once: after
    /// three failures in a row the fourth try is the old way.
    fn packs(&self, peer: Call, fails: u32) -> bool {
        fails % 4 != 3 && self.nbs.get(&peer).is_some_and(|n| n.brief)
    }
    /// The brief form for this neighbour, if both know who is meant.
    fn brief(&self, h: &Held, peer: Call, minute: Option<u32>) -> Option<Vec<u8>> {
        let m = &h.msg;
        (self.packs(peer, h.fails) && m.origin == self.cfg.call && m.dst == peer && !self.twins.contains(&peer)).then(|| m.brief(h.packed(), minute))?
    }
    /// The bytes of a held message for this neighbour, in one frame.
    fn whole(&self, now: u64, h: &Held, peer: Call) -> Vec<u8> {
        let from = self.cfg.call;
        match self.brief(h, peer, Some((now / MIN) as u32)) {
            Some(msg) => Frame::Brief { from, to: peer.mark(), msg }.encode(),
            None => Frame::data(from, peer, &h.msg, h.packed().filter(|_| self.packs(peer, h.fails))),
        }
    }
    /// The bytes that go in parts, and whether they are the brief form. Always the same ones: the time in full.
    fn to_cut(&self, h: &Held, peer: Call) -> (Vec<u8>, bool) {
        match self.brief(h, peer, None) {
            Some(b) => (b, true),
            None => (h.msg.encode_with(h.packed().filter(|_| self.packs(peer, h.fails))), false),
        }
    }
    fn cut_size(&self, brief: bool) -> usize {
        if brief { brief_part_bytes(self.cfg.call) } else { part_bytes(self.cfg.call) }
    }
    fn coded(&self, now: u64, f: &Frame) -> Vec<u8> {
        if let Frame::Data { to, msg, .. } = f {
            if let Some(h) = self.held.iter().find(|h| h.msg == *msg) {
                return self.whole(now, h, *to);
            }
        }
        f.encode()
    }

    fn choose(&mut self, now: u64) -> Option<Frame> {
        if let State::Posting { queue, .. } = &mut self.state {
            return queue.pop_front();
        }
        if let Some(i) = self.out.iter().position(|(t, _, u)| *u && *t <= now) {
            return self.out.remove(i).map(|x| x.1);
        }
        if matches!(self.state, State::Parting { .. }) {
            return if self.may_start() { self.next_part() } else { None };
        }
        if let Some(i) = self.out.iter().position(|(t, _, _)| *t <= now) {
            return self.out.remove(i).map(|x| x.1);
        }
        if !self.may_start() {
            return None;
        }
        if let Some(f) = self.choose_mail(now) {
            return Some(f);
        }
        if self.cfg.boards && !self.cfg.stays && self.next_sync <= now {
            self.next_sync = now + 10 * MIN + self.rng.below(5 * MIN);
            let sum = self.board_sum();
            if let Some(f) = self.call_out(now, sum) {
                return Some(f);
            }
            let peer = self
                .nbs
                .iter()
                .filter(|(_, n)| n.boards.is_some_and(|b| b != sum) && !n.stays && n.away < now && (n.synced == 0 || n.synced + 20 * MIN < now) && self.hears_us(n, now))
                .filter_map(|(c, _)| Some((*c, self.link(*c, now)?)))
                .min_by(|a, b| a.1.total_cmp(&b.1).then(a.0.cmp(&b.0)));
            if let Some((peer, cost)) = peer {
                if cost < 200.0 {
                    if let Some(f) = self.invite(peer, SYNC | u16::from(sum), true) {
                        return Some(f);
                    }
                }
            }
        }
        (self.next_beacon <= now).then(|| self.beacon(now))
    }

    /// Ask around for a station: soon once more, in case nobody could listen, then less and less often.
    fn ask_for(&mut self, dst: Call, now: u64) -> Option<Frame> {
        let me = self.cfg.call;
        let (last, n) = self.queries.get(&dst).copied().unwrap_or((0, 0));
        let n = if last + 48 * HOUR < now { 0 } else { n };
        let wait = if n == 1 { 4 * MIN } else { 20 * MIN << n.min(6) };
        (n == 0 || last + wait < now).then(|| {
            self.queries.insert(dst, (now, n + 1));
            self.query_id = self.query_id.wrapping_add(1);
            Frame::Query { from: me, target: dst, origin: me.code(), id: self.query_id, hops: self.cfg.query_hops - 1, cost: 0 }
        })
    }

    fn choose_mail(&mut self, now: u64) -> Option<Frame> {
        let sought: Vec<Call> = self.other.iter().flat_map(|o| &o.seek).filter(|s| *s.1 <= now).map(|s| *s.0).collect();
        for c in sought {
            let next = now + 4 * MIN + self.rng.below(4 * MIN);
            self.other.as_mut().unwrap().seek.insert(c, next);
            if let Some(f) = self.ask_for(c, now) {
                return Some(f);
            }
        }
        let me = self.cfg.call;
        let mut due: Vec<usize> = (0..self.held.len()).filter(|&i| self.held[i].next <= now).collect();
        due.sort_by_key(|&i| (self.held[i].msg.body.len() > 300, self.held[i].msg.created));
        for i in due {
            let dst = self.held[i].msg.dst;
            let Some((peer, _)) = self.next_hop(&self.held[i], now) else {
                self.held[i].next = now + 4 * MIN + self.rng.below(4 * MIN);
                // only resting after a first failure: no need to ask around yet
                let h = &self.held[i];
                if h.fails == 1 && self.next_hop(&Held { avoid: vec![], ..h.clone() }, now).is_some() {
                    let t = h.avoid.iter().map(|a| a.1).filter(|t| *t > now).min().unwrap_or(now);
                    self.held[i].next = t + self.rng.below(30 * SEC);
                    continue;
                }
                if self.waits.contains(&dst) {
                    continue;
                }
                if let Some(f) = self.ask_for(dst, now) {
                    return Some(f);
                }
                continue;
            };
            if self.nbs[&peer].away > now {
                self.held[i].next = self.nbs[&peer].away + self.rng.below(20 * SEC);
                continue;
            }
            // everything for the same station
            let all: usize = (0..self.held.len()).filter(|&k| self.next_hop(&self.held[k], now).is_some_and(|n| n.0 == peer)).map(|k| self.held[k].text(self.packs(peer, 0)) + 25).sum();
            let way = self.way(&self.held[i], peer, now);
            let (there, back) = self.path(peer, now);
            let alone = self.apart(peer) || self.held[i].stay == Some(peer) || phy::link_rate(there.min(back), self.cfg.fm) <= phy::LINK_MIN;
            let h = &mut self.held[i];
            h.offered.retain(|c| *c != peer);
            h.offered.push(peer);
            if way == Some(Way::Parts) {
                return self.in_parts(now, i, peer);
            }
            let f = Frame::Data { from: me, to: peer, msg: h.msg.clone() };
            let bunch = phy::air_ms(all, self.cfg.fm).is_some_and(|b| b <= 2 * self.cfg.move_over);
            if way == Some(Way::Whole) && (bunch || alone) {
                return Some(f);
            }
            let f = self.invite(peer, all.min(usize::from(SYNC) - 1) as u16, false);
            if f.is_some() {
                return f;
            }
            // no channel we may call on: wait for them to call
        }
        None
    }

    fn invite(&mut self, peer: Call, size: u16, sync: bool) -> Option<Frame> {
        let mut pool = self.usable();
        if pool.is_empty() {
            return None;
        }
        self.invite_id = self.invite_id.wrapping_add(1).max(1);
        for i in 0..pool.len().min(3) {
            let k = i + self.rng.below((pool.len() - i) as u64) as usize;
            pool.swap(i, k);
        }
        let channels = [0, 1, 2].map(|i| pool[i % pool.len()]);
        self.state = State::Inviting { peer, id: self.invite_id, channels, until: u64::MAX, tries: 0, size, sync };
        Some(Frame::Invite { from: self.cfg.call, to: peer, id: self.invite_id, channels, size })
    }

    /// How long a neighbour is remembered without a sign of it: about three gaps between beacons, two hours at least.
    fn long(&self) -> u64 {
        LONG.max(3 * self.cfg.beacon)
    }

    fn beacon(&mut self, now: u64) -> Frame {
        // the busier the channel, the rarer the beacons
        let k = (self.load / 0.12).clamp(1.0, 4.0);
        let iv = (self.cfg.beacon as f64 * k * (0.85 + 0.3 * self.rng.f())) as u64;
        self.next_beacon = now + iv;
        self.beaconed = Some(now);
        self.seq = self.seq.wrapping_add(1);
        // in every second beacon, or every one when they are an hour apart: a station that someone here doesn't seem to hear,
        // someone heard twice at least, so that its list is known
        let fresh = || self.nbs.iter().filter(|(_, n)| n.last + self.long() > now && n.beacons > 0);
        let intro = fresh()
            .filter(|_| self.seq % 2 == 0 || self.cfg.beacon >= 30 * MIN)
            .filter(|(c, n)| self.introduced.get(c).is_none_or(|i| i.0 + if i.2 < 2 { HOUR } else { INTRO } < now || i.1 != n.grid))
            .filter(|(c, _)| fresh().any(|(o, x)| o != *c && x.beacons > 1 && !x.lists.contains_key(&c.code())))
            .map(|(c, n)| (*c, n.grid))
            .min();
        if let Some((c, g)) = intro {
            self.introduced_now(now, c, g);
        }
        let mut v: Vec<(Call, u64)> = self.nbs.iter().filter(|(_, n)| n.last + self.long() > now).map(|(c, n)| (*c, n.reported)).collect();
        v.sort_by_key(|x| (x.1, x.0));
        let heard = v
            .into_iter()
            .take(Frame::room(self.cfg.call, intro.is_some()))
            .map(|(c, _)| {
                let n = self.nbs.get_mut(&c).unwrap();
                n.reported = now;
                Heard { code: c.code(), snr: n.snr.round().clamp(-16.0, 15.0) as i8, age: ((now - n.last) / (15 * MIN)).min(7) as u8 }
            })
            .collect();
        let flags = if self.cfg.relay { F_RELAY } else { 0 } | if self.cfg.unattended { 0 } else { F_ATTENDED } | if self.cfg.stays { F_STAYS } else { 0 } | F_PARTS | if self.twins.contains(&self.cfg.call) { 0 } else { F_BRIEF };
        Frame::Beacon { from: self.cfg.call, grid: self.cfg.grid, flags, seq: self.seq, boards: self.board_sum(), heard, intro }
    }

    /// Our transmission just ended.
    fn went_out(&mut self, tags: &[[u8; 3]]) {
        let me = self.cfg.call;
        let ours = self.held.iter().filter(|h| h.msg.origin == me && tags.contains(&h.msg.tag())).map(|h| Note::Aired(h.msg.key()));
        self.notes.extend(ours);
    }
    pub fn frame_sent(&mut self, now: u64) {
        let Some((f, n)) = self.on_air.take() else { return };
        if !matches!(f, Frame::Post { .. }) {
            self.tally(now, phy::air_ms(n, self.cfg.fm).unwrap_or(0));
        }
        match f {
            // the answer comes soon
            _ if f.asks_place() => self.hold = self.hold.max(now + 15 * SEC),
            Frame::Data { to, msg, .. } => {
                self.went_out(&[msg.tag()]);
                let tries = self.retry_no(to);
                self.state = State::WaitAck { peer: to, tag: msg.tag(), until: now + 16 * SEC, tries };
            }
            Frame::Part { ask, .. } | Frame::BriefPart { ask, .. } => {
                if let State::Parting { tag, .. } = self.state {
                    self.went_out(&[tag]);
                }
                let pause = now + 3 * SEC + self.rng.below(4 * SEC);
                if let State::Parting { next, until, .. } = &mut self.state {
                    (*next, *until) = if ask { (u64::MAX, now + 16 * SEC) } else { (pause, u64::MAX) };
                }
            }
            Frame::Invite { .. } => {
                let State::Inviting { peer, .. } = self.state else { return };
                let n = self.retry_no(peer);
                if let State::Inviting { until, tries, .. } = &mut self.state {
                    *until = now + ANSWERS;
                    *tries = n;
                }
            }
            Frame::Direct { .. } => {
                if let State::Asking { until, tries, wide, .. } = &mut self.state {
                    // for a wide one the other operator has to press a button
                    *until = now + if *wide { 95 * SEC } else { 40 * SEC };
                    *tries += 1;
                }
            }
            Frame::Call { .. } => {
                if let State::Posting { channel, start, .. } = &mut self.state {
                    // time for everyone to get there, and for the modem to judge the channel
                    *start = now + 5 * SEC;
                    self.acts.push(Do::Tune(Some(*channel)));
                }
            }
            Frame::Post { .. } => {
                if matches!(&self.state, State::Posting { queue, .. } if queue.is_empty()) {
                    self.fresh.clear();
                    self.nbs.values_mut().for_each(|n| n.boards = None);
                    self.go_home(now);
                }
            }
            Frame::Accept { .. } => {
                if let State::Accepting { peer, id, channel, direct, left, end, .. } = self.state {
                    if let Some((hz, wide)) = direct {
                        self.acts.push(Do::Direct { hz, wide });
                    }
                    self.acts.push(Do::Tune(Some(channel)));
                    let end = if end == 0 { now + if direct.is_some() { MIN } else { CALLS } } else { end };
                    // the last time we stay to the end: maybe it's the calls that we don't hear
                    let again = (left > 0 && now + COMES + 15 * SEC < end).then_some((left - 1, id, end));
                    self.state = State::Meeting { peer, channel, until: if again.is_some() { now + COMES } else { end }, caller: false, direct, again };
                }
            }
            _ => {}
        }
    }

    /// Which try in a row this is with `peer`.
    fn retry_no(&mut self, peer: Call) -> u8 {
        let e = self.retry.entry(peer).or_insert(0);
        *e += 1;
        *e
    }

    pub fn neighbours(&self, now: u64) -> HashSet<Call> {
        self.nbs.iter().filter(|(_, n)| n.last + self.long() > now).map(|(c, _)| *c).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Who has a bulletin is known from its list, or when it goes on after we wrote it; never when the connection breaks first.
    #[test]
    fn who_has_a_bulletin() {
        let (a, b) = (Call::parse("Q1AA").unwrap(), Call::parse("Q2BB").unwrap());
        let writes = |n: &mut Node| n.poll(HOUR).into_iter().filter_map(|d| if let Do::Write(b) = d { Some(b) } else { None }).flatten().collect::<Vec<u8>>();
        let has = |n: &mut Node| std::mem::take(&mut n.notes).into_iter().filter_map(|x| if let Note::Has { who, key, tell } = x { Some((who, key, tell)) } else { None }).collect::<Vec<_>>();
        for broken in [true, false] {
            let mut n = [Node::new(Config::new(a), 1, HOUR), Node::new(Config::new(b), 2, HOUR)];
            let mine = n[0].post(HOUR, b"news of a".to_vec());
            let gone = n[0].post(HOUR, b"gone".to_vec());
            assert!(n[0].withdraw(&gone));
            let theirs = n[1].post(HOUR, b"news of b".to_vec());
            n[0].linked(HOUR, b, true);
            n[1].linked(HOUR, a, false);
            // lists; the answerer's bulletins and its list; the caller's bulletins; goodbye
            for i in 0..4 {
                let w = writes(&mut n[i % 2]);
                assert!(!w.is_empty(), "turn {i}");
                if i == 3 {
                    assert_eq!(has(&mut n[0]), [], "not before the other side answered");
                    assert_eq!(has(&mut n[1]), [(a, theirs, true)]);
                    if broken {
                        n[0].unlinked(HOUR);
                        assert_eq!(has(&mut n[0]), []);
                        break;
                    }
                }
                n[1 - i % 2].bytes(HOUR, &w);
                if i == 1 {
                    assert!(n[0].notes.iter().any(|x| matches!(x, Note::Bulletin(m, from) if m.key() == theirs && *from == b)));
                    has(&mut n[0]);
                }
            }
            if !broken {
                assert_eq!(has(&mut n[0]), [(b, mine, true)]);
            }
            // the next time its list says so, also after a broken connection; its own bulletins aren't worth telling
            n[0].state = State::Idle;
            n[0].linked(HOUR, b, false);
            writes(&mut n[0]);
            let list: Vec<(Call, u16)> = n[1].newest();
            n[0].bytes(HOUR, &Rec::Boards(list).encode());
            assert_eq!(has(&mut n[0]), [(b, mine, true)]);
        }
    }

    /// In a direct connection: a removed bulletin is answered with its empty self, which means "removed", and isn't listed.
    #[test]
    fn a_removed_bulletin_is_answered_as_removed() {
        let (me, them) = (Call::parse("Q1AA").unwrap(), Call::parse("Q2BB").unwrap());
        let mut n = Node::new(Config::new(me), 1, HOUR);
        let gone = n.post(HOUR, b"gone\nsoon".to_vec());
        let kept = n.post(HOUR, b"kept".to_vec());
        assert!(n.withdraw(&gone));
        n.state = State::Direct { peer: them, caller: false, hz: 7_101_000, wide: false, until: 2 * HOUR, end: 3 * HOUR, id: 2 * HOUR, buf: vec![], told: false, mail: None, last: HOUR };
        let mut ask = |r: Rec| {
            n.bytes(HOUR, &r.encode());
            let mut b: Vec<u8> = n.poll(HOUR).into_iter().filter_map(|d| if let Do::Write(b) = d { Some(b) } else { None }).flatten().collect();
            let r = Rec::take(&mut b).unwrap().unwrap();
            assert!(b.is_empty());
            r
        };
        let Rec::Listing(l) = ask(Rec::List) else { panic!() };
        assert_eq!(l.iter().map(|i| i.num).collect::<Vec<_>>(), [kept.num]);
        let Rec::Page(m) = ask(Rec::Get { origin: me, num: gone.num }) else { panic!() };
        assert!(m.key() == gone && m.body.is_empty());
        let Rec::Page(m) = ask(Rec::Get { origin: me, num: kept.num }) else { panic!() };
        assert_eq!(m.body, b"kept");
        assert_eq!(ask(Rec::Get { origin: them, num: 3 }), Rec::Say("Bulletin Q2BB/3 isn't here.".into()));
        // one asked for by number costs about as much as the words would
        assert!(Rec::Page(n.bulletins()[0].clone()).encode().len() < 30);
    }

    /// A station heard without its beacon: one question, and its beacon comes early. Others leave the air free meanwhile.
    #[test]
    fn a_station_says_where_it_is_when_asked() {
        let (a, b) = (q("Q1AA"), q("Q2BB"));
        let ask = Frame::ask_place(a, b);
        assert!(ask.asks_place() && Frame::decode(&ask.encode()).unwrap().asks_place());
        assert!(broadcast(ask.encode().len()).unwrap().2 < 7 * SEC);
        assert!(!Frame::Route { from: a, to: b, target: b.code(), origin: 77, id: 0, cost: u16::MAX }.asks_place());
        let new = |c: Call, grid| {
            let mut n = Node::new(Config { boards: false, grid, unattended: false, ..Config::new(c) }, 1, HOUR);
            n.next_beacon = 9 * HOUR;
            n
        };
        let (mut n, mut m, mut o) = (new(a, 1), new(b, 4567), new(q("Q3CC"), 2));
        assert!(n.ask_place(HOUR, b).is_err(), "not heard here");
        n.heard(HOUR, &Frame::Decline { from: b, to: q("Q3CC"), id: 1 }.encode(), -9.0);
        n.hold = 0;
        n.ask_place(HOUR, b).unwrap();
        assert!(n.ask_place(HOUR + 9 * MIN, b).is_err(), "asked already");
        assert!(n.wants_air(HOUR));
        let f = n.take_frame(HOUR).unwrap();
        n.frame_sent(HOUR + 6 * SEC);
        assert_eq!(f, ask.encode());
        let t = HOUR + 6 * SEC;
        m.heard(t, &f, -9.0);
        o.heard(t, &f, -9.0);
        assert!(o.next_beacon == 9 * HOUR && o.hold >= t + 15 * SEC && m.next_beacon <= t + 5 * SEC);
        assert!(m.wants_air(t + 5 * SEC));
        let back = m.take_frame(t + 5 * SEC).unwrap();
        m.frame_sent(t + 11 * SEC);
        n.heard(t + 11 * SEC, &back, -9.0);
        assert_eq!(n.stations(t + 11 * SEC)[0].grid, 4567);
        assert!(n.ask_place(5 * HOUR, b).is_err(), "known now");
        // asked again at once: not right after a beacon
        m.next_beacon = 9 * HOUR;
        m.heard(t + 30 * SEC, &f, -9.0);
        assert!(m.next_beacon >= t + 5 * MIN && m.next_beacon < t + 6 * MIN);
        n.attend(HOUR, false);
        assert!(n.ask_place(9 * HOUR, b).is_err(), "nobody there");
    }
    /// On another band nobody is asked about stations that mail waits for, until they are heard there or something new is written.
    #[test]
    fn mail_waits_quietly_after_a_change_of_band() {
        let mut n = Node::new(Config { boards: false, ..Config::new(q("Q1AA")) }, 1, HOUR);
        let (b, c) = (q("Q2BB"), q("Q3CC"));
        let k = n.send(HOUR, b, b"one".to_vec()).unwrap();
        n.send(HOUR, c, b"two".to_vec()).unwrap();
        let asks = |n: &mut Node, from: u64, mins: u64| {
            let mut v = vec![];
            for s in 0..mins * 60 {
                let now = from + s * SEC;
                n.poll(now);
                if let Some(f) = n.take_frame(now) {
                    n.frame_sent(now + SEC);
                    v.push(Frame::decode(&f).unwrap());
                }
            }
            v
        };
        let about = |v: &[Frame], c: Call| v.iter().filter(|f| matches!(f, Frame::Query { target, .. } if *target == c)).count();
        let v = asks(&mut n, HOUR, 30);
        assert!(about(&v, b) > 0 && about(&v, c) > 0);
        n.move_to(2 * HOUR, 7_102_750, true, vec![true; 3]);
        let v = asks(&mut n, 2 * HOUR, 120);
        assert_eq!((about(&v, b), about(&v, c)), (0, 0));
        assert!(n.holds(&k));
        // heard here: delivery goes on soon, straight to it
        n.heard(5 * HOUR, &Frame::Beacon { from: b, grid: 1, flags: 3, seq: 1, boards: 0, heard: vec![], intro: None }.encode(), 5.0);
        let v = asks(&mut n, 5 * HOUR, 1);
        assert!(v.iter().any(|f| matches!(f, Frame::Data { to, msg, .. } if *to == b && msg.key() == k)), "{v:?}");
        assert_eq!(about(&v, c), 0);
        // a new message: the operator wants to know
        n.send(6 * HOUR, c, b"three".to_vec()).unwrap();
        let v = asks(&mut n, 6 * HOUR, 10);
        assert!(about(&v, c) > 0);
    }

    /// Two stations in a direct connection: what waits goes over it, also for others that the other one can reach.
    #[test]
    fn waiting_messages_use_a_direct_connection() {
        let (a, b, far, lost) = (q("Q1AA"), q("Q2BB"), q("Q9ZZ"), q("Q8YY"));
        let mut n = [Node::new(Config::new(a), 1, HOUR), Node::new(Config::new(b), 2, HOUR)];
        let now = HOUR;
        n[0].heard(now, &Frame::Beacon { from: b, grid: 1, flags: 3, seq: 1, boards: 0, heard: vec![Heard { code: far.code(), snr: 5, age: 0 }, Heard { code: a.code(), snr: 5, age: 0 }], intro: None }.encode(), 5.0);
        n[1].heard(now, &Frame::Beacon { from: a, grid: 1, flags: 3, seq: 1, boards: 0, heard: vec![], intro: None }.encode(), 5.0);
        let early = n[0].send(now, b, b"for you".to_vec()).unwrap();
        let on = n[0].send(now, far, b"pass it on".to_vec()).unwrap();
        let stays = n[0].send(now, lost, b"nobody knows".to_vec()).unwrap();
        let big: Vec<_> = (0..3).map(|_| n[1].send(now, a, vec![b'x'; 290]).unwrap()).collect();
        let up = |n: &mut Node, peer, caller| {
            n.state = State::Meeting { peer, channel: DIRECT, until: now + MIN, caller, direct: Some((7_118_000, false)), again: None };
            n.acts.clear();
            n.linked(now, peer, caller);
        };
        fn wrote(n: &mut Node, now: u64) -> Vec<u8> {
            n.poll(now).into_iter().filter_map(|d| if let Do::Write(b) = d { Some(b) } else { None }).flatten().collect()
        }
        up(&mut n[0], b, true);
        up(&mut n[1], a, false);
        // the answerer waits for the word: an older caller never gives it
        assert!(wrote(&mut n[1], now).is_empty());
        let (mut most, mut late) = (0, None);
        for turn in 0..20 {
            for i in 0..2 {
                let d = wrote(&mut n[i], now);
                most = most.max(d.len());
                if turn == 0 && i == 0 {
                    assert_eq!(d, Rec::Over.encode());
                }
                n[1 - i].bytes(now, &d);
            }
            if turn == 8 {
                late = n[0].send(now, b, b"typed meanwhile".to_vec());
            }
        }
        assert!(most < 420, "{most} bytes at once: chat would wait");
        let got = |n: &Node, k: Key| n.notes.iter().any(|x| matches!(x, Note::Arrived(m) if m.key() == k));
        assert!(got(&n[1], early) && got(&n[1], late.unwrap()) && big.iter().all(|k| got(&n[0], *k)));
        assert!(n[1].holds(&on) && !n[0].holds(&on) && n[0].holds(&stays));
        for (i, k) in [(0, early), (0, late.unwrap()), (1, big[0]), (1, big[2])] {
            assert!(n[i].notes.contains(&Note::Confirmed(k)));
        }
        assert_eq!((n[0].direct_given(), n[1].direct_given()), ((0, 3), (0, 3)));
        assert!(!n[0].notes.iter().chain(&n[1].notes).any(|x| matches!(x, Note::Direct(_, Talk::Got(_)))));

        // an older program doesn't give the word back: nothing goes out, nothing is lost
        let mut o = Node::new(Config::new(a), 1, HOUR);
        let k = o.send(now, b, b"hello".to_vec()).unwrap();
        up(&mut o, b, true);
        assert_eq!(wrote(&mut o, now), Rec::Over.encode());
        o.bytes(now, &Rec::Say("hi".into()).encode());
        assert!(wrote(&mut o, now).is_empty() && o.holds(&k));
    }

    #[test]
    fn blocked_authors_get_no_further() {
        let mut n = Node::new(Config::new(q("Q2BB")), 1, 0);
        let bulletin = |by: &str, num| Msg { kind: Kind::Bulletin, dst: Call::NONE, ..private(by, "Q1AA", num, 0, &[by]) };
        assert!(n.take(HOUR, q("Q3CC"), private("Q1AA", "Q9ZZ", 1, 0, &["Q1AA"])));
        assert!(n.take(HOUR, q("Q3CC"), private("Q4DD", "Q9ZZ", 1, 0, &["Q4DD"])));
        n.take_bulletin(HOUR, bulletin("Q1AA", 1), q("Q3CC"));
        let sum = n.board_sum();
        // whatever the suffix; not ourselves
        assert_eq!(n.block(&[q("Q1AA-7"), q("Q2BB")]), 1);
        assert_eq!(n.cfg.blocked, [q("Q1AA")]);
        assert_eq!((n.held(), n.bulletins.len()), (1, 0));
        assert_eq!(n.board_sum(), sum, "neighbours would offer it again");
        // from itself or handed over by others: refused, each time it is offered
        for by in ["Q1AA", "Q3CC", "Q3CC"] {
            assert!(!n.take(HOUR, q(by), private("Q1AA-2", "Q9ZZ", 2, 0, &["Q1AA-2"])));
        }
        // a bulletin is shown to the operator but goes nowhere, and is taken for known
        n.take_bulletin(HOUR, bulletin("Q1AA", 2), q("Q3CC"));
        assert!(n.notes.iter().any(|x| matches!(x, Note::Bulletin(m, _) if m.num == 2)));
        assert!(n.bulletins.is_empty() && n.fresh.is_empty() && n.newest[&q("Q1AA")] == 2);
        // to us, and its receipt for someone else's message: as ever
        assert!(n.take(HOUR, q("Q1AA"), private("Q1AA", "Q2BB", 3, 0, &["Q1AA"])));
        assert!(n.notes.iter().any(|x| matches!(x, Note::Arrived(m) if m.num == 3)));
        assert!(n.take(HOUR, q("Q1AA"), receipt(&private("Q4DD", "Q1AA", 8, 0, &["Q4DD"]), 4)));
        // and back
        n.block(&[]);
        assert!(n.take(HOUR, q("Q1AA"), private("Q1AA", "Q9ZZ", 5, 0, &["Q1AA"])));
    }

    fn q(s: &str) -> Call {
        Call::parse(s).unwrap()
    }
    fn private(from: &str, to: &str, num: u16, attempt: u8, path: &[&str]) -> Msg {
        Msg { kind: Kind::Private, attempt, origin: q(from), num, created: 60, dst: q(to), path: path.iter().map(|c| q(c).code()).collect(), body: b"hello".to_vec() }
    }
    fn receipt(m: &Msg, num: u16) -> Msg {
        Msg { kind: Kind::Receipt, attempt: 0, origin: m.dst, num, created: 60, dst: m.origin, path: vec![m.dst.code()], body: m.num.to_be_bytes().to_vec() }
    }
    fn hears(n: &mut Node, now: u64, from: &str, to: &str, msg: Msg) {
        n.heard(now, &Frame::Data { from: q(from), to: q(to), msg }.encode(), 5.0);
    }
    const DAY: u64 = 24 * HOUR;

    /// Three copies on the first day, then one a day, and after 14 days the author is told.
    #[test]
    fn sixteen_copies_in_fourteen_days() {
        let mut n = Node::new(Config::new(q("Q1AA")), 1, HOUR);
        let k = n.send(HOUR, q("Q9ZZ"), b"hello".to_vec()).unwrap();
        let mut at = vec![];
        for m in 0..15 * 24 * 60 {
            let now = HOUR + m * MIN;
            n.tidy(now);
            if n.holds(&k) {
                // some relay takes it at once
                at.push(m / 60);
                n.held.clear();
            }
            if n.notes.contains(&Note::Expired(k)) {
                assert_eq!(m, 14 * 24 * 60 + 1);
                break;
            }
        }
        assert_eq!(at, [0, 8, 16].into_iter().chain((1..14).map(|d| d * 24)).collect::<Vec<_>>());
        assert!(n.notes.contains(&Note::Expired(k)) && n.sent.is_empty());
    }

    /// The limits can be changed at any time, own and others' messages apart.
    #[test]
    fn own_limit_and_relay_limit() {
        let mut n = Node::new(Config::new(q("Q1AA")), 1, HOUR);
        let mine = n.send(HOUR, q("Q9ZZ"), b"hello".to_vec()).unwrap();
        let theirs = private("Q2BB", "Q9ZZ", 5, 0, &["Q2BB"]);
        assert!(n.take(HOUR, q("Q2BB"), theirs.clone()));
        n.cfg.relay_expiry = DAY;
        n.tidy(2 * DAY);
        assert!(n.holds(&mine) && !n.holds(&theirs.key()));
        // no use offering it again: we wouldn't carry it, and must not say that we do
        assert!(!n.take(2 * DAY, q("Q2BB"), theirs));
        n.cfg.expiry = DAY;
        n.tidy(2 * DAY);
        assert!(!n.holds(&mine) && n.notes.contains(&Note::Expired(mine)));
    }

    #[test]
    fn what_was_heard_survives_and_nonsense_does_no_harm() {
        let mut n = Node::new(Config::new(q("Q1AA")), 1, HOUR);
        let heard = vec![Heard { code: q("Q1AA").code(), snr: -7, age: 0 }, Heard { code: q("Q3CC").code(), snr: 3, age: 1 }];
        // an introduction leaves less room for the list
        for (heard, intro) in [(vec![], Some((q("Q3CC"), 88))), (heard, None)] {
            n.heard(HOUR, &Frame::Beacon { from: q("Q2BB"), grid: 77, flags: 3, seq: 1, boards: 9, heard, intro }.encode(), -4.0);
        }
        let b = n.neighbourhood();
        let fresh = |now| Node::new(Config::new(q("Q1AA")), 2, now);
        let show = |n: &Node, now| (format!("{:?}", n.stations(now)), format!("{:?}", n.far(now)));
        let mut m = fresh(2 * HOUR);
        assert!(m.remember(2 * HOUR, &b));
        // all but what the last transmission was
        let old = show(&n, 2 * HOUR);
        assert_eq!(show(&m, 2 * HOUR), (old.0.replace("\"beacon\"", "\"\""), old.1));
        assert_eq!((m.stations(2 * HOUR).len(), m.far(2 * HOUR).len(), m.neighbourhood()), (1, 1, b.clone()));
        // too old, or the clock was wrong
        for t in [14 * HOUR, HOUR / 2] {
            let mut m = fresh(t);
            m.remember(t, &b);
            assert!(m.stations(t).is_empty());
        }
        // cut off anywhere, or someone else's: nothing is taken over
        for i in 0..b.len() {
            let mut m = fresh(2 * HOUR);
            assert!(!m.remember(2 * HOUR, &b[..i]) && m.stations(2 * HOUR).is_empty());
            let mut x = b.clone();
            x[i] ^= 0xFF;
            fresh(2 * HOUR).remember(2 * HOUR, &x);
        }
        assert!(!Node::new(Config::new(q("Q4DD")), 2, HOUR).remember(2 * HOUR, &b));
    }

    #[test]
    fn a_cancelled_message_is_not_sent_again() {
        let mut n = Node::new(Config::new(q("Q1AA")), 1, HOUR);
        let k = n.send(HOUR, q("Q9ZZ"), b"hello".to_vec()).unwrap();
        let theirs = private("Q2BB", "Q9ZZ", 5, 0, &["Q2BB"]);
        n.take(HOUR, q("Q2BB"), theirs.clone());
        assert!(n.cancel(&k) && !n.cancel(&k) && !n.cancel(&theirs.key()));
        (1..15 * 24).for_each(|h| n.tidy(HOUR + h * HOUR));
        assert!(!n.holds(&k) && !n.notes.contains(&Note::Expired(k)));
    }

    /// The addressee answers every new copy that came through others, but not echoes, and shows the message once.
    #[test]
    fn a_message_that_comes_again_is_confirmed_again() {
        let mut n = Node::new(Config::new(q("Q9ZZ")), 1, HOUR);
        let receipts = |n: &mut Node| {
            let v: Vec<Msg> = n.held.drain(..).map(|h| h.msg).collect();
            assert!(v.iter().all(|r| r.kind == Kind::Receipt && r.body == 5u16.to_be_bytes() && r.dst == q("Q1AA")));
            v.iter().map(|r| r.num).collect::<Vec<_>>()
        };
        let m = |attempt, by: &str| private("Q1AA", "Q9ZZ", 5, attempt, &["Q1AA", by]);
        assert!(n.take(2 * HOUR, q("Q2BB"), m(0, "Q2BB")));
        // a second copy while the receipt still waits here
        assert!(n.take(2 * HOUR + MIN, q("Q3CC"), m(1, "Q3CC")));
        assert_eq!(receipts(&mut n).len(), 1);
        // an echo: the same copy by another way, minutes later
        assert!(n.take(2 * HOUR + 5 * MIN, q("Q3CC"), m(0, "Q3CC")));
        assert_eq!(receipts(&mut n), []);
        // the same copy again, hours later, and a new one: the receipt was lost
        assert!(n.take(9 * HOUR, q("Q2BB"), m(0, "Q2BB")));
        let a = receipts(&mut n);
        assert!(n.take(10 * HOUR, q("Q2BB"), m(2, "Q2BB")));
        let b = receipts(&mut n);
        // under new numbers: relays would ignore one that they know
        assert!(a.len() == 1 && b.len() == 1 && a != b);
        // from the author itself: the answer on the air is enough
        assert!(n.take(20 * HOUR, q("Q1AA"), private("Q1AA", "Q9ZZ", 5, 3, &["Q1AA"])));
        assert_eq!(receipts(&mut n), []);
        assert_eq!(n.notes.iter().filter(|x| matches!(x, Note::Arrived(_))).count(), 1);
    }

    /// A relay drops its copy when it hears, carries or overhears that the message has arrived.
    #[test]
    fn a_relay_drops_what_has_arrived() {
        let m = private("Q1AA", "Q9ZZ", 5, 0, &["Q1AA"]);
        let relay = || {
            let mut n = Node::new(Config::new(q("Q2BB")), 1, HOUR);
            assert!(n.take(HOUR, q("Q1AA"), m.clone()) && n.holds(&m.key()));
            n
        };
        let r = receipt(&m, 8);
        // it carries the receipt itself
        let mut n = relay();
        assert!(n.take(2 * HOUR, q("Q9ZZ"), r.clone()));
        assert!(!n.holds(&m.key()) && n.holds(&r.key()));
        // the receipt passes by
        let mut n = relay();
        hears(&mut n, 2 * HOUR, "Q9ZZ", "Q3CC", r.clone());
        assert_eq!(n.held(), 0);
        // the addressee tells another relay that it has it, whichever attempt that was
        for attempt in 0..16 {
            let mut n = relay();
            let tag = Msg { attempt, ..m.clone() }.tag();
            let ack = |from: &str, ok| Frame::Ack { from: q(from), to: q("Q3CC"), tag, ok }.encode();
            n.heard(2 * HOUR, &ack("Q3CC", true), 5.0);
            n.heard(2 * HOUR, &ack("Q9ZZ", false), 5.0);
            assert_eq!(n.held(), 1);
            n.heard(2 * HOUR, &ack("Q9ZZ", true), 5.0);
            assert_eq!(n.held(), 0);
        }
        // not every receipt counts: another message's, or one that isn't from the addressee
        let mut n = relay();
        hears(&mut n, 2 * HOUR, "Q9ZZ", "Q3CC", receipt(&private("Q1AA", "Q9ZZ", 6, 0, &[]), 8));
        hears(&mut n, 2 * HOUR, "Q8YY", "Q3CC", Msg { origin: q("Q8YY"), ..r.clone() });
        assert!(n.holds(&m.key()));
    }

    /// The author sends a new copy every day, most likely to the same relay.
    #[test]
    fn a_relay_keeps_one_copy() {
        let mut n = Node::new(Config::new(q("Q2BB")), 1, HOUR);
        for attempt in [0, 2, 1] {
            assert!(n.take(HOUR, q("Q1AA"), private("Q1AA", "Q9ZZ", 5, attempt, &["Q1AA"])));
        }
        assert!(n.held() == 1 && n.held[0].msg.attempt == 2);
    }

    /// The receipt got lost beyond this relay: a new copy of the message goes no further, the receipt goes back instead.
    #[test]
    fn a_relay_returns_the_receipt_that_was_lost() {
        let m = |attempt| private("Q1AA", "Q9ZZ", 5, attempt, &["Q1AA"]);
        let mut n = Node::new(Config::new(q("Q2BB")), 1, HOUR);
        n.take(HOUR, q("Q1AA"), m(0));
        n.held.clear();
        n.take(HOUR, q("Q9ZZ"), receipt(&m(0), 8));
        n.held.clear();
        // it still knows after a restart
        let mut n = Node::from_snapshot(Config::new(q("Q2BB")), 1, HOUR, &n.snapshot()).unwrap();
        assert!(n.take(9 * HOUR, q("Q1AA"), m(1)));
        assert_eq!(n.held(), 1);
        let r = n.held[0].msg.clone();
        assert!(r.kind == Kind::Receipt && r.origin == q("Q9ZZ") && r.dst == q("Q1AA") && r.num == 8 && r.attempt == 1);
        // the author takes it
        let mut a = Node::new(Config::new(q("Q1AA")), 1, HOUR);
        a.num = 4;
        let k = a.send(HOUR, q("Q9ZZ"), b"hello".to_vec()).unwrap();
        assert!(k == m(0).key() && a.take(9 * HOUR, q("Q2BB"), r));
        assert!(a.notes == [Note::Confirmed(k)] && a.held() == 0 && a.sent.is_empty());
        // the same offer once more: nothing new
        n.held.clear();
        assert!(n.take(9 * HOUR, q("Q1AA"), m(1)));
        assert_eq!(n.held(), 0);
    }

    /// The author overhears the addressee: it needs no receipt of its own any more.
    #[test]
    fn the_author_overhears_the_receipt() {
        let mut a = Node::new(Config::new(q("Q1AA")), 1, HOUR);
        let k = a.send(HOUR, q("Q9ZZ"), b"hello".to_vec()).unwrap();
        let m = a.sent[&k].msg.clone();
        hears(&mut a, 2 * HOUR, "Q9ZZ", "Q3CC", receipt(&m, 8));
        assert!(a.notes == [Note::Confirmed(k)] && a.held() == 0 && a.sent.is_empty());
    }

    /// A state saved by the betas up to 7.
    #[test]
    fn an_older_state_is_still_read() {
        let mut n = Node::new(Config::new(q("Q1AA")), 1, HOUR);
        let k = n.send(HOUR, q("Q9ZZ"), b"hello".to_vec()).unwrap();
        let mut old = n.snapshot();
        old[0] = 1;
        let end = old.len() - { let mut o = Out(vec![]); o.n(0); o.0.len() };
        old.truncate(end);
        assert!(Node::from_snapshot(Config::new(q("Q1AA")), 1, HOUR, &old).unwrap().holds(&k));
    }

    /// Taken back right after posting: no call to everyone for it, and one that arrives empty starts none either.
    #[test]
    fn an_empty_bulletin_starts_no_calls() {
        let me = Call::parse("Q1AA").unwrap();
        let mut n = Node::new(Config::new(me), 1, HOUR);
        let k = n.post(HOUR, b"oops".to_vec());
        assert_eq!(n.fresh.len(), 1);
        n.withdraw(&k);
        assert!(n.fresh.is_empty());
        let other = Call::parse("Q2BB").unwrap();
        let m = Msg { kind: Kind::Bulletin, attempt: 0, origin: other, num: 1, created: 60, dst: Call::NONE, path: vec![other.code()], body: vec![] };
        let before = n.next_sync;
        n.take_bulletin(2 * HOUR, m, other);
        // its number counts, so that the next beacon's sum agrees with those that have it
        assert!(n.fresh.is_empty() && n.next_sync == before && n.newest().contains(&(other, 1)));
        assert!(matches!(n.notes.last(), Some(Note::Bulletin(m, _)) if m.body.is_empty()));
    }

    // ------------------------------------------------------------ brief frames
    fn beacon_of(c: Call, flags: u8) -> Vec<u8> {
        Frame::Beacon { from: c, grid: 1, flags, seq: 1, boards: 0, heard: vec![], intro: None }.encode()
    }
    /// What it sends from `from` on, for `mins` minutes; nobody answers.
    fn sends(n: &mut Node, from: u64, mins: u64) -> Vec<Vec<u8>> {
        let mut v = vec![];
        for s in 0..mins * 60 {
            let now = from + s * SEC;
            n.poll(now);
            if n.wants_air(now) {
                if let Some(f) = n.take_frame(now) {
                    n.frame_sent(now + SEC);
                    v.push(f);
                }
            }
        }
        v
    }
    fn quiet(c: Call) -> Node {
        Node::new(Config { boards: false, stays: true, ..Config::new(c) }, 1, HOUR)
    }
    fn arrived(n: &Node) -> Vec<Msg> {
        n.notes.iter().filter_map(|x| if let Note::Arrived(m) = x { Some(m.clone()) } else { None }).collect()
    }
    /// Different calls with the same mark, found by trying.
    fn same_mark() -> (Call, Call) {
        let mut seen = HashMap::new();
        for i in 0..200_000u32 {
            let l = |k: u32| (b'A' + (i / 26u32.pow(k) % 26) as u8) as char;
            let c = q(&format!("Q{}{}{}{}", i / 17576 % 10, l(0), l(1), l(2)) );
            let c = if i / 175_760 > 0 { q(&format!("{c}-{}", i / 175_760)) } else { c };
            if let Some(o) = seen.insert(c.mark(), c).filter(|o| *o != c) {
                return (o, c);
            }
        }
        panic!("none found");
    }

    #[test]
    fn brief_only_for_those_who_said_so() {
        let (a, b) = (q("Q1AA"), q("Q2BB"));
        for (flags, want) in [(3 | F_BRIEF, true), (3, false)] {
            let mut n = quiet(a);
            n.heard(HOUR, &beacon_of(b, flags | F_PARTS), 5.0);
            let k = n.send(HOUR, b, b"Good morning, all OK here.".to_vec()).unwrap();
            let v = sends(&mut n, HOUR, 2);
            let f: Vec<Frame> = v.iter().filter_map(|b| Frame::decode(b)).collect();
            assert_eq!(f.iter().any(|f| matches!(f, Frame::Brief { .. })), want, "{f:?}");
            assert_eq!(f.iter().any(|f| matches!(f, Frame::Data { .. })), !want, "{f:?}");
            // it is the same message at the other end, and the receipt fits
            let mut o = quiet(b);
            o.heard(HOUR, &beacon_of(a, 3), 5.0);
            let data = v.iter().find(|b| matches!(b[0] & 15, 4 | 13)).unwrap();
            o.heard(HOUR + MIN, data, 5.0);
            let m = &arrived(&o)[0];
            assert!(m.key() == k && m.dst == b && m.body == b"Good morning, all OK here." && m.path == [a.code()] && m.created.abs_diff(60) <= 1);
            assert!(o.held() == 0, "a receipt of its own isn't needed: it came from the author");
            let ack = sends(&mut o, HOUR + MIN, 1).into_iter().find(|b| b[0] & 15 == 5).unwrap();
            n.heard(HOUR + 2 * MIN, &ack, 5.0);
            assert!(n.notes.contains(&Note::Confirmed(k)));
        }
    }

    /// Two stations with the same mark: neither takes the other's message, whoever finds out first.
    #[test]
    fn a_shared_mark_never_misleads() {
        let (x, y) = same_mark();
        assert!(x != y && x.mark() == y.mark());
        let a = q("Q1AA");
        let brief = |to: Call| Frame::Brief { from: a, to: to.mark(), msg: private("Q1AA", &x.to_string(), 5, 0, &["Q1AA"]).brief(None, Some(60)).unwrap() }.encode();
        let taken = |n: &mut Node, f: &[u8]| {
            n.heard(2 * HOUR, f, 5.0);
            !arrived(n).is_empty() || sends(n, 2 * HOUR, 1).iter().any(|b| b[0] & 15 == 5)
        };
        assert!(taken(&mut quiet(x), &brief(x)), "without a twin it is taken");
        // the addressee knows the other one: it takes none, and its beacon says so, soon
        let mut n = quiet(y);
        assert!(matches!(n.beacon(HOUR), Frame::Beacon { flags, .. } if flags & F_BRIEF != 0));
        n.heard(HOUR, &beacon_of(x, 3 | F_BRIEF), 5.0);
        let v = sends(&mut n, HOUR + 10 * SEC, 1);
        assert!(v.iter().any(|b| matches!(Frame::decode(b), Some(Frame::Beacon { flags, .. }) if flags & F_BRIEF == 0)), "{v:?}");
        assert!(!taken(&mut n, &brief(x)));
        // the long form still gets there
        assert!(taken(&mut n, &Frame::Data { from: a, to: y, msg: private("Q1AA", &y.to_string(), 6, 0, &["Q1AA"]) }.encode()));
        // the sender knows both: the full call sign to either
        let mut s = quiet(a);
        for c in [x, y] {
            s.heard(HOUR, &beacon_of(c, 3 | F_BRIEF | F_PARTS), 5.0);
        }
        s.send(HOUR, x, b"for one of them".to_vec()).unwrap();
        s.send(HOUR, y, b"for the other one".to_vec()).unwrap();
        let v = sends(&mut s, HOUR, 10);
        assert!(v.iter().any(|b| b[0] & 15 == 4) && !v.iter().any(|b| b[0] & 15 >= 13));
        // nobody knows of the other one: the wrong station's receipt doesn't count
        let mut s = quiet(a);
        s.heard(HOUR, &beacon_of(x, 3 | F_BRIEF), 5.0);
        let k = s.send(HOUR, x, b"for the first".to_vec()).unwrap();
        assert!(sends(&mut s, HOUR, 1).iter().any(|b| b[0] & 15 == 13));
        let tag = s.held[0].msg.tag();
        s.heard(HOUR + 2 * MIN, &Frame::Ack { from: y, to: a, tag, ok: true }.encode(), 5.0);
        assert!(s.holds(&k) && !s.notes.contains(&Note::Confirmed(k)));
        // and a bystander reads neither of them as the addressee
        let mut z = quiet(q("Q5EE"));
        for c in [x, y] {
            z.heard(HOUR, &beacon_of(c, 3), 5.0);
        }
        assert!(matches!(z.named(HOUR, Frame::decode(&brief(x)).unwrap()), Frame::Brief { .. }));
    }

    /// The time comes out right for a message that waited for minutes or for days, in one frame and in parts.
    #[test]
    fn waiting_messages_keep_their_time() {
        let (a, b) = (q("Q1AA"), q("Q2BB"));
        for wait in [0, 1, 199, 200, 201, 255, 256, 257, 3 * 24 * 60, 13 * 24 * 60] {
            for len in [10usize, 150] {
                let mut n = quiet(a);
                let k = n.send(HOUR, b, (0..len).map(|i| b'a' + (i * i % 23) as u8).collect()).unwrap();
                let then = HOUR + wait * MIN;
                n.heard(then, &beacon_of(b, 3 | F_BRIEF | F_PARTS), -7.0);
                n.held[0].next = then;
                let v = sends(&mut n, then, 4);
                let mut o = quiet(b);
                let brief: Vec<_> = v.iter().filter(|b| b[0] & 15 >= 13).collect();
                assert!(!brief.is_empty() && !v.iter().any(|b| matches!(b[0] & 15, 4 | 11)), "{wait} {len}");
                for f in brief {
                    o.heard(then + MIN, f, 5.0);
                }
                let got = arrived(&o);
                if len == 10 {
                    assert!(got[0].key() == k && got[0].created == 60, "{wait}: {}", got[0].created);
                } else if let Some(m) = got.first() {
                    assert!(m.key() == k && m.created == 60);
                }
            }
        }
    }

    /// Every try of a handover is the same frame, byte for byte, also minutes later: a modem can add up copies that failed.
    #[test]
    fn repeats_are_identical() {
        let (a, b) = (q("Q1AA"), q("Q2BB"));
        for flags in [3, 3 | F_BRIEF] {
            let mut n = quiet(a);
            n.heard(HOUR, &beacon_of(b, flags), 5.0);
            n.send(HOUR + 59 * SEC, b, b"Good morning, all OK here.".to_vec()).unwrap();
            let v: Vec<_> = sends(&mut n, HOUR + 59 * SEC, 4).into_iter().filter(|b| matches!(b[0] & 15, 4 | 13)).collect();
            assert!(v.len() >= 2 && v.iter().all(|f| *f == v[0]), "{v:?}");
        }
    }

    /// A station that went back to an old version, unheard: after three failures the old way is tried, and nothing is mixed up.
    #[test]
    fn the_old_way_is_tried_too() {
        let (a, b) = (q("Q1AA"), q("Q2BB"));
        for len in [20, 140] {
            let mut n = quiet(a);
            n.heard(HOUR, &beacon_of(b, 3 | F_BRIEF | F_PARTS), -7.0);
            n.send(HOUR, b, (0..len).map(|i| b'a' + (i * i % 23) as u8).collect()).unwrap();
            let mut kinds = vec![];
            for i in 0..40 {
                // it is heard, but only in ways that say nothing about its version
                n.heard(HOUR + i * 5 * MIN, &Frame::Query { from: b, target: q("Q9ZZ"), origin: b.code(), id: i as u8, hops: 0, cost: 0 }.encode(), -7.0);
                kinds.extend(sends(&mut n, HOUR + i * 5 * MIN, 5).iter().map(|b| b[0] & 15).filter(|k| matches!(k, 4 | 11 | 13 | 14)));
            }
            assert!(kinds[0] >= 13 && kinds.iter().any(|k| *k < 13), "{kinds:?}");
        }
    }

    #[test]
    fn parts_of_two_forms_dont_mix() {
        let (a, b) = (q("Q1AA"), q("Q2BB"));
        let m = Msg { body: (0..100).map(|i| b'a' + (i * i % 23) as u8).collect(), ..private("Q1AA", "Q2BB", 5, 0, &["Q1AA"]) };
        let long: Vec<Vec<u8>> = m.encode().chunks(part_bytes(a)).map(<[u8]>::to_vec).collect();
        let short = m.brief(None, None).unwrap();
        let short: Vec<Vec<u8>> = short.chunks(short.len().div_ceil(long.len())).map(<[u8]>::to_vec).collect();
        assert_eq!(long.len(), short.len());
        let mut n = quiet(b);
        let parts = long.len() as u8;
        for i in 0..parts {
            n.heard(HOUR + u64::from(i) * SEC, &if i % 2 == 0 { Frame::Part { from: a, to: b, tag: m.tag(), part: i, parts, ask: false, body: long[usize::from(i)].clone() } } else { Frame::BriefPart { from: a, to: b.mark(), tag: m.tag(), part: i, parts, ask: false, body: short[usize::from(i)].clone() } }.encode(), 5.0);
        }
        assert!(arrived(&n).is_empty());
        for i in 0..parts {
            n.heard(HOUR + MIN, &Frame::BriefPart { from: a, to: b.mark(), tag: m.tag(), part: i, parts, ask: false, body: short[usize::from(i)].clone() }.encode(), 5.0);
        }
        assert_eq!(arrived(&n), [m]);
    }

    /// It survives a restart, and a relayed message goes with its text packed and everything else in full.
    #[test]
    fn relays_send_packed_text_with_the_full_header() {
        let (a, b) = (q("Q1AA"), q("Q2BB"));
        let mut n = Node::new(Config { boards: false, stays: true, ..Config::new(a) }, 1, HOUR);
        n.heard(HOUR, &beacon_of(b, 3 | F_BRIEF | F_PARTS), 5.0);
        let kept = n.neighbourhood();
        let mut n = Node::new(Config { boards: false, stays: true, ..Config::new(a) }, 1, HOUR);
        assert!(n.remember(HOUR + MIN, &kept));
        let m = Msg { body: b"The generator is running and we have water.".to_vec(), ..private("Q7GG", "Q2BB", 9, 2, &["Q7GG"]) };
        assert!(n.take(HOUR + MIN, q("Q7GG"), m.clone()));
        let v = sends(&mut n, HOUR + MIN, 2);
        let f = v.iter().find(|b| b[0] & 15 == 4).unwrap();
        assert!(f.len() + 15 < Frame::Data { from: a, to: b, msg: Msg { path: vec![1, 2], ..m.clone() } }.encode().len());
        assert_eq!(Frame::decode(f), Some(Frame::Data { from: a, to: b, msg: Msg { path: vec![q("Q7GG").code(), a.code()], ..m } }));
    }
}
