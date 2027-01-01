//! Gateways: stations with two modems, one on FM and one on HF, and one mailbox. Around them stations with one radio, in
//! groups on FM or on HF. Programs can die at any moment; what they had written to disk is all they start with again.
use crate::*;
use openqtc_core::node::{restore, Joint};
use openqtc_modem::pair::Pair;
use std::sync::Mutex;

type Run = Runner<Xara, Dial>;

/// Where a station's radios are: group and place on FM, place on HF.
#[derive(Clone, Copy)]
pub struct Seat {
    pub fm: Option<(usize, usize)>,
    pub hf: Option<usize>,
}
pub struct Site {
    pub call: Call,
    pub seat: Seat,
    pub fm: Option<Run>,
    pub hf: Option<Run>,
    pub pair: Option<Pair>,
    disk: Arc<Mutex<Vec<u8>>>,
    /// Off until then.
    back: Option<u64>,
    pub starts: u64,
}
pub struct Twin {
    pub hf: Lab,
    pub fm: Vec<Lab>,
    pub sites: Vec<Site>,
    seed: u64,
    /// The FM radios stay on one frequency.
    stays: bool,
    pub arrived: HashMap<Key, (u64, usize)>,
    pub doubles: usize,
    pub confirmed: HashSet<Key>,
    /// Bulletins shown: which, at which station.
    pub boards: Vec<(Key, usize)>,
    /// How often both radios of one station were on the air at once.
    pub both: u64,
}

pub fn name(s: &str) -> Call {
    Call::parse(s).unwrap()
}

