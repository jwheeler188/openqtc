//! The complete station program, settings file to disk, on real xara modems, with a radio that is tuned over the network.
//! Everything but the sound card, the transceiver and the web page.
use openqtc_core::{call::Call, node::*};
use std::sync::atomic::Ordering::SeqCst;
use xara_lab::{net::Net, *};

const HOME: i32 = 10_143_000;

fn pair() -> Vec<Vec<f64>> {
    row(2, 9.0)
}
fn c(i: usize) -> Call {
    call(i)
}

#[test]
fn whole_stations_exchange_messages() {
    for seed in 1..=2 {
        let mut n = Net::new(&row(3, 8.0), seed, |_, t| t);
        // off: 15 minutes with messages waiting and not a sound, and the dials aren't touched
        n.p(0).send(c(1), "short one").unwrap();
        n.until(15 * MIN, |_| false);
        assert!(n.w.sent.is_empty() && n.s.iter().all(|s| s.rig.changes.lock().unwrap().is_empty()));
        n.on();
        let long = "long ".repeat(250);
        n.p(2).send(c(0), &long).unwrap();
        n.p(1).post("Hello all\nfrom the middle").unwrap();
        let ok = n.until(90 * MIN, |n| n.state(0, "short one") == "arrived" && n.has(0, &long) && n.state(2, &long) == "arrived" && [0, 2].iter().all(|i| n.s[*i].p.as_ref().unwrap().desk.bulletins.len() == 1));
        assert!(ok && n.has(1, "short one"), "seed {seed}: {} {} {}", n.state(0, "short one"), n.has(0, &long), n.state(2, &long));
        assert!(n.w.sent.iter().any(|s| s.3 != HOME), "never used a channel");
        assert!(n.until(3 * MIN, |n| (0..3).all(|i| n.dial(i) == HOME)));
        n.clean();
    }
}

/// Starts a long transfer and returns once it is running.
fn transfer(seed: u64) -> (Net, String) {
    let mut n = Net::new(&pair(), seed, |_, t| t);
    n.on();
    let long = "0123456789".repeat(300);
    n.p(0).send(c(1), &long).unwrap();
    assert!(n.until(60 * MIN, |n| n.linked()), "never connected");
    n.until(15 * SEC, |_| false);
    assert!(n.linked());
    (n, long)
}

#[test]
fn switched_off_in_the_middle_of_a_transfer() {
    for (seed, who) in [(11, 0), (12, 1)] {
        let (mut n, long) = transfer(seed);
        let t = n.w.now();
        n.p(who).switch(false).unwrap();
        n.until(20 * MIN, |_| false);
        let after = n.last(who).saturating_sub(t);
        println!("station {who}: silent {after} ms after the switch");
        assert!(after < 8000, "still sending after {after} ms");
        assert_eq!(n.dial(who), HOME);
        assert_eq!(n.dial(1 - who), HOME, "the other one is stuck on the channel");
        n.p(who).switch(true).unwrap();
        assert!(n.until(120 * MIN, |n| n.has(1, &long) && n.state(0, &long) == "arrived"), "lost: {}", n.state(0, &long));
        n.clean();
    }
}

#[test]
fn the_program_dies_in_the_middle_of_a_transfer() {
    let (mut n, long) = transfer(21);
    let t = n.w.now();
    n.s[1].p = None;
    n.until(10 * MIN, |_| false);
    let after = n.last(1).saturating_sub(t);
    println!("silent {after} ms after the program died");
    assert!(after < 8000, "the modem went on for {after} ms");
    // calls to it aren't answered either, as the other station tries again
    n.start(1, 22);
    n.until(10 * MIN, |_| false);
    assert!(n.last(1) <= t + 8000, "sent after a restart without being switched on");
    n.p(1).switch(true).unwrap();
    assert!(n.until(120 * MIN, |n| n.has(1, &long) && n.state(0, &long) == "arrived"));
    n.clean();
}

