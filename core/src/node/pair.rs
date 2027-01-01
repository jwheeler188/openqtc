//! One station with two radios: a `Node` for each side, FM nearby and HF far away, with the same call sign. Each keeps its own
//! neighbours, timing, limits and bulletin board; `join` moves messages to the side that gets them on cheaper and tells each what the other
//! has seen. Nothing here is sent by radio, and other stations need not know of it. See docs/TWO-RADIOS.md.
use super::*;

/// What a side knows of the other one.
#[derive(Default)]
pub(super) struct Other {
    /// Whom the other side reaches, and what that costs it in seconds.
    pub reach: HashMap<Call, f64>,
    /// It can look for someone: it transmits, and passing on between the radios is allowed.
    pub looks: bool,
    /// Stations the other side has messages for and no way to: ask for them here, not before the given time.
    pub seek: HashMap<Call, u64>,
    /// Our own messages that wait on the other side.
    pub holds: HashSet<Key>,
    /// News of messages of ours that were written on the other side: arrived, as this station says.
    pub done: Vec<(Key, Call)>,
}

/// "I'll look for it": the answer on FM for a station that we don't know a way to. Anyone who does is cheaper.
pub(super) const LOOK: f64 = 900.0;
/// A station heard on FM this lately isn't asked for on HF when it is off the air.
const LOCAL: u64 = 48 * HOUR;

/// Kept between calls of `join`, and with the messages on disk.
#[derive(Default)]
pub struct Joint {
    /// As it was when last looked at: changes of both, which of them transmits, whether messages may cross.
    seen: Option<(u64, u64, [bool; 3])>,
    again: u64,
    /// Heard on FM: when.
    local: HashMap<Call, u64>,
    /// Messages moved from FM to HF and back, for statistics.
    pub crossed: [u64; 2],
    /// The operator doesn't want other stations' messages to go from one radio to the other. Their own still do.
    pub closed: bool,
    /// Milliseconds of HF airtime an hour, about, for other stations' messages from FM while nobody is there. None: no limit.
    pub budget: Option<u64>,
    spent: Vec<(u64, u64)>,
    /// Other stations' messages that crossed, and whether to HF: for the operator, who takes them out.
    pub passed: Vec<(Msg, bool)>,
}

impl Node {
    /// One side for `pack`: what a station with one radio saves, and the news that the other side hasn't been told yet.
    pub fn side(&self) -> Vec<u8> {
        let mut o = Out(vec![]);
        o.bytes(&self.snapshot());
        let done = self.other.iter().flat_map(|o| &o.done);
        o.n(done.clone().count());
        for (k, by) in done {
            o.key(k);
            o.call(*by);
        }
        o.0
    }
    fn from_side(cfg: Config, seed: u64, now: u64, b: &[u8]) -> Option<Node> {
        let mut r = In(b);
        let mut n = Node::from_snapshot(cfg, seed, now, r.bytes()?)?;
        let mut o = Other::default();
        for _ in 0..r.n()? {
            o.done.push((r.key()?, r.call()?));
        }
        n.other = Some(o);
        r.0.is_empty().then_some(n)
    }
    /// Everyone this side has a way to, and its cost.
    fn reach(&self, now: u64) -> HashMap<Call, f64> {
        let mut v: HashMap<Call, f64> = HashMap::new();
        let mut add = |c: Call, x: f64| {
            let e = v.entry(c).or_insert(x);
            *e = e.min(x);
        };
        for (&c, nb) in &self.nbs {
            let Some(first) = self.link(c, now).filter(|_| self.hears_us(nb, now)) else { continue };
            add(c, first);
            if !nb.relay {
                continue;
            }
            for t in nb.lists.keys().filter_map(|k| self.name(*k)).chain(self.routes.iter().filter(|r| r.1 .0 == c).map(|r| *r.0)) {
                if let Some(x) = self.beyond(c, t, now).filter(|_| t != self.cfg.call) {
                    add(t, first + x + 5.0);
                }
            }
        }
        v
    }
    /// Not in the middle of handing something over.
    fn free(&self) -> bool {
        self.state == State::Idle && self.on_air.is_none()
    }
    /// What `o` has seen and we haven't.
    fn learn_seen(&mut self, o: &Node) {
        let n = (self.seen.len(), self.delivered.len(), self.proofs.len());
        for (k, v) in &o.seen {
            self.seen.entry(*k).or_insert(*v);
        }
        for (k, v) in &o.delivered {
            self.delivered.entry(*k).or_insert(*v);
        }
        for (k, v) in &o.proofs {
            if let std::collections::hash_map::Entry::Vacant(e) = self.proofs.entry(*k) {
                e.insert(*v);
                self.held.retain(|h| h.msg.kind != Kind::Private || h.msg.key() != *k);
            }
        }
        if n != (self.seen.len(), self.delivered.len(), self.proofs.len()) {
            self.changes += 1;
        }
    }
}

