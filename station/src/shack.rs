//! The whole station: one radio, or one on HF and one on FM with one mailbox (docs/TWO-RADIOS.md). Each radio is a `Radio` of its
//! own, with its own switch, limits and bulletin board, and goes on when the other one fails. What concerns both is here.
use crate::config::{self, Settings};
use crate::desk::{Desk, Journal};
use crate::disk::Store;
use crate::json::J;
use crate::radio::{self, Radio, EPOCH, KIND};
use crate::view::*;
use openqtc_core::{call::Call, node::*, wire::{Key, Kind, Msg, Rec}};
use openqtc_modem::{pair::Pair, Modem, Rig};
use std::collections::VecDeque;
use std::io::{self, Write};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

/// A bulletin that a station on FM wants on the HF board: letters, and how many a day from one operator.
pub const FAR_LONGEST: usize = 1000;
pub const FAR_A_DAY: usize = 3;

/// So long the FM radio's modem may be gone before transmitting goes off there: a restart of the modem takes less. Somebody
/// who stops it, to use that radio for something else, mustn't find it transmitting again when the modem is back.
const GONE: u64 = 30_000;

pub struct Shack<M: Modem, R: Rig> {
    /// The only one, or the one on HF.
    pub first: Radio<M, R>,
    pub fm: Option<Radio<M, R>>,
    pair: Option<Pair>,
    gateway: bool,
    /// Other stations' messages that went from one radio to the other: seconds since 1970, and whether to HF.
    passed: VecDeque<(u64, Msg, bool)>,
    dir: PathBuf,
    /// Since when the FM radio's modem is gone.
    gone: Option<u64>,
    /// The file the program was started with: what the page's own file doesn't say.
    start: Option<PathBuf>,
    /// While there is no second radio: what the settings say about one, for the page.
    idle: Vec<(&'static str, String)>,
}

impl<M: Modem, R: Rig> Shack<M, R> {
    pub fn one(r: Radio<M, R>) -> Self {
        Shack { dir: PathBuf::from(&r.folder_settings().folder), gateway: false, first: r, fm: None, pair: None, passed: VecDeque::new(), gone: None, start: None, idle: vec![] }
    }

    /// `set.fm` must be there.
    pub fn two(set: Settings, hf: R, fm: R, seed: u64, now: u64, node: impl Fn(&mut Config)) -> io::Result<Self> {
        let near = *set.fm.clone().expect("a second radio");
        let (dir, sub) = (PathBuf::from(&set.folder), PathBuf::from(&near.folder));
        let lock = radio::lock(&dir)?;
        std::fs::create_dir_all(&sub)?;
        let was_fm = std::fs::read_to_string(dir.join(KIND)).is_ok_and(|k| k == "fm");
        if was_fm {
            // whom that radio heard, its log and its board belong to FM
            for (a, b) in [("heard", "heard"), ("radio.log", "radio.log")] {
                if dir.join(a).exists() && !sub.join(b).exists() {
                    std::fs::rename(dir.join(a), sub.join(b))?;
                }
            }
            if dir.join("messages.log").exists() && !sub.join("board.log").exists() {
                std::fs::copy(dir.join("messages.log"), sub.join("board.log"))?;
            }
        }
        let (mut a, mut b) = (radio::node_config(&near), radio::node_config(&set));
        node(&mut a);
        node(&mut b);
        let store = Store::new(dir.join("state"));
        let (mut joint, a, b) = store.pair(a, b, was_fm, seed, now)?;
        (joint.closed, joint.budget) = (!set.gateway, Some(set.hourly * MIN / 2));
        // from here on the file is for two radios, whatever it was from
        store.save(&pack(&joint, &a.side(), &b.side()))?;
        std::fs::write(dir.join(KIND), "two")?;

        let (mut far, mut local) = (Desk::new(EPOCH), Desk::new(EPOCH));
        local.n = far.n.clone();
        let mut old: Vec<(bool, Entry)> = [(false, &dir), (true, &sub)].into_iter().flat_map(|(l, d)| radio::earlier(&d.join("radio.log"), far.clock(now)).into_iter().map(move |e| (l, e))).collect();
        old.sort_by_key(|e| e.1.t);
        let mut logged = [0, 0];
        for (l, e) in old {
            logged[usize::from(l)] = if l { &mut local } else { &mut far }.earlier(vec![e]);
        }
        if logged[0] > 0 {
            far.line(now, "info", None, "OpenQTC was started again".into());
        }
        let books = Arc::new(Mutex::new(Journal::open(&dir.join("messages.log"), &mut far)?));
        let board = Arc::new(Mutex::new(Journal::open(&sub.join("board.log"), &mut local)?));
        local.messages = far.messages.clone();
        let gateway = set.gateway;
        let mut first = Radio::with(set, hf, seed, now, b, far, [books.clone(), books.clone()], logged[0], dir.clone(), "hf");
        let mut second = Radio::with(near, fm, seed ^ 0xF3, now, a, local, [books.clone(), board.clone()], logged[1], dir.clone(), "fm");
        first.read_sharing();
        first.lock = Some(lock);
        let write = move |nodes: &[&Node], b: &[u8]| {
            let t = crate::unix();
            let notes = |n: &&Node| {
                if !n.cfg.fm {
                    return books.lock().unwrap().notes(t, &n.notes).is_ok();
                }
                let mail: Vec<Note> = n.notes.iter().filter(|x| matches!(x, Note::Arrived(_) | Note::Confirmed(_) | Note::Expired(_))).cloned().collect();
                books.lock().unwrap().notes(t, &mail).and_then(|_| board.lock().unwrap().board_notes(t, &n.notes)).is_ok()
            };
            nodes.iter().all(notes) && store.save(b).is_ok()
        };
        let pair = Pair::new(joint, &mut second.run, &mut first.run, Box::new(write));
        Ok(Shack { first, fm: Some(second), pair: Some(pair), gateway, passed: VecDeque::new(), dir, gone: None, start: None, idle: vec![] })
    }

