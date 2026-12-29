//! docs/TWO-RADIOS.md, step 3: two groups on FM, whose gateways reach each other over HF through a relay. Every modem is a
//! real one; radios and air are simulated.
use openqtc_core::node::*;
use xara_lab::{twin::*, *};

fn seeds(n: u64, f: impl Fn(u64) + Sync) {
    let bad: Vec<String> = std::thread::scope(|s| {
        let h: Vec<_> = (1..=n).map(|k| (k, s.spawn({ let f = &f; move || f(k) }))).collect();
        h.into_iter().filter_map(|(k, h)| h.join().err().map(|e| format!("seed {k}: {}", e.downcast_ref::<String>().cloned().or(e.downcast_ref::<&str>().map(|s| s.to_string())).unwrap_or_default()))).collect()
    });
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}
/// N0GA and N2GB have both radios.
fn two(stays: bool, seed: u64) -> Twin {
    let mut t = Twin::new(&["N0GA", "N1RR", "N2GB"], &row(3, 8.0), &[&["N0GA", "N0AA", "N0AB"], &["N2GB", "N2BA", "N2BB"]], stays, seed);
    t.run(16 * MIN);
    t
}
fn wait(t: &mut Twin, k: &openqtc_core::wire::Key, ms: u64) -> u64 {
    let t0 = t.now();
    assert!(t.until(ms, |t| t.done(k)), "{k:?}: arrived {:?}, author told {}, held by {:?}", t.arrived.get(k), t.confirmed.contains(k), t.holders(k));
    (t.now() - t0) / 1000
}

/// 2 m only -> gateway -> HF relay -> gateway -> 2 m only, the receipt back, and an answer.
#[test]
fn from_one_group_to_the_other() {
    seeds(4, |s| {
        let mut t = two(s % 2 == 0, 100 + s);
        let k = t.send("N0AA", "N2BB", b"hello over there");
        let a = wait(&mut t, &k, 3 * HOUR);
        assert_eq!(t.arrived[&k].1, 4, "author, gateway, relay, gateway");
        let k = t.send("N2BB", "N0AA", b"hello back");
        let b = wait(&mut t, &k, 3 * HOUR);
        println!("seed {s}: there and receipt {a} s, answer {b} s");
        t.clean();
    });
}

/// One gateway's program dies while it has the message, another moment with each seed, and starts from its file.
#[test]
fn a_gateway_dies_on_the_way() {
    seeds(6, |s| {
        let mut t = two(s % 2 == 0, 200 + s);
        let k = t.send("N0AA", "N2BB", b"through a power cut");
        let gate = ["N0GA", "N2GB"][s as usize % 2];
        assert!(t.until(2 * HOUR, |t| t.holders(&k).iter().any(|h| h.starts_with(gate)) || t.done(&k)), "never at {gate}");
        t.run((s - 1) * 4 * SEC);
        let i = t.at(gate);
        let held = t.holders(&k);
        t.kill(i, 5 * SEC + s * 10 * SEC);
        let a = wait(&mut t, &k, 12 * HOUR);
        println!("seed {s}: {gate} died, held by {held:?}; done after {a} s");
        t.run(30 * MIN);
        t.clean();
    });
}

/// Everything at once: long and short messages in all directions, both radios of a gateway busy, and both programs dying now
/// and then. Nothing is lost or shown twice.
#[test]
fn a_busy_evening_with_power_cuts() {
    seeds(4, |s| {
        let mut t = two(s % 2 == 0, 300 + s);
        let mut r = openqtc_core::rng::Rng::new(s);
        let mut v = vec![];
        for n in 0..3 {
            v.push(t.send("N0AA", "N2BA", format!("out {n}").as_bytes()));
            v.push(t.send("N2BB", "N0GA", format!("to the gateway {n}").as_bytes()));
            v.push(t.send("N0GA", "N0AB", format!("to my group {n}").as_bytes()));
            v.push(t.send("N2GB", "N0AB", format!("to the other group {n}").as_bytes()));
            v.push(t.send("N0AB", "N0AA", format!("next door {n}").as_bytes()));
            v.push(t.send("N1RR", "N2BB", format!("{n} {}", "a longer one ".repeat(10)).as_bytes()));
            t.run(MIN + r.below(10 * MIN));
            let i = t.at(["N0GA", "N2GB"][r.below(2) as usize]);
            t.kill(i, r.below(2 * MIN));
        }
        for k in &v {
            wait(&mut t, k, 24 * HOUR);
        }
        t.run(20 * MIN);
        println!("seed {s}: all {} there after {} min; both radios of a station on the air at once for {} s", v.len(), t.now() / MIN, t.both / 1000);
        assert_eq!(v.iter().collect::<std::collections::HashSet<_>>().len(), v.len(), "a number given out twice");
        t.clean();
    });
}

/// Neighbours' messages don't get onto HF, and each radio has a bulletin board of its own.
#[test]
fn what_is_local_stays_local() {
    seeds(2, |s| {
        let mut t = two(false, 400 + s);
        let k = t.send("N0AA", "N0AB", b"see you at eight");
        let a = wait(&mut t, &k, 10 * MIN);
        assert_eq!(t.crossed("N0GA"), [0, 0]);
        let (now, i, j) = (t.now(), t.at("N0GA"), t.at("N1RR"));
        let near = [t.sites[i].fm.as_mut().unwrap().node.post(now, b"Local\nbreakfast on Saturday".to_vec()), t.sites[i].fm.as_mut().unwrap().node.post(now, b"Local\nand lunch".to_vec())];
        let far = [t.sites[i].hf.as_mut().unwrap().node.post(now, b"Far\n40 m is open".to_vec()), t.sites[j].hf.as_mut().unwrap().node.post(now, b"Far\nfrom the relay".to_vec())];
        let fm = |t: &Twin, c: &str, k: &openqtc_core::wire::Key| t.sites[t.at(c)].fm.as_ref().unwrap().node.has_bulletin(k);
        let hf = |t: &Twin, c: &str, k: &openqtc_core::wire::Key| t.sites[t.at(c)].hf.as_ref().unwrap().node.bulletins().iter().any(|m| m.key() == *k && m.body.starts_with(b"Far"));
        let all = |t: &Twin| near.iter().all(|k| fm(t, "N0AA", k) && fm(t, "N0AB", k)) && far.iter().all(|k| ["N0GA", "N1RR", "N2GB"].iter().all(|c| hf(t, c, k)));
        assert!(t.until(3 * HOUR, all), "{:?}", t.boards);
        t.run(HOUR);
        for x in &t.sites {
            assert!(x.fm.iter().all(|r| r.node.bulletins().iter().all(|m| m.body.starts_with(b"Local"))), "{}: an HF bulletin on FM", x.call);
            assert!(x.hf.iter().all(|r| r.node.bulletins().iter().all(|m| m.body.starts_with(b"Far"))), "{}: an FM bulletin on HF", x.call);
        }
        println!("seed {s}: next door {a} s; bulletins everywhere they belong");
        t.clean();
    });
}
