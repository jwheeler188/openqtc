use openqtc_core::{call::Call, node::*, wire::{Frame, Kind, Msg, Rec}};
use openqtc_modem::{pair::{Pair, Write as Writer}, runner::Runner, Event, Modem, Rig};
use openqtc::{demo::{self, Demo}, disk::{Log, Store}, http::{self, Reply}, listen::{self, Listener}, view::View};
use std::fs;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::{atomic::*, Arc, Mutex};
use std::time::{Duration, Instant};

fn folder(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("relay-test-{}-{name}", std::process::id()));
    let _ = fs::remove_dir_all(&d);
    fs::create_dir_all(&d).unwrap();
    d
}
fn c(s: &str) -> Call {
    Call::parse(s).unwrap()
}

#[test]
fn state_survives_every_interruption() {
    let d = folder("disk");
    let p = d.join("state");
    let s = Store::new(&p);
    assert_eq!(s.load().unwrap(), None);
    s.save(b"one").unwrap();
    s.save(b"two two").unwrap();
    assert_eq!(s.load().unwrap().unwrap(), b"two two");
    let whole = fs::read(&p).unwrap();
    // cut off or changed at any byte: the one before is still there
    for n in 0..whole.len() {
        fs::write(&p, &whole[..n]).unwrap();
        assert_eq!(s.load().unwrap().unwrap(), b"one");
        let mut x = whole.clone();
        x[n] ^= 4;
        fs::write(&p, &x).unwrap();
        assert_eq!(s.load().unwrap().unwrap(), b"one");
    }
    // saving over a damaged file must not push out the good old one first
    fs::create_dir(p.with_extension("new")).unwrap();
    assert!(s.save(b"three").is_err());
    assert_eq!(s.load().unwrap().unwrap(), b"one");
    fs::remove_dir(p.with_extension("new")).unwrap();
    // the moment between the two renames
    fs::remove_file(&p).unwrap();
    assert_eq!(s.load().unwrap().unwrap(), b"one");
    s.save(b"three").unwrap();
    assert_eq!(s.load().unwrap().unwrap(), b"three");
    // nothing readable: say so, don't start empty
    fs::write(&p, b"junk").unwrap();
    fs::write(p.with_extension("old"), b"junk").unwrap();
    assert!(s.load().is_err());
    fs::remove_dir_all(d).unwrap();
}

#[derive(Default)]
struct Fake {
    sent: Vec<Vec<u8>>,
    ev: Vec<Event>,
}
impl Modem for Fake {
    fn broadcast(&mut self, f: &[u8]) {
        self.sent.push(f.to_vec());
        self.ev.push(Event::Sent);
    }
    fn connect(&mut self, _: &str, _: &str) {}
    fn write(&mut self, _: &[u8]) {}
    fn disconnect(&mut self) {}
    fn abort(&mut self) {}
    fn arm(&mut self, _: bool) {}
    fn answer(&mut self, _: bool) {}
    fn events(&mut self) -> Vec<Event> {
        std::mem::take(&mut self.ev)
    }
}
struct Fixed;
impl Rig for Fixed {
    fn tune(&mut self, _: Option<u8>) {}
}

#[test]
fn no_receipt_before_the_message_is_on_disk() {
    let d = folder("receipt");
    let p = d.join("state");
    let (me, other) = (c("Q1AA"), c("Q2BB"));
    let block = p.with_extension("new");
    fs::create_dir(&block).unwrap(); // the disk can't be written
    let mut r = Runner::new(Node::new(Config::new(me), 1, 0), Fake::default(), Fixed, 1);
    r.save = Some(Store::new(&p).saver());
    let msg = Msg { kind: Kind::Private, attempt: 0, origin: other, num: 9, created: 0, dst: me, path: vec![other.code()], body: b"hi".to_vec() };
    let data = Frame::Data { from: other, to: me, msg }.encode();
    r.modem.ev.push(Event::Heard { frame: data.clone(), snr: 5.0, mended: 0 });
    r.transmit_on(0).unwrap();
    let mut now = 0;
    let run = |r: &mut Runner<Fake, Fixed>, now: &mut u64, ms: u64| for _ in 0..ms / 100 { *now += 100; r.step(*now) };
    run(&mut r, &mut now, 20 * MIN);
    assert!(r.halted && r.modem.sent.is_empty(), "sent {:?}", r.modem.sent);
    // the disk works again; the sender repeats itself
    fs::remove_dir(&block).unwrap();
    r.modem.ev.push(Event::Heard { frame: data.clone(), snr: 5.0, mended: 0 });
    run(&mut r, &mut now, MIN);
    let acks = |r: &Runner<Fake, Fixed>| r.modem.sent.iter().filter(|b| matches!(Frame::decode(b), Some(Frame::Ack { ok: true, .. }))).count();
    assert!(!r.halted && acks(&r) >= 1, "{:?}", r.modem.sent);
    // power cut right after the receipt: the message must not be shown a second time, and the receipt for the author is still held
    let held = r.node.held();
    drop(r);
    let mut n = Store::new(&p).node(Config::new(me), 2, now).unwrap();
    assert_eq!(n.held(), held);
    n.heard(now, &data, 5.0);
    assert!(!n.notes.iter().any(|x| matches!(x, Note::Arrived(_))), "shown twice");
    assert!(Store::new(&p).node(Config::new(other), 2, now).is_err(), "another station's messages taken over");
    fs::remove_dir_all(d).unwrap();
}

type Side = Runner<Fake, Fixed>;
/// Two radios of Q1AA. On FM it hears Q2BB, on HF Q3CC; both hear it.
fn sides(p: &std::path::Path, now: u64, write: Writer) -> (Pair, Side, Side) {
    let me = c("Q1AA");
    let mut fm = Config::new(me);
    fm.fm = true;
    let (j, a, b) = Store::new(p).pair(fm, Config::new(me), false, now + 1, now).unwrap();
    let (mut a, mut b) = (Runner::new(a, Fake::default(), Fixed, 1), Runner::new(b, Fake::default(), Fixed, 2));
    let pair = Pair::new(j, &mut a, &mut b, write);
    for (r, who) in [(&mut a, "Q2BB"), (&mut b, "Q3CC")] {
        r.transmit_on(now).unwrap();
        let heard = vec![openqtc_core::wire::Heard { code: me.code(), snr: 10, age: 0 }];
        r.modem.ev.push(Event::Heard { frame: Frame::Beacon { from: c(who), grid: 1, flags: 3, seq: 1, boards: 0, heard, intro: None }.encode(), snr: 10.0, mended: 0 });
    }
    (pair, a, b)
}
fn go(p: &mut Pair, a: &mut Side, b: &mut Side, now: &mut u64, ms: u64) {
    for _ in 0..ms / 100 {
        *now += 100;
        p.join(*now, a, b);
        a.step(*now);
        p.join(*now, a, b);
        b.step(*now);
    }
}
fn acks(r: &Side) -> usize {
    r.modem.sent.iter().filter(|b| matches!(Frame::decode(b), Some(Frame::Ack { ok: true, .. }))).count()
}

#[test]
fn one_mailbox_for_two_radios() {
    let d = folder("pair");
    let p = d.join("state");
    let files = Arc::new(Mutex::new(vec![]));
    let (store, f) = (Store::new(&p), files.clone());
    let write = move |_: &[&Node], b: &[u8]| { f.lock().unwrap().push(b.to_vec()); store.save(b).is_ok() };
    let mut now = 100 * HOUR;
    let (mut pair, mut a, mut b) = sides(&p, now, Box::new(write));
    go(&mut pair, &mut a, &mut b, &mut now, 10 * SEC);
    // from Q2BB on FM for Q3CC on HF, while the disk can't be written: no receipt, and neither radio sends
    let block = p.with_extension("new");
    fs::create_dir(&block).unwrap();
    let msg = Msg { kind: Kind::Private, attempt: 0, origin: c("Q2BB"), num: 9, created: (now / MIN) as u32, dst: c("Q3CC"), path: vec![c("Q2BB").code()], body: b"hi".to_vec() };
    let k = msg.key();
    let data = Event::Heard { frame: Frame::Data { from: c("Q2BB"), to: c("Q1AA"), msg }.encode(), snr: 10.0, mended: 0 };
    a.modem.ev.push(data.clone());
    go(&mut pair, &mut a, &mut b, &mut now, 200);
    let sent = (a.modem.sent.len(), b.modem.sent.len());
    go(&mut pair, &mut a, &mut b, &mut now, 10 * MIN);
    assert!(a.halted && b.halted && (a.modem.sent.len(), b.modem.sent.len()) == sent && acks(&a) == 0);
    // it works again
    fs::remove_dir(&block).unwrap();
    files.lock().unwrap().clear();
    a.modem.ev.push(data);
    go(&mut pair, &mut a, &mut b, &mut now, MIN);
    assert!(!a.halted && !b.halted && acks(&a) >= 1, "{:?}", a.modem.sent);
    assert!(b.node.holds(&k) && !a.node.holds(&k) && pair.crossed()[0] >= 1);
    // a second one is first saved on the FM side, then on the HF side
    let msg = Msg { kind: Kind::Private, attempt: 0, origin: c("Q2BB"), num: 10, created: (now / MIN) as u32, dst: c("Q3CC"), path: vec![c("Q2BB").code()], body: b"more".to_vec() };
    let k2 = msg.key();
    let before = files.lock().unwrap().len();
    a.modem.ev.push(Event::Heard { frame: Frame::Data { from: c("Q2BB"), to: c("Q1AA"), msg }.encode(), snr: 10.0, mended: 0 });
    go(&mut pair, &mut a, &mut b, &mut now, 300);
    // our own message, written on the HF side, goes over FM; then it is taken back
    let own = b.node.send(now, c("Q2BB"), b"see you".to_vec()).unwrap();
    go(&mut pair, &mut a, &mut b, &mut now, 300);
    assert!(a.node.holds(&own) && !b.node.holds(&own));
    // power cut after any write: each message is there once, whichever side has it
    let cfg = |fm| Config { fm, ..Config::new(c("Q1AA")) };
    let v = files.lock().unwrap().clone();
    let (mut has_own, mut on) = (0, [0, 0]);
    for (i, b) in v.iter().enumerate() {
        let (_, x, y) = restore(cfg(true), cfg(false), false, 1, now, b).unwrap();
        assert_eq!(usize::from(x.holds(&k)) + usize::from(y.holds(&k)), 1);
        let n = usize::from(x.holds(&own)) + usize::from(y.holds(&own));
        assert!(n < 2);
        if i >= before {
            assert_eq!(usize::from(x.holds(&k2)) + usize::from(y.holds(&k2)), 1);
            on[usize::from(y.holds(&k2))] += 1;
        }
        has_own += n;
        // with one radio, of either kind, nothing is missing
        for fm in [false, true] {
            let one = Node::from_snapshot(cfg(fm), 1, now, b).unwrap();
            assert!(one.holds(&k) && one.holds(&own) == (n == 1));
            assert_eq!(one.held(), x.held() + y.held());
        }
    }
    assert!(has_own >= 1 && on[0] >= 1 && on[1] >= 1, "{} files, {has_own}, {on:?}", v.len());
    assert!(b.node.cancel(&own));
    go(&mut pair, &mut a, &mut b, &mut now, 300);
    assert!(!a.node.holds(&own), "taken back, but it still goes out");
    // a restart from the disk
    drop((pair, a, b));
    let (_, x, y) = Store::new(&p).pair(cfg(true), cfg(false), false, 5, now).unwrap();
    assert!(!x.holds(&k) && y.holds(&k) && !x.holds(&own) && !y.holds(&own));
    // the newest file is damaged: the one before is whole
    fs::write(&p, b"junk").unwrap();
    assert!(Store::new(&p).pair(cfg(true), cfg(false), false, 5, now).is_ok());
    assert!(Store::new(&p).pair(Config::new(c("Q2BB")), Config::new(c("Q2BB")), false, 5, now).is_err(), "another station's messages taken over");
    fs::remove_dir_all(d).unwrap();
}

/// Our message was written on the HF side and goes out on FM. Its receipt is saved there, and the power fails before the HF
/// side has been told.
#[test]
fn a_receipt_on_the_other_radio_survives_a_power_cut() {
    let d = folder("news");
    let p = d.join("state");
    let files = Arc::new(Mutex::new(vec![]));
    let f = files.clone();
    let mut now = 100 * HOUR;
    let (mut pair, mut a, mut b) = sides(&p, now, Box::new(move |_, b| { f.lock().unwrap().push(b.to_vec()); true }));
    go(&mut pair, &mut a, &mut b, &mut now, 10 * SEC);
    let k = b.node.send(now, c("Q2BB"), b"are you there".to_vec()).unwrap();
    go(&mut pair, &mut a, &mut b, &mut now, MIN);
    let tag = a.modem.sent.iter().find_map(|b| match Frame::decode(b) { Some(Frame::Data { msg, .. }) => Some(msg.tag()), _ => None }).expect("sent on FM");
    a.modem.ev.push(Event::Heard { frame: Frame::Ack { from: c("Q2BB"), to: c("Q1AA"), tag, ok: true }.encode(), snr: 10.0, mended: 0 });
    let n = files.lock().unwrap().len();
    a.step(now + 100);
    let v = files.lock().unwrap();
    assert!(v.len() > n && !a.node.holds(&k));
    let cfg = |fm| Config { fm, ..Config::new(c("Q1AA")) };
    let (mut j, mut x, mut y) = restore(cfg(true), cfg(false), false, 1, now, v.last().unwrap()).unwrap();
    join(now, &mut j, &mut x, &mut y);
    assert!(y.notes.contains(&Note::Confirmed(k)) && !x.holds(&k) && !y.holds(&k), "{:?}", y.notes);
    let one = Node::from_snapshot(cfg(false), 1, now, v.last().unwrap()).unwrap();
    assert!(one.notes.contains(&Note::Confirmed(k)) && !one.holds(&k), "{:?}", one.notes);
    fs::remove_dir_all(d).unwrap();
}