    pub fn settings_file(&mut self, p: PathBuf) -> io::Result<()> {
        if let Some(f) = &mut self.fm {
            f.settings_file(p.clone())?;
        }
        let text = std::fs::read_to_string(&p)?;
        self.idle = config::SECOND.iter().map(|(k, first)| (*k, config::value(&text, &format!("fm.{k}")).unwrap_or(first.to_string()))).collect();
        self.first.settings_file(p)
    }
    /// The file the program was started with, if the page's changes go to another one.
    pub fn started_with(&mut self, p: PathBuf) {
        self.start = Some(p);
    }

    /// The operator switches the second radio on or off: from then on the station is as after a restart with the other
    /// settings, with the same mailbox. `rig`: the connection to a radio, and whether it is one of two.
    pub fn set_second(&mut self, on: bool, want: &[(&str, &str)], seed: u64, rig: impl Fn(&Settings, bool) -> R) -> Result<(), String> {
        if on == self.fm.is_some() {
            return Err(if on { "The second radio is on already." } else { "The second radio is off already." }.into());
        }
        let p = self.first.conf().ok_or("There is no settings file to save that in.")?.clone();
        let read = |p: &PathBuf| std::fs::read_to_string(p).map_err(|e| format!("Can't read {}: {e}", p.display()));
        let old = read(&p)?;
        let new = config::with_second(&old, on, want)?;
        let mut set = self.first.folder_settings().clone();
        if on && set.bands[0].fm {
            return Err("The first radio is on FM. A second one is for FM beside HF.".into());
        }
        set.fm = if on {
            let mut f = config::second(&self.start.as_ref().map_or(Ok(old.clone()), read)?, &new)?;
            (f.extra, f.give_up, f.give_up_relay, f.block) = (set.extra, set.give_up, set.give_up_relay, set.block.clone());
            Some(Box::new(f))
        } else {
            None
        };
        set.gateway = config::value(&new, "gateway").as_deref() != Some("no");
        let now = self.first.now();
        self.join(now);
        for r in self.each() {
            r.hand_over()?;
        }
        let (band, last) = (self.first.band(), self.first.desk.n.load(std::sync::atomic::Ordering::Relaxed));
        config::save(&p, &new)?;
        // the folder is for one station at a time: the new one takes it over
        self.first.lock = None;
        let made = match &set.fm {
            Some(f) => Shack::two(set.clone(), rig(&set, true), rig(f, true), seed, now, |_| {}),
            None => Radio::new(set.clone(), rig(&set, false), seed, now, |_| {}).map(Shack::one),
        };
        let made = made.and_then(|mut s| s.settings_file(p.clone()).map(|_| s));
        let mut s = match made {
            Ok(s) => s,
            Err(e) => {
                let _ = config::save(&p, &old);
                self.first.lock = radio::lock(&self.dir).ok();
                return Err(format!("{}: {e}", self.dir.display()));
            }
        };
        let by = last.saturating_sub(s.each().map(|r| r.logged()).max().unwrap_or(0));
        s.each().for_each(|r| r.number_from(by));
        s.first.desk.n.fetch_add(by, std::sync::atomic::Ordering::Relaxed);
        s.first.desk.line(now, "info", None, if on { "Second radio, for FM, switched on" } else { "Second radio, for FM, switched off" }.into());
        let _ = s.first.change_band(&band);
        (s.start, s.passed) = (self.start.take(), std::mem::take(&mut self.passed));
        *self = s;
        Ok(())
    }
    /// For the page's settings. None: this station can't have one.
    fn second_view(&self) -> Option<J> {
        self.first.conf()?;
        if self.first.folder_settings().bands[0].fm {
            return None;
        }
        let mut v = vec![("on", self.fm.is_some().into())];
        match &self.fm {
            Some(f) => {
                let f = f.folder_settings();
                let list = |v: Vec<String>| v.join(" ");
                v.extend([("bands", list(f.bands.iter().map(|b| b.name.clone()).collect()).into()), ("ports", list(f.modem_ports.iter().map(u16::to_string).collect()).into()), ("rig", f.rig.clone().into()), ("mode", f.mode.clone().into())]);
            }
            None => v.extend(self.idle.iter().map(|(k, x)| (*k, x.clone().into()))),
        }
        Some(J::O(v))
    }
    /// By its place: 0 the first, 1 the one on FM.
    pub fn radio(&mut self, i: usize) -> Option<&mut Radio<M, R>> {
        if i == 0 { Some(&mut self.first) } else { self.fm.as_mut().filter(|_| i == 1) }
    }
    /// By its name on the page. None said: the first.
    pub fn named(&mut self, name: &str) -> Result<&mut Radio<M, R>, String> {
        match name {
            // a program made for one radio must not work the other one by mistake
            "" if self.fm.is_some() => Err("Which radio: hf or fm?".into()),
            "" | "hf" => Ok(&mut self.first),
            "fm" => self.fm.as_mut().ok_or("There is no second radio.".into()),
            _ => Err("Which radio?".into()),
        }
    }
    pub fn each(&mut self) -> impl Iterator<Item = &mut Radio<M, R>> {
        std::iter::once(&mut self.first).chain(&mut self.fm)
    }
    /// The operator did something: they are at both radios.
    pub fn touch(&mut self) {
        self.each().for_each(|r| r.touch());
    }