impl Twin {
    /// `hf`: the stations there and how they hear each other. `groups`: the stations on FM, who all hear each other well.
    pub fn new(hf: &[&str], snr: &[Vec<f64>], groups: &[&[&str]], stays: bool, seed: u64) -> Twin {
        let names = |v: &[&str]| v.iter().map(|s| name(s)).collect::<Vec<_>>();
        let all = |n: usize| (0..n).map(|i| (0..n).map(|j| if i == j { NO } else { 25.0 }).collect()).collect::<Vec<Vec<f64>>>();
        let far = Lab::air_as(names(hf), snr, true, seed, false);
        let near: Vec<Lab> = groups.iter().enumerate().map(|(g, v)| Lab::air_as(names(v), &all(v.len()), false, seed * 31 + g as u64, true)).collect();
        let mut sites: Vec<Site> = vec![];
        let site = |call, seat| Site { call, seat, fm: None, hf: None, pair: None, disk: Arc::default(), back: None, starts: 0 };
        for (i, c) in far.names.iter().enumerate() {
            sites.push(site(*c, Seat { fm: None, hf: Some(i) }));
        }
        for (g, w) in near.iter().enumerate() {
            for (i, c) in w.names.iter().enumerate() {
                match sites.iter_mut().find(|s| s.call == *c) {
                    Some(s) => s.seat.fm = Some((g, i)),
                    None => sites.push(site(*c, Seat { fm: Some((g, i)), hf: None })),
                }
            }
        }
        let mut t = Twin { hf: far, fm: near, sites, seed, stays, arrived: HashMap::new(), doubles: 0, confirmed: HashSet::new(), boards: vec![], both: 0 };
        (0..t.sites.len()).for_each(|k| t.start(k));
        t
    }
    pub fn now(&self) -> u64 {
        self.hf.now()
    }
    pub fn at(&self, call: &str) -> usize {
        self.sites.iter().position(|s| s.call == name(call)).unwrap()
    }
    fn config(&self, call: Call, fm: bool) -> Config {
        let mut c = Config::new(call);
        (c.beacon, c.fm, c.stays) = (5 * MIN, fm, fm && self.stays);
        if fm {
            c.home = 145_570_000;
            c.channels = 3;
        }
        c
    }
    fn open(w: &Lab, i: usize) -> Xara {
        let x = Xara::open(w.ports[i][0], w.ports[i][1], w.kiss[i], &w.names[i].to_string()).unwrap();
        w.wait_for(i);
        x
    }
    /// The program starts with what is on its disk, and its operator switches the transmitters on.
    fn start(&mut self, k: usize) {
        let now = self.now();
        let (call, seat, disk) = (self.sites[k].call, self.sites[k].seat, self.sites[k].disk.clone());
        self.sites[k].starts += 1;
        let seed = self.seed * 1000 + k as u64 * 20 + self.sites[k].starts;
        let have = disk.lock().unwrap().clone();
        let run = |node: Node, w: &Lab, i: usize, fm: bool| {
            let mut r = Runner::new(node, Twin::open(w, i), Dial(w.dial[i].clone(), w.asked[i].clone()), seed * 2 + u64::from(fm));
            r.trace = Some(vec![]);
            r
        };
        let one = |fm| if have.is_empty() { Node::new(self.config(call, fm), seed, now) } else { Node::from_snapshot(self.config(call, fm), seed, now, &have).expect("its file can be read") };
        let (mut fm, mut hf, mut pair) = (None, None, None);
        match (seat.fm, seat.hf) {
            (Some((g, i)), Some(j)) => {
                let (a, b) = (self.config(call, true), self.config(call, false));
                let (joint, a, b) = if have.is_empty() { (Joint::default(), Node::new(a, seed, now), Node::new(b, seed + 7, now)) } else { restore(a, b, false, seed, now, &have).expect("its file can be read") };
                let (mut a, mut b) = (run(a, &self.fm[g], i, true), run(b, &self.hf, j, false));
                pair = Some(Pair::new(joint, &mut a, &mut b, Box::new(move |_, f| {
                    *disk.lock().unwrap() = f.to_vec();
                    true
                })));
                (fm, hf) = (Some(a), Some(b));
            }
            (f, h) => {
                let mut r = match (f, h) {
                    (Some((g, i)), _) => run(one(true), &self.fm[g], i, true),
                    (_, Some(j)) => run(one(false), &self.hf, j, false),
                    _ => unreachable!(),
                };
                r.save = Some(Box::new(move |n| {
                    *disk.lock().unwrap() = n.snapshot();
                    true
                }));
                *if f.is_some() { &mut fm } else { &mut hf } = Some(r);
            }
        }
        fm.iter_mut().chain(&mut hf).for_each(|r| r.transmit_on(now).unwrap());
        // after a crash the modem may still be transmitting, which the program can't know
        self.fm.iter().chain([&self.hf]).flat_map(|w| &w.asked).for_each(|a| a.store(false, Ordering::SeqCst));
        let s = &mut self.sites[k];
        (s.fm, s.hf, s.pair, s.back) = (fm, hf, pair, None);
    }
    /// The program at station `k` dies, without another word to its modems, and is started again after a while.
    pub fn kill(&mut self, k: usize, away: u64) {
        let back = self.now() + away.max(5 * SEC);
        let s = &mut self.sites[k];
        (s.fm, s.hf, s.pair, s.back) = (None, None, None, Some(back));
    }
    pub fn step(&mut self) {
        self.hf.step();
        self.fm.iter_mut().for_each(Lab::step);
        let now = self.now();
        if now % 100 != 0 {
            return;
        }
        for k in 0..self.sites.len() {
            if self.sites[k].back.is_some_and(|t| t <= now) {
                self.start(k);
            }
            let s = &mut self.sites[k];
            for i in 0..2 {
                if let (Some(p), Some(a), Some(b)) = (&mut s.pair, &mut s.fm, &mut s.hf) {
                    p.join(now, a, b);
                }
                let Some(r) = (if i == 0 { &mut s.fm } else { &mut s.hf }) else { continue };
                r.step(now);
                match (i, s.seat.fm, s.seat.hf) {
                    (0, Some((g, j)), _) => self.fm[g].radio_left_alone(j),
                    (_, _, Some(j)) => self.hf.radio_left_alone(j),
                    _ => {}
                }
                if let Some(v) = &mut r.trace {
                    for l in v.drain(..) {
                        if self.hf.print {
                            println!("{:>7} {} {} {l:.180}", now / 1000, s.call, ["FM", "HF"][i]);
                        }
                    }
                }
                for x in std::mem::take(&mut r.node.notes) {
                    match x {
                        Note::Arrived(m) => self.doubles += usize::from(self.arrived.insert(m.key(), (now, m.path.len())).is_some()),
                        Note::Bulletin(m, _) => self.boards.push((m.key(), k)),
                        Note::Confirmed(k) => {
                            self.confirmed.insert(k);
                        }
                        _ => {}
                    }
                }
            }
            self.both += u64::from([&s.fm, &s.hf].iter().all(|r| r.as_ref().is_some_and(|r| r.on_air()))) * 100;
        }
    }
    pub fn until(&mut self, ms: u64, f: impl Fn(&Twin) -> bool) -> bool {
        let end = self.now() + ms;
        while self.now() < end {
            if self.now() % 100 == 0 && f(self) {
                return true;
            }
            self.step();
        }
        f(self)
    }
    pub fn run(&mut self, ms: u64) {
        self.until(ms, |_| false);
    }
    /// Written at a station, on whichever side: with two radios on the HF one.
    pub fn send(&mut self, from: &str, to: &str, body: &[u8]) -> Key {
        let k = self.at(from);
        // its operator waits while the program is down
        while self.sites[k].back.is_some() {
            self.step();
        }
        let now = self.now();
        let s = &mut self.sites[k];
        s.hf.as_mut().or(s.fm.as_mut()).unwrap().node.send(now, name(to), body.to_vec()).unwrap()
    }
    pub fn done(&self, k: &Key) -> bool {
        self.arrived.contains_key(k) && self.confirmed.contains(k)
    }
    /// Stations that still have it.
    pub fn holders(&self, k: &Key) -> Vec<String> {
        self.sites.iter().flat_map(|s| [(&s.fm, "FM"), (&s.hf, "HF")].map(|(r, n)| r.as_ref().filter(|r| r.node.holds(k)).map(|_| format!("{} {n}", s.call)))).flatten().collect()
    }
    /// Messages that crossed from FM to HF and back at a gateway since it started.
    pub fn crossed(&self, call: &str) -> [u64; 2] {
        self.sites[self.at(call)].pair.as_ref().unwrap().crossed()
    }
    pub fn clean(&self) {
        assert_eq!(self.doubles, 0, "shown twice");
        for w in self.fm.iter().chain([&self.hf]) {
            assert!(w.faults.is_empty(), "{:?}", w.faults);
        }
        if self.stays {
            assert!(self.fm.iter().all(|w| w.sent.iter().all(|s| s.3 == -1)), "an FM radio left its frequency");
        }
    }
}
