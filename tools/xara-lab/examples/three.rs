//! Can one SSB receiver take three 500 Hz broadcasts at once, 750 Hz apart, or four at 600 Hz? Real xara modems, simulated radios and band:
//! `cargo run --release --example three -- [trials]`. Every signal is wanted once: how often it is read, by slot, with the
//! neighbours so many dB stronger, with radios off frequency, and with transmitters driven too hard. SNR in 3 kHz.
use openqtc_core::rng::Rng;
use std::f64::consts::TAU;
use xara::station::{Modem, Options, Report, hf::Station};
use xara_arq::{hf::session::Config, kiss::Command};
use xara_phy::hf::level::Bandwidth;

const FS: f64 = 48_000.0;
type C = (f64, f64);
type Fir = Vec<f64>;

fn station(seed: u64) -> Station {
    let mut s = Station::new(Config { seed, ..Config::new(Bandwidth::Hz500, "N0CALL") }, Options::default());
    s.set_persistence(1.0);
    s.set_ignore_dcd(true);
    s
}

fn audio(f: &[u8]) -> Vec<f64> {
    let mut s = station(3);
    let (zero, mut o, mut x, mut on) = (vec![0.0; 480], vec![0.0; 480], vec![], false);
    for _ in 0..200 {
        s.process(&zero, &mut o);
    }
    assert!(s.kiss(Command::Generic, f.to_vec()));
    loop {
        o.fill(0.0);
        s.process(&zero, &mut o);
        on |= s.ptt();
        if on {
            x.extend(&o);
        }
        if on && !s.ptt() {
            return x;
        }
    }
}

/// Low pass: flat to `cut` - 100 Hz, more than 60 dB down from `cut` + 100 Hz.
fn low(cut: f64) -> Fir {
    let n = 900i32;
    let h: Fir = (-n..=n).map(|k| {
        let (t, w) = (f64::from(k) / FS, 0.42 + 0.5 * (TAU / 2.0 * f64::from(k) / f64::from(n)).cos() + 0.08 * (TAU * f64::from(k) / f64::from(n)).cos());
        w * if k == 0 { 2.0 * cut } else { (TAU * cut * t).sin() / (TAU / 2.0 * t) } / FS
    }).collect();
    h
}
/// The part of `x` around `f` moved to 0 Hz, every 8th sample.
fn down(x: &[f64], f: f64, h: &Fir) -> Vec<C> {
    let m: Vec<C> = x.iter().enumerate().map(|(i, v)| { let (s, c) = (TAU * f * i as f64 / FS).sin_cos(); (2.0 * v * c, -2.0 * v * s) }).collect();
    let n = h.len() / 2;
    (0..x.len()).step_by(8).map(|i| {
        let (a, b) = (i.saturating_sub(n), (i + n + 1).min(x.len()));
        m[a..b].iter().zip(&h[a + n - i..]).fold((0.0, 0.0), |s, (v, h)| (s.0 + v.0 * h, s.1 + v.1 * h))
    }).collect()
}
/// Back to sound around `f`.
fn up(z: &[C], f: f64) -> Vec<f64> {
    (0..z.len() * 8 - 8).map(|i| {
        let (k, u) = (i / 8, (i % 8) as f64 / 8.0);
        // straight lines between samples 6 kHz apart: for our 1.2 kHz at most their images are 28 dB down and above 4.8 kHz
        let (a, b) = (z[k], z[k + 1]);
        let (s, c) = (TAU * f * i as f64 / FS).sin_cos();
        (a.0 + (b.0 - a.0) * u) * c - (a.1 + (b.1 - a.1) * u) * s
    }).collect()
}
fn power(z: &[C]) -> f64 {
    let v: Vec<f64> = z.iter().map(|c| c.0 * c.0 + c.1 * c.1).filter(|p| *p > 1e-6).collect();
    v.iter().sum::<f64>() / v.len() as f64
}

