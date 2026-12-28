//! The same six stations and the same messages, on real modems and in the fast simulator.
//! compare [seeds] [hours of traffic]
use openqtc_core::{node::*, rng::Rng, wire::Key};
use openqtc_sim::world::{self, Setup, World};
use std::collections::HashMap;
use xara_lab::*;

const N: usize = 6;
/// A chain with some shortcuts, weaker the longer they are; a little different each way.
fn paths(seed: u64) -> Vec<Vec<f64>> {
    let mut r = Rng::new(seed);
    let mut t = vec![vec![NO; N]; N];
    for i in 0..N {
        for j in i + 1..N {
            let s = match j - i {
                1 => 9.0,
                2 => -1.0,
                _ => NO,
            };
            if s > NO {
                let s = s + 3.0 * r.normal();
                (t[i][j], t[j][i]) = (s + r.normal(), s + r.normal());
            }
        }
    }
    t
}
/// (minute, from, to, bytes); to = N means a bulletin
fn plan(seed: u64, minutes: u64) -> Vec<(u64, usize, usize, usize)> {
    let mut r = Rng::new(seed + 99);
    let (mut v, mut t) = (vec![], 40.0);
    loop {
        t += r.exp(5.0);
        if t as u64 >= 40 + minutes {
            return v;
        }
        let from = r.below(N as u64) as usize;
        let to = if r.f() < 0.12 { N } else { (from + 1 + r.below(N as u64 - 1) as usize) % N };
        let size = if to == N { 400 } else if r.f() < 0.8 { 20 + r.below(100) as usize } else { 300 + r.below(700) as usize };
        v.push((t as u64, from, to, size));
    }
}
#[derive(Default)]
struct Out {
    delays: Vec<f64>,
    hops: Vec<usize>,
    missing: usize,
    told: usize,
    posts: (usize, usize),
    busy: f64,
    links: usize,
    faults: Vec<String>,
    doubles: usize,
}
fn score(sent: &HashMap<Key, u64>, arrived: &HashMap<Key, (u64, usize)>, o: &mut Out) {
    for (k, t) in sent {
        match arrived.get(k) {
            Some((a, h)) => {
                o.delays.push((a - t) as f64 / MIN as f64);
                o.hops.push(*h);
            }
            None => o.missing += 1,
        }
    }
}
fn real(seed: u64, minutes: u64) -> Out {
    let mut w = Lab::new(&paths(seed), true, seed, |c| c.beacon = 10 * MIN);
    let (mut sent, mut posts) = (HashMap::new(), vec![]);
    for (t, from, to, size) in plan(seed, minutes) {
        let left = (t * MIN).saturating_sub(w.now());
        w.run(left);
        if to == N {
            let now = w.now();
            posts.push(w.st[from].node.post(now, vec![b'b'; size]));
        } else {
            sent.insert(w.send(from, to, vec![b'x'; size]), w.now());
        }
    }
    let mut o = Out { busy: w.home_share(), ..Default::default() };
    w.run(60 * MIN);
    score(&sent, &w.arrived, &mut o);
    o.told = w.confirmed.len();
    o.posts = (posts.iter().map(|k| w.boards.get(k).map_or(0, |v| v.len())).sum(), posts.len() * (N - 1));
    (o.links, o.faults, o.doubles) = (w.links(), w.faults.clone(), w.doubles);
    o
}
fn quick(seed: u64, minutes: u64) -> Out {
    let set = Setup { stations: N, seed, fixed: Some(paths(seed)), on_off: (0.0, 0.0), qrm_home: 0.0, qrm_channels: 0.0, relay: true, boards: true, weak: 0.0, fm: false };
    let mut w = World::new(set, |c| c.beacon = 10 * MIN);
    let (mut sent, mut posts) = (HashMap::new(), vec![]);
    for (t, from, to, size) in plan(seed, minutes) {
        let left = (t * MIN).saturating_sub(w.now);
        w.run(left);
        let now = w.now;
        if to == N {
            posts.push(w.st[from].node.post(now, vec![b'b'; size]));
        } else {
            sent.insert(w.st[from].node.send(now, world::call(to), vec![b'x'; size]).unwrap(), now);
        }
    }
    let mut o = Out { busy: w.stats.tx_home as f64 / w.now as f64, ..Default::default() };
    w.run(60 * MIN);
    score(&sent, &w.arrived, &mut o);
    o.told = w.confirmed.len();
    o.posts = (posts.iter().map(|k| w.boards.get(k).map_or(0, |v| v.len())).sum(), posts.len() * (N - 1));
    (o.links, o.doubles) = (w.stats.visits as usize, w.doubles);
    o
}
fn show(name: &str, v: &[Out]) {
    let mut d: Vec<f64> = v.iter().flat_map(|o| o.delays.clone()).collect();
    d.sort_by(f64::total_cmp);
    let q = |p: f64| d.get(((d.len().max(1) - 1) as f64 * p) as usize).copied().unwrap_or(f64::NAN);
    let hops: Vec<usize> = (1..=5).map(|n| v.iter().flat_map(|o| &o.hops).filter(|h| **h == n).count()).collect();
    let sum = |f: fn(&Out) -> usize| v.iter().map(f).sum::<usize>();
    println!("{name}: arrived {}, not yet {}, author told {}, doubles {}", d.len(), sum(|o| o.missing), sum(|o| o.told), sum(|o| o.doubles));
    println!("   minutes: half {:.1}, 90% {:.1}, all {:.1}; hops {hops:?}; bulletins {}/{}", q(0.5), q(0.9), q(1.0), sum(|o| o.posts.0), sum(|o| o.posts.1));
    println!("   home frequency transmitted on {:.1}% of the time; connections {}; faults {:?}", 100.0 * v.iter().map(|o| o.busy).sum::<f64>() / v.len() as f64, sum(|o| o.links), v.iter().flat_map(|o| &o.faults).collect::<Vec<_>>());
}
fn main() {
    let a: Vec<u64> = std::env::args().skip(1).map(|a| a.parse().unwrap()).collect();
    let (seeds, minutes) = (a.first().copied().unwrap_or(8), 60 * a.get(1).copied().unwrap_or(2));
    let go = |f: fn(u64, u64) -> Out| -> Vec<Out> { std::thread::scope(|s| (1..=seeds).map(|k| s.spawn(move || f(k, minutes))).collect::<Vec<_>>().into_iter().map(|h| h.join().unwrap()).collect()) };
    let t = std::time::Instant::now();
    show("real modems", &go(real));
    println!("   ({:.0} s)", t.elapsed().as_secs_f64());
    show("simulator", &go(quick));
}
