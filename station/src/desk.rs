//! What lies on the operator's desk: messages, bulletins, and the log of what was heard and sent.
use crate::disk::Log;
use crate::view::*;
use openqtc_core::{call::Call, node::{Node, Note}, wire::*};
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::Path;
use std::sync::{atomic::{AtomicU64, Ordering::Relaxed}, Arc};

#[derive(Default)]
pub struct Desk {
    /// Seconds since 1970 when the station's clock was 0.
    pub base: u64,
    pub messages: Vec<Message>,
    pub bulletins: Vec<Bulletin>,
    /// Bulletins the operator took off the list.
    hidden: HashSet<Key>,
    /// Who else has a bulletin, in the order it became known.
    has: HashMap<Key, Vec<Call>>,
    pub log: VecDeque<Entry>,
    /// The newest lines that others may see over the internet, when the operator shares them.
    pub open: VecDeque<Entry>,
    /// The last line's number: two radios share it, so that their lines make one log.
    pub n: Arc<AtomicU64>,
    /// Messages that came or went over this radio, kept only where there are two.
    pub over: HashSet<Key>,
}

pub fn id(k: &Key) -> String {
    format!("{}/{}", k.origin, k.num)
}

/// A bulletin's first line, for the log.
fn title(s: &str) -> String {
    s.lines().next().unwrap_or("").chars().take(60).collect()
}