#[test]
fn the_operator_grabs_the_dial_in_the_middle_of_a_transfer() {
    let (mut n, long) = transfer(31);
    let t = n.w.now();
    // on a real radio one waits for a pause; here it is any moment
    n.s[1].rig.dial.store(14_250_000, SeqCst);
    n.until(20 * MIN, |_| false);
    let after = n.last(1).saturating_sub(t);
    println!("silent {after} ms after the dial moved");
    assert!(after < 12000, "{after} ms");
    assert_eq!(n.dial(1), 14_250_000, "tuned away from the operator");
    assert!(n.p(1).view().tx.unwrap().why.unwrap().contains("14250.00"));
    n.p(1).switch(true).unwrap();
    assert!(n.until(120 * MIN, |n| n.has(1, &long) && n.state(0, &long) == "arrived"));
}

#[test]
fn a_radio_that_refuses_or_goes_silent_never_transmits_in_the_wrong_place() {
    let mut n = Net::new(&pair(), 41, |_, t| t);
    n.s[1].rig.stuck.store(true, SeqCst);
    assert!(n.p(1).switch(true).is_err());
    n.s[1].rig.stuck.store(false, SeqCst);
    n.on();
    n.until(12 * MIN, |_| false);
    // it stops obeying before a channel change
    n.s[1].rig.stuck.store(true, SeqCst);
    let long = "x".repeat(1200);
    n.p(0).send(c(1), &long).unwrap();
    n.until(15 * MIN, |_| false);
    assert!(n.w.sent.iter().filter(|s| s.2 == 1).all(|s| s.3 == HOME));
    n.s[1].rig.stuck.store(false, SeqCst);
    assert!(n.until(120 * MIN, |n| n.has(1, &long)), "not delivered after the radio recovered");
    n.clean();
}

/// `tune = no`: a radio that only gets keyed, weak signals both ways, an ordinary station and one behind it.
#[test]
fn a_radio_that_stays_exchanges_messages_in_parts() {
    std::thread::scope(|s| {
        for (seed, snr) in [(61, -5.0), (62, -8.0), (63, -9.0)] {
            s.spawn(move || {
                let edit = |i, t: String| if i == 0 { t.replace("tune     = yes", "tune = no").replace("bands    = 30m 20m 40m 80m", "bands = 30m") } else { t };
                let mut n = Net::new(&row(2, snr), seed, edit);
                n.s[0].rig.dial.store(HOME, SeqCst);
                n.s[0].rig.stays.store(true, SeqCst);
                n.on();
                n.until(20 * MIN, |_| false);
                let (a, b) = ("a".repeat(45), "b".repeat(150));
                n.p(0).send(c(1), &a).unwrap();
                n.p(1).send(c(0), &b).unwrap();
                assert!(n.p(0).post("Hello\nall").is_err() && n.p(0).send(c(1), &"a".repeat(151)).is_err());
                assert!(n.p(1).send(c(0), &"a".repeat(151)).unwrap_err().contains("can't change"));
                let t = n.w.now();
                let ok = n.until(120 * MIN, |n| n.has(1, &a) && n.has(0, &b) && n.state(0, &a) == "arrived" && n.state(1, &b) == "arrived");
                let air: u64 = n.w.sent.iter().filter(|s| s.0 >= t).map(|s| (s.1 - s.0) / 1000).sum();
                println!("{snr} dB: {ok} after {} s, {air} s on the air, {} transmissions", (n.w.now() - t) / 1000, n.w.sent.iter().filter(|s| s.0 >= t).count());
                for e in &n.s[0].p.as_ref().unwrap().desk.log {
                    if snr == -8.0 { println!("   {} {}", e.way, e.text); }
                }
                assert!(ok, "{} {}", n.state(0, &a), n.state(1, &b));
                assert!(n.w.sent.iter().all(|s| s.3 == HOME), "left the home frequency");
                n.clean();
            });
        }
    });
}