#[test]
fn a_second_radio_comes_and_goes() {
    let d = folder("second");
    let p = d.join("state");
    let me = c("Q1AA");
    let cfg = |fm| Config { fm, ..Config::new(me) };
    let mut now = 100 * HOUR;
    // one radio, with a waiting message and a bulletin of its own and one of another station
    let mut n = Store::new(&p).node(cfg(false), 1, now).unwrap();
    let k = n.send(now, c("Q2BB"), b"waiting".to_vec()).unwrap();
    let mine = n.post(now, b"my bulletin".to_vec());
    Store::new(&p).save(&n.snapshot()).unwrap();
    // the second radio: Q2BB is on FM, so the message goes there, and our bulletin stays on HF
    let store = Store::new(&p);
    let (mut pair, mut a, mut b) = sides(&p, now, Box::new(move |_, b| store.save(b).is_ok()));
    go(&mut pair, &mut a, &mut b, &mut now, 10 * SEC);
    assert!(a.node.holds(&k) && !b.node.holds(&k) && !a.node.has_bulletin(&mine) && b.node.has_bulletin(&mine));
    // numbers go on, whichever side they are given out on
    let k2 = a.node.send(now, c("Q3CC"), b"two".to_vec()).unwrap();
    go(&mut pair, &mut a, &mut b, &mut now, 100);
    let k3 = b.node.send(now, c("Q3CC"), b"three".to_vec()).unwrap();
    let post = b.node.post(now, b"another".to_vec());
    let near = a.node.post(now, b"for the neighbourhood".to_vec());
    go(&mut pair, &mut a, &mut b, &mut now, 300);
    assert_eq!((k2.num, k3.num, post.num), (k.num + 1, k.num + 2, mine.num + 1));
    // a board for each radio
    assert_eq!((a.node.bulletins().len(), b.node.bulletins().len()), (1, 2));
    let near2 = a.node.post(now, b"more".to_vec());
    assert_eq!(near2.num, near.num + 1, "a gap in the numbers");
    go(&mut pair, &mut a, &mut b, &mut now, 300);
    drop((pair, a, b));
    // back to one radio
    let mut n = Store::new(&p).node(cfg(false), 1, now).unwrap();
    assert!(n.held() >= 3 && n.bulletins().iter().map(|m| &m.body[..]).eq([&b"my bulletin"[..], b"another"]));
    // the other radio's numbers aren't given out again
    assert!(n.post(now, b"next".to_vec()).num > near2.num.max(post.num));
    assert_eq!(n.send(now, c("Q3CC"), b"four".to_vec()).unwrap().num, k3.num + 1);
    fs::remove_dir_all(d).unwrap();
}

#[test]
fn heard_log_survives_a_torn_line() {
    let d = folder("log");
    let p = d.join("heard.log");
    let (mut l, v) = Log::open(&p, 0).unwrap();
    assert!(v.is_empty());
    l.add(&(5, 2, vec![0, 255])).unwrap();
    l.add(&(50, 0, vec![1])).unwrap();
    drop(l);
    fs::OpenOptions::new().append(true).open(&p).unwrap().write_all(b"60 2 0a0").unwrap();
    let (mut l, v) = Log::open(&p, 10).unwrap();
    assert_eq!(v, [(50, 0, vec![1])]);
    l.add(&(70, 2, vec![7])).unwrap();
    assert_eq!(Log::open(&p, 0).unwrap().1, [(5, 2, vec![0, 255]), (50, 0, vec![1]), (70, 2, vec![7])]);
    fs::remove_dir_all(d).unwrap();
}

/// A modem that goes away and comes back, sends rubbish, and notes every byte it is sent.
#[test]
fn the_listener_never_sends() {
    let modem = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = modem.local_addr().unwrap().to_string();
    let l = Arc::new(Mutex::new(Listener::new(Some(c("Q1AA")), 0)));
    let stop = Arc::new(AtomicBool::new(false));
    let t = std::thread::spawn({ let (l, stop) = (l.clone(), stop.clone()); move || listen::run(&l, &addr, &stop) });
    let beacon = Frame::Beacon { from: c("Q2BB"), grid: 0, flags: 3, seq: 1, boards: 0, heard: vec![], intro: None };
    let msg = Msg { kind: Kind::Private, attempt: 0, origin: c("Q2BB"), num: 1, created: 0, dst: c("Q1AA"), path: vec![1], body: b"answer me".to_vec() };
    let mut got: Vec<u8> = vec![];
    for round in 0..3u8 {
        let mut s = modem.accept().unwrap().0;
        s.set_read_timeout(Some(Duration::from_millis(400))).unwrap();
        for f in [&beacon, &Frame::Data { from: c("Q2BB"), to: c("Q1AA"), msg: msg.clone() }, &Frame::Query { from: c("Q2BB"), target: c("Q1AA"), origin: 1, id: round, hops: 1, cost: 1 }] {
            s.write_all(&openqtc_modem::xara::kiss(&f.encode())).unwrap();
        }
        let junk: Vec<u8> = (0..20000u32).map(|i| (i.wrapping_mul(2654435761) >> 24) as u8).collect();
        s.write_all(&junk).unwrap();
        s.write_all(&[0xC0]).unwrap();
        s.write_all(&openqtc_modem::xara::kiss(&beacon.encode())).unwrap();
        let mut b = [0; 64];
        while let Ok(n @ 1..) = s.read(&mut b) {
            got.extend(&b[..n]);
        }
    }
    stop.store(true, Ordering::SeqCst);
    drop(modem);
    t.join().unwrap();
    let v = l.lock().unwrap().view(0);
    assert!(got.is_empty(), "the modem was sent {got:?}");
    assert_eq!(v.messages.iter().filter(|m| m.text == "answer me").count(), 1, "repeats are shown once");
    assert!(v.stations.iter().any(|s| s.call == "Q2BB") && !v.can_send);
}

#[test]
fn the_listener_shows_who_only_others_hear() {
    let mut l = Listener::new(Some(c("Q1AA")), 0);
    let heard = |x: &str, snr| openqtc_core::wire::Heard { code: c(x).code(), snr, age: 0 };
    let b = |from: &str, grid, heard| Frame::Beacon { from: c(from), grid, flags: 3, seq: 1, boards: 0, heard, intro: None }.encode();
    l.heard(1000, 2, b("Q2BB", 500, vec![heard("Q3CC", -5), heard("Q1AA", 2)]));
    l.heard(1010, 2, b("Q4DD", 600, vec![heard("Q3CC", 4)]));
    let v = l.view(1020);
    let f = v.stations.iter().find(|s| s.via.is_some()).unwrap();
    assert!(v.stations.len() == 3 && f.nameless && f.via.as_deref() == Some("Q4DD") && f.pos.is_none());
    // someone answers it: now its call sign is known
    l.heard(1030, 2, Frame::Ack { from: c("Q2BB"), to: c("Q3CC"), tag: [1; 3], ok: true }.encode());
    let v = l.view(1040);
    assert!(v.stations.len() == 3 && v.stations.iter().any(|s| s.call == "Q3CC" && !s.nameless && s.via.is_some()));
    // someone introduces it: now also its place
    l.heard(1035, 2, Frame::Beacon { from: c("Q2BB"), grid: 500, flags: 3, seq: 2, boards: 0, heard: vec![], intro: Some((c("Q3CC"), 700)) }.encode());
    assert!(l.view(1040).stations.iter().any(|s| s.call == "Q3CC" && s.pos.is_some() && s.via.is_some()));
    // heard itself, it is an ordinary station, and later again one that others hear
    l.heard(1050, 2, b("Q3CC", 700, vec![]));
    assert!(l.view(1060).stations.iter().all(|s| s.via.is_none()));
    l.heard(9000, 2, b("Q4DD", 600, vec![heard("Q3CC", 4)]));
    let v = l.view(9010);
    let f: Vec<_> = v.stations.iter().filter(|s| s.call == "Q3CC").collect();
    assert!(f.len() == 1 && f[0].via.as_deref() == Some("Q4DD") && f[0].pos.is_some());
}

#[test]
fn demo_messages_arrive_and_are_answered() {
    let mut late = 0;
    for seed in 1..=8 {
        let mut d = Demo::new(c("Q0AAA"), seed, 1_000_000);
        assert!(d.view().stations.len() > 2, "seed {seed}: nobody near");
        let to: Vec<Call> = (1..6).map(demo::call).collect();
        for x in &to {
            d.send(*x, "How copy?").unwrap();
        }
        d.post("Hello all\nFrom the demo").unwrap();
        assert!(d.send(c("Q0AAA"), "me").is_err() && d.send(to[0], &"x".repeat(5000)).is_err());
        d.run(4 * HOUR);
        late += d.view().messages.iter().filter(|m| m.from == "Q0AAA" && m.state != "arrived").count();
        // one in a hundred loses its receipt and is sent again after 8 hours
        d.run(20 * HOUR);
        let v = d.view();
        let mine: Vec<_> = v.messages.iter().filter(|m| m.from == "Q0AAA").collect();
        assert_eq!(mine.len(), 5);
        assert!(mine.iter().all(|m| m.state == "arrived"), "seed {seed}: {:?}", mine.iter().map(|m| (&m.to, m.state)).collect::<Vec<_>>());
        assert_eq!(v.messages.iter().filter(|m| m.text.starts_with("Simulated answer")).count(), 5, "seed {seed}");
        assert!(d.w.st.iter().all(|s| s.node.bulletins().iter().any(|b| b.body.starts_with(b"Hello all"))));
        assert!(v.log.windows(2).all(|w| w[0].n < w[1].n) && v.json(0).text().starts_with('{'));
    }
    assert!(late <= 4, "{late} of 40 took more than 4 hours");
}

fn ask(port: u16, head: &str, body: &str) -> String {
    let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
    s.write_all(format!("{head}\r\nContent-Length: {}\r\n\r\n{body}", body.len()).as_bytes()).unwrap();
    let mut o = String::new();
    s.read_to_string(&mut o).unwrap();
    o
}

#[test]
fn the_page_answers_only_itself() {
    let hits = Arc::new(AtomicUsize::new(0));
    let h = hits.clone();
    let p = http::start(0, move |r| {
        h.fetch_add(1, Ordering::SeqCst);
        Reply { code: 200, kind: "text/plain", body: format!("{} {:?}", r.path, r.form.get("text")).into_bytes() }
    })
    .unwrap();
    let me = format!("Host: 127.0.0.1:{p}");
    assert!(ask(p, &format!("POST /api/send HTTP/1.1\r\n{me}\r\nOrigin: http://127.0.0.1:{p}"), "text=a%26b+%C3%A9%zz").ends_with("/api/send Some(\"a&b é%zz\")"));
    assert!(ask(p, &format!("GET / HTTP/1.1\r\nHost: localhost:{p}"), "").contains("200 OK"));
    let n = hits.load(Ordering::SeqCst);
    // another web site in the same browser, and one whose name was pointed at this computer
    assert!(ask(p, &format!("POST /api/send HTTP/1.1\r\n{me}\r\nOrigin: https://example.com"), "text=x").contains("403"));
    assert!(ask(p, &format!("POST /api/send HTTP/1.1\r\n{me}\r\nOrigin: null"), "text=x").contains("403"));
    assert!(ask(p, "GET /api/view HTTP/1.1\r\nHost: example.com", "").contains("403"));
    assert_eq!(hits.load(Ordering::SeqCst), n);
    // a client that says nothing doesn't block the others
    let _idle = TcpStream::connect(("127.0.0.1", p)).unwrap();
    let t = Instant::now();
    assert!(ask(p, &format!("GET / HTTP/1.1\r\n{me}"), "").contains("200 OK") && t.elapsed() < Duration::from_secs(1));
    assert!(TcpStream::connect(("127.0.0.1", p)).unwrap().write_all(b"\xff\xfe\r\n\r\n").is_ok());
}

use openqtc_modem::rig::RigCtl;
use openqtc::{config::{Settings, EXAMPLE}, radio::{Clock, Radio, EPOCH}};