    fn join(&mut self, now: u64) {
        if let (Some(p), Some(f)) = (&mut self.pair, &mut self.fm) {
            p.join(now, &mut f.run, &mut self.first.run);
        }
    }
    pub fn step(&mut self, now: u64, gap: u64) {
        self.join(now);
        self.first.step(now, gap);
        if self.fm.is_none() {
            return;
        }
        self.join(now);
        let f = self.fm.as_mut().unwrap();
        f.step(now, gap);
        self.gone = if f.connected() { None } else { self.gone.or(Some(now)) };
        if f.run.transmitting() && self.gone.is_some_and(|t| now >= t + GONE) {
            f.run.transmit_off(now, Some("its modem is gone".into()));
        }
        // both desks have the same messages
        for n in std::mem::take(&mut f.echo) {
            if let Note::Arrived(Msg { origin, num, .. }) | Note::HandedTo(Key { origin, num, .. }, _) = &n {
                f.desk.over.insert(Key { origin: *origin, bulletin: false, num: *num });
            }
            self.first.desk.note(now, &n);
        }
        for n in std::mem::take(&mut self.first.echo) {
            if let Note::HandedTo(k, _) = &n {
                f.desk.over.remove(k);
            }
            f.desk.note(now, &n);
        }
        for (who, r) in std::mem::take(&mut f.far) {
            let a = self.far(now, who, r);
            self.fm.as_mut().unwrap().run.node.say(now, a);
        }
        for (m, to_hf) in self.pair.as_ref().unwrap().joint(|j| std::mem::take(&mut j.passed)) {
            self.pass(now, m, to_hf);
        }
    }