impl Desk {
    pub fn new(base: u64) -> Desk {
        Desk { base, ..Default::default() }
    }
    pub fn clock(&self, ms: u64) -> u64 {
        self.base + ms / 1000
    }
    pub fn line(&mut self, ms: u64, way: &'static str, snr: Option<f64>, text: String) {
        let n = self.next();
        self.log.push_back(Entry { radio: "", n, t: self.clock(ms), way, snr, text });
        if self.log.len() > 500 {
            self.log.pop_front();
        }
    }
    /// A line of the log for others: only what was made for them, never a line of `log` as it is.
    pub fn share(&mut self, ms: u64, way: &'static str, snr: Option<f64>, text: String) {
        self.open.push_back(Entry { radio: "", n: 0, t: self.clock(ms), way, snr, text });
        if self.open.len() > 40 {
            self.open.pop_front();
        }
    }
    /// What happened before a restart; returns the number of the last line.
    pub fn earlier(&mut self, v: Vec<Entry>) -> u64 {
        for e in v {
            let n = self.next();
            self.log.push_back(Entry { n, ..e });
        }
        self.log.back().map_or(0, |e| e.n)
    }
    fn next(&self) -> u64 {
        self.n.fetch_add(1, Relaxed) + 1
    }
    pub fn sent(&mut self, ms: u64, m: &Msg) {
        let e = Message { id: id(&m.key()), from: m.origin.to_string(), to: m.dst.to_string(), mine: true, text: text(&m.body), t: self.clock(ms), state: "waiting", aired: false, days: None, via: None, net: "relay", radio: "" };
        self.messages.push(e);
    }
    pub fn board(&mut self, m: &Msg, ms: u64) {
        let b = Bulletin { from: m.origin.to_string(), id: m.num.to_string(), t: self.clock(ms), text: text(&m.body), net: "relay", has: vec![], maybe: vec![], radio: "" };
        self.bulletins.retain(|o| (&o.from, &o.id) != (&b.from, &b.id));
        // empty: its author took it back
        if !m.body.is_empty() && !self.hidden.contains(&m.key()) {
            self.bulletins.push(b);
        }
    }
    /// True: that wasn't known yet.
    fn has(&mut self, k: &Key, who: Call) -> bool {
        let v = self.has.entry(*k).or_default();
        let new = !v.contains(&who);
        if new {
            v.push(who);
        }
        new
    }
    /// The newest first, with who else has them.
    pub fn boards(&self, n: &Node) -> Vec<Bulletin> {
        let same = n.same_boards();
        let one = |b: &Bulletin| {
            let has = self.has.iter().find(|(k, _)| k.origin.to_string() == b.from && k.num.to_string() == b.id).map_or(&[][..], |(_, v)| v);
            let maybe = same.iter().filter(|c| !has.contains(c) && c.to_string() != b.from).map(Call::to_string).collect();
            Bulletin { has: has.iter().map(Call::to_string).collect(), maybe, ..b.clone() }
        };
        self.bulletins.iter().rev().map(one).collect()
    }
    pub fn hide(&mut self, k: Key) {
        self.bulletins.retain(|o| (&o.from, &o.id) != (&k.origin.to_string(), &k.num.to_string()));
        self.hidden.insert(k);
    }
    pub fn note(&mut self, ms: u64, n: &Note) {
        match n {
            Note::Arrived(m) => {
                let i = id(&m.key());
                if self.messages.iter().any(|x| !x.mine && x.id == i) {
                    return;
                }
                let via = (m.path.len() > 1).then(|| format!("{} relay{}", m.path.len() - 1, if m.path.len() == 2 { "" } else { "s" }));
                self.messages.push(Message { id: i, from: m.origin.to_string(), to: m.dst.to_string(), mine: false, text: text(&m.body), t: self.clock(ms), state: "", aired: false, days: None, via, net: "relay", radio: "" });
            }
            Note::Bulletin(m, from) => {
                self.board(m, ms);
                let (k, via) = (m.key(), if *from == m.origin { String::new() } else { format!(" (through {from})") });
                if *from != m.origin {
                    self.has(&k, *from);
                }
                let what = if m.body.is_empty() { format!("{} took back a bulletin{via}", m.origin) } else { format!("Got a bulletin from {}{via}: {}", m.origin, title(&text(&m.body))) };
                self.line(ms, "info", None, what);
            }
            Note::Has { who, key, tell } => {
                if self.has(key, *who) && *tell {
                    let what = self.bulletins.iter().find(|b| b.from == key.origin.to_string() && b.id == key.num.to_string()).map_or(String::new(), |b| format!(": {}", title(&b.text)));
                    self.line(ms, "info", None, format!("{who} has the bulletin from {}{what}", key.origin));
                }
            }
            Note::Aired(k) => {
                if let Some(m) = self.messages.iter_mut().find(|m| m.mine && m.id == id(k)) {
                    m.aired = true;
                }
            }
            Note::HandedTo(k, to) => self.mark(ms, k, "sent", Some(to.to_string())),
            Note::Confirmed(k) => self.mark(ms, k, "arrived", None),
            Note::Expired(k) => self.mark(ms, k, "gave up", None),
            Note::Dropped(..) | Note::Direct(..) | Note::NotMet(..) => {}
        }
    }
    pub fn cancelled(&mut self, ms: u64, k: &Key) {
        self.mark(ms, k, "cancelled", None);
    }
    fn mark(&mut self, ms: u64, k: &Key, state: &'static str, via: Option<String>) {
        let now = self.clock(ms);
        if let Some(m) = self.messages.iter_mut().find(|m| m.mine && m.id == id(k)) {
            if m.state != "arrived" {
                m.days = (state == "gave up").then(|| (now.saturating_sub(m.t) + 43_200) / 86_400);
                m.state = state;
                m.via = via.or(m.via.take());
            }
        }
    }
}

/// Everything that belongs on the desk, on disk, in the order it happened.
pub struct Journal {
    log: Log,
    /// The station only for `HAS`: one line for each.
    have: HashSet<(u8, Key, Call)>,
}

const ARRIVED: u8 = 16;
const SENT: u8 = 17;
const CONFIRMED: u8 = 18;
const EXPIRED: u8 = 19;
const HIDDEN: u8 = 20;
const CANCELLED: u8 = 21;
/// A bulletin's number, and as the addressee a station that has it.
const HAS: u8 = 22;
/// It came or went over this radio.
const OVER: u8 = 23;

fn whose(kind: u8, m: &Msg) -> (u8, Key, Call) {
    (kind, m.key(), if kind == HAS { m.dst } else { Call::NONE })
}

