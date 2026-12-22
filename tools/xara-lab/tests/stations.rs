//! Complete stations on real xara modems. Several seeds of each at once; every one also checks that nobody ever
//! transmitted while its dial moved.
use openqtc_core::node::*;
use openqtc_modem::Modem;
use xara_lab::*;

fn seeds(n: u64, f: impl Fn(u64) + Sync) {
    let bad: Vec<String> = std::thread::scope(|s| {
        let h: Vec<_> = (1..=n).map(|k| (k, s.spawn({ let f = &f; move || f(k) }))).collect();
        h.into_iter().filter_map(|(k, h)| h.join().err().map(|e| format!("seed {k}: {}", e.downcast_ref::<String>().cloned().or(e.downcast_ref::<&str>().map(|s| s.to_string())).unwrap_or_default()))).collect()
    });
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}
fn home(w: &Lab) -> bool {
    w.st.iter().all(|s| s.node.at_home())
}
fn clean(w: &Lab) {
    assert!(w.faults.is_empty(), "{:?}", w.faults);
    assert_eq!(w.doubles, 0, "shown twice");
}

#[test]
fn two_stations_short_and_long() {
    seeds(4, |s| {
        let mut w = Lab::new(&row(2, 2.0 + 2.0 * s as f64), true, s, |_| {});
        w.run(11 * MIN);
        let a = w.send(0, 1, b"Hello from the lab".to_vec());
        assert!(w.until(10 * MIN, |w| w.confirmed.contains(&a)), "short");
        assert_eq!(w.links(), 0, "short message left the home frequency");
        let b = w.send(1, 0, vec![b'x'; 1500]);
        assert!(w.until(30 * MIN, |w| w.confirmed.contains(&b)), "long");
        assert!(w.links() >= 1);
        assert!(w.until(MIN, home), "not home again");
        clean(&w);
    });
}

#[test]
fn relay_between_two_that_cannot_hear_each_other() {
    seeds(4, |s| {
        let mut w = Lab::new(&row(3, 7.0), true, 10 + s, |_| {});
        w.run(16 * MIN);
        let a = w.send(0, 2, b"Through the middle station".to_vec());
        let b = w.send(2, 0, vec![b'y'; 700]);
        assert!(w.until(90 * MIN, |w| w.confirmed.contains(&a) && w.confirmed.contains(&b)), "{:?} {:?}", w.arrived, w.confirmed);
        assert_eq!((w.arrived[&a].1, w.arrived[&b].1), (2, 2));
        clean(&w);
    });
}

#[test]
fn bulletins_cross_four_stations() {
    seeds(3, |s| {
        let mut w = Lab::new(&row(4, 8.0), true, 20 + s, |_| {});
        w.run(16 * MIN);
        let now = w.now();
        let k = [w.st[0].node.post(now, vec![b'a'; 400]), w.st[3].node.post(now, vec![b'b'; 500])];
        assert!(w.until(120 * MIN, |w| k.iter().all(|k| w.st.iter().all(|s| s.node.has_bulletin(k)))), "{:?}", w.boards);
        assert!(w.boards.values().all(|v| v.len() == 3), "taken twice");
        clean(&w);
    });
}

#[test]
fn taken_channels_are_avoided() {
    seeds(3, |s| {
        let mut w = Lab::new(&row(2, 10.0), true, 30 + s, |_| {});
        w.jam = (0..8).filter(|c| c % 2 == 0).collect();
        w.run(11 * MIN);
        let b = w.send(0, 1, vec![b'z'; 900]);
        assert!(w.until(60 * MIN, |w| w.confirmed.contains(&b)));
        let used: Vec<_> = w.sent.iter().filter(|s| w.jam.contains(&s.3)).collect();
        assert!(used.is_empty(), "transmitted on a taken channel: {used:?}");
        clean(&w);
    });
}

#[test]
fn partner_vanishes_in_the_middle() {
    seeds(3, |s| {
        let mut w = Lab::new(&row(2, 10.0), true, 40 + s, |_| {});
        w.run(11 * MIN);
        let b = w.send(0, 1, vec![b'z'; 3000]);
        assert!(w.until(30 * MIN, |w| w.links() == 1));
        w.run(30 * SEC);
        w.cut(1);
        assert!(w.until(12 * MIN, home), "never came home");
        assert!(w.st[0].node.holds(&b), "message lost");
        clean(&w);
    });
}

