use openqtc_core::node::*;
use openqtc_core::wire::Frame;
use openqtc_sim::world::*;

const DAY: u64 = 24 * HOUR;
const NO: f64 = -99.0;
fn world(t: Vec<Vec<f64>>, seed: u64, relay: bool, boards: bool) -> World {
    let n = t.len();
    World::new(Setup { stations: n, seed, fixed: Some(t), on_off: (0.0, 0.0), qrm_home: 0.0, qrm_channels: 0.2, relay, boards, weak: 0.0, fm: false }, |_| {})
}
/// Stations in a row, each hearing only the next.
fn row(n: usize, snr: f64) -> Vec<Vec<f64>> {
    (0..n).map(|i| (0..n).map(|j| if i.abs_diff(j) == 1 { snr } else { NO }).collect()).collect()
}
fn seeds(f: impl Fn(u64) + Sync) {
    std::thread::scope(|s| {
        for k in 0..8 {
            let f = &f;
            s.spawn(move || (0..3).for_each(|m| f(1 + k * 3 + m)));
        }
    });
}
fn deliver(w: &mut World, from: usize, to: usize, bytes: usize, within: u64) -> (u64, usize) {
    let k = w.st[from].node.send(w.now, call(to), vec![b'x'; bytes]).unwrap();
    let t0 = w.now;
    while !w.arrived.contains_key(&k) {
        assert!(w.now < t0 + within, "seed: {bytes} bytes {from}->{to} not there after {} min", within / MIN);
        w.step();
    }
    let a = w.arrived[&k];
    while !w.confirmed.contains(&k) {
        assert!(w.now < t0 + 2 * within, "{bytes} bytes {from}->{to}: author never told");
        w.step();
    }
    w.run(30 * MIN);
    assert_eq!(w.doubles, 0);
    assert!(w.st.iter().all(|s| s.node.held() == 0), "copies left behind");
    (a.0 - t0, a.1)
}

#[test]
fn two_stations_short_and_long() {
    seeds(|s| {
        let mut w = world(row(2, 5.0), s, true, false);
        w.run(40 * MIN);
        let (t, _) = deliver(&mut w, 0, 1, 60, HOUR);
        assert!(t < 5 * MIN, "short took {} s", t / SEC);
        assert_eq!(w.stats.visits, 0, "short message left the home frequency");
        let (t, _) = deliver(&mut w, 1, 0, 2500, HOUR);
        assert!(t < 20 * MIN, "long took {} s", t / SEC);
        assert!(w.stats.visits >= 1);
        assert!(w.st.iter().all(|s| s.node.at_home()));
    });
}

#[test]
fn relay_between_two_that_cannot_hear_each_other() {
    seeds(|s| {
        let mut w = world(row(3, 5.0), s, true, false);
        w.run(HOUR);
        for n in [40, 1500] {
            let (_, hops) = deliver(&mut w, 0, 2, n, 3 * HOUR);
            assert_eq!(hops, 2);
        }
    });
}

#[test]
fn four_hops_found_by_asking() {
    seeds(|s| {
        let mut w = world(row(5, 5.0), s, true, false);
        w.run(HOUR);
        let (_, hops) = deliver(&mut w, 0, 4, 40, 8 * HOUR);
        assert_eq!(hops, 4);
    });
}

#[test]
fn without_relay_it_expires_and_the_author_is_told() {
    let mut w = world(row(3, 5.0), 4, false, false);
    w.run(HOUR);
    let k = w.st[0].node.send(w.now, call(2), b"hello".to_vec()).unwrap();
    w.run(13 * 24 * HOUR);
    assert!(!w.arrived.contains_key(&k) && !w.expired.contains(&k));
    w.run(26 * HOUR);
    assert!(w.expired.contains(&k) && w.st[0].node.held() == 0);
}

#[test]
fn one_way_path_is_not_used() {
    // 2 hears 0 well but 0 never hears 2; 0-1-2 works both ways
    seeds(|s| {
        let mut t = row(3, 5.0);
        t[0][2] = 10.0;
        let mut w = world(t, s, true, false);
        w.run(2 * HOUR);
        let (_, hops) = deliver(&mut w, 0, 2, 40, 6 * HOUR);
        // a direct broadcast does arrive, but its receipt can't: either path is fine, the author must know
        assert!(hops <= 2);
        let (_, hops) = deliver(&mut w, 2, 0, 40, 6 * HOUR);
        assert_eq!(hops, 2);
    });
}