#[test]
fn settings_are_checked() {
    let good = EXAMPLE.replace("N0CALL", "q1aa");
    let s = Settings::read(&good).unwrap();
    let b = &s.bands[0];
    assert_eq!((s.call, b.home, b.channels.len(), b.channels[1], s.modem_ports, s.unattended, s.test), (c("Q1AA"), 10_143_000, 3, 10_142_000, [8300, 8301, 8100], true, false));
    assert!(Settings::read(&good.replace("test     = no", "test = yes")).unwrap().test);
    // left out: no test mode, a beacon an hour
    assert!(!Settings::read(&good.replace("test     = no", "")).unwrap().test);
    for (a, b, why) in [
        ("q1aa", "N0CALL", "own call"),
        ("# 30m.home     = 10143.0", "30m.home = 10149.0", "outside the part"),
        ("# 30m.home     = 10143.0", "40m.home = 7010.0", "class = extra"),
        ("class    = general", "class = novice", "general or extra"),
        ("# 30m.home     = 10143.0", "30m.home = 7101.0", "outside"),
        ("# 30m.home     = 10143.0", "17m.home = 18107.0", "unknown"),
        ("# 30m.channels = 10141.25", "30m.channels = 7101.0", "outside"),
        ("# 30m.channels = 10141.25", "30m.channels = 10141.5", "apart"),
        ("# 30m.direct   = 10144.0 10145.0 10147.0", "30m.direct = 10147.5w", "that wide"),
        ("bands    = 30m", "bands = 2mfm", "with the others"),
        ("bands    = 30m", "bands = 11m", "unknown"),
        ("unattended = yes", "unattended = maybe", "yes or no"),
        ("hourly   = 10", "hourly = 59", "hourly"),
        ("away     = 30", "away = 600", "away"),
        ("relay    = yes", "relay = maybe", "yes or no"),
        ("test     = no", "test = 15", "yes or no"),
        ("mode     = PKTUSB", "mode = PKTUSB 0; T 1", "mode"),
        ("tune     = yes", "tune = no", "one band only"),
        ("folder ", "foldr ", "unknown"),
        ("EM12", "ZZ99", "grid"),
    ] {
        assert!(good.contains(a), "{a}");
        let e = Settings::read(&good.replace(a, b)).unwrap_err();
        assert!(e.contains(why), "{b}: {e}");
    }
    assert!(Settings::read(EXAMPLE).is_err());
    // changed to 20 m by hand or by a script, the old band's frequency still there: it starts, and a misspelt name is still noticed
    let moved = "call = Q1AA\ngrid = EM00\nrig = 127.0.0.1:4532\nmode = USB\ntune = no\nbands = 20m\n40m.home = 7102.75\n20m.home = 14097.00\n";
    let m = Settings::read(moved).unwrap();
    assert!(m.bands.len() == 1 && m.bands[0].name == "20m" && m.bands[0].home == 14_097_000);
    for bad in ["40m.hme = 7102.75", "41m.home = 7102.75", "home = 7102.75"] {
        assert!(Settings::read(&format!("{moved}{bad}\n")).unwrap_err().contains("is unknown"));
    }
    // the proposal passes its own rules
    for n in openqtc::bands::names() {
        let t = good.replace("30m 20m 40m 80m", n).replace("PKTUSB", if n.ends_with("fm") { "PKTFM" } else { "PKTUSB" });
        Settings::read(&t).unwrap_or_else(|e| panic!("{n}: {e}"));
    }
}

#[test]
fn fm_on_two_bands() {
    let good = EXAMPLE.replace("N0CALL", "Q1AA").replace("mode     = PKTUSB", "mode     = PKTFM");
    let s = Settings::read(&good.replace("30m 20m 40m 80m", "70cmfm 2mfm")).unwrap();
    assert_eq!(s.bands.iter().map(|b| (b.home, b.fm, openqtc::config::auto(b))).collect::<Vec<_>>(), [(441_025_000, true, true), (145_570_000, true, true)]);
    assert_eq!(openqtc::config::dials(&s.bands[0], openqtc_core::rules::Sig::Fm, false), Some((438_010_000, 449_990_000)));
    // the coordinator's word counts more than our proposal: other frequencies work, also with 12.5 kHz steps
    let own = |l: &str| Settings::read(&format!("{}{l}\n", good.replace("30m 20m 40m 80m", "70cmfm")));
    assert_eq!(own("70cmfm.home = 441.1125").unwrap().bands[0].home, 441_112_500);
    for (l, why) in [("70cmfm.home = 436.5", "outside the part"), ("70cmfm.home = 145.57", "outside the part"), ("70cmfm.home = 441.06", "15 kHz apart"), ("70cmfm.home = 451.0", "not a frequency")] {
        let e = own(l).unwrap_err();
        assert!(e.contains(why), "{l}: {e}");
    }
    assert!(Settings::read(&good.replace("30m 20m 40m 80m", "70cmfm 40m")).unwrap_err().contains("with the others"));
}

#[test]
fn the_clock_never_runs_backwards() {
    let mut k = Clock::default();
    let t = EPOCH * 1000 + 5_000_000;
    assert_eq!(k.tick(t), (5_000_000, 0));
    assert_eq!(k.tick(t + 100), (5_000_100, 100));
    assert_eq!(k.tick(t - 3_600_000), (5_000_100, 0));
    assert_eq!(k.tick(t - 3_600_000 + 50), (5_000_150, 50));
    assert_eq!(k.tick(t + 7_200_000).1, 10_800_000 - 50);
}

/// Records everything that would make a modem transmit, and what the lock was set to.
#[derive(Default)]
struct Shared {
    armed: bool,
    answering: bool,
    sent: Vec<Vec<u8>>,
    calls: usize,
    unlocked_use: usize,
    ev: Vec<Event>,
}
struct Spy(Arc<Mutex<Shared>>);
impl Modem for Spy {
    fn arm(&mut self, on: bool) {
        let mut s = self.0.lock().unwrap();
        s.armed = on;
        s.answering &= on;
    }
    fn answer(&mut self, on: bool) {
        let mut s = self.0.lock().unwrap();
        s.unlocked_use += usize::from(on && !s.armed);
        s.answering = on;
    }
    fn broadcast(&mut self, f: &[u8]) {
        let mut s = self.0.lock().unwrap();
        s.unlocked_use += usize::from(!s.armed);
        s.sent.push(f.to_vec());
        s.ev.push(Event::Sent);
    }
    fn connect(&mut self, _: &str, _: &str) {
        let mut s = self.0.lock().unwrap();
        s.unlocked_use += usize::from(!s.armed);
        s.calls += 1;
    }
    fn write(&mut self, _: &[u8]) {
        let mut s = self.0.lock().unwrap();
        s.unlocked_use += usize::from(!s.armed);
    }
    fn disconnect(&mut self) {}
    fn abort(&mut self) {}
    fn events(&mut self) -> Vec<Event> {
        std::mem::take(&mut self.0.lock().unwrap().ev)
    }
}

/// A radio on a tuning port: (Hz, mode, answers, changes).
type Dial = Arc<Mutex<(u32, String, bool, Vec<String>)>>;
fn fake_rig() -> (String, Dial) {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let a = l.local_addr().unwrap().to_string();
    let d: Dial = Arc::new(Mutex::new((14_200_000, "USB".into(), true, vec![])));
    let k = d.clone();
    std::thread::spawn(move || {
        for s in l.incoming() {
            let k = k.clone();
            std::thread::spawn(move || {
                let mut s = s.unwrap();
                for l in std::io::BufRead::lines(std::io::BufReader::new(s.try_clone().unwrap())) {
                    let Ok(l) = l else { return };
                    let mut k = k.lock().unwrap();
                    if !k.2 {
                        return; // gone
                    }
                    let w: Vec<&str> = l.split_whitespace().collect();
                    let r = match w[..] {
                        ["f"] => format!("{}\n", k.0),
                        ["m"] => format!("{}\n2200\n", k.1),
                        ["F", f] => { k.0 = f.parse().unwrap(); k.3.push(l.clone()); "RPRT 0\n".into() }
                        ["M", m, _] => { k.1 = m.into(); k.3.push(l.clone()); "RPRT 0\n".into() }
                        _ => { k.3.push(format!("BAD {l}")); "RPRT -11\n".into() }
                    };
                    let _ = s.write_all(r.as_bytes());
                }
            });
        }
    });
    (a, d)
}

struct Bench {
    r: Radio<Spy, RigCtl>,
    m: Arc<Mutex<Shared>>,
    rig: Dial,
    addr: String,
    now: u64,
    dir: PathBuf,
}
impl Bench {
    fn new(name: &str) -> Bench {
        Bench::with(name, "unattended = no")
    }
    fn with(name: &str, unattended: &str) -> Bench {
        let dir = folder(name);
        let (a, rig) = fake_rig();
        let text = EXAMPLE.replace("N0CALL", "Q1AA").replace("127.0.0.1:4533", &a).replace("station-data", dir.to_str().unwrap()).replace("unattended = yes", unattended);
        let s = Settings::read(&text).unwrap();
        let ctl = RigCtl::new(&s.rig, s.bands[0].home, s.bands[0].channels.clone(), &s.mode);
        let now = 500 * HOUR;
        let r = Radio::new(s, ctl, 5, now, |c| c.beacon = 3 * MIN).unwrap();
        let mut b = Bench { r, m: Default::default(), rig, addr: a, now, dir };
        b.r.plug(Spy(b.m.clone()));
        b
    }
    fn run(&mut self, ms: u64) {
        for _ in 0..ms / 100 {
            self.now += 100;
            self.r.step(self.now, 100);
        }
    }
    fn sent(&self) -> usize {
        self.m.lock().unwrap().sent.len()
    }
    fn hear(&mut self, f: &Frame) {
        self.m.lock().unwrap().ev.push(Event::Heard { frame: f.encode(), snr: 8.0, mended: 0 });
        self.run(100);
    }
    fn on(&mut self) {
        self.r.switch(true).unwrap();
        self.run(5 * MIN);
        assert!(self.sent() > 0, "no beacon although switched on");
    }
    fn off(&mut self, why: &str) {
        let v = self.r.view().tx.unwrap();
        assert!(!v.on && !self.m.lock().unwrap().armed, "still on");
        assert!(v.why.clone().unwrap_or_default().contains(why), "{:?}", v.why);
        let n = self.sent();
        self.run(20 * MIN);
        assert_eq!((self.sent(), self.m.lock().unwrap().unlocked_use), (n, 0), "sent after switching off");
    }
}
fn beacon(from: &str) -> Frame {
    Frame::Beacon { from: c(from), grid: 0, flags: 3, seq: 1, boards: 9, heard: vec![openqtc_core::wire::Heard { code: c("Q1AA").code(), snr: 5, age: 0 }], intro: None }
}

#[test]
fn nothing_is_sent_or_tuned_until_the_operator_says_so() {
    let mut b = Bench::new("off");
    b.r.send(c("Q2BB"), "waiting").unwrap();
    b.r.post("news").unwrap();
    let msg = Msg { kind: Kind::Private, attempt: 0, origin: c("Q2BB"), num: 9, created: 500 * 60, dst: c("Q1AA"), path: vec![1], body: b"hi".to_vec() };
    for i in 0..30u8 {
        b.hear(&beacon("Q2BB"));
        b.hear(&Frame::Data { from: c("Q2BB"), to: c("Q1AA"), msg: msg.clone() });
        b.hear(&Frame::Invite { from: c("Q2BB"), to: c("Q1AA"), id: i, channels: [1, 2, 3], size: 900 });
        b.hear(&Frame::Query { from: c("Q2BB"), target: c("Q1AA"), origin: 7, id: i, hops: 3, cost: 9 });
        b.hear(&Frame::Call { from: c("Q2BB"), channel: 3, secs: 60, boards: 77 });
        b.m.lock().unwrap().ev.push(Event::Connected { caller: "Q2BB".into(), answerer: "Q1AA".into() });
        b.run(MIN);
        b.m.lock().unwrap().ev.push(Event::Disconnected);
        b.run(MIN);
    }
    {
        let m = b.m.lock().unwrap();
        assert!(m.sent.is_empty() && m.calls == 0 && m.unlocked_use == 0 && !m.armed && !m.answering);
    }
    assert!(b.rig.lock().unwrap().3.is_empty(), "the radio was touched: {:?}", b.rig.lock().unwrap().3);
    assert!(b.r.view().stations.iter().any(|s| s.call == "Q2BB" && s.two_way == Some(true)), "but it listens");
    // a message can't be taken without confirming it, so its sender must keep it
    assert!(!b.r.view().messages.iter().any(|m| m.text == "hi"));
    b.on();
    assert_eq!(b.rig.lock().unwrap().3, ["M PKTUSB 0", "F 10143000"]);
    let sent = b.m.lock().unwrap().sent.clone();
    assert!(sent.iter().any(|f| matches!(Frame::decode(f), Some(Frame::Data { msg, .. }) if msg.body == b"waiting")), "{sent:?}");
    b.r.switch(false).unwrap();
    b.off("");
    fs::remove_dir_all(&b.dir).unwrap();
}

