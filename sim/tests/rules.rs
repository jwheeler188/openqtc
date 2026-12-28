//! Stations with nobody at the controls keep to 97.221, whatever the traffic.
use openqtc_core::{node::*, wire::Frame};
use openqtc_sim::world::*;

/// Six stations that all hear each other; 3, 4 and 5 are unattended. Only channels 0-2 are in an automatic segment.
fn run(seed: u64, home_auto: bool, outside: bool) -> World {
    let t = (0..6).map(|i| (0..6).map(|j| if i == j { -99.0 } else { 6.0 }).collect()).collect();
    let mut w = World::new(
        Setup { stations: 6, seed, fixed: Some(t), on_off: (0.0, 0.0), qrm_home: 1.0, qrm_channels: 0.2, relay: true, boards: true, weak: 0.0, fm: false },
        |c| {
            c.home_auto = home_auto;
            c.outside = outside;
            c.channel_auto = (0..8).map(|i| i < 3).collect();
            c.unattended = [3, 4, 5].map(call).contains(&c.call);
        },
    );
    w.sent = Some(vec![]);
    w.run(HOUR);
    for i in 0..12 {
        let (a, b) = (i % 6, (i * 5 + 2) % 6);
        if a != b {
            w.st[a].node.send(w.now, call(b), vec![b'x'; 40 + 170 * i]).unwrap();
        }
        w.st[i % 6].node.post(w.now, vec![b'b'; 200 + 40 * i]);
        w.run(HOUR);
    }
    w.run(12 * HOUR);
    assert!(w.met.len() > 3, "too quiet to mean anything");
    for (a, b, c) in &w.met {
        // the caller transmits unasked; the one called answers
        assert!(*a < 3 || *c < 3, "unattended {a} called {b} on channel {c}");
    }
    for (t, i, ch, f) in w.sent.as_ref().unwrap() {
        if *i < 3 {
            continue;
        }
        match ch {
            Some(c) => assert!(*c < 3, "{i} broadcast on channel {c}"),
            None if home_auto => {}
            None if !outside => panic!("{t}: {i} sent {f:?} outside the segments"),
            None => {
                let answered = matches!(f, Frame::Ack { .. } | Frame::Accept { .. } | Frame::Decline { .. } | Frame::Route { .. });
                assert!(answered && f.to().is_some_and(|c| [0, 1, 2].map(call).contains(&c)), "{t}: {i} sent {f:?}");
            }
        }
    }
    w
}

#[test]
fn outside_a_segment_they_only_answer_operators() {
    for seed in 1..=12 {
        run(seed, false, true);
    }
}

/// As shipped: the owner has not set `outside`.
#[test]
fn outside_a_segment_they_are_silent_unless_told() {
    for seed in 1..=12 {
        let w = run(seed, false, false);
        assert!(w.met.iter().all(|(a, b, _)| *a < 3 && *b < 3), "seed {seed}: an unattended station met someone");
    }
}
#[test]
fn the_default_is_the_careful_one() {
    let c = Config::new(call(0));
    assert!(!c.outside);
}

#[test]
fn inside_a_segment_everything_still_arrives() {
    for seed in 1..=12 {
        let w = run(seed, true, false);
        assert_eq!(w.arrived.len(), w.confirmed.len());
        assert!(w.st.iter().all(|s| s.node.held() == 0), "seed {seed}: messages stuck");
        for i in 0..12u16 {
            let k = openqtc_core::wire::Key { origin: call(usize::from(i % 6)), bulletin: true, num: i / 6 + 1 };
            assert!(w.st.iter().all(|s| s.node.has_bulletin(&k)), "seed {seed}: {k:?}");
        }
    }
}
