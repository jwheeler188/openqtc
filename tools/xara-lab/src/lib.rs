//! Every station here is the real thing down to the audio: station logic, modem driver, TCP ports, xara. Only the radio and
//! the air are simulated, and time runs as fast as the computer allows.
pub mod net;
pub mod rig;
pub mod twin;
use openqtc_core::{call::Call, node::*, rng::Rng, wire::Key};
use openqtc_modem::{Ready, Rig, runner::Runner, xara::Xara};
use std::collections::{HashMap, HashSet, VecDeque};
use std::f64::consts::TAU;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use xara::{station::{Modem as Station, Options, fm, hf}, tnc::Tnc};
use xara_arq::hf::session::Config as XConfig;
use xara_host::{kiss::KissServer, server::Host};
use xara_phy::{fm::level::FmBandwidth, hf::level::Bandwidth};

/// A modem for either kind of signal.
pub trait Box48 {
    fn process(&mut self, x: &[f64], o: &mut [f64]);
    fn keyed(&self) -> bool;
    fn ready(&self) -> bool;
}
impl<M: Station> Box48 for Tnc<M> {
    fn process(&mut self, x: &[f64], o: &mut [f64]) {
        Tnc::process(self, x, o);
    }
    fn keyed(&self) -> bool {
        Tnc::keyed(self)
    }
    fn ready(&self) -> bool {
        self.host().has_cmd_client() && self.host().has_data_client() && self.kiss().unwrap().has_clients()
    }
}

const B: usize = 480;
const FS: f64 = 48_000.0;
/// Mean square of xara's output at its usual drive, measured.
const POWER: f64 = 0.2710 * 0.2710;
/// Receiver noise, rms.
const NOISE: f64 = 0.05;
pub const NO: f64 = -99.0;

/// The second value: the station talked to its radio.
pub struct Dial(Arc<AtomicI32>, Arc<AtomicBool>);
impl Rig for Dial {
    fn ready(&mut self) -> Ready {
        self.1.store(true, Ordering::SeqCst);
        Ready::Yes
    }
    fn tune(&mut self, c: Option<u8>) {
        self.1.store(true, Ordering::SeqCst);
        self.0.store(c.map_or(-1, i32::from), Ordering::SeqCst);
    }
}

/// One direction between two stations: two paths 1 ms apart, 0.5 Hz of Doppler spread.
struct Path {
    gain: f64,
    taps: [Vec<(f64, f64)>; 2],
    hist: VecDeque<f64>,
    quiet: bool,
}

impl Path {
    fn new(snr: f64, fading: bool, r: &mut Rng) -> Path {
        let gain = if snr <= NO { 0.0 } else { NOISE / (POWER * 8.0).sqrt() * 10f64.powf(snr / 20.0) };
        let taps = [0, 1].map(|_| if fading { (0..12).map(|_| (0.25 * r.normal(), TAU * r.f())).collect() } else { vec![] });
        Path { gain, taps, hist: VecDeque::from(vec![0.0; 64]), quiet: true }
    }
    fn at(&self, k: usize, t: f64) -> (f64, f64) {
        let n = (2.0 * self.taps[k].len() as f64).sqrt();
        let (a, b) = self.taps[k].iter().fold((0.0, 0.0), |a, (f, p)| {
            let (s, c) = (TAU * f * t + p).sin_cos();
            (a.0 + c, a.1 + s)
        });
        (a / n, b / n)
    }
    /// Adds what arrives of `x` (sent at time t) to `out`.
    fn add(&mut self, x: &[f64], t: f64, out: &mut [f64]) {
        let silent = x.iter().all(|v| *v == 0.0);
        if self.gain == 0.0 || silent && self.quiet {
            return;
        }
        self.quiet = silent;
        if self.taps[0].is_empty() {
            out.iter_mut().zip(x).for_each(|(o, v)| *o += v * self.gain);
            return;
        }
        let e = t + B as f64 / FS;
        let [p0, q0, p1, q1] = [self.at(0, t), self.at(1, t), self.at(0, e), self.at(1, e)];
        for (k, v) in x.iter().enumerate() {
            self.hist.push_front(*v);
            self.hist.pop_back();
            let u = k as f64 / B as f64;
            let m = |a: (f64, f64), b: (f64, f64)| (a.0 + (b.0 - a.0) * u, a.1 + (b.1 - a.1) * u);
            let (p, q, h) = (m(p0, p1), m(q0, q1), &self.hist);
            // 8 samples: a quarter cycle at 1500 Hz
            out[k] += self.gain * (p.0 * h[0] - p.1 * h[8] + q.0 * h[48] - q.1 * h[56]);
        }
    }
}