    /// Noted, since our operator answers for what goes out on HF: in the log, and with its text in a file.
    fn pass(&mut self, now: u64, m: Msg, to_hf: bool) {
        let t = self.first.desk.clock(now);
        let to = if to_hf { "HF" } else { "FM" };
        self.first.desk.line(now, "info", None, format!("From {} to {}: goes on over {to}", m.origin, m.dst));
        let line = format!("{} to {to}, {} for {}: {}\n", radio::utc(t), m.origin, m.dst, text(&m.body).replace('\n', " / "));
        let _ = std::fs::OpenOptions::new().create(true).append(true).open(self.dir.join("passed.log")).and_then(|mut f| f.write_all(line.as_bytes()));
        self.passed.push_back((t, m, to_hf));
        if self.passed.len() > 100 {
            self.passed.pop_front();
        }
    }

    /// A station on FM asks for the HF board, or wants something put on it.
    fn far(&mut self, now: u64, who: Call, r: Rec) -> Rec {
        let hf = &mut self.first;
        let Some(talk) = self.fm.as_mut().and_then(|f| f.talk.as_mut()) else { return Rec::Say("HF board: not now.".into()) };
        match r {
            Rec::Get { num: 0, .. } => {
                let v = hf.run.node.listing();
                talk.places = v.iter().map(|i| (i.origin, i.num)).collect();
                Rec::Listing(v)
            }
            Rec::Get { num, .. } => {
                let at = talk.places.get(usize::from(num) - 1);
                let m = at.and_then(|(c, n)| hf.run.node.bulletins().iter().find(|m| (m.origin, m.num) == (*c, *n))).cloned();
                m.map_or(Rec::Say(format!("Bulletin {}/{num} isn't here.", Call::board())), Rec::Page)
            }
            Rec::Post(s) => {
                let s = text(s.trim().as_bytes());
                let head = format!("From {}", who.base());
                // counted on the board itself, so that a restart doesn't start afresh
                let day = (now / MIN) as u32;
                let theirs = |m: &&Msg| m.origin == hf.run.node.cfg.call && m.created + 24 * 60 > day && m.body.strip_prefix(head.as_bytes()).is_some_and(|b| b.starts_with(b":") || b.starts_with(b"-"));
                let n = hf.run.node.bulletins().iter().filter(theirs).count();
                let no = |s: &str| Rec::Say(format!("HF board: {s}"));
                if !self.gateway || hf.run.node.cfg.blocked.contains(&who.base()) {
                    return no("this station doesn't take bulletins for it now.");
                }
                if !hf.run.node.cfg.boards {
                    return no("this station has no bulletins on HF.");
                }
                if s.is_empty() || s.len() > FAR_LONGEST {
                    return no(&format!("1 to {FAR_LONGEST} letters, please."));
                }
                if n >= FAR_A_DAY {
                    return no(&format!("{FAR_A_DAY} bulletins a day from each station. Please try again tomorrow."));
                }
                hf.put_up(&format!("From {who}: {s}"));
                hf.desk.line(now, "info", None, format!("Put a bulletin of {who} on the HF board"));
                no(&format!("posted, under the call sign {}.{}", hf.run.node.cfg.call, if hf.run.transmitting() { "" } else { " Transmitting on HF is off here just now: it goes out when it is on again." }))
            }
            _ => Rec::Say("HF board: not understood.".into()),
        }
    }

    // ---- what the operator does with the station as a whole
    pub fn send(&mut self, to: Call, body: &str) -> Result<(), String> {
        self.join(self.first.now());
        let Some(f) = &mut self.fm else { return self.first.send(to, body).map(|_| ()) };
        // it finds the right radio by itself; written where the length that gets there is known
        let near = f.run.node.hears(to) && !self.first.run.node.hears(to);
        let (a, b) = if near { (f, &mut self.first) } else { (&mut self.first, f) };
        let m = a.send(to, body)?;
        b.desk.sent(b.now(), &m);
        let now = self.first.now();
        self.join(now);
        Ok(())
    }
    pub fn cancel(&mut self, num: u16) -> Result<(), String> {
        let Some(f) = &mut self.fm else { return self.first.cancel(num) };
        let k = Key { origin: self.first.run.node.cfg.call, bulletin: false, num };
        // written on one of them, whichever has it now
        if !(self.first.run.node.cancel(&k) | f.run.node.cancel(&k)) {
            return Err("That message isn't waiting any more.".into());
        }
        f.desk.cancelled(f.now(), &k);
        let r = self.first.cancelled(k);
        let now = self.first.now();
        self.join(now);
        r
    }
    pub fn set_limits(&mut self, own: u64, relay: u64) -> Result<(), String> {
        self.first.set_limits(own, relay)?;
        self.same();
        Ok(())
    }
    pub fn block(&mut self, who: Call, on: bool) -> Result<(), String> {
        self.first.block(who, on)?;
        self.same();
        Ok(())
    }
    /// After a change to what the settings say for both.
    pub fn same(&mut self) {
        if let Some(f) = &mut self.fm {
            f.same_as(self.first.folder_settings());
        }
    }
    /// Whether other stations' messages go from one radio to the other.
    pub fn set_gateway(&mut self, on: bool) -> Result<(), String> {
        let p = self.pair.as_ref().ok_or("There is no second radio.")?;
        let c = self.first.conf().ok_or("There is no settings file to save that in.")?;
        let old = std::fs::read_to_string(c).map_err(|e| format!("Can't read {}: {e}", c.display()))?;
        config::save(c, &config::with(&old, "gateway", if on { "yes" } else { "no" }, "fm.rig"))?;
        p.joint(|j| j.closed = !on);
        self.gateway = on;
        let now = self.first.now();
        self.first.desk.line(now, "info", None, if on { "Other stations' messages go from one radio to the other" } else { "Other stations' messages no longer go from one radio to the other" }.into());
        Ok(())
    }

