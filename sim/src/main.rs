use openqtc_sim::trial::*;

fn line(name: &str, v: &[Res]) {
    let sum = |f: &dyn Fn(&Res) -> usize| v.iter().map(f).sum::<usize>();
    let avg = |f: &dyn Fn(&Res) -> f64| v.iter().map(f).sum::<f64>() / v.len() as f64;
    let all = |f: &dyn Fn(&Res) -> Vec<f64>| v.iter().flat_map(f).collect::<Vec<f64>>();
    let (mut d, mut p, mut h) = (all(&|r| r.delays.clone()), all(&|r| r.ideal_delays.clone()), all(&|r| r.post_hours.clone()));
    let (sent, pos) = (sum(&|r| r.sent), sum(&|r| r.possible));
    let reach = all(&|r| r.post_reach.clone());
    println!("{name}: {} runs, {:.1} stations in two-way range on average", v.len(), avg(&|r| r.neighbours));
    println!("  messages {sent}, possible {:.1}% (direct only {:.1}%), arrived {:.1}% of possible", 100.0 * pos as f64 / sent as f64, 100.0 * sum(&|r| r.direct_possible) as f64 / sent as f64, 100.0 * sum(&|r| r.arrived) as f64 / pos as f64);
    println!("  minutes to arrive: half {:.0}, 90% {:.0}   (perfect network: {:.0}, {:.0})", quantile(&mut d, 0.5), quantile(&mut d, 0.9), quantile(&mut p, 0.5), quantile(&mut p, 0.9));
    let hops: Vec<usize> = (1..=5).map(|n| v.iter().flat_map(|r| &r.hops).filter(|h| **h == n).count()).collect();
    println!("  by hops 1-5: {hops:?}; author told {}; told 'expired' though it arrived {}; vanished {}; doubles {}", sum(&|r| r.told), sum(&|r| r.wrong_expired), sum(&|r| r.vanished), sum(&|r| r.doubles));
    println!("  home channel in use {:.1}% (worst hour {:.0}%), a station transmits {:.2}%", 100.0 * avg(&|r| r.busy), 100.0 * v.iter().map(|r| r.busy_worst).fold(0.0, f64::max), 100.0 * avg(&|r| r.tx_share));
    if !reach.is_empty() {
        println!("  bulletins {}, reached {:.1}% of the other stations, half within {:.1} h, 90% {:.1} h, doubles {}", reach.len(), 100.0 * reach.iter().sum::<f64>() / reach.len() as f64, quantile(&mut h, 0.5), quantile(&mut h, 0.9), sum(&|r| r.post_doubles));
    }
    let names = ["beacon", "invite", "accept", "decline", "data", "ack", "query", "route", "call", "(post)", "direct", "part", "got", "brief", "brief part"];
    let k: Vec<String> = (0..15).map(|i| format!("{} {:.1}/{:.1}%", names[i], avg(&|r| r.stats.kinds[i].0 as f64 / r.hours), 100.0 * avg(&|r| r.stats.kinds[i].1 as f64 / r.hours / 3.6e6))).collect();
    println!("  an hour / share of time: {}", k.join(", "));
    println!("  frames lost to collisions {:.1}%; connections {}, broken {}, moved nothing {}\n", 100.0 * sum(&|r| r.stats.collided as usize) as f64 / sum(&|r| (r.stats.collided + r.stats.heard) as usize) as f64, sum(&|r| r.stats.visits as usize), sum(&|r| r.stats.visit_fail as usize), sum(&|r| r.stats.visit_useless as usize));
}

fn four(c: &mut Case, snr: f64) {
    (c.set.stations, c.set.fixed, c.mail, c.posts, c.set.on_off) = (4, Some(vec![vec![snr; 4]; 4]), 24.0, 1.0, (0.0, 0.0));
}

fn main() {
    let runs: u64 = std::env::args().nth(1).and_then(|a| a.parse().ok()).unwrap_or(20);
    let only = std::env::args().nth(2).unwrap_or_default();
    let cases = |f: &dyn Fn(&mut Case)| (1..=runs).map(|s| { let mut c = base(s); f(&mut c); c }).collect::<Vec<_>>();
    let list: Vec<(&str, Vec<Case>)> = vec![
        ("base: 20 stations, 60 messages and 6 bulletins a day", cases(&|_| {})),
        ("norelay: the same without relaying", cases(&|c| c.set.relay = false)),
        ("poor: every path 10 dB worse", cases(&|c| c.set.weak = 10.0)),
        ("poornorelay: every path 10 dB worse, no relaying", cases(&|c| (c.set.weak, c.set.relay) = (10.0, false))),
        ("awful: every path 16 dB worse", cases(&|c| c.set.weak = 16.0)),
        ("awfulnorelay: every path 16 dB worse, no relaying", cases(&|c| (c.set.weak, c.set.relay) = (16.0, false))),
        ("noboards: the same without bulletins", cases(&|c| (c.set.boards, c.posts) = (false, 0.0))),
        ("always: stations never go off the air", cases(&|c| c.set.on_off = (0.0, 0.0))),
        ("heavy: 240 messages and 12 bulletins a day", cases(&|c| (c.mail, c.posts) = (240.0, 12.0))),
        ("pair9: 4 stations, all hearing each other at -9 dB", cases(&|c| four(c, -9.0))),
        ("pair11: 4 stations, all hearing each other at -11 dB", cases(&|c| four(c, -11.0))),
        ("pair12: 4 stations, all hearing each other at -12 dB", cases(&|c| four(c, -12.0))),
        ("few: 6 stations, 18 messages a day", cases(&|c| (c.set.stations, c.mail, c.posts) = (6, 18.0, 2.0))),
        ("many: 40 stations, 120 messages, 12 bulletins a day", cases(&|c| (c.set.stations, c.mail, c.posts) = (40, 120.0, 12.0))),
    ];
    for (name, c) in list {
        if name.split(':').next() == Some(&only) || only.is_empty() {
            // OPENQTC_BEACON=15: minutes between beacons instead of the hour
            let b: Option<u64> = std::env::var("OPENQTC_BEACON").ok().map(|x| x.parse().expect("OPENQTC_BEACON: minutes"));
            // OPENQTC_STAY=4: every fourth station stays on the home frequency; messages of up to 150 characters
            let stay: usize = std::env::var("OPENQTC_STAY").ok().map_or(0, |x| x.parse().expect("OPENQTC_STAY: every how many"));
            let c = c.into_iter().map(|mut c| { c.short = std::env::var("OPENQTC_SHORT").is_ok() || stay > 0; c }).collect();
            line(name, &many(c, |cfg| {
                if let Some(n) = std::env::var("OPENQTC_ASKS").ok() {
                    // OPENQTC_ASKS=31: ask three times for a change of channel, answer once
                    let n: u8 = n.parse().expect("OPENQTC_ASKS: two digits");
                    (cfg.asks, cfg.agrees) = (n / 10, n % 10);
                }
                if let Some(b) = b {
                    cfg.beacon = b * 60_000;
                }
                cfg.stays = stay > 0 && (0..40).position(|i| openqtc_sim::world::call(i) == cfg.call).is_some_and(|i| i % stay == 0);
            }));
        }
    }
}