pub struct Lab {
    pub names: Vec<Call>,
    pub st: Vec<Runner<Xara, Dial>>,
    tnc: Vec<Box<dyn Box48>>,
    pub dial: Vec<Arc<AtomicI32>>,
    pub asked: Vec<Arc<AtomicBool>>,
    path: Vec<Vec<Path>>,
    wire: Vec<Vec<f64>>,
    rng: Rng,
    blocks: u64,
    pub arrived: HashMap<Key, (u64, usize)>,
    pub doubles: usize,
    pub confirmed: HashSet<Key>,
    pub boards: HashMap<Key, Vec<(u64, usize)>>,
    /// Transmissions on a frequency nobody agreed to, or by a station whose dial moved while it was transmitting.
    pub faults: Vec<String>,
    keyed_on: Vec<Option<i32>>,
    /// (start, end, station, dial) of everything sent.
    pub sent: Vec<(u64, u64, usize, i32)>,
    /// For each of those, its power above 2200 Hz, where only a wide signal has much, and all of it.
    pub spread: Vec<(f64, f64)>,
    /// The sound of each of them, when wanted.
    pub keep: Option<Vec<Vec<f64>>>,
    pub print: bool,
    /// Dial positions with a loud carrier on them.
    pub jam: Vec<i32>,
    /// Asked at each broadcast: station, what the log says about it. True = nobody hears it.
    pub lose: Option<Box<dyn FnMut(usize, &str) -> bool>>,
    pub mute: Vec<bool>,
    /// Each modem's KISS port, and its command and data ports.
    pub kiss: Vec<std::net::SocketAddr>,
    pub ports: Vec<[std::net::SocketAddr; 2]>,
}

pub fn call(i: usize) -> Call {
    Call::parse(["N0AA", "N1BB-1", "N2CC-10", "N3DDD", "N4EE", "N5FFF-15"][i]).unwrap()
}

/// Stations in a row, each hearing only the next.
pub fn row(n: usize, snr: f64) -> Vec<Vec<f64>> {
    (0..n).map(|i| (0..n).map(|j| if i.abs_diff(j) == 1 { snr } else { NO }).collect()).collect()
}

impl Lab {
    /// `snr[i][j]`: how station j hears station i, dB in 3 kHz.
    pub fn new(snr: &[Vec<f64>], fading: bool, seed: u64, cfg: impl Fn(&mut Config)) -> Lab {
        let mut w = Lab::air(snr, fading, seed);
        for i in 0..snr.len() {
            let me = call(i);
            let mut x = Xara::open(w.ports[i][0], w.ports[i][1], w.kiss[i], &me.to_string()).unwrap();
            x.log = Some(vec![]);
            w.wait_for(i);
            let mut c = Config::new(me);
            c.beacon = 5 * MIN; // everything happens sooner in the lab
            cfg(&mut c);
            let mut r = Runner::new(Node::new(c, seed * 100 + i as u64, 0), x, Dial(w.dial[i].clone(), w.asked[i].clone()), seed * 7 + i as u64);
            r.trace = Some(vec![]);
            r.transmit_on(0).unwrap();
            w.st.push(r);
        }
        w
    }

    /// Until a program has connected to all three ports of modem i.
    pub fn wait_for(&self, i: usize) {
        while !self.tnc[i].ready() {
            std::thread::yield_now();
        }
    }

