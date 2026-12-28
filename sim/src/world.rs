//! A made-up piece of the 40 m band: who hears whom and how well, collisions, other users, stations going off the air.
use openqtc_core::call::Call;
use openqtc_core::node::*;
use openqtc_core::phy;
use openqtc_core::rng::Rng;
use openqtc_core::wire::{self, Key, Msg};
use std::collections::{HashMap, HashSet};

pub const STEP: u64 = 200;
/// How long the modem of a station keeps trying when the other one is gone.
const GIVE_UP: u64 = 60 * SEC;

#[derive(Clone)]
pub struct Setup {
    pub stations: usize,
    pub seed: u64,
    /// Fixed SNR table [from][to] instead of the band model.
    pub fixed: Option<Vec<Vec<f64>>>,
    /// Hours a station stays on / off the air on average; 0 = always on.
    pub on_off: (f64, f64),
    /// Other users: bursts an hour on the home frequency; share of the time a working channel is taken.
    pub qrm_home: f64,
    pub qrm_channels: f64,
    pub relay: bool,
    pub boards: bool,
    /// Every path this many dB worse.
    pub weak: f64,
    /// 2 m FM: shorter broadcasts, faster connections.
    pub fm: bool,
}

struct Tx {
    ch: Option<u8>,
    start: u64,
    end: u64,
    bytes: Vec<u8>,
    /// Receivers that were listening from the start and haven't been jammed.
    ears: Vec<bool>,
}

pub struct Station {
    pub node: Node,
    pub up: bool,
    change: u64,
    x: f64,
    y: f64,
    power: f64,
    floor: f64,
    channel: Option<u8>,
    tx: Option<Tx>,
    home_since: u64,
    go: Option<u64>,
    scan: Option<([u8; 3], usize, u64, [bool; 3])>,
    calling: Option<(usize, u64, bool)>,
}

struct Link {
    /// Caller first.
    ends: [usize; 2],
    channel: u8,
    out: [Vec<u8>; 2],
    credit: f64,
    wait: u64,
    turn: usize,
    progress: u64,
    close: Option<u64>,
    moved: u64,
}

struct Fade {
    both: f64,
    way: [f64; 2],
}

#[derive(Default, Clone, Debug)]
pub struct Stats {
    pub tx_home: u64,
    pub kinds: [(u64, u64); 16],
    pub heard: u64,
    pub collided: u64,
    pub visits: u64,
    pub visit_ms: u64,
    pub visit_fail: u64,
    pub visit_useless: u64,
    pub busy_ms: u64,
}

pub struct World {
    pub now: u64,
    pub st: Vec<Station>,
    pub calls: HashMap<Call, usize>,
    pub set: Setup,
    rng: Rng,
    shadow: Vec<Vec<f64>>,
    fade: HashMap<(usize, usize), Fade>,
    links: Vec<Link>,
    /// Still on a channel with a station that is gone: who, until when.
    left: Vec<(usize, u64)>,
    qrm: Vec<(u64, u64)>,
    noise: Option<(u64, Vec<f64>)>,
    pub stats: Stats,
    /// Broadcast time of each station in ms, without connections.
    pub aired: Vec<u64>,
    pub arrived: HashMap<Key, (u64, usize)>,
    pub doubles: usize,
    pub confirmed: HashSet<Key>,
    pub expired: HashSet<Key>,
    pub boards: HashMap<Key, Vec<(u64, usize)>>,
    pub board_doubles: usize,
    /// How often a station was noted as having a bulletin, and how often that was wrong.
    pub noted: (usize, usize),
    pub log: bool,
    /// Every frame sent, when wanted: time, station, channel, frame.
    pub sent: Option<Vec<(u64, usize, Option<u8>, wire::Frame)>>,
    /// Every connection: caller, called station, channel.
    pub met: Vec<(usize, usize, u8)>,
    /// What this station hears and is told, when wanted.
    pub watch: Option<usize>,
    pub heard: Vec<(u64, f64, Vec<u8>)>,
    pub notes: Vec<(u64, Note)>,
}