#[test]
fn a_bulletin_taken_back_stays_gone_and_costs_nothing_more() {
    seeds(|s| {
        let mut w = world(row(3, 6.0), s, true, true);
        w.run(HOUR);
        let k = w.st[0].node.post(w.now, vec![b'b'; 400]);
        assert!(!w.st[1].node.withdraw(&k));
        assert!(w.st[0].node.withdraw(&k) && !w.st[0].node.withdraw(&k));
        let k2 = w.st[0].node.post(w.now, vec![b'c'; 90]);
        w.run(12 * HOUR);
        for i in 0..3 {
            let b = w.st[i].node.bulletins();
            assert!(b.iter().any(|m| m.key() == k && m.body.is_empty()), "station {i} never caught up");
            assert!(b.iter().any(|m| m.key() == k2 && m.body.len() == 90));
        }
        // all the same: nobody connects any more
        let n = w.stats.visits;
        w.run(12 * HOUR);
        assert_eq!(w.stats.visits, n);
    });
}

#[test]
fn removing_a_bulletin_everyone_has_costs_no_airtime() {
    seeds(|s| {
        let mut w = world(row(3, 6.0), s, true, true);
        w.run(HOUR);
        let k = w.st[0].node.post(w.now, vec![b'b'; 300]);
        w.run(6 * HOUR);
        assert!((0..3).all(|i| w.st[i].node.bulletins().iter().any(|m| m.key() == k && m.body.len() == 300)), "seed {s}");
        let (n, sent) = (w.stats.visits, w.stats.tx_home);
        assert!(w.st[0].node.withdraw(&k));
        w.run(6 * HOUR);
        // beacons go on as before, nobody connects for it, and who has the text keeps it
        assert_eq!(w.stats.visits, n, "seed {s}");
        assert!(w.stats.tx_home > sent);
        assert!((1..3).all(|i| w.st[i].node.bulletins().iter().any(|m| m.key() == k && m.body.len() == 300)));
    });
}

#[test]
fn a_bulletin_reaches_everyone_once() {
    seeds(|s| {
        let mut w = world(row(5, 5.0), s, true, true);
        w.run(HOUR);
        let a = w.st[0].node.post(w.now, vec![b'b'; 400]);
        let b = w.st[3].node.post(w.now, vec![b'c'; 700]);
        w.run(20 * HOUR);
        for k in [a, b] {
            assert!(w.st.iter().all(|s| s.node.has_bulletin(&k)), "seed {s}: {k:?} reached {:?}", w.boards.get(&k));
        }
        assert_eq!(w.board_doubles, 0);
        // all lists equal: no more connections
        let v = w.stats.visits;
        w.run(6 * HOUR);
        assert_eq!(w.stats.visits, v, "seed {s}: still exchanging");
    });
}

#[test]
fn several_messages_go_in_one_connection() {
    seeds(|s| {
        let mut w = world(row(2, 8.0), s, true, true);
        w.run(HOUR);
        let k: Vec<_> = (0..4).map(|i| w.st[0].node.send(w.now, call(1), vec![b'x'; 300 + 50 * i]).unwrap()).collect();
        w.run(HOUR);
        assert!(k.iter().all(|k| w.arrived.contains_key(k) && w.confirmed.contains(k)), "seed {s}");
        assert_eq!((w.stats.visits, w.stats.visit_useless), (1, 0), "seed {s}");
    });
}

#[test]
fn waiting_mail_goes_as_soon_as_the_other_is_heard_both_ways() {
    seeds(|s| {
        let mut w = world(row(2, 20.0), s, false, false);
        // nobody hears the question who can reach the other
        w.set.fixed = Some(vec![vec![NO; 2]; 2]);
        let k = w.st[0].node.send(w.now, call(1), b"hello".to_vec()).unwrap();
        w.run(90 * SEC);
        w.set.fixed = Some(row(2, 20.0));
        while !w.st[0].node.stations(w.now).iter().any(|n| n.two_way) {
            w.run(SEC);
            assert!(w.now < 3 * HOUR);
        }
        w.run(90 * SEC);
        assert!(w.arrived.contains_key(&k), "seed {s}");
    });
}