// ---------------------------------------------------------------- on disk
/// Both sides in one piece, so that a message on its way from one to the other is never in neither. `fm` and `hf` come
/// from `Node::side`, both taken after the same `join` or later.
pub fn pack(j: &Joint, fm: &[u8], hf: &[u8]) -> Vec<u8> {
    let mut o = Out(vec![3]);
    o.n(j.local.len());
    for (c, t) in &j.local {
        o.call(*c);
        o.t(*t);
    }
    o.bytes(fm);
    o.bytes(hf);
    o.0
}
pub(super) fn unpack(b: &[u8]) -> Option<(HashMap<Call, u64>, &[u8], &[u8])> {
    let mut r = In(b);
    if r.u8()? != 3 {
        return None;
    }
    let mut local = HashMap::new();
    for _ in 0..r.n()? {
        local.insert(r.call()?, r.t()?);
    }
    let v = (local, r.bytes()?, r.bytes()?);
    r.0.is_empty().then_some(v)
}

/// Two sides that carry on from what `pack` gave, or from the snapshot of a station that had one radio, for FM if `was_fm`:
/// that becomes one of the sides, and messages the other one gets on better cross by themselves. None: damaged, or another
/// station's.
pub fn restore(fm: Config, hf: Config, was_fm: bool, seed: u64, now: u64, b: &[u8]) -> Option<(Joint, Node, Node)> {
    if let Some((mut local, f, h)) = unpack(b) {
        // from the future: the computer's clock was wrong then or is now
        local.retain(|_, t| *t <= now);
        return Some((Joint { local, ..Joint::default() }, Node::from_side(fm, seed, now, f)?, Node::from_side(hf, seed ^ 0x5A, now, h)?));
    }
    let (mine, new) = if was_fm { (fm, hf) } else { (hf, fm) };
    if mine.call != new.call {
        return None;
    }
    let mine = Node::from_snapshot(mine, seed ^ 0x5A, now, b)?;
    let mut new = Node::new(new, seed, now);
    (new.num, new.bnum) = (mine.num, mine.bnum);
    let (fm, hf) = if was_fm { (mine, new) } else { (new, mine) };
    Some((Joint::default(), fm, hf))
}

impl Node {
    /// For a station that has one radio now.
    pub(super) fn alone(cfg: Config, seed: u64, now: u64, fm: &[u8], hf: &[u8]) -> Option<Node> {
        let (mut a, mut b) = (Node::from_side(cfg.clone(), seed, now, fm)?, Node::from_side(cfg.clone(), seed, now, hf)?);
        news(&mut a, &mut b);
        news(&mut b, &mut a);
        let mut n = if cfg.fm { a.merge(b) } else { b.merge(a) };
        n.other = None;
        n.changes = 0;
        Some(n)
    }
    /// One radio is left: it takes over the messages the other side had. The other radio's bulletin board isn't kept, only
    /// how far its numbers went: should that radio come back, its neighbours would take a lower one for old.
    pub(super) fn merge(mut self, o: Node) -> Node {
        (self.num, self.bnum) = (later(self.num, o.num), self.bnum.max(o.bnum));
        self.learn_seen(&o);
        for h in o.held {
            if !self.held.iter().any(|x| (x.msg.key(), x.msg.kind) == (h.msg.key(), h.msg.kind)) {
                self.held.push(h);
            }
        }
        self.held.retain(|h| h.msg.kind != Kind::Private || !self.proofs.contains_key(&h.msg.key()));
        self.sent.extend(o.sent);
        self
    }
}
/// Of two message numbers the one given out later: they go round.
fn later(a: u16, b: u16) -> u16 {
    if a.wrapping_sub(b) < 0x8000 { a } else { b }
}

