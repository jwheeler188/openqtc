//! What copying every bulletin to every station costs: 20 stations, 60 messages a day, 2 days.
//! `cargo run --release -p openqtc-sim --example boards -- [runs]`
use openqtc_sim::trial::*;
fn main() {
    let runs: u64 = std::env::args().nth(1).and_then(|a| a.parse().ok()).unwrap_or(16);
    let mut none = 0.0;
    println!("bulletins a day | home frequency in use | all stations' airtime on all frequencies, min a day | of that for each bulletin, min | reached | half within, 90 % within, h | messages: half within, min");
    for posts in [0.0, 2.0, 6.0, 12.0, 24.0] {
        let v = many((1..=runs).map(|s| { let mut c = base(s); (c.posts, c.set.boards) = (posts, posts > 0.0); c }).collect(), |_| {});
        let avg = |f: &dyn Fn(&Res) -> f64| v.iter().map(f).sum::<f64>() / v.len() as f64;
        let all = |f: &dyn Fn(&Res) -> Vec<f64>| v.iter().flat_map(f).collect::<Vec<f64>>();
        // kind 9: bulletins sent to everyone on another channel
        let air = avg(&|r| (r.stats.tx_home + r.stats.visit_ms + r.stats.kinds[9].1) as f64 / 60_000.0 / (r.hours / 24.0));
        if posts == 0.0 {
            none = air;
        }
        let (mut h, mut d, reach) = (all(&|r| r.post_hours.clone()), all(&|r| r.delays.clone()), all(&|r| r.post_reach.clone()));
        let made = reach.len() as f64 / v.len() as f64 / (avg(&|r| r.hours) / 24.0);
        println!("{posts} (really {made:.1}) | {:.1} % | {air:.0} | {:.1} | {:.0} % | {:.1}, {:.1} | {:.0}", 100.0 * avg(&|r| r.busy), (air - none) / made, 100.0 * reach.iter().sum::<f64>() / reach.len() as f64, quantile(&mut h, 0.5), quantile(&mut h, 0.9), quantile(&mut d, 0.5));
    }
}