/// A transmitter that flattens peaks: `hard` = peak level against its limit. Third order products as a real amplifier makes them.
fn amplifier(z: &mut [C], hard: f64) {
    let top = z.iter().map(|c| c.0.hypot(c.1)).fold(0.0, f64::max);
    for c in z {
        let a = c.0.hypot(c.1) / top * hard;
        let g = if a > 1e-9 { a.tanh() / a } else { 1.0 };
        *c = (c.0 * g, c.1 * g);
    }
}

/// Two paths 1 ms apart, 0.5 Hz spread, off frequency by `df`, scaled to `amp`.
fn band(r: &mut Rng, z: &[C], df: f64, amp: f64) -> Vec<C> {
    let p: Vec<Vec<C>> = (0..2).map(|_| (0..12).map(|_| (0.25 * r.normal(), TAU * r.f())).collect()).collect();
    let mut g = [(0.0, 0.0); 2];
    (0..z.len()).map(|i| {
        let t = i as f64 / FS * 8.0;
        if i % 60 == 0 {
            for k in 0..2 {
                let s = p[k].iter().fold((0.0, 0.0), |a, (f, h)| { let (s, c) = (TAU * f * t + h).sin_cos(); (a.0 + c, a.1 + s) });
                g[k] = (s.0 / 24f64.sqrt(), s.1 / 24f64.sqrt());
            }
        }
        let e = if i >= 6 { z[i - 6] } else { (0.0, 0.0) };
        let y = (g[0].0 * z[i].0 - g[0].1 * z[i].1 + g[1].0 * e.0 - g[1].1 * e.1, g[0].0 * z[i].1 + g[0].1 * z[i].0 + g[1].0 * e.1 + g[1].1 * e.0);
        let (s, c) = (TAU * df * t).sin_cos();
        (amp * (y.0 * c - y.1 * s), amp * (y.0 * s + y.1 * c))
    }).collect()
}

#[derive(Clone, Copy)]
struct Case {
    bytes: usize,
    snr: f64,
    /// How much stronger the two others are; None: they are silent.
    more: Option<f64>,
    /// Largest error of a radio's frequency.
    off: f64,
    hard: f64,
    step: f64,
    slots: usize,
    slot_filter: bool,
}

/// Whether the wanted slot was read.
fn trial(c: Case, r: &mut Rng, wanted: usize, f: &[Fir; 3]) -> bool {
    let sent: Vec<Vec<u8>> = (0..c.slots).map(|_| (0..c.bytes).map(|_| r.next() as u8 | 0x80).collect()).collect();
    let mut sum: Vec<f64> = vec![0.0; 48_000 * 2];
    for k in 0..c.slots {
        if k != wanted && c.more.is_none() {
            continue;
        }
        let mut z = down(&audio(&sent[k]), 1500.0, &f[0]);
        amplifier(&mut z, c.hard);
        let p = power(&z);
        // noise of variance 1 a sample in 24 kHz: 1/8 of it in 3 kHz
        let s = c.snr + if k == wanted { 0.0 } else { c.more.unwrap() };
        let amp = (2.0 * 10f64.powf(s / 10.0) / 8.0 / p).sqrt();
        let df = (2.0 * r.f() - 1.0) * c.off;
        let y = up(&band(r, &z, df, amp), 1500.0 + (k as f64 - (c.slots - 1) as f64 / 2.0) * c.step);
        let at = 24_000 + (r.f() * 24_000.0) as usize;
        if sum.len() < at + y.len() + 72_000 {
            sum.resize(at + y.len() + 72_000, 0.0);
        }
        y.iter().enumerate().for_each(|(i, v)| sum[at + i] += v);
    }
    sum.iter_mut().for_each(|v| *v += r.normal());
    // the receiver's own filter, 300 to 2700 Hz, then the wanted slot moved to where a modem expects it
    let heard = up(&down(&sum, 1500.0, &f[1]), 1500.0);
    let slot = 1500.0 + (wanted as f64 - (c.slots - 1) as f64 / 2.0) * c.step;
    let one = up(&down(&heard, slot, if c.slot_filter { &f[2] } else { &f[1] }), 1500.0);
    let mut rx = station(5);
    rx.set_kiss_rx(true);
    let mut o = [0.0; 480];
    for b in one.chunks_exact(480) {
        // to the level of a sound card
        let b: Vec<f64> = b.iter().map(|v| v * 0.01).collect();
        rx.process(&b, &mut o);
        while let Some(e) = rx.pop() {
            if matches!(&e, Report::Kiss(_, d) if *d == sent[wanted]) {
                return true;
            }
        }
    }
    false
}