    pub fn view(&self) -> View {
        let mut v = self.first.view();
        v.other_radio = self.second_view();
        let Some(r) = &self.fm else { return v };
        let mut f = r.view();
        (v.radio, f.radio) = ("hf", "fm");
        for (x, n) in [(&mut v, "hf"), (&mut f, "fm")] {
            x.stations.iter_mut().for_each(|s| s.radio = n);
            x.bulletins.iter_mut().for_each(|b| b.radio = n);
            x.log.iter_mut().for_each(|e| e.radio = n);
            x.messages.iter_mut().for_each(|m| m.radio = n);
        }
        // both have the same messages: the way of a waiting one is known where it is now
        for m in v.messages.iter_mut().filter(|m| m.net == "relay") {
            let key = m.id.rsplit_once('/').and_then(|(c, n)| Some(Key { origin: Call::parse(c)?, bulletin: false, num: n.parse().ok()? }));
            let there = f.messages.iter().find(|o| o.net == "relay" && (&o.id, o.mine) == (&m.id, m.mine));
            if key.is_some_and(|k| r.run.node.holds(&k)) {
                (m.via, m.radio) = (there.and_then(|o| o.via.clone()), "fm");
            } else if key.is_some_and(|k| r.desk.over.contains(&k)) {
                m.radio = "fm";
            }
            // not sent yet, or stopped before another station had it: it belongs to neither
            if m.mine && m.via.is_none() && (m.state == "waiting" && !m.aired || ["cancelled", "gave up"].contains(&m.state)) {
                m.radio = "";
            }
        }
        v.messages.extend(f.messages.drain(..).filter(|m| m.net != "relay"));
        v.messages.sort_by_key(|m| m.t);
        v.bulletins.append(&mut f.bulletins);
        v.bulletins.sort_by_key(|b| std::cmp::Reverse(b.t));
        v.log.append(&mut f.log);
        v.log.sort_by_key(|e| e.n);
        for mut s in std::mem::take(&mut f.stations) {
            match v.stations.iter_mut().find(|o| o.call == s.call && o.net == s.net) {
                Some(o) => {
                    if s.pos.is_none() {
                        (s.pos, s.grid) = (o.pos, o.grid.clone());
                    } else if o.pos.is_none() {
                        (o.pos, o.grid) = (s.pos, s.grid.clone());
                    }
                    // the one that hears it itself comes first, and FM before HF
                    if s.via.is_none() || o.via.is_some() {
                        std::mem::swap(o, &mut s);
                    }
                    o.also = Some(Box::new(s));
                }
                None => v.stations.push(s),
            }
        }
        v.ok = v.ok || f.ok;
        let row = |(t, m, to_hf): &(u64, Msg, bool)| J::O(vec![("t", (*t).into()), ("from", m.origin.to_string().into()), ("to", m.dst.to_string().into()), ("text", text(&m.body).into()), ("over", if *to_hf { "hf" } else { "fm" }.into())]);
        v.gateway = Some(J::O(vec![("on", self.gateway.into()), ("passed", J::A(self.passed.iter().rev().filter(|p| p.1.kind == Kind::Private).map(row).collect()))]));
        v.second = Some(Box::new(f));
        v
    }
}
