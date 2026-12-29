use openqtc_core::node::*;
use openqtc_core::wire::Key;
use openqtc_sim::twin::*;
use openqtc_sim::world::*;

const NO: f64 = -99.0;
fn all(n: usize, snr: f64) -> Vec<Vec<f64>> {
    vec![vec![snr; n]; n]
}
fn set(seed: u64, t: Vec<Vec<f64>>) -> Setup {
    Setup { stations: t.len(), seed, fixed: Some(t), on_off: (0.0, 0.0), qrm_home: 0.0, qrm_channels: 0.2, relay: true, boards: false, weak: 0.0, fm: false }
}
/// Two groups of four on 2 m. Their gateways are the ends of a row of three on HF: the middle one relays.
fn two(seed: u64) -> Twin {
    let hf = vec![vec![NO, 3.0, NO], vec![3.0, NO, 3.0], vec![NO, 3.0, NO]];
    Twin::new(set(seed, hf), vec![set(seed + 50, all(4, 15.0)), set(seed + 90, all(4, 15.0))], &[0, 2])
}
fn seeds(f: impl Fn(u64) + Sync) {
    std::thread::scope(|s| {
        for k in 0..8 {
            let f = &f;
            s.spawn(move || (0..3).for_each(|m| f(1 + k * 3 + m)));
        }
    });
}
/// Until it is there and the author knows.
fn done(t: &mut Twin, k: Key, within: u64) -> (u64, usize) {
    let t0 = t.now();
    while !(t.arrived(&k).is_some() && t.confirmed(&k)) {
        assert!(t.now() < t0 + within, "{k:?}: arrived {:?}, author told {}, still held {}", t.arrived(&k), t.confirmed(&k), t.holds(&k));
        t.step();
    }
    let a = t.arrived(&k).unwrap();
    (a.0 - t0, a.1)
}

#[test]
fn from_one_group_to_the_other_over_hf() {
    seeds(|s| {
        let mut t = two(s);
        t.run(3 * HOUR);
        let now = t.now();
        let k = t.fm[0].st[1].node.send(now, local(1, 2), b"hello over there".to_vec()).unwrap();
        let (ms, hops) = done(&mut t, k, 3 * HOUR);
        assert_eq!(hops, 4, "author, gateway, relay, gateway");
        // and an answer the other way
        let now = t.now();
        let k = t.fm[1].st[2].node.send(now, local(0, 1), b"hello back".to_vec()).unwrap();
        let (back, _) = done(&mut t, k, 3 * HOUR);
        println!("seed {s}: {} s, back {} s", ms / 1000, back / 1000);
        t.run(HOUR);
        assert_eq!((t.doubles(), t.held()), (0, 0));
    });
}

#[test]
fn a_gateways_own_operator_writes_both_ways() {
    seeds(|s| {
        let mut t = two(s);
        t.run(3 * HOUR);
        let now = t.now();
        // typed on one side only, whichever radio it needs
        let v = [local(0, 3), call(1), call(2), local(1, 1)].map(|to| t.hf.st[0].node.send(now, to, b"from the gateway".to_vec()).unwrap());
        let nums: std::collections::HashSet<u16> = v.iter().map(|k| k.num).collect();
        assert_eq!(nums.len(), 4);
        for k in v {
            done(&mut t, k, 4 * HOUR);
        }
        // to the gateway, from both sides
        let now = t.now();
        let a = t.fm[0].st[2].node.send(now, call(0), b"local".to_vec()).unwrap();
        let b = t.fm[1].st[2].node.send(now, call(0), b"far".to_vec()).unwrap();
        done(&mut t, a, HOUR);
        done(&mut t, b, 4 * HOUR);
        t.run(HOUR);
        assert_eq!((t.doubles(), t.held()), (0, 0));
    });
}

