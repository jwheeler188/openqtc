use openqtc_core::{node::*, wire::Frame};
use openqtc_sim::world::*;
fn main() {
    for seed in 1..=24 {
        let t = vec![vec![-99.0, 5.0], vec![5.0, -99.0]];
        let mut w = World::new(Setup { stations: 2, seed, fixed: Some(t), on_off: (0.0, 0.0), qrm_home: 0.0, qrm_channels: 0.2, relay: true, boards: false, weak: 0.0, fm: false }, |_| {});
        w.run(40 * MIN);
        w.log = std::env::args().nth(1) == Some(seed.to_string());
        let k = w.st[1].node.send(w.now, call(0), vec![1; 2500]).unwrap();
        let t0 = w.now;
        while !w.arrived.contains_key(&k) && w.now < t0 + 5 * HOUR { w.step(); }
        println!("seed {seed}: {} s, visits {} failed {}", (w.now - t0) / 1000, w.stats.visits, w.stats.visit_fail);
    }
    let _ = Frame::decode(&[]);
}