    /// Modems and radios without anyone using them.
    pub fn air(snr: &[Vec<f64>], fading: bool, seed: u64) -> Lab {
        Lab::air_of(snr, fading, seed, false)
    }
    pub fn air_of(snr: &[Vec<f64>], fading: bool, seed: u64, fm: bool) -> Lab {
        Lab::air_as((0..snr.len()).map(call).collect(), snr, fading, seed, fm)
    }
    pub fn air_as(names: Vec<Call>, snr: &[Vec<f64>], fading: bool, seed: u64, fm: bool) -> Lab {
        let n = snr.len();
        let mut rng = Rng::new(seed);
        let (mut tnc, mut dial, mut kiss, mut ports): (Vec<Box<dyn Box48>>, _, _, _) = (vec![], vec![], vec![], vec![]);
        for i in 0..n {
            let me = names[i];
            let mut c = XConfig { seed: seed * 10 + i as u64, ..XConfig::new(Bandwidth::Hz500, &me.to_string()) };
            c.host.registered = true;
            let host = Host::bind("127.0.0.1", 0).unwrap();
            let server = KissServer::bind("127.0.0.1", 0).unwrap();
            ports.push([host.cmd_addr, host.data_addr]);
            kiss.push(server.addr);
            let t: Box<dyn Box48> = if fm {
                let mut c = xara_arq::fm::Config { seed: seed * 10 + i as u64, ..xara_arq::fm::Config::new(FmBandwidth::Narrow, &me.to_string()) };
                c.host.registered = true;
                let mut t = Tnc::new(fm::Station::new(c, Options::default()), host);
                t.set_kiss(server);
                Box::new(t)
            } else {
                let mut t = Tnc::new(hf::Station::new(c, Options::default()), host);
                t.set_kiss(server);
                Box::new(t)
            };
            let d = Arc::new(AtomicI32::new(-1));
            tnc.push(t);
            dial.push(d);
        }
        let path = snr.iter().map(|v| v.iter().map(|s| Path::new(*s, fading, &mut rng)).collect()).collect();
        Lab {
            names,
            st: vec![],
            tnc,
            dial,
            asked: (0..n).map(|_| Arc::default()).collect(),
            path,
            wire: vec![vec![0.0; B]; n],
            rng,
            blocks: 0,
            arrived: HashMap::new(),
            doubles: 0,
            confirmed: HashSet::new(),
            boards: HashMap::new(),
            faults: vec![],
            keyed_on: vec![None; n],
            sent: vec![],
            spread: vec![],
            keep: None,
            print: std::env::var("LAB").is_ok(),
            jam: vec![],
            lose: None,
            mute: vec![false; n],
            kiss,
            ports,
        }
    }

    /// Nobody hears station i any more, nor it them.
    pub fn cut(&mut self, i: usize) {
        for k in 0..self.tnc.len() {
            self.path[i][k].gain = 0.0;
            self.path[k][i].gain = 0.0;
        }
    }

    pub fn now(&self) -> u64 {
        self.blocks * 10
    }

    /// After a step of station i: it may not have talked to its radio while that transmitted, or just after.
    pub fn radio_left_alone(&mut self, i: usize) {
        if self.asked[i].swap(false, Ordering::SeqCst) {
            let now = self.now();
            let over = self.sent.iter().rfind(|s| s.2 == i).map_or(0, |s| s.1 + 500);
            // the modem may just have keyed without the program knowing it yet
            let since = self.sent.iter().rfind(|s| s.2 == i).map_or(0, |s| s.0);
            if self.keyed_on[i].is_some() && now >= since + 200 || self.keyed_on[i].is_none() && now < over {
                self.faults.push(format!("{} asked its radio while it transmitted, at {now}", self.names[i]));
            }
        }
    }