#[test]
fn local_messages_stay_off_hf() {
    seeds(|s| {
        let mut t = two(s);
        t.run(3 * HOUR);
        t.hf.sent = Some(vec![]);
        let now = t.now();
        let k = t.fm[0].st[1].node.send(now, local(0, 2), b"see you at eight".to_vec()).unwrap();
        let (ms, hops) = done(&mut t, k, 10 * MIN);
        assert!(hops == 1 && ms < MIN, "{ms} ms, {hops} hops");
        // to one that is off the air: not asked for on HF either
        t.fm[0].st[3].up = false;
        let now = t.now();
        t.fm[0].st[1].node.send(now, local(0, 3), b"are you there?".to_vec()).unwrap();
        t.run(5 * HOUR);
        let v = t.hf.sent.take().unwrap();
        assert!(v.iter().all(|x| matches!(x.3, openqtc_core::wire::Frame::Beacon { .. })), "{:?}", v.iter().find(|x| !matches!(x.3, openqtc_core::wire::Frame::Beacon { .. })));
        assert_eq!(t.gates[0].joint.crossed, [0, 0]);
    });
}

#[test]
fn a_gateway_restarts_on_the_way() {
    seeds(|s| {
        let mut t = two(s);
        t.run(3 * HOUR);
        let now = t.now();
        let k = t.fm[0].st[1].node.send(now, local(1, 2), b"through a restart".to_vec()).unwrap();
        // at another moment with each seed
        t.run(20 * SEC + s * 17 * SEC);
        t.restart(0, s);
        t.restart(1, s + 40);
        done(&mut t, k, 12 * HOUR);
        t.run(2 * HOUR);
        assert_eq!(t.doubles(), 0);
    });
}

/// Power cuts all the time, at any moment, with messages in every direction: only the one file is left each time.
#[test]
fn many_restarts_lose_and_double_nothing() {
    seeds(|s| {
        let mut t = two(s);
        t.run(3 * HOUR);
        let mut r = openqtc_core::rng::Rng::new(s);
        let mut v = vec![];
        for n in 0..6 {
            let now = t.now();
            v.push(t.fm[0].st[1].node.send(now, local(1, 2), format!("out {n}").into_bytes()).unwrap());
            v.push(t.fm[1].st[3].node.send(now, call(0), format!("to the gateway {n}").into_bytes()).unwrap());
            v.push(t.hf.st[0].node.send(now, local(0, 2), format!("gateway to its group {n}").into_bytes()).unwrap());
            v.push(t.hf.st[2].node.send(now, local(0, 3), format!("gateway to the other group {n}").into_bytes()).unwrap());
            for _ in 0..3 {
                t.run(SEC + r.below(5 * MIN));
                t.restart((r.below(2)) as usize, r.next());
            }
        }
        for k in &v {
            done(&mut t, *k, 24 * HOUR);
        }
        t.run(3 * HOUR);
        assert_eq!((t.doubles(), t.held(), v.iter().collect::<std::collections::HashSet<_>>().len()), (0, 0, v.len()));
    });
}

#[test]
fn a_blocked_station_does_not_get_onto_hf() {
    seeds(|s| {
        let mut t = two(s);
        t.run(3 * HOUR);
        for n in [&mut t.fm[0].st[0].node, &mut t.hf.st[0].node] {
            n.block(&[local(0, 1)]);
        }
        let now = t.now();
        let no = t.fm[0].st[1].node.send(now, local(1, 2), b"not from here".to_vec()).unwrap();
        let near = t.fm[0].st[1].node.send(now, local(0, 2), b"straight to a neighbour".to_vec()).unwrap();
        let to_us = t.fm[0].st[1].node.send(now, call(0), b"to the operator".to_vec()).unwrap();
        let other = t.fm[0].st[2].node.send(now, local(1, 2), b"from someone else".to_vec()).unwrap();
        for k in [near, to_us, other] {
            done(&mut t, k, 4 * HOUR);
        }
        t.run(12 * HOUR);
        assert!(t.arrived(&no).is_none() && t.fm[0].st[1].node.holds(&no), "it went out, or its author lost it");
        // everybody else's radio may still carry it: here nobody has HF
        assert!(!t.hf.st.iter().any(|x| x.node.holds(&no)));
    });
}
