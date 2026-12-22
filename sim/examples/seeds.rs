use openqtc_sim::trial::*;
fn main() {
    for (i, r) in many(std::env::args().nth(1).map_or(1..=20, |a| { let n = a.parse().unwrap(); n..=n }).map(base).collect(), |_| {}).iter().enumerate() {
        println!("seed {} visits {} useless {} posts {} busy {:.0}%", i + 1, r.stats.visits, r.stats.visit_useless, r.post_reach.len(), r.busy * 100.0);
    }
}