/// Of a finished message only its number matters.
fn bare(k: &Key) -> Msg {
    Msg { kind: Kind::Private, attempt: 0, origin: k.origin, num: k.num, created: 0, dst: k.origin, path: vec![], body: vec![] }
}

impl Journal {
    /// Puts the earlier entries back on the desk.
    pub fn open(path: &Path, desk: &mut Desk) -> std::io::Result<Journal> {
        let (log, old) = Log::open(path, 0)?;
        let mut have = HashSet::new();
        for (t, kind, b) in old {
            let Some(m) = Msg::from_bytes(&b) else { continue };
            let ms = t.saturating_sub(desk.base) * 1000;
            let k = m.key();
            if !have.insert(whose(kind, &m)) {
                continue;
            }
            match kind {
                ARRIVED => desk.note(ms, &Note::Arrived(m)),
                SENT => desk.sent(ms, &m),
                CONFIRMED => desk.note(ms, &Note::Confirmed(k)),
                EXPIRED => desk.note(ms, &Note::Expired(k)),
                HIDDEN => desk.hide(k),
                CANCELLED => desk.cancelled(ms, &k),
                OVER => {
                    desk.over.insert(k);
                }
                HAS => {
                    desk.has(&Key { bulletin: true, ..k }, m.dst);
                }
                _ => {}
            }
        }
        Ok(Journal { log, have })
    }

    fn put(&mut self, t: u64, kind: u8, m: &Msg) -> std::io::Result<bool> {
        if self.have.contains(&whose(kind, m)) {
            return Ok(false);
        }
        self.log.add(&(t, kind, m.encode()))?;
        self.have.insert(whose(kind, m));
        Ok(true)
    }
    pub fn sent(&mut self, t: u64, m: &Msg) -> std::io::Result<()> {
        self.put(t, SENT, m)?;
        self.log.sync()
    }
    pub fn hidden(&mut self, t: u64, k: &Key) -> std::io::Result<()> {
        self.put(t, HIDDEN, &Msg { kind: Kind::Bulletin, attempt: 0, origin: k.origin, num: k.num, created: 0, dst: openqtc_core::call::Call::NONE, path: vec![], body: vec![] })?;
        self.log.sync()
    }
    pub fn cancelled(&mut self, t: u64, k: &Key) -> std::io::Result<()> {
        self.put(t, CANCELLED, &bare(k))?;
        self.log.sync()
    }
    /// For the FM side of a station with two radios, whose messages are in the other journal: what is about its board, and
    /// which messages it carried.
    pub fn board_notes(&mut self, t: u64, notes: &[Note]) -> std::io::Result<()> {
        for n in notes {
            match n {
                Note::Arrived(m) => self.put(t, OVER, &bare(&m.key()))?,
                Note::HandedTo(k, _) => self.put(t, OVER, &bare(k))?,
                _ => false,
            };
        }
        let v: Vec<Note> = notes.iter().filter(|n| matches!(n, Note::Has { .. } | Note::Bulletin(..))).cloned().collect();
        self.notes(t, &v)
    }
    /// Call before the station's state is saved: a message counts as received once that is on disk.
    pub fn notes(&mut self, t: u64, notes: &[Note]) -> std::io::Result<()> {
        let mut new = false;
        for n in notes {
            new |= match n {
                Note::Arrived(m) => self.put(t, ARRIVED, m)?,
                Note::Confirmed(k) => self.put(t, CONFIRMED, &bare(k))?,
                Note::Expired(k) => self.put(t, EXPIRED, &bare(k))?,
                Note::Has { who, key, .. } => self.put(t, HAS, &Msg { dst: *who, ..bare(key) })?,
                // it came through this station, so that one has it too
                Note::Bulletin(m, from) if *from != m.origin => self.put(t, HAS, &Msg { dst: *from, ..bare(&m.key()) })?,
                _ => false,
            };
        }
        if new { self.log.sync() } else { Ok(()) }
    }
}