pub fn call(i: usize) -> Call {
    Call::parse(&format!("N{}{}{}", i % 10, (b'A' + (i / 26 % 26) as u8) as char, (b'A' + (i % 26) as u8) as char)).unwrap()
}

impl Station {
    /// Kilometres east and south of the north-west corner.
    pub fn place(&self) -> (f64, f64) {
        (self.x, self.y)
    }
    pub fn channel(&self) -> Option<u8> {
        self.channel
    }
    pub fn sending(&self) -> bool {
        self.tx.is_some()
    }
}

impl World {
    pub fn new(set: Setup, cfg: impl Fn(&mut Config)) -> World {
        let mut rng = Rng::new(set.seed);
        let n = set.stations;
        let st = (0..n)
            .map(|i| {
                let mut c = Config::new(call(i));
                (c.relay, c.boards, c.fm) = (set.relay, set.boards, set.fm);
                cfg(&mut c);
                Station {
                    node: Node::new(c, set.seed * 1000 + i as u64, 0),
                    up: true,
                    change: if set.on_off.1 > 0.0 { (rng.exp(set.on_off.0) * HOUR as f64) as u64 } else { u64::MAX },
                    x: rng.f() * 2400.0,
                    y: rng.f() * 1400.0,
                    power: 2.5 * rng.normal(),
                    floor: 3.0 * rng.normal(),
                    channel: None,
                    tx: None,
                    home_since: 0,
                    go: None,
                    scan: None,
                    calling: None,
                }
            })
            .collect();
        let st: Vec<Station> = st;
        let st_calls = st.iter().enumerate().map(|(i, s)| (s.node.cfg.call, i)).collect();
        let shadow = (0..n).map(|_| (0..n).map(|_| 5.0 * rng.normal()).collect()).collect();
        let mut fade = HashMap::new();
        for a in 0..n {
            for b in a + 1..n {
                fade.insert((a, b), Fade { both: rng.normal(), way: [rng.normal(), rng.normal()] });
            }
        }
        World {
            now: 0,
            st,
            calls: st_calls,
            rng,
            shadow,
            fade,
            links: vec![],
            left: vec![],
            qrm: vec![(0, 0); 256],
            noise: None,
            stats: Stats::default(),
            aired: vec![0; set.stations],
            arrived: HashMap::new(),
            doubles: 0,
            confirmed: HashSet::new(),
            expired: HashSet::new(),
            boards: HashMap::new(),
            board_doubles: 0,
            noted: (0, 0),
            log: std::env::var("SIMLOG").is_ok(),
            sent: None,
            met: vec![],
            watch: None,
            heard: vec![],
            notes: vec![],
            set,
        }
    }

    /// dB in 3 kHz. The day/night curves are a guess at 40 m near sunspot-average, not measured.
    pub fn snr(&self, i: usize, j: usize) -> f64 {
        let (a, b) = (i.min(j), i.max(j));
        let f = &self.fade[&(a, b)];
        let fade = 3.5 * f.both + 1.5 * f.way[usize::from(i > j)];
        if let Some(t) = &self.set.fixed {
            return t[i][j] + if t[i][j] < -90.0 { 0.0 } else { fade * 0.4 };
        }
        let (p, q) = (&self.st[i], &self.st[j]);
        let d = (p.x - q.x).hypot(p.y - q.y);
        let hour = (self.now as f64 / HOUR as f64 + 12.0) % 24.0; // starts at local noon
        let day = (0.5 + 1.2 * (std::f64::consts::TAU * (hour - 13.0) / 24.0).cos()).clamp(0.0, 1.0);
        let by_day = 9.0 - (d - 600.0).max(0.0) / 100.0;
        let by_night = 9.0 - ((900.0 - d).max(0.0) / 35.0).min(26.0) - (d - 1800.0).max(0.0) / 200.0;
        day * by_day + (1.0 - day) * by_night + self.shadow[a][b] + p.power - q.floor + fade - self.set.weak
    }