fn main() {
    let trials: usize = std::env::args().nth(1).and_then(|a| a.parse().ok()).unwrap_or(40);
    let only = std::env::args().nth(2).unwrap_or_default();
    let f = [low(1100.0), low(1200.0), low(430.0)];
    let base = Case { bytes: 17, snr: -6.0, more: Some(0.0), off: 15.0, hard: 0.5, step: 750.0, slots: 3, slot_filter: true };
    let run = |name: &str, c: Case| {
        if !name.contains(&only) {
            return;
        }
        let n = 8;
        let got: Vec<[usize; 4]> = std::thread::scope(|s| {
            let h: Vec<_> = (0..n).map(|w| { let f = &f; s.spawn(move || {
                let mut r = Rng::new(77 + w as u64);
                let mut g = [0; 4];
                for _ in 0..trials.div_ceil(n) {
                    (0..c.slots).for_each(|k| g[k] += usize::from(trial(c, &mut r, k, f)));
                }
                g
            })}).collect();
            h.into_iter().map(|h| h.join().unwrap()).collect()
        });
        let t = (trials.div_ceil(n) * n) as f64;
        let g: Vec<String> = (0..c.slots).map(|k| format!("{:3.0}%", 100.0 * got.iter().map(|g| g[k]).sum::<usize>() as f64 / t)).collect();
        println!("{name}: slots from low to high {}", g.join(" "));
    };
    for (what, bytes, snr) in [("6 s frame, -6 dB", 17, -6.0), ("11 s line, -5 dB", 41, -5.0), ("fast 118 bytes, +3 dB", 118, 3.0)] {
        run(&format!("{what}, alone"), Case { bytes, snr, more: None, ..base });
        for more in [0.0, 10.0, 20.0, 30.0] {
            run(&format!("{what}, neighbours +{more:.0} dB"), Case { bytes, snr, more: Some(more), ..base });
        }
        run(&format!("{what}, neighbours +20 dB, no slot filter"), Case { bytes, snr, more: Some(20.0), slot_filter: false, ..base });
        run(&format!("{what}, neighbours +10 dB, up to 50 Hz off"), Case { bytes, snr, more: Some(10.0), off: 50.0, ..base });
        // four of them just fill 300 to 2700 Hz
        for (more, off) in [(0.0, 15.0), (10.0, 15.0), (20.0, 15.0), (10.0, 50.0)] {
            run(&format!("{what}, FOUR 600 Hz apart, neighbours +{more:.0} dB, up to {off:.0} Hz off"), Case { bytes, snr, more: Some(more), off, step: 600.0, slots: 4, ..base });
        }
        // these have to fail, or the simulation is wrong
        for step in [0.0, 300.0, 500.0, 600.0] {
            run(&format!("{what}, neighbours +10 dB, only {step:.0} Hz apart"), Case { bytes, snr, more: Some(10.0), step, ..base });
        }
        for more in [10.0, 20.0] {
            run(&format!("{what}, neighbours +{more:.0} dB, driven too hard"), Case { bytes, snr, more: Some(more), hard: 2.0, ..base });
        }
    }
}