#[test]
fn a_beacon_when_the_operator_asks() {
    let mut b = Bench::new("beacon");
    let beacons = |b: &Bench| b.m.lock().unwrap().sent.iter().filter(|f| matches!(Frame::decode(f), Some(Frame::Beacon { .. }))).count();
    assert!(b.r.beacon().is_err(), "transmitting is off");
    b.run(5 * MIN);
    assert_eq!(b.sent(), 0);
    b.on();
    // right after one: not yet
    let n = beacons(&b);
    while beacons(&b) == n {
        b.run(100);
    }
    assert!(b.r.beacon().is_err() && b.r.view().tx.unwrap().beacon_wait.unwrap() > 50);
    b.run(MIN);
    assert_eq!((beacons(&b), b.r.view().tx.unwrap().beacon_wait), (n + 1, Some(0)));
    b.r.beacon().unwrap();
    b.r.beacon().unwrap(); // pressed twice: still one
    b.run(30 * 1000);
    assert_eq!(beacons(&b), n + 2);
    assert!(b.r.beacon().is_err());
    b.r.switch(false).unwrap();
    b.run(2 * MIN);
    assert!(b.r.beacon().is_err());
    let v = b.r.view().tx.unwrap();
    assert!(v.beacon_wait.is_none() && v.next_beacon.is_none());
    b.off("");
    fs::remove_dir_all(&b.dir).unwrap();
}

#[test]
fn it_switches_itself_off() {
    let mut b = Bench::new("self");
    // the operator takes the radio: it is left where they put it
    b.on();
    b.rig.lock().unwrap().0 = 14_250_000;
    let n = b.sent();
    b.run(5 * SEC);
    assert!(b.sent() <= n + 1);
    b.off("was changed to 14250.00");
    assert_eq!(b.rig.lock().unwrap().0, 14_250_000, "tuned away from the operator");
    b.on();
    b.rig.lock().unwrap().1 = "FM".into();
    b.run(5 * SEC);
    b.off("FM");
    // nobody there; a sign of life counts
    b.on();
    b.run(20 * MIN);
    b.r.touch();
    b.run(20 * MIN);
    assert!(b.r.view().tx.unwrap().on);
    b.run(11 * MIN);
    b.off("no sign of the operator");
    b.on();
    b.now += 2 * HOUR;
    b.r.step(b.now, 2 * HOUR);
    b.off("asleep");
    b.on();
    b.m.lock().unwrap().ev.push(Event::Lost);
    b.run(SEC);
    b.off("modem broke");
    // the radio stops answering: silent, but on again by itself when it does
    b.on();
    b.rig.lock().unwrap().2 = false;
    b.run(4 * SEC);
    let n = b.sent();
    b.run(10 * MIN);
    assert_eq!(b.sent(), n, "sent without knowing the frequency");
    assert!(b.r.view().state.contains("doesn't answer"));
    b.rig.lock().unwrap().2 = true;
    b.r.touch();
    b.run(10 * MIN);
    assert!(b.sent() > n);
    // and it can't be switched on while the radio is silent
    b.r.switch(false).unwrap();
    b.run(MIN);
    b.rig.lock().unwrap().2 = false;
    assert!(b.r.switch(true).unwrap_err().contains("doesn't answer"));
    b.off("");
    fs::remove_dir_all(&b.dir).unwrap();
}

#[test]
fn alone_it_takes_the_radio_back_when_nobody_touches_it() {
    let mut b = Bench::with("back", "unattended = yes");
    let alone = |b: &mut Bench| {
        b.r.switch(true).unwrap();
        b.r.leave();
        b.run(10 * SEC);
        assert!(b.r.view().tx.unwrap().alone);
    };
    let dial = |b: &Bench, f| b.rig.lock().unwrap().0 = f;
    let at = |b: &Bench| b.rig.lock().unwrap().0;
    let on = |b: &Bench| b.r.view().tx.unwrap().on;
    // moved once, then left alone: silent for 10 minutes, then home and on
    alone(&mut b);
    b.run(5 * MIN);
    dial(&b, 7_292_500);
    b.run(5 * SEC);
    let n = b.sent();
    b.run(9 * MIN);
    let t = b.r.view().tx.unwrap();
    assert!(!t.on && t.why.unwrap().contains("7292.50") && t.back.is_some());
    assert_eq!((b.sent(), at(&b), b.m.lock().unwrap().armed), (n, 7_292_500, false));
    b.run(2 * MIN);
    let t = b.r.view().tx.unwrap();
    assert!(t.on && t.alone && t.back.is_none() && at(&b) == 10_143_000);
    b.run(10 * MIN);
    assert!(b.sent() > n);
    // someone tunes on: it stays theirs
    dial(&b, 7_100_000);
    b.run(5 * MIN);
    dial(&b, 7_105_000);
    b.run(SEC * 15);
    assert!(b.r.view().tx.unwrap().back.is_none());
    b.off("7100.00");
    assert_eq!(at(&b), 7_105_000);
    // someone uses the page, or stops the station from afar
    for stop in [false, true] {
        alone(&mut b);
        dial(&b, 7_100_000);
        b.run(5 * MIN);
        assert!(b.r.view().tx.unwrap().back.is_some());
        if stop { b.r.switch(false).unwrap() } else { b.r.touch() }
        b.off("7100.00");
        assert_eq!(at(&b), 7_100_000);
    }
    // while the radio doesn't answer the time doesn't count
    alone(&mut b);
    dial(&b, 7_100_000);
    b.run(5 * MIN);
    b.rig.lock().unwrap().2 = false;
    b.run(20 * MIN);
    assert!(!on(&b));
    b.rig.lock().unwrap().2 = true;
    b.run(9 * MIN);
    assert!(!on(&b));
    b.run(2 * MIN);
    assert!(on(&b));
    // the third time in a day is the last
    dial(&b, 7_100_000);
    b.run(11 * MIN);
    assert!(on(&b));
    dial(&b, 7_100_000);
    b.run(5 * SEC);
    b.off("7100.00");
    assert_eq!((at(&b), b.m.lock().unwrap().unlocked_use), (7_100_000, 0));
    fs::remove_dir_all(&b.dir).unwrap();
}

#[test]
fn with_the_operator_there_it_takes_the_radio_back_too_but_only_if_it_may_run_alone() {
    let mut b = Bench::with("backthere", "unattended = yes");
    let dial = |b: &Bench, f| b.rig.lock().unwrap().0 = f;
    let tx = |b: &Bench| b.r.view().tx.unwrap();
    // bumped while the operator counts as present: silent, then home, and alone since nobody touched anything
    b.on();
    assert!(!tx(&b).alone);
    dial(&b, 7_292_500);
    b.run(5 * SEC);
    let n = b.sent();
    b.run(9 * MIN);
    let t = tx(&b);
    assert!(!t.on && t.why.unwrap().contains("7292.50") && t.back.is_some());
    assert_eq!((b.sent(), b.rig.lock().unwrap().0), (n, 7_292_500));
    b.run(2 * MIN);
    assert!(tx(&b).on && tx(&b).alone && b.rig.lock().unwrap().0 == 10_143_000);
    // the page is used meanwhile: the operator is there and decides
    b.r.touch();
    assert!(tx(&b).on && !tx(&b).alone);
    dial(&b, 7_292_500);
    b.run(5 * MIN);
    b.r.touch();
    b.run(HOUR);
    b.off("7292.50");
    // switched off first, to listen elsewhere: the radio stays there
    b.on();
    b.r.switch(false).unwrap();
    b.run(MIN);
    dial(&b, 7_292_500);
    b.run(HOUR);
    b.off("");
    assert_eq!(b.rig.lock().unwrap().0, 7_292_500);
    fs::remove_dir_all(&b.dir).unwrap();
    // a station that may not run alone never does it
    let mut b = Bench::with("noback", "unattended = no");
    b.on();
    dial(&b, 7_292_500);
    b.run(5 * SEC);
    assert!(tx(&b).back.is_none());
    b.run(HOUR);
    b.off("7292.50");
    assert_eq!((b.rig.lock().unwrap().0, b.m.lock().unwrap().unlocked_use), (7_292_500, 0));
    fs::remove_dir_all(&b.dir).unwrap();
}

#[test]
fn removed_bulletins_stay_removed() {
    let mut b = Bench::new("remove");
    let titles = |b: &Bench| b.r.view().bulletins.iter().map(|x| x.text.clone()).collect::<Vec<_>>();
    b.r.post("mine").unwrap();
    b.r.post("stays").unwrap();
    b.on();
    let m = Msg { kind: Kind::Bulletin, attempt: 0, origin: c("Q2BB"), num: 1, created: 500 * 60, dst: Call::NONE, path: vec![c("Q2BB").code()], body: b"theirs".to_vec() };
    // it comes in on a channel, after a call to everyone
    b.hear(&Frame::Call { from: c("Q2BB"), channel: 1, secs: 60, boards: 77 });
    b.run(20 * SEC);
    b.hear(&Frame::Post { from: c("Q2BB"), tag: m.tag(), part: 0, parts: 1, body: m.encode() });
    b.hear(&Frame::Post { from: c("Q2BB"), tag: [0; 3], part: 0, parts: 0, body: vec![] });
    b.run(2 * SEC);
    assert_eq!(titles(&b).len(), 3, "{:?}", titles(&b));
    let id = b.r.view().bulletins.iter().find(|x| x.text == "mine").unwrap().id.parse().unwrap();
    b.r.remove(c("Q1AA"), id).unwrap();
    b.r.remove(c("Q2BB"), 1).unwrap();
    assert!(b.r.remove(c("Q2BB"), 8).is_err());
    assert_eq!(titles(&b), ["stays"]);
    // one removed before this station had it arrives empty: it is counted, and shown nowhere
    let gone = Msg { num: 2, body: vec![], ..m.clone() };
    b.hear(&Frame::Call { from: c("Q2BB"), channel: 1, secs: 60, boards: 78 });
    b.run(20 * SEC);
    b.hear(&Frame::Post { from: c("Q2BB"), tag: gone.tag(), part: 0, parts: 1, body: gone.encode() });
    b.hear(&Frame::Post { from: c("Q2BB"), tag: [0; 3], part: 0, parts: 0, body: vec![] });
    b.run(2 * SEC);
    assert!(b.r.run.node.has_bulletin(&gone.key()));
    assert_eq!(titles(&b), ["stays"]);
    b.run(SEC);
    let Bench { r, rig, now, dir, .. } = b;
    drop(r);
    let text = EXAMPLE.replace("N0CALL", "Q1AA").replace("station-data", dir.to_str().unwrap());
    let s = Settings::read(&text).unwrap();
    let ctl = RigCtl::new("127.0.0.1:9", s.bands[0].home, s.bands[0].channels.clone(), &s.mode);
    let r: Radio<Spy, RigCtl> = Radio::new(s, ctl, 6, now, |_| {}).unwrap();
    drop(rig);
    assert_eq!(r.view().bulletins.iter().map(|x| x.text.clone()).collect::<Vec<_>>(), ["stays"]);
    // the text of ours is gone from the disk too, theirs is still there to pass on
    assert!(r.run.node.bulletins().iter().any(|x| x.key() == m.key() && x.body == b"theirs"));
    assert!(r.run.node.bulletins().iter().all(|x| x.body != b"mine"));
    drop(r);
    fs::remove_dir_all(&dir).unwrap();
}

/// The log says what only came through because the modem put damaged copies together.
#[test]
fn recovered_frames_say_so() {
    let mut b = Bench::new("mended");
    for mended in 0..3 {
        b.m.lock().unwrap().ev.push(Event::Heard { frame: beacon("Q2BB").encode(), snr: -9.0, mended });
        b.run(SEC);
    }
    b.run(SEC);
    let log = fs::read_to_string(b.dir.join("radio.log")).unwrap();
    let l: Vec<&str> = log.lines().filter(|l| l.contains("Q2BB is on the air")).collect();
    assert!(l.len() == 3 && !l[0].contains("recovered") && l[1].ends_with(" (recovered from a damaged copy) (-9 dB)") && l[2].ends_with(" (recovered from 2 damaged copies) (-9 dB)"), "{log}");
    fs::remove_dir_all(&b.dir).unwrap();
}

