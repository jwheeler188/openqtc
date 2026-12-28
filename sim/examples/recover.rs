//! One of two stations restarts in the middle of a transfer: how long until the message is there, and the airtime on the
//! home frequency until then: `cargo run --release --example recover`
use openqtc_core::node::*;
use openqtc_sim::{trial::quantile, world::*};
fn main() {
    for (who, snr) in [(0, 15.0), (1, 15.0), (0, 0.0), (1, 0.0)] {
        let (mut t, mut air) = (vec![], 0.0);
        for seed in 1..=400 {
            let fixed = Some(vec![vec![-99.0, snr], vec![snr, -99.0]]);
            let mut w = World::new(Setup { stations: 2, seed, fixed, on_off: (0.0, 0.0), qrm_home: 3.0, qrm_channels: 0.2, relay: true, boards: false, weak: 0.0, fm: false }, |_| {});
            w.run(40 * MIN);
            let k = w.st[0].node.send(w.now, call(1), vec![b'x'; 2500]).unwrap();
            while !w.linked() {
                w.step();
            }
            w.run(5 * SEC);
            if w.arrived.contains_key(&k) || !w.linked() {
                continue;
            }
            w.restart(who);
            let (t0, b0) = (w.now, w.stats.busy_ms);
            while !w.arrived.contains_key(&k) && w.now < t0 + 3 * HOUR {
                w.step();
            }
            t.push((w.now - t0) as f64 / MIN as f64);
            air += (w.stats.busy_ms - b0) as f64 / 1000.0;
        }
        let n = t.len();
        println!("{} restarts, {snr:2} dB: {n} runs, minutes: half {:.1}, 90% {:.1}, longest {:.1}; home frequency used {:.0} s", if who == 0 { "sender  " } else { "receiver" }, quantile(&mut t, 0.5), quantile(&mut t, 0.9), quantile(&mut t, 1.0), air / n as f64);
    }
}