#[test]
fn a_strangers_call_is_not_answered_and_does_no_harm() {
    seeds(2, |s| {
        let mut w = Lab::new(&row(2, 12.0), false, 50 + s, |_| {});
        w.run(11 * MIN);
        // station 0's modem used by some other program
        w.st[0].modem.connect(&call(0).to_string(), &call(1).to_string());
        let before = w.sent.len();
        w.run(MIN / 2);
        assert!(w.sent[before..].iter().any(|s| s.2 == 0) && !w.sent[before..].iter().any(|s| s.2 == 1), "answered: {:?}", &w.sent[before..]);
        w.run(150 * SEC);
        assert!(!w.modem_lines(1).iter().any(|l| l.starts_with("CONNECTED")));
        let a = w.send(1, 0, b"still here".to_vec());
        assert!(w.until(15 * MIN, |w| w.confirmed.contains(&a)));
        clean(&w);
    });
}

#[test]
fn one_call_brings_a_bulletin_to_everyone() {
    seeds(3, |s| {
        let all = (0..5).map(|i| (0..5).map(|j| if i == j { NO } else { 10.0 }).collect()).collect::<Vec<_>>();
        let mut w = Lab::new(&all, true, 60 + s, |_| {});
        w.run(25 * MIN);
        let now = w.now();
        let k = w.st[2].node.post(now, vec![b'n'; 600]);
        assert!(w.until(90 * MIN, |w| w.st.iter().all(|s| s.node.has_bulletin(&k))), "{:?}", w.boards);
        assert!(w.until(5 * MIN, home), "not home again");
        let call = w.sent.iter().filter(|s| s.3 >= 0).count();
        // four connections would be the alternative
        assert!(w.links() <= 2, "{} connections, {call} transmissions away from home", w.links());
        clean(&w);
    });
}

/// The receive-only program on a real modem's port, next to a working station: it shows what that station hears, both our
/// own frames and APRS, and the modem never gets a byte from it.
#[test]
fn the_listener_hears_what_the_modem_hears() {
    use openqtc::listen::{Listener, run};
    use std::io::{Read, Write};
    use std::sync::{Arc, Mutex, atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst}};
    let mut w = Lab::new(&row(2, 9.0), true, 77, |c| c.grid = openqtc_core::place::grid_code("EM12"));
    // everything between listener and modem goes through here and is counted
    let (tap, modem) = (std::net::TcpListener::bind("127.0.0.1:0").unwrap(), w.kiss[1]);
    let addr = tap.local_addr().unwrap().to_string();
    let sent = Arc::new(AtomicUsize::new(0));
    let count = sent.clone();
    std::thread::spawn(move || {
        let mut a = tap.accept().unwrap().0;
        let mut b = std::net::TcpStream::connect(modem).unwrap();
        let (mut a2, mut b2) = (a.try_clone().unwrap(), b.try_clone().unwrap());
        std::thread::spawn(move || std::io::copy(&mut b2, &mut a2));
        let mut x = [0; 100];
        while let Ok(n @ 1..) = a.read(&mut x) {
            count.fetch_add(n, SeqCst);
            b.write_all(&x[..n]).unwrap();
        }
    });
    let l = Arc::new(Mutex::new(Listener::new(Some(call(1)), 0)));
    let stop = Arc::new(AtomicBool::new(false));
    let t = std::thread::spawn({ let (l, stop) = (l.clone(), stop.clone()); move || run(&l, &addr, &stop) });
    while !l.lock().unwrap().ok {
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    w.run(12 * MIN);
    let k = w.send(0, 1, b"Hello listener".to_vec());
    assert!(w.until(10 * MIN, |w| w.confirmed.contains(&k)));
    // another program sends APRS through station 0's modem
    let mut f = vec![0xC0, 0];
    for (i, c) in ["APRS  ", "N0AA  "].iter().enumerate() {
        f.extend(c.bytes().map(|b| b << 1));
        f.push(0x60 | i as u8);
    }
    f.extend(b"\x03\xf0!3245.00N/09650.00W-on 40 m\xc0");
    std::net::TcpStream::connect(w.kiss[0]).unwrap().write_all(&f).unwrap();
    let seen = |l: &Listener| l.view(0).stations.iter().any(|s| s.note.contains("on 40 m"));
    assert!(w.until(5 * MIN, |_| seen(&l.lock().unwrap())), "APRS not shown");
    stop.store(true, SeqCst);
    t.join().unwrap();
    let v = l.lock().unwrap().view(0);
    assert!(v.messages.iter().any(|m| m.text == "Hello listener" && m.mine), "message not shown");
    assert!(v.stations.iter().any(|s| s.call == "N0AA" && s.grid.as_deref() == Some("EM12")), "{:?}", v.log.iter().map(|e| &e.text).collect::<Vec<_>>());
    assert_eq!(sent.load(SeqCst), 0, "the listener sent something");
    clean(&w);
}