#[test]
fn a_question_nobody_heard_is_soon_asked_again() {
    seeds(|s| {
        let set = Setup { stations: 2, seed: s, fixed: Some(vec![vec![NO; 2]; 2]), on_off: (0.0, 0.0), qrm_home: 0.0, qrm_channels: 0.2, relay: false, boards: false, weak: 0.0, fm: false };
        // no beacon comes to the rescue
        let mut w = World::new(set, |c| c.beacon = 100 * HOUR);
        let k = w.st[0].node.send(w.now, call(1), b"hello".to_vec()).unwrap();
        w.run(90 * SEC);
        w.set.fixed = Some(row(2, 20.0));
        w.run(12 * MIN);
        assert!(w.arrived.contains_key(&k), "seed {s}");
    });
}

#[test]
fn a_station_only_a_neighbour_hears_is_known_with_its_route() {
    seeds(|s| {
        let set = Setup { stations: 3, seed: s, fixed: Some(row(3, 5.0)), on_off: (0.0, 0.0), qrm_home: 0.0, qrm_channels: 0.2, relay: true, boards: false, weak: 0.0, fm: false };
        let mut w = World::new(set, |c| c.grid = 1234);
        // with a beacon an hour, the introduction takes some hours
        w.run(9 * HOUR);
        // no message was sent: name and place come from a beacon of the one in the middle
        let f = w.st[0].node.far(w.now);
        assert_eq!(f.iter().map(|f| (f.call, f.via, f.grid)).collect::<Vec<_>>(), [(Some(call(2)), call(1), 1234)], "seed {s}");
        assert!(f[0].snr.is_some() && w.st[1].node.far(w.now).is_empty(), "seed {s}");
        // heard for a while, then no more: the place it gave stays
        let mut t = row(3, 5.0);
        (t[0][2], t[2][0]) = (5.0, 5.0);
        w.set.fixed = Some(t);
        w.run(3 * HOUR);
        assert!(w.st[0].node.far(w.now).is_empty(), "seed {s}");
        w.set.fixed = Some(row(3, 5.0));
        // a lost neighbour is remembered for three hours
        w.run(6 * HOUR);
        let f = w.st[0].node.far(w.now);
        assert_eq!((f.len(), f[0].call, f[0].via, f[0].grid), (1, Some(call(2)), call(1), 1234), "seed {s}");
    });
}

#[test]
fn after_a_restart_in_a_transfer_mail_soon_moves_again() {
    seeds(|s| {
        // the sender, or the receiver
        for who in [0, 1] {
            let mut w = world(row(2, 15.0), s, false, false);
            w.run(40 * MIN);
            let k = w.st[0].node.send(w.now, call(1), vec![b'x'; 2500]).unwrap();
            while !w.linked() {
                w.step();
            }
            w.run(5 * SEC);
            assert!(w.linked() && !w.arrived.contains_key(&k), "seed {s}");
            w.restart(who);
            // the other one notices after a minute; a lost signal may cost one more round, two lost ones (about 1 in 200)
            // a few minutes more
            w.run(30 * MIN);
            assert!(w.arrived.contains_key(&k), "seed {s}: station {who} restarted");
            let took = w.arrived[&k].0 + 30 * MIN - w.now;
            FAST.fetch_add(u32::from(took < 5 * MIN), std::sync::atomic::Ordering::SeqCst);
            LATE.fetch_add(u32::from(took > 12 * MIN), std::sync::atomic::Ordering::SeqCst);
        }
    });
    let n = FAST.load(std::sync::atomic::Ordering::SeqCst);
    assert!(n >= 40, "only {n} of 48 within five minutes");
    let late = LATE.load(std::sync::atomic::Ordering::SeqCst);
    assert!(late <= 1, "{late} of 48 later than 12 minutes");
}
static FAST: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
static LATE: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// The addressee is off the air for ten days: the message waits, without asking for it all day long, and arrives.
#[test]
fn it_waits_ten_days_and_arrives() {
    seeds(|s| {
        let mut w = world(row(3, 5.0), s, true, false);
        w.run(HOUR);
        w.st[2].up = false;
        let k = w.st[0].node.send(w.now, call(2), b"hello".to_vec()).unwrap();
        w.sent = Some(vec![]);
        w.run(10 * 24 * HOUR);
        let sent = w.sent.take().unwrap();
        let queries = sent.iter().filter(|x| matches!(x.3, Frame::Query { .. })).count();
        assert!(!w.arrived.contains_key(&k) && queries < 80, "{queries} questions in ten days");
        w.st[2].up = true;
        // a beacon or two of each, and the next try
        w.run(26 * HOUR);
        assert!(w.arrived.contains_key(&k) && w.confirmed.contains(&k), "seed {s}");
        w.run(2 * HOUR);
        assert_eq!((w.doubles, w.st.iter().map(|x| x.node.held()).sum::<usize>()), (0, 0));
    });
}