/// Which stations have a bulletin is shown and logged once, and is still known after a restart.
#[test]
fn who_has_a_bulletin_is_kept() {
    let mut b = Bench::new("has");
    b.r.post("Antenna party\nSaturday").unwrap();
    b.on();
    let of = |v: &View| v.bulletins.iter().find(|x| x.from == "Q1AA").map(|x| (x.has.clone(), x.maybe.clone())).unwrap();
    assert_eq!(of(&b.r.view()), (vec![], vec![]));
    let num = b.r.run.node.bulletins()[0].num;
    let theirs = Msg { kind: Kind::Bulletin, attempt: 0, origin: c("Q3CC"), num: 1, created: 500 * 60, dst: Call::NONE, path: vec![c("Q3CC").code(), c("Q2BB").code()], body: b"Net moved".to_vec() };
    for _ in 0..2 {
        b.r.run.node.linked(b.now, c("Q2BB"), false);
        b.r.run.node.bytes(b.now, &[Rec::Boards(vec![(c("Q1AA"), num)]).encode(), Rec::Msg(theirs.clone()).encode()].concat());
        b.run(SEC);
        b.r.run.node.unlinked(b.now);
        b.run(SEC);
    }
    let q2 = vec!["Q2BB".to_string()];
    assert_eq!(of(&b.r.view()), (q2.clone(), vec![]));
    let lines = |v: &View, s: &str| v.log.iter().filter(|e| e.text == s).count();
    let v = b.r.view();
    assert_eq!(v.bulletins.iter().find(|x| x.from == "Q3CC").unwrap().has, q2, "it came from there");
    assert_eq!((lines(&v, "Q2BB has the bulletin from Q1AA: Antenna party"), lines(&v, "Got a bulletin from Q3CC (through Q2BB): Net moved")), (1, 1), "{:?}", v.log.iter().map(|e| &e.text).collect::<Vec<_>>());
    assert!(!b.r.shares().text().contains("Antenna"), "never over the internet");
    // the same sum in a beacon: probably there too
    let Some(Frame::Beacon { boards, .. }) = b.m.lock().unwrap().sent.iter().rev().find_map(|f| Frame::decode(f).filter(|f| matches!(f, Frame::Beacon { .. }))) else { panic!() };
    let sum = |b: &mut Bench, boards| {
        b.hear(&Frame::Beacon { from: c("Q4DD"), grid: 0, flags: 3, seq: 1, boards, heard: vec![], intro: None });
        of(&b.r.view()).1
    };
    assert_eq!(sum(&mut b, boards), Vec::<String>::new(), "that was before the other bulletin came");
    b.run(10 * MIN);
    let Some(Frame::Beacon { boards, .. }) = b.m.lock().unwrap().sent.iter().rev().find_map(|f| Frame::decode(f).filter(|f| matches!(f, Frame::Beacon { .. }))) else { panic!() };
    assert_eq!(sum(&mut b, boards), ["Q4DD"]);
    let Bench { r, now, dir, .. } = b;
    drop(r);
    let s = Settings::read(&EXAMPLE.replace("N0CALL", "Q1AA").replace("station-data", dir.to_str().unwrap())).unwrap();
    let r = Radio::<Spy, _>::new(s, RigCtl::new("127.0.0.1:1", 7_101_000, vec![], "PKTUSB"), 6, now, |_| {}).unwrap();
    let v = r.view();
    assert_eq!(of(&v).0, q2);
    assert_eq!(v.bulletins.iter().find(|x| x.from == "Q3CC").unwrap().has, q2);
    assert_eq!(lines(&v, "Q2BB has the bulletin from Q1AA: Antenna party"), 1, "from the old log only");
    drop(r);
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_restart_starts_switched_off_and_keeps_everything() {
    let mut b = Bench::new("restart");
    b.r.send(c("Q3CC"), "long way").unwrap();
    b.r.post("kept").unwrap();
    b.on();
    let msg = Msg { kind: Kind::Private, attempt: 0, origin: c("Q2BB"), num: 9, created: 500 * 60, dst: c("Q1AA"), path: vec![c("Q2BB").code()], body: b"for you".to_vec() };
    b.hear(&Frame::Data { from: c("Q2BB"), to: c("Q1AA"), msg: msg.clone() });
    b.run(MIN);
    let text = |b: &Bench| { let mut v: Vec<_> = b.r.view().messages.iter().map(|m| (m.text.clone(), m.mine)).collect(); v.sort(); v };
    let before = text(&b);
    assert_eq!(before, [("for you".to_string(), false), ("long way".to_string(), true)]);
    let s = Settings::read(&EXAMPLE.replace("N0CALL", "Q1AA").replace("station-data", b.dir.to_str().unwrap())).unwrap();
    let rig = || RigCtl::new("127.0.0.1:1", 7_101_000, vec![], "PKTUSB");
    assert!(Radio::<Spy, _>::new(s.clone(), rig(), 6, b.now, |_| {}).is_err(), "two programs on one folder");
    let held = b.r.run.node.held();
    let Bench { r, now, dir, .. } = b;
    drop(r); // no goodbye, as in a power cut
    let mut r = Radio::<Spy, _>::new(s, rig(), 6, now, |_| {}).unwrap();
    let m: Arc<Mutex<Shared>> = Default::default();
    r.plug(Spy(m.clone()));
    let v = r.view();
    assert!(!v.tx.unwrap().on && v.bulletins.iter().any(|b| b.text == "kept"));
    // the sender didn't hear our receipt and repeats itself
    m.lock().unwrap().ev.push(Event::Heard { frame: Frame::Data { from: c("Q2BB"), to: c("Q1AA"), msg }.encode(), snr: 5.0, mended: 0 });
    (0..6000).for_each(|i| r.step(now + i * 100, 100));
    let mut after: Vec<_> = r.view().messages.iter().map(|m| (m.text.clone(), m.mine)).collect();
    after.sort();
    assert_eq!(after, before);
    assert_eq!((r.run.node.held(), held), (1, 1), "the message still to be sent");
    assert!(m.lock().unwrap().sent.is_empty());
    fs::remove_dir_all(dir).unwrap();
}

/// After a restart the page still shows who was heard and what happened, and a message goes straight to a station heard before.
#[test]
fn a_restart_remembers_who_was_heard() {
    let mut b = Bench::new("remember");
    b.on();
    b.r.send(c("Q2BB"), "Howdy").unwrap();
    b.r.switch(false).unwrap();
    let hears_me = Frame::Beacon { from: c("Q2BB"), grid: 0, flags: 3, seq: 1, boards: 9, heard: vec![openqtc_core::wire::Heard { code: c("Q1AA").code(), snr: -4, age: 0 }], intro: None };
    b.hear(&hears_me);
    // a modem that lets us in and hangs up, again and again, isn't news
    let lines = |b: &Bench| b.r.view().log.len();
    b.run(MIN);
    b.r.unplug("gone".into());
    let n = lines(&b);
    for _ in 0..20 {
        b.r.plug(Spy(b.m.clone()));
        b.run(2 * SEC);
        b.r.unplug("gone".into());
    }
    assert_eq!(lines(&b), n);
    let old = b.r.view();
    let was = old.stations.iter().find(|s| s.call == "Q2BB").unwrap().clone();
    let start = |b: &mut Bench, home: u32, later: u64| {
        let text = EXAMPLE.replace("N0CALL", "Q1AA").replace("station-data", b.dir.to_str().unwrap()).replace("unattended = yes", "unattended = no");
        let mut s = Settings::read(&text).unwrap();
        s.bands[0].home = home;
        b.rig.lock().unwrap().0 = home;
        s.rig = b.addr.clone();
        let ctl = RigCtl::new(&s.rig, home, s.bands[0].channels.clone(), &s.mode);
        // the old one has to let go of the folder first
        let away = Settings::read(&text.replace(b.dir.to_str().unwrap(), b.dir.join("away").to_str().unwrap())).unwrap();
        b.r = Radio::new(away, RigCtl::new("127.0.0.1:1", home, vec![], "PKTUSB"), 1, b.now, |_| {}).unwrap();
        b.now += later;
        b.r = Radio::new(s, ctl, 7, b.now, |c| c.beacon = 3 * MIN).unwrap();
        b.m = Default::default();
        b.r.plug(Spy(b.m.clone()));
    };
    let home = b.r.here.home;
    start(&mut b, home, 10 * MIN);
    let v = b.r.view();
    let is = v.stations.iter().find(|s| s.call == "Q2BB").unwrap();
    assert_eq!((is.last, is.hears_us, is.two_way, is.snr.map(|x| x.round())), (was.last, was.hears_us, was.two_way, was.snr.map(|x| x.round())));
    // the same lines with the same times, then the start
    let line = |e: &openqtc::view::Entry| (e.t, e.way, e.text.clone(), e.snr.map(|x| x.round()));
    let (a, z): (Vec<_>, Vec<_>) = (old.log.iter().map(line).collect(), v.log.iter().map(line).collect());
    assert!(a.iter().any(|e| e.1 == "in" && e.3 == Some(8.0)));
    assert_eq!(z[..a.len()], a[..]);
    assert_eq!((z.len(), z.last().unwrap().2.as_str()), (a.len() + 1, "OpenQTC was started again"));
    assert!(!v.tx.unwrap().on);
    // the lines aren't written to the file a second time
    b.run(MIN);
    let text = fs::read_to_string(b.dir.join("radio.log")).unwrap();
    assert_eq!(text.matches("Q2BB is on the air").count(), 1);
    // the message goes to it without asking around
    b.r.switch(true).unwrap();
    b.run(2 * MIN);
    let sent: Vec<Frame> = b.m.lock().unwrap().sent.iter().filter_map(|x| Frame::decode(x)).collect();
    assert!(sent.iter().any(|f| matches!(f, Frame::Data { to, .. } if *to == c("Q2BB"))), "{sent:?}");
    assert!(!sent.iter().any(|f| matches!(f, Frame::Query { .. })), "{sent:?}");
    // on another home frequency it counts for nothing, nor after a day, nor when the file is damaged
    start(&mut b, 10_141_000, MIN);
    assert!(b.r.view().stations.is_empty());
    start(&mut b, home, MIN);
    fs::write(b.dir.join("heard"), b"junk").unwrap();
    fs::write(b.dir.join("heard.old"), b"junk").unwrap();
    fs::write(b.dir.join("radio.log"), b"junk\n\xff\xfe 2026\n2026-99-99 99:99:99Z in   x\n").unwrap();
    start(&mut b, home, MIN);
    let v = b.r.view();
    assert!(v.stations.is_empty() && v.log.is_empty() && v.messages.len() == 1);
    fs::remove_dir_all(&b.dir).unwrap();
}

/// What docs/RULES.md promises about the settings as they come.
#[test]
fn shipped_settings_are_the_recommended_ones() {
    use openqtc_core::rules::{may_alone, may_send, Sig};
    let text = EXAMPLE.replace("N0CALL", "Q1AA");
    let s = Settings::read(&text).unwrap();
    assert_eq!((s.unattended, s.outside, s.away, s.hourly), (true, false, 30, 10));
    // the same when the lines are left out
    let short: String = text.lines().filter(|l| !["unattended", "outside", "away", "hourly"].iter().any(|k| l.starts_with(k))).map(|l| format!("{l}\n")).collect();
    assert!(!short.contains("\noutside"));
    assert_eq!(Settings::read(&short).unwrap(), s);
    for n in openqtc::bands::names() {
        let b = openqtc::bands::plan(n).unwrap();
        let sig = if b.fm { Sig::Fm } else { Sig::Narrow };
        assert!(may_alone(sig, b.home), "{n} home");
        assert!(b.channels.iter().all(|c| may_send(sig, *c, false)), "{n} channels");
        assert!(b.direct.iter().all(|(f, w)| may_send(if *w { Sig::Wide } else { sig }, *f, false)), "{n} direct");
    }
}

fn conf(dir: &PathBuf, text: &str) -> PathBuf {
    let p = dir.join("station.conf");
    fs::write(&p, text).unwrap();
    p
}

#[test]
fn bands_are_changed_in_the_page_and_saved_with_the_remarks() {
    use openqtc::config;
    let mut b = Bench::new("bands");
    assert!(b.r.set_bands(&["40m"], &[], false).is_err(), "no settings file: can't be changed");
    let text = EXAMPLE.replace("N0CALL", "Q1AA").replace("station-data", b.dir.to_str().unwrap());
    let p = conf(&b.dir, &text);
    b.r.settings_file(p.clone()).unwrap();
    b.on();
    let bands = |b: &Bench| b.r.view().tx.unwrap().bands.iter().map(|(n, k)| format!("{n} {k}")).collect::<Vec<_>>();
    assert_eq!(bands(&b), ["30m 10143.00 kHz", "20m 14097.00 kHz", "40m 7102.75 kHz", "80m 3591.00 kHz"]);
    // refused, and nothing changes: for Extra class, outside the data part, on the band's own channels, no band at all, FM with sideband
    for (on, home) in [(vec!["40m"], vec![("40m", "7010.0")]), (vec!["40m"], vec![("40m", "7130.0")]), (vec!["40m"], vec![("40m", "7102.0")]), (vec![], vec![]), (vec!["40m", "2mfm"], vec![]), (vec!["40m", "70cmfm"], vec![]), (vec!["40m", "40m"], vec![]), (vec!["40m"], vec![("40m", "seven")])] {
        assert!(b.r.set_bands(&on, &home, false).is_err(), "{on:?} {home:?}");
    }
    assert_eq!(fs::read_to_string(&p).unwrap(), text);
    assert!(b.r.view().tx.unwrap().on);
    // another band, not the one in use: transmitting stays on
    b.r.set_bands(&["30m", "40m"], &[("40m", "7101.0")], false).unwrap();
    assert!(b.r.view().tx.unwrap().on);
    assert_eq!(bands(&b), ["30m 10143.00 kHz", "40m 7101.00 kHz"]);
    let new = fs::read_to_string(&p).unwrap();
    assert!(new.contains("bands    = 30m 40m\n") && new.contains("\n40m.home     = 7101.0\n") && new.contains("\n#off 40m.home") == false);
    // every remark is still there
    let remarks = |t: &str| t.lines().filter(|l| l.trim_start().starts_with('#')).map(String::from).collect::<Vec<_>>();
    assert_eq!(remarks(&new), remarks(&text));
    assert_eq!(Settings::read(&new).unwrap().bands.iter().map(|b| b.name.as_str()).collect::<Vec<_>>(), ["30m", "40m"]);
    assert_eq!(fs::read_to_string(p.with_extension("conf.bak")).unwrap(), text);
    // the home frequency in use: off, and the radio goes there only when switched on again
    b.r.set_bands(&["40m", "30m"], &[("30m", "10144.0")], false).unwrap();
    let v = b.r.view().tx.unwrap();
    assert!(!v.on && v.why.unwrap().contains("home frequency") && v.band == "30m");
    b.run(30 * SEC);
    let v = b.r.view().tx.unwrap();
    assert_eq!((v.band.as_str(), v.home.as_str(), v.changing), ("30m", "10144.00 kHz", None));
    b.r.switch(true).unwrap();
    b.run(5 * SEC);
    assert_eq!(b.rig.lock().unwrap().0, 10_144_000);
    // 40m off: its own frequency is kept for later, as a remark
    b.r.set_bands(&["30m"], &[], false).unwrap();
    let t = fs::read_to_string(&p).unwrap();
    assert!(t.contains("\n#off 40m.home     = 7101.0\n") && t.contains("bands    = 30m\n"), "{t}");
    assert_eq!(config::known(&t, false).iter().find(|b| b.name == "40m").unwrap().home, 7_101_000);
    b.r.set_bands(&["30m", "40m"], &[], false).unwrap();
    assert_eq!(bands(&b), ["30m 10144.00 kHz", "40m 7101.00 kHz"]);
    assert!(fs::read_to_string(&p).unwrap().contains("\n40m.home     = 7101.0\n"));
    // and the program reads it back as it was
    let s = Settings::read(&fs::read_to_string(&p).unwrap()).unwrap();
    assert_eq!(s.bands.iter().map(|b| (b.name.as_str(), b.home)).collect::<Vec<_>>(), [("30m", 10_144_000), ("40m", 7_101_000)]);
    b.r.switch(false).unwrap();
    b.off("");
    fs::remove_dir_all(&b.dir).unwrap();
}

#[test]
fn a_home_frequency_outside_the_segments_needs_the_operator() {
    let mut b = Bench::with("custom", "unattended = yes");
    let text = EXAMPLE.replace("N0CALL", "Q1AA").replace("station-data", b.dir.to_str().unwrap());
    let p = conf(&b.dir, &text);
    b.r.settings_file(p.clone()).unwrap();
    let tx = |b: &Bench| b.r.view().tx.unwrap();
    let at = |b: &Bench| b.rig.lock().unwrap().0;
    // inside: it may go on alone
    b.on();
    assert!(tx(&b).may_alone && !tx(&b).here_only);
    // typed the way a radio shows it
    b.r.set_bands(&["40m", "30m"], &[("40m", "7.093.00")], false).unwrap();
    b.r.change_band("40m").unwrap();
    b.run(10 * SEC);
    assert!(fs::read_to_string(&p).unwrap().contains("\n40m.home     = 7093.0\n"));
    b.r.switch(true).unwrap();
    b.run(5 * SEC);
    let t = tx(&b);
    assert!(t.on && !t.may_alone && t.here_only && at(&b) == 7_093_000 && !b.r.run.node.cfg.home_auto);
    // with the operator there it goes on
    for _ in 0..12 {
        b.run(10 * MIN);
        b.r.touch();
    }
    assert!(tx(&b).on && !tx(&b).alone);
    let n = b.sent();
    assert!(n > 0);
    // no sign of them: off, though unattended = yes, and nothing more goes out
    b.run(31 * MIN);
    let why = tx(&b).why.unwrap();
    assert!(!tx(&b).on && why.contains("30 minutes") && why.contains("7093.00 kHz needs an operator"), "{why}");
    let n = b.sent();
    b.run(3 * HOUR);
    assert_eq!(b.sent(), n);
    // "I'm leaving": off at once
    b.r.switch(true).unwrap();
    b.run(5 * SEC);
    b.r.leave();
    b.run(5 * SEC);
    assert!(!tx(&b).on && !tx(&b).alone);
    // the dial is turned: it doesn't come back by itself either
    b.r.switch(true).unwrap();
    b.run(5 * SEC);
    b.rig.lock().unwrap().0 = 7_050_000;
    b.run(5 * SEC);
    assert!(!tx(&b).on && tx(&b).back.is_none());
    b.run(HOUR);
    assert!(!tx(&b).on && at(&b) == 7_050_000);
    // the first 25 kHz: only after the class was changed, and that is saved
    assert!(b.r.set_bands(&["40m"], &[("40m", "7010")], false).unwrap_err().contains("Extra class"));
    b.r.set_bands(&["40m", "30m"], &[("40m", "7010")], true).unwrap();
    let t = fs::read_to_string(&p).unwrap();
    assert!(t.contains("\nclass    = extra  ") && t.contains("\n40m.home     = 7010.0\n"), "{t}");
    let s = Settings::read(&t).unwrap();
    assert!(s.extra && s.bands[0].home == 7_010_000 && b.r.run.node.cfg.extra);
    // back to General: not while a frequency needs Extra
    assert!(b.r.set_bands(&["40m", "30m"], &[], false).is_err() && b.r.extra());
    b.r.set_bands(&["40m", "30m"], &[("40m", "7101.0")], false).unwrap();
    b.run(10 * SEC);
    b.r.switch(true).unwrap();
    b.r.leave();
    b.run(10 * SEC);
    assert!(tx(&b).on && tx(&b).alone && b.r.run.node.cfg.home_auto && !b.r.run.node.cfg.extra);
    assert_eq!(b.m.lock().unwrap().unlocked_use, 0);
    fs::remove_dir_all(&b.dir).unwrap();
}

#[test]
fn frequencies_are_read_as_people_write_them() {
    use openqtc::bands::hz;
    for s in ["7093", "7093.0", "7093.00", "7,093.00", "7.093", "7.093.00", "7.093.000", "7093,00", " 7093 "] {
        assert_eq!(hz(s), Ok(7_093_000), "{s}");
    }
    assert_eq!((hz("14.097.5"), hz("144.240"), hz("7102.75")), (Ok(14_097_500), Ok(144_240_000), Ok(7_102_750)));
    for s in ["709300", "seven", "", "0", "7.093.00.0", "-7093", "nan", "inf", "7.93.0"] {
        assert!(hz(s).is_err(), "{s}");
    }
}

#[test]
fn home_frequencies_offered_are_all_allowed() {
    use openqtc::{bands, config};
    use openqtc_core::rules::{self, Sig};
    for n in bands::names() {
        let p = bands::plan(n).unwrap();
        let r = config::home_ranges(&p);
        let sig = if p.fm { Sig::Fm } else { Sig::Narrow };
        assert!(!r.is_empty() && r.iter().any(|(a, z)| (*a..=*z).contains(&p.home)), "{n}: the plan's own home isn't offered");
        for (a, z) in r {
            assert!(rules::may_alone(sig, a) && rules::may_alone(sig, z) && rules::band(sig, a) == rules::band(sig, p.home), "{n}");
        }
    }
    // and with the operator there: from the band's edge, or 25 kHz above it for General
    let d = |n, extra| config::attended_range(&bands::plan(n).unwrap(), extra).unwrap();
    assert_eq!((d("40m", false), d("40m", true), d("20m", true)), ((7_024_300, 7_122_850), (6_999_300, 7_122_850), (13_999_300, 14_147_850)));
    for n in bands::names() {
        for extra in [false, true] {
            let (a, z) = d(n, extra);
            for home in [a, z] {
                let b = bands::Band { home, channels: bands::plan(n).unwrap().channels.into_iter().filter(|c| c.abs_diff(home) >= 15_000).chain([]).collect(), ..bands::plan(n).unwrap() };
                assert!(!matches!(config::check(&b, extra), Err(e) if e.contains(".home")), "{n} {home}");
            }
        }
    }
    // the 40 m segment is 7100 to 7105 kHz: the dials between the channels at 7099.5 and 7102.0
    assert_eq!(config::home_ranges(&bands::plan("40m").unwrap()), [(7_100_250, 7_101_250), (7_102_750, 7_102_850)]);
}

#[test]
fn the_aprs_frequency_is_refused_everywhere() {
    use openqtc::{bands, config};
    let p = bands::plan("2mfm").unwrap();
    assert!(config::check(&p, false).is_ok());
    let near = |b: &bands::Band| config::check(b, true).unwrap_err();
    for hz in [144_390_000, 144_375_000, 144_405_000] {
        let mut b = p.clone();
        b.home = hz;
        assert!(near(&b).starts_with("2mfm.home: ") && near(&b).contains("APRS"), "{}", near(&b));
        let mut b = p.clone();
        b.channels[0] = hz;
        assert!(near(&b).starts_with("2mfm.channels: ") && near(&b).contains("APRS"));
        let mut b = p.clone();
        b.direct[0].0 = hz;
        assert!(near(&b).starts_with("2mfm.direct: ") && near(&b).contains("APRS"));
        assert!(config::home_ranges(&p).iter().chain(&config::auto_ranges(&p)).all(|(a, z)| !(*a..=*z).contains(&hz)), "offered: {hz}");
    }
    let mut b = p.clone();
    b.home = 144_410_000;
    assert_eq!(config::check(&b, false), Ok(()));
}

#[test]
fn the_packages_own_settings_file_can_take_the_bands_too() {
    use openqtc::{bands, config};
    let text = include_str!("../../tools/partner/example.conf");
    let mut b40 = bands::plan("40m").unwrap();
    b40.home = 7_101_000;
    let new = config::rewrite("bands", text, &[b40, bands::plan("30m").unwrap()]).unwrap();
    // only the bands line changes, and one line is added
    let old: Vec<&str> = text.lines().collect();
    let now: Vec<&str> = new.lines().collect();
    assert_eq!(now.len(), old.len() + 1);
    assert_eq!(now.iter().filter(|l| !old.contains(l)).collect::<Vec<_>>(), [&"bands     = 40m 30m", &"40m.home     = 7101.0"]);
    assert!(config::rewrite("bands", text, &[bands::plan("2mfm").unwrap(), bands::plan("40m").unwrap()]).is_err());
}

#[test]
fn limits_and_cancelling() {
    use openqtc::config;
    let mut b = Bench::new("limits");
    assert!(b.r.set_limits(7, 3).is_err(), "no settings file");
    let text = EXAMPLE.replace("N0CALL", "Q1AA").replace("station-data", b.dir.to_str().unwrap());
    let p = conf(&b.dir, &text);
    b.r.settings_file(p.clone()).unwrap();
    for (own, relay) in [(0, 3), (15, 3), (3, 15)] {
        assert!(b.r.set_limits(own, relay).is_err());
    }
    b.r.set_limits(7, 3).unwrap();
    let new = fs::read_to_string(&p).unwrap();
    let s = Settings::read(&new).unwrap();
    assert_eq!((s.give_up, s.give_up_relay), (7, 3));
    assert_eq!(new.lines().zip(text.lines()).filter(|(a, b)| a != b).count(), 2, "{new}");
    assert!(new.contains("# days until a message of yours"));
    // the settings file of an earlier beta has no such lines yet
    let old: String = include_str!("../../tools/partner/example.conf").lines().filter(|l| !l.starts_with("give_up")).map(|l| format!("{l}\n")).collect();
    let new = config::with(&config::with(&old, "give_up", "7", "relay"), "give_up_relay", "3", "give_up");
    assert!(new.contains("\nrelay     = yes\ngive_up       = 7\ngive_up_relay = 3\n"), "{new}");

    let id = |b: &Bench, t: &str| b.r.view().messages.iter().find(|m| m.text == t).unwrap().clone();
    b.r.send(c("Q9ZZ"), "never mind").unwrap();
    b.r.send(c("Q9ZZ"), "wait for it").unwrap();
    let num = |m: &openqtc::view::Message| m.id.rsplit('/').next().unwrap().parse().unwrap();
    let k = num(&id(&b, "never mind"));
    b.r.cancel(k).unwrap();
    assert!(b.r.cancel(k).is_err());
    assert_eq!((id(&b, "never mind").state, b.r.run.node.held()), ("cancelled", 1));
    b.r.run.node.tidy(b.now + 7 * 24 * HOUR + 2 * MIN);
    b.now += 7 * 24 * HOUR + 2 * MIN;
    b.r.step(b.now, 100);
    let m = id(&b, "wait for it");
    assert_eq!((m.state, m.days, b.r.run.node.held()), ("gave up", Some(7), 0));
    // and after a restart it is still cancelled
    let Bench { r, now, dir, .. } = b;
    drop(r);
    let r = Radio::<Spy, _>::new(Settings { folder: dir.to_str().unwrap().into(), ..s }, RigCtl::new("127.0.0.1:1", 7_101_000, vec![], "PKTUSB"), 6, now, |_| {}).unwrap();
    assert_eq!(r.view().messages.iter().find(|m| m.text == "never mind").unwrap().state, "cancelled");
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn sharing_tells_only_what_it_says() {
    let mut b = Bench::new("sharing");
    let set = |b: &mut Bench, mode: &str, server: &str, login: &str, pw: &str, sched, wait| b.r.set_sharing(|s| s.change(mode, server, login, pw, sched, wait, false));
    assert_eq!(b.r.shares().text(), "null", "nothing without a login");
    assert!(b.r.view().json(0).text().contains("\"sharing\":{\"mode\":\"both\",\"server\":\"u9409243.aka.us-east-1.emqxsl.com\",\"login\":\"\""), "on, waiting for a login");
    assert!(set(&mut b, "both", "a.example", "", "", true, true).is_err(), "no login");
    set(&mut b, "off", "", "", "", true, true).unwrap();
    assert_eq!(b.r.shares().text(), "null");
    b.r.send(c("Q9ZZ"), "SECRETWORDS").unwrap();
    let relayed = Msg { kind: Kind::Private, attempt: 0, origin: c("Q7SEND"), num: 9, created: 500 * 60 - 90, dst: c("Q9ZZ"), path: vec![c("Q2BB").code()], body: b"OTHERWORDS".to_vec() };
    b.on();
    b.hear(&beacon("Q2BB"));
    b.hear(&Frame::Data { from: c("Q2BB"), to: c("Q1AA"), msg: relayed });
    for (mode, server) in [("both", ""), ("loud", "a.example"), ("both", "a.example:0"), ("both", "a b"), ("both", "http://a.example"), ("both", "a.example\nx")] {
        assert!(set(&mut b, mode, server, "me", "pw", true, true).is_err(), "{mode} {server}");
    }
    set(&mut b, "both", "a.example", "me", "pa=ss#word", true, true).unwrap();
    let t = b.r.shares().text();
    assert!(t.contains("\"call\":\"Q1AA\"") && t.contains("\"on\":true") && t.contains("\"khz\":10143") && t.contains("[[\"Q9ZZ\",1,1,"), "{t}");
    assert!(t.contains("\"heard\":[[\"Q2BB\",8,") && t.contains(",\"message\"]]") && t.contains("\"bulletin\":null") && t.contains("\"by\":[[\"Q2BB\",5]]") && t.contains("\"next\":1"), "{t}");
    for no in ["SECRET", "OTHER", "SEND", "ss#word", "a.example"] {
        assert!(!t.contains(no), "{no} in {t}");
    }
    // of a bulletin only when it was posted, and only our own
    b.r.post("HEADLINE\nNEWSTEXT").unwrap();
    let t = b.r.shares().text();
    assert!(t.contains("\"bulletin\":1") && !t.contains("HEADLINE") && !t.contains("NEWSTEXT"), "{t}");
    let own = b.r.run.node.bulletins()[0].num;
    b.r.remove(c("Q1AA"), own).unwrap();
    assert!(b.r.shares().text().contains("\"bulletin\":null"), "a removed one is not news");
    // each of the two choices
    set(&mut b, "both", "a.example", "me", "", false, true).unwrap();
    let t = b.r.shares().text();
    assert!(t.contains("\"next\":null") && t.contains("\"last\":null") && t.contains("Q9ZZ"));
    set(&mut b, "share", "a.example", "me", "", true, false).unwrap();
    let t = b.r.shares().text();
    assert!(t.contains("\"wait\":null") && !t.contains("Q9ZZ") && !t.contains("\"next\":null"));
    // not transmitting: no beacon to announce
    b.r.switch(false).unwrap();
    b.run(SEC);
    assert!(b.r.shares().text().contains("\"next\":null"));
    set(&mut b, "view", "a.example", "me", "", true, true).unwrap();
    assert_eq!(b.r.shares().text(), "null");
    // the password: kept for the same server and login only, never shown, readable only for the owner
    let file = b.dir.join("sharing.conf");
    assert!(fs::read_to_string(&file).unwrap().contains("\npassword = pa=ss#word\n"));
    assert!(set(&mut b, "both", "evil.example", "me", "", true, true).is_err());
    assert!(set(&mut b, "both", "a.example", "you", "", true, true).is_err());
    let page = b.r.view().json(0).text();
    assert!(!page.contains("ss#word") && page.contains("\"password\":true"));
    #[cfg(unix)]
    assert_eq!(std::os::unix::fs::PermissionsExt::mode(&fs::metadata(&file).unwrap().permissions()) & 0o777, 0o600);
    fs::remove_dir_all(&b.dir).unwrap();
}

#[test]
fn the_log_for_others_says_nothing_of_what_messages_say() {
    let mut b = Bench::new("openlog");
    let set = |b: &mut Bench, mode: &str, log| b.r.set_sharing(|s| s.change(mode, "a.example", "me", "pw", true, true, log)).unwrap();
    let msg = |kind, body: &[u8]| Msg { kind, attempt: 0, origin: c("Q7SEND"), num: 9, created: 500 * 60 - 90, dst: c("Q9ZZ"), path: vec![c("Q2BB").code()], body: body.to_vec() };
    let has = |b: &Bench, s: &str| b.r.shares().text().contains(s);
    // off unless switched on, and nothing from before that gets out later
    set(&mut b, "both", false);
    b.on();
    b.hear(&beacon("Q2BB"));
    assert!(has(&b, "\"log\":null"));
    set(&mut b, "both", true);
    assert!(has(&b, "\"log\":[]"));
    b.hear(&Frame::Data { from: c("Q2BB"), to: c("Q1AA"), msg: msg(Kind::Private, b"SECRETWORDS") });
    b.hear(&Frame::Data { from: c("Q2BB"), to: c("Q1AA"), msg: msg(Kind::Receipt, b"") });
    b.hear(&Frame::Invite { from: c("Q2BB"), to: c("Q3CC"), id: 1, channels: [1, 0, 2], size: 4321 });
    b.hear(&Frame::Accept { from: c("Q3CC"), to: c("Q2BB"), id: 1, channel: 1 });
    b.r.send(c("Q2BB"), "HUSHHUSH").unwrap();
    b.run(3 * MIN);
    b.r.switch(false).unwrap();
    b.run(SEC);
    let t = b.r.shares().text();
    for yes in ["\"in\",8,\"Q2BB to Q1AA: a message for Q9ZZ\"", "Q2BB to Q1AA: a receipt for Q9ZZ", "\"Q2BB asks Q3CC to change to channel 1, 0 or 2\"", "Q3CC agrees with Q2BB on channel 1", "\"out\",null,\"Q1AA", "\"info\",null,\"Transmitting switched off"] {
        assert!(t.contains(yes), "{yes} not in {t}");
    }
    for no in ["SECRET", "HUSH", "SEND", "4321", "bytes", "a.example"] {
        assert!(!t.contains(no), "{no} in {t}");
    }
    // our own page still shows all of it
    assert!(b.r.view().json(0).text().contains("message from Q7SEND for Q9ZZ: SECRETWORDS"));
    // the newest 40
    for _ in 0..50 {
        b.hear(&Frame::Accept { from: c("Q3CC"), to: c("Q2BB"), id: 1, channel: 2 });
    }
    assert_eq!(b.r.shares().text().matches("on channel 2").count(), 40);
    // saved, and gone when switched off
    assert!(fs::read_to_string(b.dir.join("sharing.conf")).unwrap().contains("\nlog = yes\n"));
    set(&mut b, "view", true);
    set(&mut b, "both", true);
    assert!(has(&b, "\"log\":[]"));
    // whose log the page shows: a note for the sharing program
    b.r.look(c("Q2BB"));
    assert_eq!(fs::read_to_string(b.dir.join("looking")).unwrap(), "Q2BB");
    b.r.look(c("Q3CC"));
    assert_eq!(fs::read_to_string(b.dir.join("looking")).unwrap(), "Q3CC");
    fs::remove_dir_all(&b.dir).unwrap();
}

#[test]
fn what_the_page_is_refused_is_in_the_log() {
    let mut b = Bench::new("refused");
    b.r.set_sharing(|s| s.change("both", "a.example", "me", "pw", true, true, true)).unwrap();
    b.run(SEC);
    let own = |b: &Bench| b.r.desk.log.iter().map(|e| e.text.clone()).collect::<Vec<_>>().join("\n");
    let fixed = "This radio stays on one frequency (tune = no): change the band in the settings file and on the radio.";
    // the same again counts once, until some time has passed
    for _ in 0..50 {
        b.r.refused("/api/bands", fixed);
    }
    let line = format!("Refused, bands in the settings: {fixed}");
    assert_eq!((own(&b).matches(&line).count(), b.r.shares().text().matches(&line).count()), (1, 1));
    b.run(6 * MIN);
    b.r.refused("/api/bands", fixed);
    assert_eq!(own(&b).matches(&line).count(), 2);
    // a file's name, what was typed and anything about messages: only in one's own log
    for (path, why, others) in [
        ("/api/bands", "Can't read /home/hushname/my-station.conf: gone", "Refused, bands in the settings\""),
        ("/api/bands", "hushtyped is not a frequency in kHz: write it like 7101.0", "Refused, bands in the settings\""),
        ("/api/send", "Q9ZZ: 150 characters at most, this has 4321.", "Refused, message\""),
        ("/api/direct/say", "1 to 2000 letters, please. hushsay", "Refused, in the direct connection\""),
        ("/api/sharing", "hushserver", "Refused, sharing\""),
    ] {
        b.r.refused(path, why);
        assert!(own(&b).contains(why), "{why}");
        assert!(b.r.shares().text().contains(others), "{others}");
    }
    // not one of the page's buttons: nothing, whatever it says
    b.r.refused("/api/hushpath", "No such thing.");
    let t = b.r.shares().text();
    for no in ["hush", "4321", "Q9ZZ"] {
        assert!(!t.contains(no), "{no} in {t}");
    }
    assert!(!own(&b).contains("hushpath") && !own(&b).contains("No such thing"));
    // one line each in the file, also when the reason has more
    b.r.refused("/api/tx", "first\nsecond");
    b.run(SEC);
    let f = fs::read_to_string(b.dir.join("radio.log")).unwrap();
    assert!(f.contains(&line) && f.contains("Refused, transmitting on or off: first second\n"), "{f}");
    // the real thing: the operator asks for a beacon while transmitting is off
    let e = b.r.beacon().unwrap_err();
    b.r.refused("/api/beacon", &e);
    assert!(b.r.shares().text().contains("Refused, beacon now: Transmitting is off."));
    // log sharing off: nothing goes out
    b.r.set_sharing(|s| s.change("both", "a.example", "me", "", true, true, false)).unwrap();
    b.r.refused("/api/tx", "later");
    assert!(own(&b).contains("later") && b.r.shares().text().contains("\"log\":null"));
    fs::remove_dir_all(&b.dir).unwrap();
}

/// Whatever comes from the internet: the station hands it to the page as it is, and does nothing with it.
#[test]
fn nothing_shared_reaches_the_station() {
    let mut b = Bench::new("shared");
    assert_eq!(b.r.shared(), b"null");
    b.r.set_sharing(|s| s.change("both", "a.example", "me", "pw", true, true, false)).unwrap();
    let before = (b.r.view().json(0).text(), b.r.run.node.changes(), b.sent());
    let junk = br#"{"state":"connected","at":1,"stations":[{"t":1,"s":{"call":"Q5EE","on":true,"heard":[["Q1AA",9,1]],"wait":[["Q1AA",3,0,1]]}}]}"#;
    fs::write(b.dir.join("shared.json"), junk).unwrap();
    assert_eq!(b.r.shared(), junk);
    b.r.step(b.now, 0);
    assert_eq!((b.r.view().json(0).text(), b.r.run.node.changes(), b.sent()), before);
    assert!(b.r.view().stations.is_empty());
    fs::remove_dir_all(&b.dir).unwrap();
}

#[test]
fn asking_a_station_for_its_location() {
    let mut b = Bench::new("locate");
    let asked = |b: &Bench| b.m.lock().unwrap().sent.iter().filter(|f| Frame::decode(f).is_some_and(|f| f.asks_place())).count();
    assert!(b.r.locate(c("Q2BB")).is_err(), "transmitting is off");
    b.on();
    b.run(2 * MIN);
    assert!(b.r.locate(c("Q2BB")).is_err(), "not heard");
    b.hear(&Frame::Decline { from: c("Q2BB"), to: c("Q3CC"), id: 1 });
    b.run(MIN);
    let one = |b: &mut Bench| b.r.view().stations.into_iter().find(|s| s.call == "Q2BB").unwrap();
    assert!(one(&mut b).grid.is_none() && one(&mut b).asked.is_none());
    b.r.locate(c("Q2BB")).unwrap();
    b.run(MIN);
    assert!(asked(&b) == 1 && one(&mut b).asked.is_some() && b.r.locate(c("Q2BB")).is_err());
    b.hear(&Frame::Beacon { from: c("Q2BB"), grid: 4567, flags: 3, seq: 1, boards: 0, heard: vec![], intro: None });
    b.run(100);
    assert!(one(&mut b).grid.is_some());
    b.r.switch(false).unwrap();
    b.off("");
    fs::remove_dir_all(&b.dir).unwrap();
}

/// The page suggests a place to meet by whether a station with nobody there may answer on it, and shows by the modem's own
/// figures what has arrived.
#[test]
fn direct_places_and_what_has_arrived() {
    let mut b = Bench::new("direct");
    let text = b.r.view().direct.unwrap().text();
    // 30 m: every channel lies in the segment, and the one meant for direct connections isn't listed twice
    assert_eq!((text.matches("\"auto\":true").count(), text.matches("\"khz\":10147,").count()), (5, 1), "{text}");
    // the whole signal inside the segment, near the channels too
    assert!(text.contains("\"auto\":[[10139.3,10147.85]]"), "{text}");
    b.on();
    b.hear(&beacon("Q2BB"));
    b.run(MIN);
    while b.r.call(c("Q2BB"), 10_147_000, false).is_err() {
        b.run(1000);
    }
    let asked = |b: &Bench| b.m.lock().unwrap().sent.iter().rev().find_map(|f| match Frame::decode(f) { Some(Frame::Direct { id, .. }) => Some(id), _ => None });
    while asked(&b).is_none() {
        b.run(100);
    }
    b.hear(&Frame::Accept { from: c("Q2BB"), to: c("Q1AA"), id: asked(&b).unwrap(), channel: openqtc_core::wire::DIRECT });
    b.run(10_000);
    let say = |b: &Bench, e: Event| b.m.lock().unwrap().ev.push(e);
    say(&b, Event::Connected { caller: "Q1AA".into(), answerer: "Q2BB".into() });
    b.run(5000);
    say(&b, Event::Buffer(0));
    b.run(100);
    let seen = |b: &Bench| b.r.talk.as_ref().unwrap().lines.iter().map(|l| (l.sent, l.mark <= b.r.talk.as_ref().unwrap().arrived)).collect::<Vec<_>>();
    b.r.say("first").unwrap();
    // written by the modem before it had seen the line
    say(&b, Event::Buffer(0));
    b.run(100);
    assert_eq!(seen(&b), [(false, false)]);
    say(&b, Event::Ptt(true));
    b.run(3000);
    say(&b, Event::Ptt(false));
    b.run(100);
    assert_eq!(seen(&b), [(true, false)], "one mark: it went out");
    b.r.say("second").unwrap();
    b.run(3000);
    let second = b.r.run.written - b.r.talk.as_ref().unwrap().lines[0].mark;
    say(&b, Event::Buffer(second as usize));
    b.run(100);
    assert_eq!(seen(&b), [(true, true), (false, false)]);
    b.r.browse().unwrap();
    assert!(b.r.browse().unwrap_err().contains("Still waiting"));
    assert!(b.r.view().direct.unwrap().text().contains("\"want\":{\"id\":null,\"files\":false,\"file\":null,\"there\":false"));
    b.run(3000);
    say(&b, Event::Buffer(0));
    b.run(100);
    assert_eq!(seen(&b), [(true, true), (true, true)]);
    assert!(b.r.view().direct.unwrap().text().contains("\"want\":{\"id\":null,\"files\":false,\"file\":null,\"there\":true"));
    say(&b, Event::Data(openqtc_core::wire::Rec::Listing(vec![]).encode()));
    b.run(200);
    assert!(b.r.view().direct.unwrap().text().contains("\"want\":null"));
    // lost: what wasn't confirmed stays that way
    b.r.say("third").unwrap();
    say(&b, Event::Disconnected);
    b.run(5000);
    assert_eq!(seen(&b), [(true, true), (true, true), (false, false)]);
    fs::remove_dir_all(&b.dir).unwrap();
}

/// The file area: only what lies in the folder, listed in pages, fetched, and the rest fetched later after a break.
#[test]
fn files_to_fetch() {
    use openqtc::{shelf::{self, Shelf}, talk::{Stage, Talk, Want}};
    use openqtc_core::wire::Rec;
    let d = folder("shelf");
    let (here, there) = (d.join("a/files"), d.join("b/files"));
    let s = Shelf(d.join("a/shared"));
    assert!(s.list().is_empty() && s.page(0) == (false, vec![]));
    let big: Vec<u8> = (0..5000u32).map(|i| (i * 7 + i / 256) as u8).collect();
    s.add("../../out.bin", b"x").unwrap();
    assert!(!d.join("out.bin").exists() && s.list().len() == 1);
    s.remove(s.list()[0].num).unwrap();
    s.add("plan.bin", &big).unwrap();
    assert!(s.add("plan.bin", b"other").unwrap_err().contains("already"), "overwritten");
    assert!(s.add("none", b"").is_err() && s.add("huge", &vec![0; 200_001]).is_err());
    // what isn't meant for others stays out of the list
    fs::write(d.join("secret.txt"), "secret").unwrap();
    std::os::unix::fs::symlink(d.join("secret.txt"), s.0.join("link.txt")).unwrap();
    fs::write(s.0.join(".hidden"), "x").unwrap();
    fs::create_dir(s.0.join("folder")).unwrap();
    fs::write(s.0.join("too large"), vec![1; 200_001]).unwrap();
    assert_eq!((s.list().len(), s.page(0).1.len()), (2, 1));
    for i in 0..20 {
        s.add(&format!("z{i:02}"), &[i + 1]).unwrap();
    }
    let ((more, one), (last, two)) = (s.page(0), s.page(1));
    assert!(more && !last && one.len() == 15 && two.len() == 6);
    let mut nums: Vec<u16> = one.iter().chain(&two).map(|f| f.num).collect();
    nums.sort();
    nums.dedup();
    assert_eq!(nums.len(), 21);

    // two ends without a modem between them
    let ends = || (Talk::new("Q2BB".into(), 7_100_000, false, Stage::Up), Talk::new("Q1AA".into(), 7_100_000, false, Stage::Up));
    let list = |t: &mut Talk| {
        t.want = Some((Want::Files(0), 0, 0));
        assert!(t.got(0, Rec::Files { more, files: one.clone() }, &there).is_none() && t.want.is_none());
        t.want = Some((Want::Files(1), 0, 0));
        t.got(0, Rec::Files { more: last, files: two.clone() }, &there);
        assert_eq!(t.files.as_ref().map(|f| (f.0, f.1.len())), Some((false, 21)));
        t.files.as_ref().unwrap().1.iter().find(|f| f.name == "plan.bin").unwrap().num
    };
    // the server, a client; stops after so many pieces
    let run = |a: &mut Talk, b: &mut Talk, pieces: usize| {
        let num = list(b);
        let ask = b.fetch(num, &there).unwrap();
        b.want = Some((Want::File(num), 0, 0));
        let from = if let Rec::Fetch { at, .. } = ask { at } else { panic!() };
        let offer = a.got(0, ask, &here).unwrap();
        assert!(b.got(0, offer, &there).is_none(), "no answer is needed");
        for _ in 0..pieces {
            let Some(p) = a.piece(0) else { break };
            if let Some(r) = b.got(0, p, &there) {
                a.got(0, r, &here);
            }
        }
        from
    };
    let (mut a, mut b) = ends();
    assert_eq!(run(&mut a, &mut b, 3), 0);
    assert!(b.fetch(nums[0], &there).is_err(), "one at a time");
    // someone else's request meanwhile, on the same connection
    let busy = a.got(0, Rec::Fetch { num: nums[0], at: 0, sum: 0 }, &here);
    assert!(matches!(&busy, Some(Rec::Say(s)) if s.starts_with("File: ")));
    b.over("lost", &there);
    assert!(b.coming.as_ref().unwrap().saved.as_ref().unwrap().as_ref().unwrap_err().contains("42%"));
    assert!(shelf::received(&there).is_empty(), "a part looks like a file");
    // the rest
    let (mut a, mut b) = ends();
    assert_eq!(run(&mut a, &mut b, 99), 2100);
    assert_eq!(fs::read(b.coming.as_ref().unwrap().saved.clone().unwrap().unwrap()).unwrap(), big);
    assert_eq!(a.out.as_ref().unwrap().done, Some(true));
    assert!(shelf::part(&there, "Q2BB", "plan.bin", 5000).is_none());
    assert_eq!(shelf::open(&there, "plan.bin"), Some(big.clone()));
    assert!(shelf::open(&there, "../../secret.txt").is_none() && shelf::open(&there, ".parts").is_none());
    // the file changed meanwhile, with the same size: from the start
    let (mut a, mut b) = ends();
    run(&mut a, &mut b, 2);
    b.over("lost", &there);
    s.remove(s.list().iter().find(|e| e.name == "plan.bin").unwrap().num).unwrap();
    assert!(d.join("a/unshared/plan.bin").exists());
    let new: Vec<u8> = big.iter().rev().copied().collect();
    s.add("plan.bin", &new).unwrap();
    let num = s.list().iter().find(|e| e.name == "plan.bin").unwrap().num;
    let (mut a, mut b) = ends();
    b.files = Some((false, s.page(0).1));
    let ask = b.fetch(num, &there).unwrap();
    assert!(matches!(ask, Rec::Fetch { at: 1400, .. }));
    b.want = Some((Want::File(num), 0, 0));
    let offer = a.got(0, ask, &here).unwrap();
    b.got(0, offer, &there);
    while let Some(p) = a.piece(0) {
        b.got(0, p, &there);
    }
    assert_eq!(fs::read(b.coming.as_ref().unwrap().saved.clone().unwrap().unwrap()).unwrap(), new);
    // at 500 Hz only small ones, whichever end is asked; at 2300 Hz any
    s.add("large.bin", &vec![7; 10_001]).unwrap();
    s.add("limit.bin", &vec![7; 10_000]).unwrap();
    for wide in [false, true] {
        let new = |c: &str| Talk::new(c.into(), 7_100_000, wide, Stage::Up);
        let (mut a, mut b) = (new("Q2BB"), new("Q1AA"));
        b.files = Some((false, s.page(0).1));
        for (name, ok) in [("limit.bin", true), ("large.bin", wide)] {
            let num = s.list().iter().find(|e| e.name == name).unwrap().num;
            assert_eq!(b.fetch(num, &there).is_ok(), ok, "{name} {wide}");
            a.out = None;
            assert_eq!(matches!(a.got(0, Rec::Fetch { num, at: 0, sum: 0 }, &here), Some(Rec::Offer { .. })), ok, "{name} {wide}");
        }
    }
    // removed, and a station with an older program
    let r = a.got(0, Rec::Fetch { num: 1, at: 0, sum: 0 }, &here).unwrap();
    a.out = None;
    assert!(matches!(&r, Rec::Say(s) if s.starts_with("File: ")));
    b.want = Some((Want::Files(0), 0, 0));
    b.got(0, Rec::Say("Bulletin FILES/0 isn't here.".into()), &there);
    assert!(b.no_files && b.want.is_none() && b.lines.is_empty());
    // a file nobody asked for still needs the operator
    b.got(0, Rec::Offer { name: "x".into(), size: 9, sum: 1 }, &there);
    assert_eq!(b.coming.as_ref().unwrap().taken, None);
    fs::remove_dir_all(d).unwrap();
}

#[test]
fn blocking_a_station() {
    let mut b = Bench::new("block");
    assert!(b.r.block(c("Q4DD"), true).is_err(), "no settings file");
    let text = EXAMPLE.replace("N0CALL", "Q1AA").replace("station-data", b.dir.to_str().unwrap());
    let p = conf(&b.dir, &text);
    b.r.settings_file(p.clone()).unwrap();
    assert!(b.r.block(c("Q1AA-3"), true).is_err(), "our own");
    b.r.block(c("Q4DD-7"), true).unwrap();
    b.r.block(c("Q3CC"), true).unwrap();
    b.r.block(c("Q3CC"), true).unwrap();
    let s = Settings::read(&fs::read_to_string(&p).unwrap()).unwrap();
    assert_eq!(s.block, [c("Q3CC"), c("Q4DD")]);
    assert_eq!(b.r.run.node.cfg.blocked, s.block);
    b.r.block(c("Q3CC"), false).unwrap();
    b.r.block(c("Q4DD"), false).unwrap();
    let new = fs::read_to_string(&p).unwrap();
    assert!(Settings::read(&new).unwrap().block.is_empty(), "{new}");
    assert!(Settings::read(&format!("{}block = Q3CC no/call\n", text)).is_err());
    // it holds from the start
    let Bench { r, now, dir, .. } = b;
    drop(r);
    let r = Radio::<Spy, _>::new(Settings { folder: dir.to_str().unwrap().into(), ..s }, RigCtl::new("127.0.0.1:1", 7_101_000, vec![], "PKTUSB"), 6, now, |_| {}).unwrap();
    assert_eq!(r.run.node.cfg.blocked, [c("Q3CC"), c("Q4DD")]);
    fs::remove_dir_all(dir).unwrap();
}
