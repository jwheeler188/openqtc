//! One station with two radios: a `Node` for each side, FM nearby and HF far away, with the same call sign. Each keeps its own
//! neighbours, timing and limits; `join` moves messages to the side that gets them on cheaper and tells each what the other
//! has seen. Nothing here is sent by radio, and other stations need not know of it. See docs/TWO-RADIOS.md.
use super::*;

/// What a side knows of the other one.
#[derive(Default)]
pub(super) struct Other {
    /// Whom the other side reaches, and what that costs it in seconds.
    pub reach: HashMap<Call, f64>,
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

/// Kept between calls of `join`.
#[derive(Default)]
pub struct Joint {
    seen: Option<(u64, u64)>,
    again: u64,
    /// Heard on FM: when.
    local: HashMap<Call, u64>,
    /// Messages moved from FM to HF and back, for statistics.
    pub crossed: [u64; 2],
}

impl Node {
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

/// Call it after every step of either side, before the other one's next step: message numbers are shared.
pub fn join(now: u64, j: &mut Joint, fm: &mut Node, hf: &mut Node) {
    for n in [&mut *fm, &mut *hf] {
        n.other.get_or_insert_with(Default::default);
    }
    let num = if fm.num.wrapping_sub(hf.num) < 0x8000 { fm.num } else { hf.num };
    (fm.num, hf.num) = (num, num);
    if j.seen == Some((fm.changes, hf.changes)) && now < j.again {
        return;
    }
    j.again = now + 5 * SEC;
    fm.learn_seen(hf);
    hf.learn_seen(fm);
    news(fm, hf);
    news(hf, fm);
    for (c, n) in &fm.nbs {
        j.local.insert(*c, n.last);
    }
    j.local.retain(|_, t| *t + LOCAL > now);
    fm.other.as_mut().unwrap().reach = hf.reach(now);
    hf.other.as_mut().unwrap().reach = fm.reach(now);
    j.crossed[0] += cross(now, fm, hf);
    j.crossed[1] += cross(now, hf, fm);
    seek(now, fm, hf, &j.local);
    seek(now, hf, fm, &HashMap::new());
    j.seen = Some((fm.changes, hf.changes));
}

/// Receipts for messages that were written on side `b` and came in on side `a`.
fn news(a: &mut Node, b: &mut Node) {
    for (k, by) in std::mem::take(&mut a.other.as_mut().unwrap().done) {
        if b.sent.get(&k).is_some_and(|s| s.msg.dst == by) {
            b.confirmed(k);
            a.held.retain(|h| h.msg.key() != k);
        }
    }
}

/// Moves what `b` gets on clearly cheaper than `a`, or `a` not at all.
fn cross(now: u64, a: &mut Node, b: &mut Node) -> u64 {
    let mut n = 0;
    if a.free() {
        let mut i = 0;
        while i < a.held.len() {
            let h = &a.held[i];
            let there = Held { avoid: h.aside.clone(), aside: h.avoid.clone(), next: now, offered: vec![], fails: 0, stay: None, have: None, ..h.clone() };
            let (x, y) = (a.next_hop(h, now).map(|c| c.1), b.next_hop(&there, now).map(|c| c.1));
            if y.is_some_and(|y| x.is_none_or(|x| y < 0.7 * x)) && !b.holds(&h.msg.key()) {
                a.held.swap_remove(i);
                b.held.push(there);
                (a.changes, b.changes, n) = (a.changes + 1, b.changes + 1, n + 1);
            } else {
                i += 1;
            }
        }
    }
    let me = a.cfg.call;
    b.other.as_mut().unwrap().holds = a.held.iter().map(|h| h.msg.key()).filter(|k| k.origin == me).collect();
    n
}

/// What `a` has no way for, `b` asks for too.
fn seek(now: u64, a: &Node, b: &mut Node, local: &HashMap<Call, u64>) {
    let want: HashSet<Call> = a.held.iter().filter(|h| a.next_hop(h, now).is_none()).map(|h| h.msg.dst).filter(|c| !local.contains_key(c)).collect();
    let v = &mut b.other.as_mut().unwrap().seek;
    v.retain(|c, _| want.contains(c));
    for c in want {
        v.entry(c).or_insert(now);
    }
}