/// Two relays hold copies when the addressee comes back. It gets the message from one; the other hears that and drops its own.
#[test]
fn the_second_relay_drops_its_copy() {
    let (two, second) = (std::sync::atomic::AtomicUsize::new(0), std::sync::atomic::AtomicUsize::new(0));
    seeds(|s| {
        // 0 and 3 don't hear each other
        let mut t = vec![vec![5.0; 4]; 4];
        (t[0][3], t[3][0]) = (NO, NO);
        let mut w = world(t, s, true, false);
        // a new copy after an hour, while the way to 3 is still remembered
        w.st[0].node.cfg.resend = HOUR;
        w.run(HOUR);
        w.st[3].up = false;
        let k = w.st[0].node.send(w.now, call(3), b"hello".to_vec()).unwrap();
        // the first relay is gone when the next copy goes out
        w.run(20 * MIN);
        let first = if w.st[1].node.holds(&k) { 1 } else { 2 };
        w.st[first].up = false;
        w.run(100 * MIN);
        w.st[first].up = true;
        w.run(DAY);
        let holding = [1, 2].iter().filter(|i| w.st[**i].node.holds(&k)).count();
        w.st[3].up = true;
        w.sent = Some(vec![]);
        w.run(26 * HOUR);
        assert!(w.confirmed.contains(&k) && w.doubles == 0, "seed {s}");
        assert!(w.st.iter().all(|x| !x.node.holds(&k)));
        let by: std::collections::HashSet<usize> = w.sent.take().unwrap().iter().filter(|x| matches!(&x.3, Frame::Data { to, msg, .. } if *to == call(3) && msg.key() == k)).map(|x| x.1).collect();
        if holding == 2 {
            two.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            second.fetch_add(by.len() - 1, std::sync::atomic::Ordering::Relaxed);
        }
    });
    let (two, second) = (two.into_inner(), second.into_inner());
    println!("both held a copy in {two} of 24 runs, both sent it to the addressee in {second}");
    assert!(two >= 5 && second * 4 <= two, "{second} of {two}");
}

/// A radio that stays on one frequency: messages go in parts, both ways, and nobody asks it to change to a channel.
#[test]
fn a_station_that_stays_gets_messages_in_parts() {
    use openqtc_core::wire::Frame;
    let (mut there, mut back, mut parts, mut air) = (0, 0, 0, vec![]);
    for seed in 1..=12 {
        let set = Setup { stations: 3, seed, fixed: Some(vec![vec![NO, -7.0, NO], vec![-7.0, NO, -5.0], vec![NO, -5.0, NO]]), on_off: (0.0, 0.0), qrm_home: 1.0, qrm_channels: 0.2, relay: true, boards: false, weak: 0.0, fm: false };
        // the first one stays; the third is only reached through the second
        let mut w = World::new(set, |c| c.stays = c.call == call(0));
        w.sent = Some(vec![]);
        while w.now < 4 * HOUR {
            w.step();
        }
        let a = w.st[1].node.send(w.now, call(0), vec![b'x'; 45]).unwrap();
        let b = w.st[0].node.send(w.now, call(1), vec![b'y'; 150]).unwrap();
        let c = w.st[0].node.send(w.now, call(2), vec![b'z'; 60]).unwrap();
        assert!(w.st[0].node.send(w.now, call(2), vec![b'z'; 151]).is_none());
        assert!(w.st[1].node.send(w.now, call(0), vec![b'z'; 151]).is_none());
        let from = w.now;
        while w.now < from + 6 * HOUR {
            w.step();
        }
        there += [a, c].iter().filter(|k| w.arrived.contains_key(k)).count();
        back += usize::from(w.arrived.contains_key(&b));
        let sent = w.sent.as_ref().unwrap();
        // calls of the other two among themselves are fine
        for (_, from, ch, f) in sent {
            assert!(*from != 0 || ch.is_none());
            assert!(!matches!(f, Frame::Invite { to, .. } if *to == call(0)) && !matches!(f, Frame::Invite { from, .. } if *from == call(0)), "{f:?}");
        }
        parts += sent.iter().filter(|x| matches!(x.3, Frame::Part { .. })).count();
        air.push(sent.iter().filter(|x| x.0 >= from && x.1 == 0).map(|x| openqtc_core::wire::broadcast(x.3.encode().len()).unwrap().2 / 1000).sum::<u64>());
    }
    println!("{there} of 24, {back} of 12, {parts} parts, airtime of the first {air:?}");
    assert!(there == 24 && back == 12);
}