/// Call it after every step of either side, before the other one's next step: message numbers are shared.
pub fn join(now: u64, j: &mut Joint, fm: &mut Node, hf: &mut Node) {
    for n in [&mut *fm, &mut *hf] {
        n.other.get_or_insert_with(Default::default);
    }
    // not those of bulletins: each radio has a board of its own, and a gap in its numbers would hold up the next one
    let num = later(fm.num, hf.num);
    (fm.num, hf.num) = (num, num);
    let state = [fm.silent, hf.silent, j.closed];
    if j.seen == Some((fm.changes, hf.changes, state)) && now < j.again {
        return;
    }
    j.again = now + 5 * SEC;
    fm.learn_seen(hf);
    hf.learn_seen(fm);
    news(fm, hf);
    news(hf, fm);
    unwanted(fm, hf);
    unwanted(hf, fm);
    for (c, n) in &fm.nbs {
        j.local.insert(*c, n.last);
    }
    j.local.retain(|_, t| *t + LOCAL > now);
    // a side that doesn't transmit can't promise anything
    let (a, b) = (&mut *fm, &mut *hf);
    for i in 0..2 {
        let (a, b) = if i == 0 { (&mut *a, &mut *b) } else { (&mut *b, &mut *a) };
        let (o, looks) = (a.other.as_mut().unwrap(), !b.silent && !j.closed);
        (o.looks, o.reach) = (looks, if looks { b.reach(now) } else { HashMap::new() });
    }
    j.spent.retain(|(t, _)| t + HOUR > now);
    cross(now, j, fm, hf);
    cross(now, j, hf, fm);
    seek(now, fm, hf, &j.local, j.closed);
    seek(now, hf, fm, &HashMap::new(), j.closed);
    j.seen = Some((fm.changes, hf.changes, state));
}

/// Receipts for messages that were written on side `b` and came in on side `a`.
fn news(a: &mut Node, b: &mut Node) {
    for (k, by) in std::mem::take(&mut a.other.as_mut().unwrap().done) {
        if b.sent.get(&k).is_some_and(|s| s.msg.dst == by) {
            b.confirmed(k);
            a.held.retain(|h| h.msg.key() != k);
        }
        a.changes += 1;
    }
}

/// Messages of ours that wait on side `a`, but that no side wants delivered any more: taken back by the operator, or given up.
fn unwanted(a: &mut Node, b: &Node) {
    let (n, me, sent) = (a.held.len(), a.cfg.call, &a.sent);
    a.held.retain(|h| h.msg.kind != Kind::Private || h.msg.origin != me || sent.contains_key(&h.msg.key()) || b.sent.contains_key(&h.msg.key()));
    a.changes += u64::from(n != a.held.len());
}

/// Moves what `b` gets on clearly cheaper than `a`, or `a` not at all.
fn cross(now: u64, j: &mut Joint, a: &mut Node, b: &mut Node) {
    let me = a.cfg.call;
    if a.free() {
        let mut i = 0;
        while i < a.held.len() {
            let h = &a.held[i];
            let there = Held { avoid: h.aside.clone(), aside: h.avoid.clone(), next: now, offered: vec![], fails: 0, stay: None, have: None, ..h.clone() };
            let ways = |n: &Node, h: &Held| n.next_hop(h, now).filter(|_| !n.silent);
            let (x, y) = (ways(a, h).map(|c| c.1), ways(b, &there));
            // someone nearby whose radio, or ours, is off just now: waits on FM, so that HF isn't asked for them
            let nearby = b.cfg.fm && x.is_none() && y.is_none() && j.local.contains_key(&h.msg.dst);
            let theirs = h.msg.origin != me;
            let cost = y.and_then(|y| b.link(y.0, now)).map_or(0, |s| (s * 1000.0) as u64);
            let used: u64 = j.spent.iter().map(|s| s.1).sum();
            // the first one always: else a single long way could never be used
            let full = theirs && a.cfg.fm && b.cfg.unattended && used > 0 && j.budget.is_some_and(|m| used + cost > m);
            if (nearby || y.is_some_and(|y| x.is_none_or(|x| y.1 < 0.7 * x))) && !(theirs && j.closed) && !full && !b.holds(&h.msg.key()) {
                if theirs && a.cfg.fm {
                    j.spent.push((now, cost));
                }
                if theirs && h.msg.kind == Kind::Private {
                    j.passed.push((h.msg.clone(), a.cfg.fm));
                }
                a.held.swap_remove(i);
                b.held.push(there);
                (a.changes, b.changes) = (a.changes + 1, b.changes + 1);
                j.crossed[usize::from(b.cfg.fm)] += 1;
            } else {
                i += 1;
            }
        }
    }
    b.other.as_mut().unwrap().holds = a.held.iter().map(|h| h.msg.key()).filter(|k| k.origin == me).collect();
}

/// What `a` has no way for, `b` asks for too.
fn seek(now: u64, a: &Node, b: &mut Node, local: &HashMap<Call, u64>, closed: bool) {
    let want: HashSet<Call> = a.held.iter().filter(|h| (!closed || h.msg.origin == a.cfg.call) && a.next_hop(h, now).is_none()).map(|h| h.msg.dst).filter(|c| !local.contains_key(c)).collect();
    let v = &mut b.other.as_mut().unwrap().seek;
    v.retain(|c, _| want.contains(c));
    for c in want {
        v.entry(c).or_insert(now);
    }
}
