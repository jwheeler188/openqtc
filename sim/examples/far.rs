//! How many stations are known only through a neighbour, and how many of those by name and place: `cargo run --release --example far`
use openqtc_core::node::*;
use openqtc_sim::world::*;
fn main() {
    for weak in [0.0, 10.0, 16.0] {
        let (mut near, mut far, mut named, mut placed) = (0, 0, 0, 0);
        for seed in 0..6 {
            let mut w = World::new(Setup { stations: 20, seed, fixed: None, on_off: (6.0, 3.0), qrm_home: 0.02, qrm_channels: 0.2, relay: true, boards: true, weak, fm: false }, |c| c.grid = 1234);
            for h in 0..24u64 {
                for i in 0..3 {
                    let (a, b) = ((h * 7 + i * 5 + seed) as usize % 20, (h * 3 + i * 11 + 1) as usize % 20);
                    if a != b {
                        let _ = w.st[a].node.send(w.now, call(b), b"hello there".to_vec());
                    }
                }
                w.run(HOUR);
                if h >= 4 {
                    for s in &w.st {
                        near += s.node.stations(w.now).len();
                        let f = s.node.far(w.now);
                        far += f.len();
                        named += f.iter().filter(|f| f.call.is_some()).count();
                        placed += f.iter().filter(|f| f.grid > 0).count();
                    }
                }
            }
        }
        println!("{weak:4} dB weaker: {:.1} heard, {:.1} only through a neighbour; of those {:.0}% by name, {:.0}% with a place", near as f64 / 2400.0, far as f64 / 2400.0, 100.0 * named as f64 / far.max(1) as f64, 100.0 * placed as f64 / far.max(1) as f64);
    }
}
