//! Measures how well xara gets through noise and two-path fading, modem to modem, no radio.
//! cargo run --release -- 60     (trials a point; 10 threads)
use std::collections::VecDeque;
use xara::station::{Modem, Options, Report, hf::Station};
use xara_arq::{hf::session::Config, host::HostEvent, kiss::Command};
use xara_phy::hf::level::Bandwidth;
const B: usize = 480;
struct R(u64);
impl R {
    fn f(&mut self) -> f64 { self.0 ^= self.0 << 13; self.0 ^= self.0 >> 7; self.0 ^= self.0 << 17; (self.0 >> 11) as f64 / (1u64 << 53) as f64 }
    fn g(&mut self) -> f64 { (-2.0 * self.f().max(1e-300).ln()).sqrt() * (std::f64::consts::TAU * self.f()).cos() }
}
/// one direction of a two-path fading channel (Watterson style): doppler spread hz, delay ms; hz=0 = no fading
struct Ch { tap: [Vec<(f64, f64, f64)>; 2], d: usize, hist: VecDeque<f64>, t: f64, fade: bool }
impl Ch {
    fn new(r: &mut R, hz: f64, ms: f64) -> Self {
        let mut tap = || (0..12).map(|_| (hz / 2.0 * r.g(), std::f64::consts::TAU * r.f(), 0.0)).collect::<Vec<_>>();
        let tap = [tap(), tap()];
        Ch { tap, d: (ms * 48.0) as usize, hist: VecDeque::from(vec![0.0; 200]), t: 0.0, fade: hz > 0.0 }
    }
    fn go(&mut self, x: &[f64]) -> Vec<f64> {
        if !self.fade { return x.to_vec(); }
        let g = |tap: &Vec<(f64, f64, f64)>, t: f64| { let (mut a, mut b) = (0.0, 0.0); for (f, p, _) in tap { let w = std::f64::consts::TAU * f * t + p; a += w.cos(); b += w.sin(); } let n = (tap.len() as f64 * 2.0).sqrt(); (a / n, b / n) };
        let (t0, t1) = (self.t, self.t + B as f64 / 48000.0); self.t = t1;
        let e = [g(&self.tap[0], t0), g(&self.tap[1], t0), g(&self.tap[0], t1), g(&self.tap[1], t1)];
        x.iter().enumerate().map(|(k, &v)| {
            self.hist.push_front(v); self.hist.pop_back();
            let u = k as f64 / B as f64;
            let m = |a: (f64, f64), b: (f64, f64)| (a.0 * (1.0 - u) + b.0 * u, a.1 * (1.0 - u) + b.1 * u);
            let (p, q) = (m(e[0], e[2]), m(e[1], e[3]));
            let h = &self.hist; let d = self.d;
            // 8 samples = a quarter cycle at 1500 Hz
            p.0 * h[0] - p.1 * h[8] + q.0 * h[d] - q.1 * h[d + 8]
        }).collect()
    }
}
struct Air { st: [Station; 2], w: [VecDeque<f64>; 2], ch: [Ch; 2], noise: f64, r: R, ev: [Vec<(f64, Report)>; 2], got: usize, pw: (f64, f64) }
impl Air {
    fn new(seed: u64, bw: Bandwidth, noise: f64, hz: f64, ms: f64) -> Self {
        let mut r = R(seed.wrapping_mul(0x9E3779B97F4A7C15) | 1); for _ in 0..20 { r.f(); }
        let s = |c: &str, k| { let mut g = Config { seed: seed * 2 + k, ..Config::new(bw, c) }; g.host.registered = true; Station::new(g, Options::default()) };
        let ch = [Ch::new(&mut r, hz, ms), Ch::new(&mut r, hz, ms)];
        Air { st: [s("N0CALL", 3), s("N1CALL", 4)], w: [VecDeque::from(vec![0.0; 2400]), VecDeque::from(vec![0.0; 2400])], ch, noise, r, ev: [vec![], vec![]], got: 0, pw: (0.0, 0.0) }
    }
    fn now(&self) -> f64 { self.st[0].common_now() }
    fn step(&mut self) {
        let h: [Vec<f64>; 2] = std::array::from_fn(|i| self.w[i].drain(..B).collect());
        for v in &h[0] { if *v != 0.0 { self.pw.0 += v * v; self.pw.1 += 1.0; } }
        let h = [self.ch[0].go(&h[0]), self.ch[1].go(&h[1])];
        for i in 0..2 {
            let x: Vec<f64> = h[1 - i].iter().map(|v| v + self.noise * self.r.g()).collect();
            let mut o = vec![0.0; B];
            self.st[i].process(&x, &mut o);
            let t = self.now();
            while let Some(r) = self.st[i].pop() { match r { Report::Host(HostEvent::Data(d)) => if i == 1 { self.got += d.len() }, Report::Trace(_) => {}, r => self.ev[i].push((t, r)) } }
            self.w[i].extend(o);
        }
    }
    fn until(&mut self, s: f64, d: impl Fn(&Self) -> bool) -> bool { let e = self.now() + s; while self.now() < e { if d(self) { return true } self.step() } d(self) }
}
trait N { fn common_now(&self) -> f64; }
impl N for Station { fn common_now(&self) -> f64 { self.now() as f64 / 48000.0 } }
fn noise(p: f64, snr: f64) -> f64 { (p * 8.0 / 10f64.powf(snr / 10.0)).sqrt() } // 24 kHz of noise bandwidth, SNR in 3 kHz
fn bcast(seed: u64, n: usize, snr: f64, p: f64, f: (f64, f64)) -> bool {
    let mut a = Air::new(seed, Bandwidth::Hz500, noise(p, snr), f.0, f.1);
    a.st[1].set_kiss_rx(true); a.st[0].set_ignore_dcd(true);
    let start = a.r.f() * 3.0; a.until(1.0 + start, |_| false);
    let d: Vec<u8> = (0..n).map(|_| (a.r.f() * 256.0) as u8).collect();
    a.st[0].kiss(Command::Generic, d.clone());
    a.until(75.0, |a| a.ev[0].iter().any(|(_, r)| *r == Report::Host(HostEvent::CancelPending)));
    a.until(2.0, |_| false);
    a.ev[1].iter().any(|(_, r)| matches!(r, Report::Kiss(_, x) if *x == d))
}
/// (link up after s, delivered 600 bytes after s more, bytes got)
fn arq(seed: u64, bw: Bandwidth, snr: f64, p: f64, f: (f64, f64)) -> (Option<f64>, Option<f64>, usize) {
    let mut a = Air::new(seed, bw, noise(p, snr), f.0, f.1);
    a.until(1.0, |_| false); let t0 = a.now();
    a.st[0].connect("N0CALL", "N1CALL", &[]);
    let c = |a: &Air, i: usize| a.ev[i].iter().any(|(_, r)| matches!(r, Report::Host(HostEvent::Connected { .. })));
    if !a.until(60.0, |a| c(a, 0) && c(a, 1)) { return (None, None, 0) }
    let t1 = a.now(); let d: Vec<u8> = (0..600).map(|_| (a.r.f() * 256.0) as u8).collect();
    a.st[0].send(&d);
    let ok = a.until(300.0, |a| a.got >= 600);
    (Some(t1 - t0), ok.then(|| a.now() - t1), a.got)
}
fn par<T: Send>(n: usize, f: impl Fn(u64) -> T + Sync) -> Vec<T> {
    let k = std::sync::atomic::AtomicU64::new(0); let out = std::sync::Mutex::new(vec![]);
    std::thread::scope(|s| for _ in 0..10 { s.spawn(|| loop { let i = k.fetch_add(1, std::sync::atomic::Ordering::SeqCst); if i as usize >= n { break } let v = f(i + 1); out.lock().unwrap().push(v); }); });
    out.into_inner().unwrap()
}
fn main() {
    let mut a = Air::new(1, Bandwidth::Hz500, 1e-6, 0.0, 0.0); a.st[1].set_kiss_rx(true); a.st[0].set_ignore_dcd(true);
    a.st[0].kiss(Command::Generic, vec![65; 40]); a.until(15.0, |_| false); let p = a.pw.0 / a.pw.1;
    println!("tx rms {:.4}, burst {:.2} s, received {}", p.sqrt(), a.pw.1 / 48000.0, a.ev[1].iter().any(|(_, r)| matches!(r, Report::Kiss(..))));
    let n: usize = std::env::args().nth(1).unwrap().parse().unwrap();
    let f = (0.5, 1.0); let s: Vec<i32> = vec![-14, -12, -10, -8, -6, -4, -2, 0, 4];
    println!("fading, {n} trials, broadcast success %; {s:?}");
    for len in [20usize, 40, 90, 200] { print!("{len:5}"); for &q in &s { let v = par(n, |k| bcast(k + 500, len, q as f64, p, f)); print!(" {:4}", v.iter().filter(|x| **x).count() * 100 / n); } println!(); }
    println!("connection, 500 Hz: SNR, connected %, median s to connect, 600 bytes delivered % of links, median s");
    for q in [-12, -9, -6, -3, 0, 3, 6, 9, 12, 15] {
        let v = par((n / 5).max(4), |k| arq(k, Bandwidth::Hz500, q as f64, p, f));
        let med = |mut x: Vec<f64>| { x.sort_by(f64::total_cmp); if x.is_empty() { f64::NAN } else { x[x.len() / 2] } };
        let c: Vec<f64> = v.iter().filter_map(|x| x.0).collect(); let d: Vec<f64> = v.iter().filter_map(|x| x.1).collect();
        println!("{q:4} {:4} {:6.1} {:4} {:6.1}", c.len() * 100 / v.len(), med(c.clone()), if c.is_empty() { 0 } else { d.len() * 100 / c.len() }, med(d));
    }
}