    fn home(&self, i: usize) -> bool {
        self.st[i].up && self.st[i].channel.is_none()
    }

    fn step_band(&mut self) {
        // slow fading: about ten minutes; fast fading is inside the measured tables
        let k = (-10.0f64 / 600.0).exp();
        let s = (1.0 - k * k).sqrt();
        for a in 0..self.st.len() {
            for b in a + 1..self.st.len() {
                let r = [self.rng.normal(), self.rng.normal(), self.rng.normal()];
                let f = self.fade.get_mut(&(a, b)).unwrap();
                f.both = k * f.both + s * r[0];
                f.way = [k * f.way[0] + s * r[1], k * f.way[1] + s * r[2]];
            }
        }
        for c in 0..self.qrm.len().min(32) {
            if self.qrm[c].1 <= self.now {
                let p = self.set.qrm_channels;
                let start = self.now + (self.rng.exp(10.0 * MIN as f64 * (1.0 - p) / p.max(0.001))) as u64;
                self.qrm[c] = (start, start + self.rng.exp(10.0 * MIN as f64) as u64);
            }
        }
        if self.noise.as_ref().is_some_and(|n| n.0 <= self.now) {
            self.noise = None;
        }
        if self.noise.is_none() && self.rng.f() < self.set.qrm_home * 10.0 / 3600.0 {
            let v = (0..self.st.len()).map(|_| if self.rng.f() < 0.4 { -2.0 + 6.0 * self.rng.normal() } else { -99.0 }).collect();
            self.noise = Some((self.now + (self.rng.exp(30.0) * SEC as f64) as u64, v));
        }
    }

    /// Does station i's receiver call the home channel busy? A signal is noticed after half a second.
    fn busy(&self, i: usize) -> bool {
        if let Some(c) = self.st[i].channel {
            if !self.channel_clear(i, c) {
                return true;
            }
        }
        self.st[i].channel.is_none() && self.noise.as_ref().is_some_and(|n| n.1[i] > -6.0)
            || (0..self.st.len()).any(|j| j != i && self.st[j].tx.as_ref().is_some_and(|t| t.ch == self.st[i].channel && t.start + 500 <= self.now) && self.snr(j, i) > -9.0)
    }

    fn channel_clear(&self, i: usize, c: u8) -> bool {
        let q = self.qrm[c as usize];
        !(q.0 <= self.now && self.now < q.1) && !self.links.iter().any(|l| l.channel == c && !l.ends.contains(&i) && l.ends.iter().any(|&e| e != i && self.snr(e, i) > -9.0))
    }

    fn end_link(&mut self, k: usize) {
        let l = self.links.swap_remove(k);
        let gain = l.ends.iter().map(|&e| self.st[e].node.moved).sum::<u64>() - l.moved;
        if gain == 0 && l.close.is_some() {
            self.stats.visit_useless += 1;
            if self.log {
                println!("useless {:?} {:?} left {:?} new {:?}", l.ends, l.ends.map(|e| self.st[e].node.newest()), l.out.each_ref().map(|o| o.len()), self.now);
            }
        }
        if self.log {
            println!("{:8.1} link {:?} ends, closed {:?}", self.now as f64 / 1000.0, l.ends, l.close);
        }
        for e in l.ends {
            self.st[e].node.unlinked(self.now);
        }
    }