/// What is asked for again is only what got lost, and an answer that gets lost is given again.
#[test]
fn only_lost_parts_go_again() {
    use openqtc_core::{node::{Config, Node, Note}, wire::Frame};
    let (a, b) = (call(1), call(2));
    let mut c = Config::new(a);
    c.stays = true;
    let (mut x, mut y) = (Node::new(c, 1, 0), Node::new(Config::new(b), 2, 0));
    let hello = |from| Frame::Beacon { from, grid: 0, flags: 2 | 16, seq: 1, boards: 0, heard: vec![], intro: None };
    x.heard(1000, &hello(b).encode(), -8.0);
    y.heard(1000, &hello(a).encode(), -8.0);
    let k = x.send(2000, b, vec![b'q'; 120]).unwrap();
    let (mut n, mut log) = (0, vec![]);
    for t in (2000..400_000).step_by(500) {
        for (me, other, name) in [(true, false, "a"), (false, true, "b")] {
            let _ = other;
            let (s, r) = if me { (&mut x, &mut y) } else { (&mut y, &mut x) };
            s.poll(t);
            if s.wants_air(t) {
                let Some(f) = s.take_frame(t) else { continue };
                s.frame_sent(t);
                let f = Frame::decode(&f).unwrap();
                n += 1;
                let lost = matches!(f, Frame::Part { part: 1, .. }) && !log.iter().any(|l: &String| l.starts_with("a part 1")) || matches!(f, Frame::Ack { .. }) && !log.iter().any(|l| l.starts_with("b ack"));
                match &f {
                    Frame::Part { part, ask, .. } => log.push(format!("{name} part {part}{}", if *ask { " ?" } else { "" })),
                    Frame::Got { have, .. } => log.push(format!("{name} got {have:b}")),
                    Frame::Ack { .. } => log.push(format!("{name} ack")),
                    Frame::Beacon { .. } | Frame::Query { .. } => continue,
                    f => panic!("{f:?}"),
                }
                if !lost {
                    r.heard(t, &f.encode(), -8.0);
                }
            }
        }
    }
    println!("{n} {log:?}");
    assert_eq!(log, ["a part 0", "a part 1", "a part 2 ?", "b got 101", "a part 1", "a part 3", "a part 4", "a part 5 ?", "b ack", "a part 1 ?", "b ack"]);
    assert!(y.notes.iter().any(|n| matches!(n, Note::Arrived(m) if m.body.len() == 120)) && y.notes.iter().filter(|n| matches!(n, Note::Arrived(_))).count() == 1);
    assert!(x.notes.contains(&Note::Confirmed(k)));
}

/// Older versions don't know parts: they are never sent any, and their invitation gets an answer they may ignore.
#[test]
fn an_older_station_is_sent_no_parts() {
    use openqtc_core::{node::{Config, Node}, wire::{Frame, STAYS}};
    let (a, b) = (call(1), call(2));
    let mut c = Config::new(a);
    c.stays = true;
    let mut x = Node::new(c, 1, 0);
    x.heard(1000, &Frame::Beacon { from: b, grid: 0, flags: 2, seq: 1, boards: 9, heard: vec![], intro: None }.encode(), -9.0);
    x.send(2000, b, vec![b'q'; 100]).unwrap();
    x.heard(3000, &Frame::Invite { from: b, to: a, id: 3, channels: [0, 1, 2], size: 50 }.encode(), -9.0);
    let mut stays = 0;
    for t in (3000..3_600_000).step_by(1000) {
        assert!(x.poll(t).is_empty());
        if x.wants_air(t) {
            if let Some(f) = x.take_frame(t) {
                x.frame_sent(t);
                match Frame::decode(&f).unwrap() {
                    Frame::Got { tag: STAYS, .. } => stays += 1,
                    Frame::Beacon { flags, .. } => assert_eq!(flags & 24, 24),
                    Frame::Query { .. } => {}
                    f => panic!("{f:?}"),
                }
            }
        }
    }
    assert_eq!(stays, 1);
}