    /// 10 ms of audio for everyone.
    pub fn step(&mut self) {
        let n = self.tnc.len();
        let t = self.blocks as f64 / 100.0;
        let on: Vec<i32> = self.dial.iter().map(|d| d.load(Ordering::SeqCst)).collect();
        let now = self.now();
        let mut next = vec![];
        for j in 0..n {
            let mut x: Vec<f64> = (0..B).map(|_| NOISE * self.rng.normal()).collect();
            for i in 0..n {
                if i != j && on[i] == on[j] && !self.mute[i] {
                    self.path[i][j].add(&self.wire[i], t, &mut x);
                }
            }
            if self.jam.contains(&on[j]) {
                for (k, v) in x.iter_mut().enumerate() {
                    *v += 0.2 * (TAU * 1450.0 * (t + k as f64 / FS)).sin();
                }
            }
            let mut o = vec![0.0; B];
            self.tnc[j].process(&x, &mut o);
            next.push(o);
        }
        self.wire = next;
        for i in 0..n {
            let loud = self.wire[i].iter().any(|v| *v != 0.0);
            match (self.keyed_on[i], loud) {
                (None, true) => {
                    self.keyed_on[i] = Some(on[i]);
                    self.sent.push((now, now, i, on[i]));
                    self.spread.push((0.0, 0.0));
                    if let Some(k) = &mut self.keep {
                        k.resize(self.sent.len(), vec![]);
                    }
                }
                (Some(c), true) if c != on[i] => self.faults.push(format!("{} moved its dial while transmitting at {now}", self.names[i])),
                // pauses inside a transmission are short
                (Some(_), false) if !self.tnc[i].keyed() => {
                    self.keyed_on[i] = None;
                    self.mute[i] = false;
                    self.sent.iter_mut().rfind(|s| s.2 == i).unwrap().1 = now;
                }
                _ => {}
            }
        }
        for i in 0..n {
            if self.keyed_on[i].is_some() {
                let k = self.sent.iter().rposition(|s| s.2 == i).unwrap();
                if let Some(v) = &mut self.keep {
                    v[k].extend(&self.wire[i]);
                }
                for f in (500..=2500).step_by(100) {
                    let (a, b) = self.wire[i].iter().enumerate().fold((0.0, 0.0), |(a, b), (k, v)| {
                        let (s, c) = (TAU * f64::from(f) * k as f64 / FS).sin_cos();
                        (a + v * c, b + v * s)
                    });
                    let p = a * a + b * b;
                    self.spread[k].0 += if f > 2200 { p } else { 0.0 };
                    self.spread[k].1 += p;
                }
            }
        }
        self.blocks += 1;
        if self.blocks % 10 == 0 {
            // let the network threads hand over what the modem said
            std::thread::sleep(std::time::Duration::from_micros(300));
            let now = self.now();
            for i in 0..self.st.len() {
                let seen = self.st[i].trace.as_ref().unwrap().len();
                self.st[i].step(now);
                self.radio_left_alone(i);
                if let Some(f) = &mut self.lose {
                    let v = self.st[i].trace.as_ref().unwrap();
                    self.mute[i] |= v[seen..].iter().any(|l| l.contains("sends Some(") && f(i, l));
                }
                if self.print {
                    for l in self.st[i].trace.as_mut().unwrap().drain(..) {
                        println!("{l:.200}");
                    }
                }
                for x in std::mem::take(&mut self.st[i].node.notes) {
                    match x {
                        Note::Arrived(m) => self.doubles += usize::from(self.arrived.insert(m.key(), (now, m.path.len())).is_some()),
                        Note::Bulletin(m, _) => self.boards.entry(m.key()).or_default().push((now, i)),
                        Note::Confirmed(k) => {
                            self.confirmed.insert(k);
                        }
                        _ => {}
                    }
                }
            }
        }
    }

    pub fn until(&mut self, ms: u64, f: impl Fn(&Lab) -> bool) -> bool {
        let end = self.now() + ms;
        while self.now() < end {
            if self.blocks % 10 == 0 && f(self) {
                return true;
            }
            self.step();
        }
        f(self)
    }
    pub fn run(&mut self, ms: u64) {
        self.until(ms, |_| false);
    }
    pub fn send(&mut self, from: usize, to: usize, body: Vec<u8>) -> Key {
        let now = self.now();
        self.st[from].node.send(now, call(to), body).unwrap()
    }
    pub fn modem_lines(&self, i: usize) -> &[String] {
        self.st[i].modem.log.as_ref().unwrap()
    }
    pub fn home_share(&self) -> f64 {
        self.sent.iter().filter(|s| s.3 == -1).map(|s| s.1 - s.0).sum::<u64>() as f64 / self.now() as f64
    }
    pub fn links(&self) -> usize {
        self.st.iter().enumerate().map(|(i, _)| self.modem_lines(i).iter().filter(|l| l.starts_with(&format!("CONNECTED {} ", call(i)))).count()).sum()
    }
}