    fn act(&mut self, i: usize, d: Do) {
        let now = self.now;
        if self.log {
            let short = format!("{d:?}");
            println!("{:8.1} {i} {}", now as f64 / 1000.0, &short[..short.len().min(60)]);
        }
        match d {
            Do::Direct { .. } => {}
            Do::Scan(c) => {
                self.st[i].channel = Some(c[0]);
                self.st[i].scan = Some((c, 0, now + 3 * SEC, [true; 3]));
            }
            Do::Tune(c) => {
                self.st[i].channel = c;
                self.st[i].home_since = now + 500;
                self.st[i].calling = None;
            }
            Do::Connect(peer) => {
                self.st[i].calling = self.calls.get(&peer).map(|&p| (p, now + 3800, false));
            }
            Do::Write(b) => {
                if let Some(l) = self.links.iter_mut().find(|l| l.ends.contains(&i)) {
                    l.out[usize::from(l.ends[1] == i)].extend(b);
                }
            }
            Do::Disconnect => {
                self.st[i].calling = None;
                if let Some(l) = self.links.iter_mut().find(|l| l.ends.contains(&i)) {
                    l.close.get_or_insert(now + 5 * SEC);
                }
                for x in self.left.iter_mut().filter(|x| x.0 == i) {
                    x.1 = x.1.min(now + 5 * SEC);
                }
            }
        }
    }

    fn step_links(&mut self) {
        let now = self.now;
        for i in 0..self.st.len() {
            // looking at the channels of an invitation
            if let Some((c, k, t, mut clear)) = self.st[i].scan {
                clear[k] &= self.channel_clear(i, c[k]);
                self.st[i].scan = Some((c, k, t, clear));
                if now >= t {
                    if k < 2 && !clear[k] {
                        self.st[i].channel = Some(c[k + 1]);
                        self.st[i].scan = Some((c, k + 1, now + 3 * SEC, clear));
                    } else {
                        // later ones weren't looked at
                        for x in &mut clear[k + 1..] {
                            *x = false;
                        }
                        self.st[i].scan = None;
                        self.st[i].channel = None;
                        self.st[i].home_since = now + 500;
                        self.st[i].node.scanned(now, clear, c);
                    }
                }
            }
            if let Some((p, t, heard)) = self.st[i].calling {
                if now >= t {
                    let ch = self.st[i].channel;
                    let s = self.snr(i, p).min(self.snr(p, i));
                    let ready = self.st[p].up && self.st[p].channel == ch && ch.is_some() && self.st[p].scan.is_none();
                    let good = ready && s > if self.set.fm { 1.0 } else { -13.0 } && self.channel_clear(i, ch.unwrap()) && self.channel_clear(p, ch.unwrap());
                    if good && !heard {
                        // it answers; the connection stands seven seconds later
                        self.st[p].node.called();
                        self.st[i].calling = Some((p, now + 6700, true));
                    } else if good {
                        self.st[i].calling = None;
                        self.links.push(Link { ends: [i, p], channel: ch.unwrap(), out: [vec![], vec![]], credit: 0.0, wait: now, turn: 0, progress: now, close: None, moved: self.st[i].node.moved + self.st[p].node.moved });
                        self.stats.visits += 1;
                        self.met.push((i, p, ch.unwrap()));
                        let (a, b) = (self.st[i].node.cfg.call, self.st[p].node.cfg.call);
                        self.st[p].node.linked(now, a, false);
                        self.st[i].node.linked(now, b, true);
                    } else {
                        self.st[i].calling = Some((p, now + 2940, false));
                    }
                }
            }
        }
        for (i, _) in self.left.extract_if(.., |x| x.1 <= now).collect::<Vec<_>>() {
            self.st[i].node.unlinked(now);
        }
        let mut k = 0;
        while k < self.links.len() {
            let ends = self.links[k].ends;
            self.stats.visit_ms += STEP;
            let s = self.snr(ends[0], ends[1]).min(self.snr(ends[1], ends[0]));
            let jam = !ends.iter().all(|&e| self.channel_clear(e, self.links[k].channel));
            let l = &mut self.links[k];
            if l.out[l.turn].is_empty() && !l.out[1 - l.turn].is_empty() {
                l.turn = 1 - l.turn;
                l.wait = now + 3500;
                l.credit = 0.0;
            }
            let mut give = None;
            if !l.out[l.turn].is_empty() && now >= l.wait {
                let r = phy::link_rate(s, self.set.fm) * if jam { 0.3 } else { 1.0 };
                l.credit += r * STEP as f64 / 1000.0;
                if r > 0.0 {
                    l.progress = now;
                }
                // arrives a block at a time
                let n = l.out[l.turn].len().min(40);
                if l.credit >= n as f64 {
                    l.credit -= n as f64;
                    give = Some((ends[1 - l.turn], l.out[l.turn].drain(..n).collect::<Vec<u8>>()));
                }
            } else {
                l.progress = now;
            }
            let dead = l.progress + 40 * SEC < now;
            let closed = l.close.is_some_and(|t| now >= t);
            if let Some((to, b)) = give {
                self.st[to].node.bytes(now, &b);
            }
            if dead || closed {
                self.stats.visit_fail += u64::from(dead);
                self.end_link(k);
            } else {
                k += 1;
            }
        }
    }

