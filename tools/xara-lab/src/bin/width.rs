//! Occupied bandwidth (99 % of the power, and 26 dB below the peak) of everything xara sends in a connection at 500 Hz.
use openqtc_core::node::*;
use std::f64::consts::TAU;
use xara_lab::*;

const N: usize = 4800;

/// Average spectrum, 10 Hz steps up to 3500 Hz.
fn spectrum(x: &[f64]) -> Vec<f64> {
    let mut p = vec![0.0; 351];
    for c in x.chunks_exact(N).step_by(1) {
        for (k, p) in p.iter_mut().enumerate() {
            let (mut a, mut b) = (0.0, 0.0);
            let w = TAU * (k * 10) as f64 / 48000.0;
            // every 4th sample is plenty below 3.5 kHz
            for (i, v) in c.iter().enumerate().step_by(4) {
                let h = 0.5 - 0.5 * (TAU * i as f64 / N as f64).cos();
                let (s, cs) = (w * i as f64).sin_cos();
                a += v * h * cs;
                b += v * h * s;
            }
            *p += a * a + b * b;
        }
    }
    p
}

fn main() {
    let mut w = Lab::new(&row(2, 12.0), false, 3, |c| c.beacon = 3 * MIN);
    w.keep = Some(vec![]);
    w.run(8 * MIN);
    if std::env::args().nth(1).as_deref() == Some("wide") {
        w.st.iter_mut().for_each(|s| s.node.cfg.home = 7_102_500);
        let now = w.now();
        w.st[0].node.direct(now, call(1), 7_121_000, true).unwrap();
        w.run(30 * SEC);
        let now = w.now();
        w.st[1].node.answer_direct(now, true);
        w.run(90 * SEC);
        for k in 0..12 {
            let now = w.now();
            w.st[0].node.say(now, openqtc_core::wire::Rec::Say(format!("{k} {}", "wide ".repeat(300))));
        }
        w.run(3 * MIN);
        let now = w.now();
        w.st[0].node.hang_up(now, "");
        w.run(MIN);
    } else {
        w.send(0, 1, vec![b'x'; 1500]);
        w.run(12 * MIN);
    }
    let mut seen = std::collections::HashSet::new();
    for (s, x) in w.sent.iter().zip(w.keep.as_ref().unwrap()) {
        let ms = s.1 - s.0;
        if s.1 <= s.0 || !seen.insert((s.2, ms / 100, s.3 == -1)) {
            continue;
        }
        let p = spectrum(x);
        let all: f64 = p.iter().sum();
        let cut = |share: f64| {
            let mut t = 0.0;
            p.iter().position(|v| { t += v; t >= share * all }).unwrap() * 10
        };
        let top = p.iter().cloned().fold(0.0, f64::max);
        // 97.3(a)(8): outside it, 26 dB less power than inside; the Morse at 750 Hz counted apart
        let q: Vec<f64> = p.iter().enumerate().map(|(k, v)| if k < 95 { 0.0 } else { *v }).collect();
        let t: f64 = q.iter().sum();
        let edge = |share: f64| { let mut s = 0.0; q.iter().position(|v| { s += v; s >= share * t }).unwrap() * 10 };
        print!("[data 26 dB rule: {}-{} = {} Hz] ", edge(0.00125), edge(0.99875), edge(0.99875) - edge(0.00125));
        let on: Vec<usize> = (0..p.len()).filter(|k| p[*k] > top / 400.0).collect();
        println!("{:7.1} s station {} {:5} ms {:7}: 99% {}-{} = {} Hz; -26 dB {}-{} = {} Hz", s.0 as f64 / 1000.0, s.2, ms, if s.3 == -1 { "home".into() } else { format!("ch {}", s.3) }, cut(0.005), cut(0.995), cut(0.995) - cut(0.005), on[0] * 10, on[on.len() - 1] * 10, (on[on.len() - 1] - on[0]) * 10);
    }
}
