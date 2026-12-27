//! The numbers for docs/NET.md: cargo run --release -p openqtc-sim --example net -- [runs]
use openqtc_sim::net::*;
fn main() {
    let runs: u64 = std::env::args().nth(1).and_then(|a| a.parse().ok()).unwrap_or(500);
    println!("stations signal | could join joined relayed | check-in  round  closing (min) | lines to NCS, first turn enough | lines everywhere before, after closing | overlaps");
    for relay in [true, false] {
        println!("relay by members: {relay}");
        for snr in [5.0, 0.0, -5.0, -8.0] {
            for n in [4, 8, 12, 20, 30] {
                let v: Vec<Out> = (0..runs).map(|s| Net::new(Case { n, snr, deaf: 0.15, rounds: 3, dies: f64::MAX, asks: true, wait: 60.0, relay }, s).run()).collect();
                let s = |f: &dyn Fn(&Out) -> f64| v.iter().map(f).sum::<f64>();
                let k = runs as f64;
                println!("{n:3} {snr:5} dB | {:5.1} {:3.0}% {:4.1} | {:4.1} {:4.1} {:4.1} | {:3.0}% {:.2} turns | {:3.0}% {:3.0}% | {}", s(&|o| o.could as f64) / k, 100.0 * s(&|o| o.joined.min(o.could) as f64) / s(&|o| o.could as f64), s(&|o| o.relayed as f64) / k,
                    s(&|o| o.checkin) / k / 60.0, s(&|o| o.round) / k / 60.0, s(&|o| o.closing) / k / 60.0, 100.0 * s(&|o| o.lines as f64) / s(&|o| 3.0 * o.joined as f64), s(&|o| o.turns as f64) / s(&|o| 3.0 * o.joined as f64),
                    100.0 * s(&|o| o.before as f64) / s(&|o| o.wanted as f64), 100.0 * s(&|o| o.after as f64) / s(&|o| o.wanted as f64), s(&|o| o.overlaps as f64));
            }
        }
    }
    println!("\nNCS lost after 20 min: rule, stations, signal | wrong takeovers an hour with NCS there | takeover after min (half, 90%), never within 30 min | stations that hear the new NCS");
    for (asks, wait) in [(false, 180.0), (true, 180.0), (true, 60.0)] {
        for n in [6, 12, 20] {
            for snr in [0.0, -5.0, -8.0] {
                let c = Case { n, snr, deaf: 0.15, rounds: 0, dies: f64::MAX, asks, wait, relay: true };
                // BNCS hears NCS well when it is named
                let pick = |c: &Case| (0..).map(|s| Net::new(c.clone(), s)).filter(|w| w.good_backup()).take(runs as usize).collect::<Vec<_>>();
                let there: Vec<Out> = pick(&c).into_iter().map(|w| w.watch(60.0)).collect();
                let (wrong, asked) = there.iter().fold((0, 0), |a, o| (a.0 + o.false_takeover, a.1 + o.asked));
                let v: Vec<Out> = (0..).map(|s| (s, Net::new(Case { dies: 1200.0 + (s * 37 % 300) as f64, ..c.clone() }, s))).filter(|w| w.1.good_backup()).take(runs as usize).map(|w| w.1.watch(55.0)).collect();
                let mut t: Vec<f64> = v.iter().filter_map(|o| o.takeover).collect();
                t.sort_by(f64::total_cmp);
                let (a, b) = v.iter().fold((0, 0), |x, o| (x.0 + o.kept.0, x.1 + o.kept.1));
                println!("{} {n:3} {snr:5} dB | wrong {:.2}, asked {:.2} | {:4.1} {:4.1}, {} | {:.0}%", if asks { "asks first" } else { "plain     " }.to_owned() + &format!(" {wait:3} s"), wrong as f64 / runs as f64, asked as f64 / runs as f64, t[t.len() / 2] / 60.0, t[t.len() * 9 / 10] / 60.0, runs as usize - t.len(), 100.0 * a as f64 / b.max(1) as f64);
            }
        }
    }
}