    fn step_home(&mut self) {
        let (now, n) = (self.now, self.st.len());
        // endings
        for i in 0..n {
            if self.st[i].tx.as_ref().is_some_and(|t| t.end <= now) {
                let t = self.st[i].tx.take().unwrap();
                self.st[i].node.frame_sent(now);
                self.st[i].home_since = now;
                for j in 0..n {
                    if j == i || !self.st[j].up || self.st[j].channel != t.ch {
                        continue;
                    }
                    let s = self.snr(i, j);
                    let p = phy::frame_ok(t.bytes.len(), s, self.set.fm);
                    if t.ears[j] {
                        if self.rng.f() < p {
                            self.stats.heard += 1;
                            if self.watch == Some(j) {
                                self.heard.push((now, s, t.bytes.clone()));
                            }
                            self.st[j].node.heard(now, &t.bytes, s);
                        }
                    } else if p > 0.5 {
                        self.stats.collided += 1;
                    }
                }
            }
        }
        // damage: own transmission, being away, or another signal less than 8 dB weaker
        let on: Vec<usize> = (0..n).filter(|&i| self.st[i].tx.is_some()).collect();
        if on.iter().any(|&i| self.st[i].tx.as_ref().unwrap().ch.is_none()) {
            self.stats.busy_ms += STEP;
        }
        for &i in &on {
            for j in 0..n {
                if !self.st[i].tx.as_ref().unwrap().ears[j] {
                    continue;
                }
                let (start, ch) = { let t = self.st[i].tx.as_ref().unwrap(); (t.start, t.ch) };
                let want = self.snr(i, j);
                let bad = !self.st[j].up
                    || self.st[j].channel != ch
                    || self.st[j].tx.is_some()
                    || self.st[j].home_since > start + 300
                    || on.iter().any(|&k| k != i && k != j && self.st[k].tx.as_ref().unwrap().ch == ch && self.snr(k, j) > want - 8.0 && self.snr(k, j) > -15.0)
                    || ch.is_none() && self.noise.as_ref().is_some_and(|q| q.1[j] > want - 8.0 && q.1[j] > -15.0);
                if bad {
                    self.st[i].tx.as_mut().unwrap().ears[j] = false;
                }
            }
        }
        // beginnings
        for i in 0..n {
            if !self.home(i) && !(self.st[i].up && self.st[i].node.posting()) || self.st[i].tx.is_some() || !self.st[i].node.wants_air(now) || self.busy(i) {
                self.st[i].go = None;
                continue;
            }
            match self.st[i].go {
                None => {
                    let w = if self.st[i].node.urgent(now) { 400 + self.rng.below(600) } else { 1500 + self.rng.below(12 * SEC) };
                    self.st[i].go = Some(now + w);
                }
                Some(t) if t <= now => {
                    self.st[i].go = None;
                    if let Some(b) = self.st[i].node.take_frame(now) {
                        let ms = phy::air_ms(b.len(), self.set.fm).expect("frame too long for a broadcast");
                        if self.log {
                            println!("{:8.1} {i} sends {:.110}", now as f64 / 1000.0, format!("{:?}", wire::Frame::decode(&b).map(|f| self.st[i].node.named(now, f))));
                        }
                        let ch = self.st[i].channel;
                        if let Some(v) = &mut self.sent {
                            v.push((now, i, ch, self.st[i].node.named(now, wire::Frame::decode(&b).unwrap())));
                        }
                        self.aired[i] += ms;
                        self.stats.tx_home += if ch.is_none() { ms } else { 0 };
                        let k = &mut self.stats.kinds[usize::from(b[0] & 15)];
                        *k = (k.0 + 1, k.1 + ms);
                        let ears = (0..n).map(|j| j != i).collect();
                        self.st[i].tx = Some(Tx { ch, start: now, end: now + ms, bytes: b, ears });
                    }
                }
                _ => {}
            }
        }
    }