/// Too weak for a connection, but both hear each other: short messages go straight there, longer ones in parts.
#[test]
fn a_weak_path_still_carries_short_messages() {
    use std::sync::Mutex;
    let took = Mutex::new((vec![], vec![]));
    seeds(|s| {
        let mut w = world(row(2, -10.4), s, true, false);
        w.run(6 * HOUR);
        let from = w.now;
        let a = w.st[0].node.send(w.now, call(1), b"Howdy!".to_vec()).unwrap();
        let b = w.st[1].node.send(w.now, call(0), vec![b'y'; 120]).unwrap();
        w.run(DAY);
        for (k, v) in [(a, 0), (b, 1)] {
            let t = w.arrived.get(&k).unwrap_or_else(|| panic!("seed {s}: message {v} never came")).0 - from;
            let mut l = took.lock().unwrap();
            if v == 0 { l.0.push(t / MIN) } else { l.1.push(t / MIN) }
        }
        assert_eq!(w.doubles, 0);
    });
    let (mut a, mut b) = took.into_inner().unwrap();
    a.sort();
    b.sort();
    println!("minutes, short {a:?}\n120 characters {b:?}");
    assert!(a[12] <= 60, "{a:?}");
}

/// What a station sends first for a message to a neighbour heard at `back` that reported to hear us at `there`, `hours` ago.
#[cfg(test)]
fn first_sent(flags: u8, there: i8, back: f64, hours: u64, restart: bool, text: usize) -> Frame {
    use openqtc_core::{node::{Config, Node}, wire::Heard};
    let (me, other) = (call(1), call(2));
    let mut c = Config::new(me);
    c.beacon = 100 * HOUR;
    let mut x = Node::new(c.clone(), 1, 0);
    let heard = vec![Heard { code: me.code(), snr: there, age: 0 }];
    x.heard(1000, &Frame::Beacon { from: other, grid: 0, flags, seq: 1, boards: 0, heard, intro: None }.encode(), back);
    // since then only things that don't say how well it hears us
    let now = 1000 + hours * HOUR;
    // a beacon every 100 hours would keep the report fresh for 300
    x.cfg.beacon = 15 * MIN;
    if hours > 0 {
        x.heard(now, &Frame::Beacon { from: other, grid: 0, flags, seq: 2, boards: 0, heard: vec![], intro: None }.encode(), back);
    }
    if restart {
        let b = x.neighbourhood();
        x = Node::new(x.cfg.clone(), 2, 0);
        assert!(x.remember(now, &b));
    }
    x.send(now, other, vec![b'q'; text]).unwrap();
    (now..now + 10 * MIN)
        .step_by(500)
        .find_map(|t| {
            x.poll(t);
            if !x.wants_air(t) {
                return None;
            }
            let f = Frame::decode(&x.take_frame(t)?).unwrap();
            x.frame_sent(t);
            (!matches!(f, Frame::Beacon { .. })).then_some(f)
        })
        .unwrap()
}

/// The first thing sent is the message, not a question who can reach the other.
#[test]
fn a_weak_neighbour_is_not_asked_for() {
    const NEW: u8 = 2 | 16;
    const OLD: u8 = 2;
    let whole = |f: &Frame| matches!(f, Frame::Data { .. });
    let part = |f: &Frame| matches!(f, Frame::Part { .. });
    let asks = |f: &Frame| matches!(f, Frame::Query { .. });
    // weak both ways: older versions are sent whole ones only
    assert!(whole(&first_sent(NEW, -10, -10.4, 0, false, 6)) && part(&first_sent(NEW, -10, -10.4, 0, false, 100)));
    assert!(whole(&first_sent(OLD, -10, -10.4, 0, false, 6)) && asks(&first_sent(OLD, -10, -10.4, 0, false, 100)));
    // it hears us well, only its receipt is weak; also when it said so hours ago, and after a restart
    for (hours, restart) in [(0, false), (7, false), (7, true)] {
        for flags in [NEW, OLD] {
            for text in [6, 100] {
                let f = first_sent(flags, -2, -11.3, hours, restart, text);
                assert!(whole(&f), "{hours} {restart} {flags} {text}: {f:?}");
            }
        }
    }
    // too weak for the receipt, or it hardly hears us
    assert!(asks(&first_sent(NEW, -2, -14.5, 0, false, 6)) && asks(&first_sent(NEW, -13, -5.0, 0, false, 6)));
}
