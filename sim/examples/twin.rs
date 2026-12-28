//! What gateways save on HF: 16 stations on HF, four of them with a 2 m group of 5 more. The same messages when everybody has
//! an HF radio instead. `cargo run --release --example twin [runs]`, or `twin log SEED` for one message, step by step.
use openqtc_core::node::*;
use openqtc_core::rng::Rng;
use openqtc_sim::trial::quantile;
use openqtc_sim::twin::*;
use openqtc_sim::world::*;

const HF: usize = 16;
const GROUPS: usize = 4;
const EACH: usize = 5;
const DAYS: u64 = 2;

fn set(stations: usize, seed: u64, fixed: Option<Vec<Vec<f64>>>, fm: bool) -> Setup {
    Setup { stations, seed, fixed, on_off: (0.0, 0.0), qrm_home: if fm { 0.5 } else { 3.0 }, qrm_channels: 0.25, relay: true, boards: false, weak: 0.0, fm }
}
#[derive(Default)]
struct Out {
    sent: [usize; 2],
    there: [usize; 2],
    min: [Vec<f64>; 2],
    busy: f64,
    worst: f64,
    crossed: u64,
    doubles: usize,
}
/// Person 0..HF is on HF; then the groups. Local or far, from whom, to whom, when.
fn mail(seed: u64) -> Vec<(u64, usize, usize, usize)> {
    let mut r = Rng::new(seed ^ 0x77);
    let (mut v, mut t) = (vec![], 4 * HOUR);
    let n = HF + GROUPS * EACH;
    while t < 4 * HOUR + DAYS * 24 * HOUR {
        t += (r.exp(24.0 / 150.0) * HOUR as f64) as u64;
        let from = r.below(n as u64) as usize;
        let group = |p: usize| if p >= HF { Some((p - HF) / EACH) } else { None };
        // people on 2 m write to their group two times out of three
        let to = match group(from) {
            Some(g) if r.f() < 0.67 => HF + g * EACH + r.below(EACH as u64) as usize,
            _ => r.below(n as u64) as usize,
        };
        if to != from {
            v.push((t, from, to, 20 + r.below(130) as usize));
        }
    }
    v
}
fn run(seed: u64, gates: bool) -> Out {
    let who = |p: usize| if p < HF { call(p) } else if gates { local((p - HF) / EACH, 1 + (p - HF) % EACH) } else { call(p) };
    let groups = if gates { GROUPS } else { 0 };
    let fm = (0..groups).map(|g| set(EACH + 1, seed * 10 + g as u64, Some(vec![vec![14.0; EACH + 1]; EACH + 1]), true)).collect();
    let mut t = Twin::new(set(if gates { HF } else { HF + GROUPS * EACH }, seed, None, false), fm, &(0..groups).collect::<Vec<_>>());
    let (list, mut keys, mut o) = (mail(seed), vec![], Out::default());
    let mut i = 0;
    let end = 4 * HOUR + DAYS * 24 * HOUR;
    while t.now() < end + 24 * HOUR {
        t.step();
        let now = t.now();
        while i < list.len() && list[i].0 <= now {
            let (_, from, to, n) = list[i];
            let st = if from >= HF && gates { &mut t.fm[(from - HF) / EACH].st[1 + (from - HF) % EACH] } else { &mut t.hf.st[from] };
            keys.push((st.node.send(now, who(to), vec![b'x'; n]).unwrap(), usize::from(!(from >= HF && to >= HF && (from - HF) / EACH == (to - HF) / EACH)), now));
            i += 1;
        }
        if now == end {
            o.busy = t.hf.stats.busy_ms as f64 / now as f64;
            o.worst = t.hf.aired.iter().map(|a| *a as f64 / MIN as f64 / (now as f64 / HOUR as f64)).fold(0.0, f64::max);
        }
    }
    for (k, far, at) in keys {
        o.sent[far] += 1;
        if let Some((when, _)) = t.arrived(&k) {
            o.there[far] += 1;
            o.min[far].push((when - at) as f64 / MIN as f64);
        }
    }
    o.crossed = t.gates.iter().map(|g| g.joint.crossed[0] + g.joint.crossed[1]).sum();
    o.doubles = t.doubles();
    o
}
fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    if a.first().is_some_and(|a| a == "log") {
        let seed = a[1].parse().unwrap();
        let fixed = vec![vec![-99.0, 3.0, -99.0], vec![3.0, -99.0, 3.0], vec![-99.0, 3.0, -99.0]];
        let s = |seed, f| Setup { qrm_home: 0.0, qrm_channels: 0.2, ..set(if f { 4 } else { 3 }, seed, Some(if f { vec![vec![15.0; 4]; 4] } else { fixed.clone() }), f) };
        let mut t = Twin::new(s(seed, false), vec![s(seed + 50, true), s(seed + 90, true)], &[0, 2]);
        t.run(3 * HOUR);
        t.hf.sent = Some(vec![]);
        t.fm.iter_mut().for_each(|w| w.sent = Some(vec![]));
        let t0 = t.now();
        let k = t.fm[0].st[1].node.send(t0, local(1, 2), b"hello over there".to_vec()).unwrap();
        while t.arrived(&k).is_none() {
            t.step();
        }
        let mut v = vec![];
        for (n, w) in [("HF", &t.hf), ("2m A", &t.fm[0]), ("2m B", &t.fm[1])] {
            v.extend(w.sent.as_ref().unwrap().iter().map(|x| (x.0, n, x.1, format!("{:.170}", format!("{:?}", x.3)))));
        }
        v.sort();
        v.iter().filter(|x| !x.3.starts_with("Beacon")).for_each(|x| println!("{:6} s {:4} station {}: {}", (x.0 - t0) / 1000, x.1, x.2, x.3));
        return;
    }
    let runs: u64 = a.first().map_or(8, |a| a.parse().unwrap());
    for gates in [true, false] {
        let v: Vec<Out> = std::thread::scope(|s| (1..=runs).map(|i| s.spawn(move || run(i, gates))).collect::<Vec<_>>().into_iter().map(|h| h.join().unwrap()).collect());
        println!("{}", if gates { "2 m groups with a gateway each" } else { "everybody on HF" });
        for (far, name) in ["within a group", "all others"].iter().enumerate() {
            let mut m: Vec<f64> = v.iter().flat_map(|o| o.min[far].clone()).collect();
            let (s, t) = (v.iter().map(|o| o.sent[far]).sum::<usize>(), v.iter().map(|o| o.there[far]).sum::<usize>());
            println!("  {name}: {s} messages, {:.1}% arrived, half within {:.1} min, 90% within {:.0} min", 100.0 * t as f64 / s as f64, quantile(&mut m, 0.5), quantile(&mut m, 0.9));
        }
        let avg = |f: &dyn Fn(&Out) -> f64| v.iter().map(f).sum::<f64>() / v.len() as f64;
        println!("  HF home frequency in use {:.1}%; the busiest station sends {:.1} min an hour; {:.0} crossed; shown twice {}", 100.0 * avg(&|o| o.busy), avg(&|o| o.worst), avg(&|o| o.crossed as f64), v.iter().map(|o| o.doubles).sum::<usize>());
    }
}