    fn collect(&mut self, i: usize) {
        for x in std::mem::take(&mut self.st[i].node.notes) {
            if self.watch == Some(i) {
                self.notes.push((self.now, x.clone()));
            }
            match x {
                Note::Arrived(m) => self.note_arrival(i, &m),
                Note::Bulletin(m, _) => {
                    let v = self.boards.entry(m.key()).or_default();
                    self.board_doubles += usize::from(v.iter().any(|e| e.1 == i));
                    v.push((self.now, i));
                }
                Note::Confirmed(k) => {
                    self.confirmed.insert(k);
                }
                Note::Expired(k) => {
                    self.expired.insert(k);
                }
                Note::Has { who, key, .. } => {
                    self.noted.0 += 1;
                    self.noted.1 += usize::from(!self.st.iter().any(|s| s.node.cfg.call == who && s.node.has_bulletin(&key)));
                }
                Note::Aired(..) | Note::HandedTo(..) | Note::Dropped(..) | Note::Direct(..) | Note::NotMet(..) => {}
            }
        }
    }

    fn note_arrival(&mut self, i: usize, m: &Msg) {
        assert_eq!(m.dst, self.st[i].node.cfg.call, "wrong station got it");
        if self.arrived.insert(m.key(), (self.now, m.path.len())).is_some() {
            self.doubles += 1;
        }
    }

    fn power(&mut self, i: usize, up: bool) {
        // what it noted is on its disk together with its state, as in the real program: don't lose it with the power
        if !up {
            self.collect(i);
        }
        let now = self.now;
        let s = &mut self.st[i];
        s.up = up;
        (s.channel, s.tx, s.go, s.scan, s.calling, s.home_since) = (None, None, None, None, None, now);
        if up {
            // only what was on disk survives a power cut
            let disk = s.node.snapshot();
            let seed = self.rng.next();
            s.node = Node::from_snapshot(s.node.cfg.clone(), seed, now, &disk).expect("snapshot");
            return;
        }
        self.left.retain(|x| x.0 != i);
        while let Some(k) = self.links.iter().position(|l| l.ends.contains(&i)) {
            // the other one doesn't know yet
            let l = self.links.swap_remove(k);
            self.stats.visit_fail += 1;
            self.left.push((l.ends[usize::from(l.ends[0] == i)], now + GIVE_UP));
        }
    }

    /// The program stops and starts again at once.
    pub fn restart(&mut self, i: usize) {
        self.power(i, false);
        self.power(i, true);
    }
    pub fn linked(&self) -> bool {
        !self.links.is_empty()
    }

    pub fn step(&mut self) {
        self.now += STEP;
        let now = self.now;
        if now % (10 * SEC) == 0 {
            self.step_band();
        }
        for i in 0..self.st.len() {
            if self.st[i].change <= now {
                let up = !self.st[i].up;
                let mean = if up { self.set.on_off.0 } else { self.set.on_off.1 };
                self.st[i].change = now + (self.rng.exp(mean) * HOUR as f64) as u64;
                self.power(i, up);
            }
            if self.st[i].up {
                if now % MIN == 0 {
                    self.st[i].node.tidy(now);
                }
                for d in self.st[i].node.poll(now) {
                    self.act(i, d);
                }
                self.collect(i);
            }
        }
        self.step_links();
        self.step_home();
    }

    pub fn run(&mut self, ms: u64) {
        let end = self.now + ms;
        while self.now < end {
            self.step();
        }
    }
}
