//! How long FM broadcasts take and how well they arrive, and how fast a connection is: real modems, simulated audio.
use openqtc_modem::{xara::Xara, Event, Modem};
use xara_lab::*;

fn step(w: &mut Lab, m: &mut [Xara], ms: u64) -> Vec<(usize, Event)> {
    let mut v = vec![];
    for _ in 0..ms / 100 {
        (0..10).for_each(|_| w.step());
        for (i, x) in m.iter_mut().enumerate() {
            v.extend(x.events().into_iter().map(|e| (i, e)));
        }
    }
    v
}
fn pair(snr: f64, seed: u64) -> (Lab, Vec<Xara>) {
    let mut w = Lab::air_of(&row(2, snr), false, seed, true);
    let mut m = vec![];
    for i in 0..2 {
        m.push(Xara::open(w.ports[i][0], w.ports[i][1], w.kiss[i], &call(i).to_string()).unwrap());
        w.wait_for(i);
        m[i].arm(true);
        m[i].answer(true);
    }
    step(&mut w, &mut m, 2000);
    (w, m)
}

fn main() {
    println!("{} bytes in one piece", xara_arq::fm::broadcast::room(xara_phy::fm::level::FmBandwidth::Narrow));
    let v: Vec<f64> = std::env::args().skip(1).map(|a| a.parse().expect("SNR in dB")).collect();
    for snr in if v.is_empty() { vec![6.0, 9.0, 12.0, 15.0, 20.0, 30.0] } else { v } {
        let (mut w, mut m) = pair(snr, 3);
        print!("{snr:4.0} dB:");
        for n in [16, 21, 41, 60, 80, 100, 150, 200, 236, 400] {
            let (mut ok, mut ms, mut told, k) = (0, 0, 0.0, 10);
            for t in 0..k {
                let f: Vec<u8> = (0..n).map(|i| (i * 31 + t * 7) as u8).collect();
                let a = w.sent.len();
                m[0].broadcast(&f);
                for (i, e) in step(&mut w, &mut m, 9000) {
                    if let (1, Event::Heard { frame, snr, .. }) = (i, e) {
                        ok += usize::from(frame == f);
                        told = snr;
                    }
                }
                ms += w.sent[a..].iter().map(|s| s.1 - s.0).sum::<u64>();
            }
            print!(" {n}: {} ms {ok}/{k} ({told:.0} dB)", ms / k as u64);
        }
        println!();
        // a connection: the time until it stands, then 600 bytes, then 6000 more
        let (mut w, mut m) = pair(snr, 4);
        let t = w.now();
        m[0].connect(&call(0).to_string(), &call(1).to_string());
        let mut got = vec![];
        let (mut up, mut at) = (None, vec![]);
        while w.now() < t + 300_000 && got.len() < 6600 {
            for (i, e) in step(&mut w, &mut m, 100) {
                match (i, e) {
                    (0, Event::Connected { .. }) => {
                        up = Some(w.now() - t);
                        m[0].write(&(0..6600u32).map(|i| (i * 7919 >> 5) as u8).collect::<Vec<_>>());
                    }
                    (1, Event::Data(d)) => {
                        got.extend(d);
                        if at.is_empty() && got.len() >= 600 || got.len() >= 6600 {
                            at.push((w.now() - t) / 100);
                        }
                    }
                    _ => {}
                }
            }
        }
        println!("     connected after {up:?} ms, 600 and 6600 bytes there after {at:?} tenths of a second ({} bytes)", got.len());
    }
}
