//! A station with two radios, as the program runs it: switches, page and files. The radio protocol between several of them is
//! tested in sim/tests/twin.rs and tools/xara-lab/tests/twin.rs.
use openqtc::{config::{self, Settings, EXAMPLE}, disk::Store, radio::Radio, shack::Shack, talk::Stage, view::View};
use openqtc_core::{call::Call, node::*, wire::{Frame, Heard, Kind, Msg}};
use openqtc_modem::{Event, Modem, Ready, Rig};
use std::fs;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

fn c(s: &str) -> Call {
    Call::parse(s).unwrap()
}
/// A modem; joined to another one, each hears the other and they can connect.
#[derive(Default)]
struct Line {
    armed: bool,
    answering: bool,
    sent: Vec<Vec<u8>>,
    bad: usize,
    ev: Vec<Event>,
    peer: Option<Arc<Mutex<Line>>>,
}
#[derive(Clone, Default)]
struct Wire(Arc<Mutex<Line>>);
impl Wire {
    fn hear(&self, f: &Frame) {
        self.0.lock().unwrap().ev.push(Event::Heard { frame: f.encode(), snr: 20.0, mended: 0 });
    }
    fn sent(&self) -> Vec<Frame> {
        self.0.lock().unwrap().sent.iter().filter_map(|b| Frame::decode(b)).collect()
    }
    fn there(&self) -> Option<Arc<Mutex<Line>>> {
        self.0.lock().unwrap().peer.clone()
    }
}
impl Modem for Wire {
    fn arm(&mut self, on: bool) {
        self.0.lock().unwrap().armed = on;
    }
    fn answer(&mut self, on: bool) {
        self.0.lock().unwrap().answering = on;
    }
    fn broadcast(&mut self, f: &[u8]) {
        {
            let mut s = self.0.lock().unwrap();
            s.bad += usize::from(!s.armed);
            s.sent.push(f.to_vec());
            s.ev.push(Event::Sent);
        }
        if let Some(p) = self.there() {
            p.lock().unwrap().ev.push(Event::Heard { frame: f.to_vec(), snr: 20.0, mended: 0 });
        }
    }
    fn connect(&mut self, a: &str, b: &str) {
        let e = Event::Connected { caller: a.into(), answerer: b.into() };
        if let Some(p) = self.there().filter(|p| p.lock().unwrap().answering) {
            p.lock().unwrap().ev.push(e.clone());
            self.0.lock().unwrap().ev.push(e);
        }
    }
    fn write(&mut self, b: &[u8]) {
        if let Some(p) = self.there() {
            p.lock().unwrap().ev.push(Event::Data(b.to_vec()));
        }
        self.0.lock().unwrap().ev.push(Event::Buffer(0));
    }
    fn disconnect(&mut self) {
        if let Some(p) = self.there() {
            p.lock().unwrap().ev.push(Event::Disconnected);
        }
        self.0.lock().unwrap().ev.push(Event::Disconnected);
    }
    fn abort(&mut self) {}
    fn events(&mut self) -> Vec<Event> {
        std::mem::take(&mut self.0.lock().unwrap().ev)
    }
}
/// Answers, unless it is broken.
#[derive(Clone, Default)]
struct Set(Arc<Mutex<bool>>);
impl Rig for Set {
    fn tune(&mut self, _: Option<u8>) {}
    fn ready(&mut self) -> Ready {
        if *self.0.lock().unwrap() { Ready::No("The radio doesn't answer".into()) } else { Ready::Yes }
    }
}

struct Bench {
    s: Option<Shack<Wire, Set>>,
    hf: Wire,
    fm: Wire,
    rigs: [Set; 2],
    now: u64,
    dir: PathBuf,
    conf: PathBuf,
}
const START: u64 = 500 * HOUR;
fn text(dir: &std::path::Path, more: &str) -> String {
    let t = EXAMPLE.replace("N0CALL", "Q1AA").replace("station-data", dir.to_str().unwrap());
    format!("{t}fm.bands = 2mfm\nfm.ports = 8320 8321 8322\nfm.rig = 127.0.0.1:4538\n{more}")
}
impl Bench {
    fn new(name: &str, more: &str) -> Bench {
        let dir = std::env::temp_dir().join(format!("two-test-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let conf = dir.join("station.conf");
        fs::write(&conf, text(&dir, more)).unwrap();
        let mut b = Bench { s: None, hf: Wire::default(), fm: Wire::default(), rigs: Default::default(), now: START, dir, conf };
        b.start();
        b
    }
    fn start(&mut self) {
        self.s = None;
        (self.hf, self.fm) = Default::default();
        let set = Settings::read(&fs::read_to_string(&self.conf).unwrap()).unwrap();
        let mut s = Shack::two(set, self.rigs[0].clone(), self.rigs[1].clone(), self.now, self.now, |_| {}).unwrap();
        s.settings_file(self.conf.clone()).unwrap();
        s.first.plug(self.hf.clone());
        s.fm.as_mut().unwrap().plug(self.fm.clone());
        self.s = Some(s);
    }
    fn s(&mut self) -> &mut Shack<Wire, Set> {
        self.s.as_mut().unwrap()
    }
    fn fm(&mut self) -> &mut Radio<Wire, Set> {
        self.s().fm.as_mut().unwrap()
    }
    fn run(&mut self, ms: u64) {
        for _ in 0..ms / 100 {
            self.now += 100;
            let now = self.now;
            self.s().step(now, 100);
        }
    }
    fn view(&self) -> View {
        self.s.as_ref().unwrap().view()
    }
    /// Whether each radio's transmitter is on.
    fn on(&self) -> (bool, bool) {
        let v = self.view();
        (v.tx.unwrap().on, v.second.unwrap().tx.unwrap().on)
    }
    fn switch(&mut self, hf: bool, fm: bool) {
        self.s().first.switch(hf).unwrap();
        self.fm().switch(fm).unwrap();
        self.run(SEC);
    }
    /// Q2BB is heard on FM, Q3CC on HF, and both hear us.
    fn neighbours(&mut self) {
        self.fm.hear(&beacon("Q2BB"));
        self.hf.hear(&beacon("Q3CC"));
        self.run(SEC);
    }
}
impl Drop for Bench {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}
fn beacon(from: &str) -> Frame {
    Frame::Beacon { from: c(from), grid: 1, flags: 3, seq: 1, boards: 0, heard: vec![Heard { code: c("Q1AA").code(), snr: 20, age: 0 }], intro: None }
}
fn data(from: &str, to: &str, num: u16, body: &str) -> Frame {
    let msg = Msg { kind: Kind::Private, attempt: 0, origin: c(from), num, created: (START / MIN) as u32, dst: c(to), path: vec![c(from).code()], body: body.as_bytes().to_vec() };
    Frame::Data { from: c(from), to: c("Q1AA"), msg }
}
fn carries(w: &Wire, body: &str) -> bool {
    w.sent().iter().any(|f| matches!(f, Frame::Data { msg, .. } if msg.body == body.as_bytes()))
}

#[test]
fn settings_for_a_second_radio() {
    let d = PathBuf::from("x");
    let s = Settings::read(&text(&d, "fm.unattended = no\n2mfm.home = 145550\n")).unwrap();
    let f = s.fm.unwrap();
    assert_eq!((f.bands[0].name.as_str(), f.bands[0].home, f.mode.as_str(), f.modem_ports, f.unattended, f.tune), ("2mfm", 145_550_000, "PKTFM", [8320, 8321, 8322], false, true));
    assert_eq!((f.call, f.grid, f.folder.as_str()), (s.call, s.grid, "x/fm"));
    assert!(s.unattended && s.gateway && s.mode == "PKTUSB");
    assert!(Settings::read(EXAMPLE.replace("N0CALL", "Q1AA").as_str()).unwrap().fm.is_none(), "one radio stays one");
    for (bad, why) in [("fm.bands = 20m", "FM"), ("fm.ports = 8300 8321 8322", "ports"), ("fm.ports = 8320", "ports"), ("fm.rig = 127.0.0.1:4533", "first radio"), ("fm.grid = EM10", "unknown"), ("fm.tune = maybe", "tune"), ("gateway = perhaps", "gateway"), ("fm.rig =", "rig"), ("fm.mode = USB", "mode"), ("2mfm.home = 144390", "APRS")] {
        let k = bad.split(" =").next().unwrap();
        let t: String = text(&d, "").lines().filter(|l| !l.starts_with(k)).map(|l| format!("{l}\n")).collect();
        let e = Settings::read(&format!("{t}{bad}\n")).unwrap_err();
        assert!(e.contains(why), "{bad}: {e}");
    }
    let only = text(&d, "").replace("fm.bands = 2mfm\n", "");
    assert!(Settings::read(&only).unwrap_err().contains("fm.bands"));
    let twice = text(&d, "").replace("bands    = 30m 20m 40m 80m", "bands = 70cmfm").replace("PKTUSB", "PKTFM");
    assert!(Settings::read(&twice).unwrap_err().contains("HF"));
}

#[test]
fn each_radio_has_its_own_switch_and_limits() {
    let mut b = Bench::new("switch", "fm.unattended = no\n");
    b.neighbours();
    b.run(5 * MIN);
    assert!(b.on() == (false, false) && b.hf.sent().is_empty() && b.fm.sent().is_empty(), "off at the start");
    b.switch(false, true);
    b.run(3 * MIN);
    assert!(b.on() == (false, true) && b.hf.sent().is_empty() && !b.fm.sent().is_empty());
    b.switch(true, true);
    b.run(3 * MIN);
    assert!(!b.hf.sent().is_empty());
    assert!(b.s().named("").is_err() && b.s().named("fm").is_ok() && b.s().named("hf").is_ok(), "a request must say which");
    // one radio breaks: the other goes on
    *b.rigs[1].0.lock().unwrap() = true;
    b.run(10 * SEC);
    let v = b.view();
    assert!(v.ok && !v.second.as_ref().unwrap().ok && v.second.unwrap().state.contains("doesn't answer"));
    *b.rigs[1].0.lock().unwrap() = false;
    b.run(10 * SEC);
    // its modem goes away
    b.fm().unplug("gone".into());
    b.run(SEC);
    assert!(b.on().0);
    let w = b.fm.clone();
    b.fm().plug(w);
    b.run(SEC);
    assert_eq!(b.on(), (true, true), "back in time");
    b.fm().unplug("gone".into());
    b.run(40 * SEC);
    assert_eq!(b.on(), (true, false));
    assert!(b.fm().switch(true).is_err(), "without a modem");
    let w = b.fm.clone();
    b.fm().plug(w);
    b.run(SEC);
    assert_eq!(b.on(), (true, false), "only the operator switches it on again");
    b.fm().switch(true).unwrap();
    b.run(SEC);
    // the operator leaves: FM may not go on alone, HF may
    b.run(31 * MIN);
    assert_eq!(b.on(), (true, false));
    assert!(b.view().tx.unwrap().alone);
    b.s().touch();
    b.run(SEC);
    assert!(!b.view().tx.unwrap().alone, "here again, at both");
    assert_eq!((b.hf.0.lock().unwrap().bad, b.fm.0.lock().unwrap().bad), (0, 0));
}

#[test]
fn a_message_from_fm_goes_on_over_hf_and_the_page_says_so() {
    let mut b = Bench::new("cross", "");
    b.neighbours();
    b.switch(true, true);
    b.fm.hear(&data("Q2BB", "Q3CC", 7, "over the hill"));
    b.run(2 * MIN);
    assert!(carries(&b.hf, "over the hill") && !carries(&b.fm, "over the hill"));
    let p = b.view().gateway.unwrap().text();
    assert!(p.contains("over the hill") && p.contains("\"hf\""), "{p}");
    assert!(fs::read_to_string(b.dir.join("passed.log")).unwrap().contains("to HF, Q2BB for Q3CC: over the hill"));
    // ours, to both; each on the right radio, and the page knows which
    b.s().send(c("Q2BB"), "near").unwrap();
    b.s().send(c("Q3CC"), "far").unwrap();
    b.hf.hear(&data("Q3CC", "Q1AA", 3, "hello from afar"));
    b.fm.hear(&data("Q2BB", "Q1AA", 8, "hello next door"));
    b.run(2 * MIN);
    assert!(carries(&b.fm, "near") && !carries(&b.hf, "near") && carries(&b.hf, "far") && !carries(&b.fm, "far"));
    let of = |b: &Bench| ["near", "far", "hello next door", "hello from afar"].map(|t| { let v = b.view(); let m: Vec<_> = v.messages.iter().filter(|m| m.text == t).collect(); assert_eq!(m.len(), 1, "{t}"); m[0].radio });
    assert_eq!(of(&b), ["fm", "hf", "fm", "hf"]);
    let v = b.view();
    let near: Vec<_> = v.stations.iter().map(|s| (s.call.as_str(), s.radio)).collect();
    assert!(near.contains(&("Q2BB", "fm")) && near.contains(&("Q3CC", "hf")), "{near:?}");
    assert!(v.log.windows(2).all(|w| w[0].n < w[1].n) && v.log.iter().any(|e| e.radio == "fm") && v.log.iter().any(|e| e.radio == "hf"));
    // heard on both: once on the page, with both reports
    b.hf.hear(&beacon("Q2BB"));
    b.run(SEC);
    let v = b.view();
    let s: Vec<_> = v.stations.iter().filter(|s| s.call == "Q2BB").collect();
    assert!(s.len() == 1 && s[0].radio == "fm" && s[0].also.as_ref().unwrap().radio == "hf");
    // numbers never given out twice, and one can be taken back whichever radio has it
    let ids: std::collections::HashSet<_> = v.messages.iter().filter(|m| m.mine).map(|m| m.id.clone()).collect();
    assert_eq!(ids.len(), 2);
    for t in ["near", "far"] {
        let id = b.view().messages.iter().find(|m| m.text == t).unwrap().id.rsplit('/').next().unwrap().parse().unwrap();
        b.s().cancel(id).unwrap();
        assert!(b.s().cancel(id).is_err());
    }
    b.run(SEC);
    let mine = |v: &View| v.messages.iter().filter(|m| m.mine).map(|m| m.state).collect::<Vec<_>>();
    assert_eq!(mine(&b.view()), ["cancelled", "cancelled"]);
    // after a restart everything is there, each once, and with its radio
    b.start();
    b.run(SEC);
    assert_eq!(mine(&b.view()), ["cancelled", "cancelled"]);
    assert_eq!(of(&b)[2..], ["fm", "hf"]);
    assert!(b.on() == (false, false));
    let v = b.view();
    assert!(v.stations.iter().any(|s| s.call == "Q2BB" && s.radio == "fm") && v.stations.iter().any(|s| s.call == "Q3CC" && s.radio == "hf"));
    assert!(v.log.iter().filter(|e| e.text.contains("started again")).count() == 1);
}

/// A message that was stopped before any station had it belongs to neither radio.
#[test]
fn one_cancelled_before_it_went_out_has_no_radio() {
    let mut b = Bench::new("never", "");
    b.neighbours();
    b.s().send(c("Q9ZZ"), "never mind").unwrap();
    b.run(SEC);
    let of = |b: &Bench| b.view().messages.iter().find(|m| m.text == "never mind").map(|m| (m.state, m.radio)).unwrap();
    assert_eq!(of(&b), ("waiting", ""));
    let id = b.view().messages[0].id.rsplit('/').next().unwrap().parse().unwrap();
    b.s().cancel(id).unwrap();
    b.run(SEC);
    assert_eq!(of(&b), ("cancelled", ""));
    b.start();
    b.run(SEC);
    assert_eq!(of(&b), ("cancelled", ""));
}

/// The other radio is off, or the operator has closed the gateway: nothing is promised on FM that can't be kept.
#[test]
fn nothing_is_promised_for_a_radio_that_is_off() {
    let mut b = Bench::new("promise", "");
    b.neighbours();
    let asks = |b: &mut Bench, id: u8, who: &str| {
        b.fm.hear(&Frame::Query { from: c("Q2BB"), target: c(who), origin: c("Q2BB").code(), id, hops: 2, cost: 0 });
        b.run(2 * MIN);
        b.fm.sent().iter().filter_map(|f| if let Frame::Route { id: i, cost, .. } = f { (*i == id).then_some(*cost) } else { None }).next()
    };
    b.switch(false, true);
    assert_eq!((asks(&mut b, 1, "Q3CC"), asks(&mut b, 2, "Q9ZZ")), (None, None));
    b.switch(true, true);
    let x = asks(&mut b, 3, "Q3CC");
    assert!(x.is_some_and(|x| x < 200), "{x:?} {:?} {:?}", b.fm.sent(), b.view().log.iter().rev().take(12).map(|e| e.text.clone()).collect::<Vec<_>>());
    assert!(asks(&mut b, 4, "Q9ZZ").unwrap() >= 900, "it would have to look");
    b.s().set_gateway(false).unwrap();
    b.run(10 * SEC);
    assert_eq!(asks(&mut b, 5, "Q3CC"), None);
    // one taken before stays here, ours still goes
    b.fm.hear(&data("Q2BB", "Q3CC", 7, "stays"));
    b.s().send(c("Q3CC"), "mine").unwrap();
    b.run(3 * MIN);
    assert!(carries(&b.hf, "mine") && !carries(&b.hf, "stays"));
    assert!(!Settings::read(&fs::read_to_string(&b.conf).unwrap()).unwrap().gateway, "kept in the file");
    b.s().set_gateway(true).unwrap();
    b.run(3 * MIN);
    assert!(carries(&b.hf, "stays"));
    // HF off: what is for there waits, and goes when it is on
    b.switch(false, true);
    b.fm.hear(&data("Q2BB", "Q3CC", 8, "waits"));
    b.run(5 * MIN);
    assert!(!carries(&b.hf, "waits"));
    b.switch(true, true);
    b.run(3 * MIN);
    assert!(carries(&b.hf, "waits"));
}

/// While FM is off, a message to someone nearby waits for it and isn't asked about on HF.
#[test]
fn a_neighbour_isnt_looked_for_on_hf() {
    let mut b = Bench::new("nearby", "");
    b.neighbours();
    b.switch(true, false);
    b.s().send(c("Q2BB"), "see you").unwrap();
    b.run(30 * MIN);
    assert!(!b.hf.sent().iter().any(|f| matches!(f, Frame::Query { .. } | Frame::Data { .. })), "{:?}", b.hf.sent());
    b.switch(true, true);
    b.neighbours();
    b.run(3 * MIN);
    assert!(carries(&b.fm, "see you") && !carries(&b.hf, "see you"));
}

#[test]
fn strangers_dont_use_up_hf_while_nobody_is_there() {
    let mut b = Bench::new("budget", "");
    b.neighbours();
    b.switch(true, true);
    b.run(31 * MIN);
    assert!(b.view().tx.unwrap().alone);
    b.neighbours();
    for i in 0..80 {
        b.fm.hear(&data("Q2BB", "Q3CC", 100 + i, &format!("number {i}")));
    }
    b.run(20 * MIN);
    let n = (0..80).filter(|i| carries(&b.hf, &format!("number {i}"))).count();
    assert!((5..60).contains(&n), "{n} went out");
    b.s().touch();
    b.neighbours();
    b.run(60 * MIN);
    b.s().touch();
    assert!((0..80).filter(|i| carries(&b.hf, &format!("number {i}"))).count() > n);
}

#[test]
fn each_radios_bands_are_changed_apart() {
    let mut b = Bench::new("bands", "");
    let hf = |b: &Bench| Settings::read(&fs::read_to_string(&b.conf).unwrap()).unwrap();
    b.fm().set_bands(&["70cmfm", "2mfm"], &[("2mfm", "145550")], false).unwrap();
    let s = hf(&b);
    let names = |v: &[openqtc::bands::Band]| v.iter().map(|b| b.name.clone()).collect::<Vec<_>>();
    assert_eq!(names(&s.bands), ["30m", "20m", "40m", "80m"]);
    let f = s.fm.unwrap();
    assert_eq!((names(&f.bands), f.bands[1].home), (vec!["70cmfm".to_string(), "2mfm".into()], 145_550_000));
    b.s().first.set_bands(&["40m"], &[("40m", "7101.0")], true).unwrap();
    b.s().same();
    let s = hf(&b);
    assert!(s.extra && names(&s.bands) == ["40m"] && s.fm.as_ref().unwrap().bands == f.bands, "FM is as it was");
    b.fm().set_bands(&["2mfm"], &[], true).unwrap();
    let s = hf(&b);
    assert!(s.bands[0].home == 7_101_000 && s.fm.unwrap().bands.len() == 1);
    assert!(b.fm().set_bands(&["40m"], &[], true).is_err() && b.s().first.set_bands(&["2mfm"], &[], true).is_err());
    b.s().block(c("Q2BB"), true).unwrap();
    b.s().set_limits(3, 2).unwrap();
    let f = hf(&b).fm.unwrap();
    assert_eq!((f.block, f.give_up, f.give_up_relay), (vec![c("Q2BB")], 3, 2));
    assert!(b.fm().run.node.cfg.expiry == 72 * HOUR && b.fm().run.node.cfg.blocked == [c("Q2BB")]);
}

/// A station that had one radio, of either kind, keeps what it has; and back to one.
#[test]
fn from_one_radio_to_two_and_back() {
    for was_fm in [false, true] {
        let mut b = Bench::new(if was_fm { "was-fm" } else { "was-hf" }, "");
        b.s = None;
        fs::remove_dir_all(&b.dir).unwrap();
        fs::create_dir_all(&b.dir).unwrap();
        let t = EXAMPLE.replace("N0CALL", "Q1AA").replace("station-data", b.dir.to_str().unwrap());
        let t = if was_fm { t.replace("bands    = 30m 20m 40m 80m", "bands = 2mfm").replace("PKTUSB", "PKTFM") } else { t };
        let one = Settings::read(&t).unwrap();
        fs::write(&b.conf, text(&b.dir, "")).unwrap();
        let w = Wire::default();
        let mut r: Radio<Wire, Set> = Radio::new(one.clone(), Set::default(), 1, b.now, |_| {}).unwrap();
        r.plug(w.clone());
        r.post("an old bulletin").unwrap();
        r.send(c("Q3CC"), "still waiting").unwrap();
        w.hear(&beacon("Q2BB"));
        for _ in 0..200 {
            b.now += 100;
            r.step(b.now, 100);
        }
        drop(r);
        b.start();
        b.run(SEC);
        let v = b.view();
        let here = if was_fm { "fm" } else { "hf" };
        assert_eq!(v.bulletins.iter().map(|x| (x.text.as_str(), x.radio)).collect::<Vec<_>>(), [("an old bulletin", here)]);
        assert!(v.stations.iter().any(|s| s.call == "Q2BB" && s.radio == here), "{here}");
        assert!(v.messages.iter().any(|m| m.text == "still waiting" && m.state == "waiting"));
        b.neighbours();
        b.switch(true, true);
        b.run(3 * MIN);
        assert!(carries(&b.hf, "still waiting"));
        b.s().send(c("Q2BB"), "from two").unwrap();
        b.run(SEC);
        b.s = None;
        let r: Radio<Wire, Set> = Radio::new(one, Set::default(), 1, b.now, |_| {}).unwrap();
        assert_eq!(r.view().messages.iter().filter(|m| m.mine).count(), 2);
        assert!(Store::new(b.dir.join("state")).load().unwrap().is_some());
    }
}

/// The switch under Settings: on and off while the program runs, as if it had been started again with the other settings.
#[test]
fn the_second_radio_is_switched_on_and_off_in_the_page() {
    let mut b = Bench::new("toggle", "");
    b.s = None;
    fs::remove_dir_all(&b.dir).unwrap();
    fs::create_dir_all(&b.dir).unwrap();
    let t = EXAMPLE.replace("N0CALL", "Q1AA").replace("station-data", b.dir.to_str().unwrap());
    // as with the package: the page's changes go to another file, with lines only its scripts know
    let mine = b.dir.join("my-station.conf");
    fs::write(&b.conf, &t).unwrap();
    fs::write(&mine, format!("call = Q1AA\nradio = 1035\nbands = 30m 20m 40m 80m   # mine\n2mfm.home = 145550\nsound_in = Some: card # 2\n")).unwrap();
    let mut s: Shack<Wire, Set> = Shack::one(Radio::new(Settings::read(&t).unwrap(), Set::default(), 1, b.now, |_| {}).unwrap());
    s.settings_file(mine.clone()).unwrap();
    s.started_with(b.conf.clone());
    s.first.plug(b.hf.clone());
    b.s = Some(s);
    b.run(SEC);
    let shown = |b: &Bench| b.view().other_radio.unwrap().text();
    assert!(shown(&b).contains("\"on\":false") && shown(&b).contains("8320 8321 8322"), "{}", shown(&b));
    b.s().first.change_band("40m").unwrap();
    b.run(SEC);
    b.s().first.switch(true).unwrap();
    b.s().send(c("Q2BB"), "for a neighbour").unwrap();
    b.s().block(c("Q9XX"), true).unwrap();
    b.run(MIN);
    let last = |b: &Bench| b.view().log.last().unwrap().n;
    let n = last(&b);
    let rig = |_: &Settings, _: bool| Set::default();
    // not with settings that can't be right, and then nothing has changed
    let before = fs::read_to_string(&mine).unwrap();
    for (bad, why) in [(("ports", "8300 8301 8100"), "ports"), (("rig", "127.0.0.1:4533"), "first radio"), (("mode", "USB"), "mode"), (("rig", "x\ncall = Q9ZZ"), "right")] {
        let e = b.s().set_second(true, &[bad], 1, rig).unwrap_err();
        assert!(e.contains(why), "{e}");
    }
    assert!(b.view().second.is_none() && b.view().tx.unwrap().on && fs::read_to_string(&mine).unwrap() == before);
    b.s().set_second(true, &[("mode", "FM"), ("rig", "")], 1, rig).unwrap();
    assert!(b.s().set_second(true, &[], 1, rig).is_err());
    let now = fs::read_to_string(&mine).unwrap();
    assert!(now.contains("second_radio  = yes") && now.contains("fm.mode       = FM") && now.contains("sound_in = Some: card # 2") && now.contains("# mine"), "{now}");
    let v = b.view();
    assert!(!v.tx.as_ref().unwrap().on && !v.second.as_ref().unwrap().tx.as_ref().unwrap().on);
    assert!(v.second.as_ref().unwrap().tx.as_ref().unwrap().home.starts_with("145550"), "its own home frequency");
    assert!(v.log.iter().any(|e| e.n > n && e.text.contains("switched on")) && !v.log.iter().any(|e| e.n > n && e.text.contains("started again")));
    assert!(v.log.windows(2).all(|w| w[0].n < w[1].n));
    // and it works: the message goes to the neighbour on FM
    (b.hf, b.fm) = Default::default();
    let (hf, fm) = (b.hf.clone(), b.fm.clone());
    b.s().first.plug(hf);
    b.fm().plug(fm);
    b.run(SEC);
    assert_eq!(b.view().tx.unwrap().band, "40m", "HF stays where it was");
    b.switch(true, true);
    b.neighbours();
    b.run(3 * MIN);
    assert!(carries(&b.fm, "for a neighbour") && !carries(&b.hf, "for a neighbour"));
    assert!(b.view().setup.unwrap().text().contains("Q9XX"), "still blocked");
    b.s().send(c("Q2BB"), "another").unwrap();
    // off again: all messages stay, its lines too
    b.s().set_second(false, &[], 1, rig).unwrap();
    b.run(SEC);
    let v = b.view();
    assert!(v.second.is_none() && v.gateway.is_none() && !v.tx.unwrap().on);
    assert_eq!(v.messages.iter().filter(|m| m.mine).count(), 2);
    assert!(v.messages.iter().any(|m| m.text == "another" && m.state == "waiting"));
    let now = fs::read_to_string(&mine).unwrap();
    assert!(now.contains("second_radio  = no") && now.contains("fm.mode       = FM"), "{now}");
    assert!(shown(&b).contains("\"mode\":\"FM\""), "{}", shown(&b));
    assert!(Settings::read(&format!("{t}{}", now.lines().filter(|l| l.starts_with("fm.") || l.starts_with("second")).map(|l| format!("{l}\n")).collect::<String>())).unwrap().fm.is_none());
    let w = Wire::default();
    b.s().first.plug(w.clone());
    b.s().first.switch(true).unwrap();
    w.hear(&beacon("Q2BB"));
    b.run(3 * MIN);
    assert!(carries(&w, "another"), "now over HF");
    b.s().set_second(true, &[], 2, rig).unwrap();
    assert!(b.view().second.is_some());
}

/// Someone with FM only reads the HF board at the gateway and puts something on it.
#[test]
fn the_hf_board_from_fm() {
    let mut b = Bench::new("board", "");
    let d = b.dir.with_extension("other");
    let _ = fs::remove_dir_all(&d);
    let t = EXAMPLE.replace("N0CALL", "Q2BB").replace("station-data", d.to_str().unwrap()).replace("bands    = 30m 20m 40m 80m", "bands = 2mfm").replace("PKTUSB", "PKTFM");
    let mut o: Radio<Wire, Set> = Radio::new(Settings::read(&t).unwrap(), Set::default(), 9, b.now, |_| {}).unwrap();
    let w = Wire::default();
    (w.0.lock().unwrap().peer, b.fm.0.lock().unwrap().peer) = (Some(b.fm.0.clone()), Some(w.0.clone()));
    o.plug(w.clone());
    fn both(b: &mut Bench, o: &mut Radio<Wire, Set>, ms: u64) {
        for _ in 0..ms / 100 {
            b.run(100);
            o.step(b.now, 100);
        }
    }
    b.s().first.post("Far\n40 m is open").unwrap();
    b.fm().post("Local\nbreakfast").unwrap();
    b.switch(true, true);
    o.switch(true).unwrap();
    both(&mut b, &mut o, 5 * MIN);
    for _ in 0..20 {
        if o.call(c("Q1AA"), 145_670_000, false).is_ok() {
            break;
        }
        both(&mut b, &mut o, MIN);
    }
    for _ in 0..300 {
        both(&mut b, &mut o, SEC);
        if o.talk.as_ref().is_some_and(|t| t.stage == Stage::Up) {
            break;
        }
    }
    assert!(o.talk.as_ref().is_some_and(|t| t.stage == Stage::Up), "{}", o.view().state);
    assert!(o.post_far("too early").is_err());
    o.browse_far().unwrap();
    both(&mut b, &mut o, 5 * SEC);
    let list = |o: &Radio<Wire, Set>| o.talk.as_ref().unwrap().far.as_ref().unwrap().iter().map(|i| i.title.clone()).collect::<Vec<_>>();
    assert_eq!(list(&o), ["Far"]);
    o.read_far(1).unwrap();
    both(&mut b, &mut o, 5 * SEC);
    assert_eq!(o.talk.as_ref().unwrap().page.as_ref().unwrap().body, b"Far\n40 m is open");
    assert!(o.talk.as_ref().unwrap().want.is_none() && o.read_far(2).is_err());
    // four wishes, three are granted
    for i in 0..4 {
        o.post_far(&format!("Lost dog {i}\nbrown")).unwrap();
        both(&mut b, &mut o, 5 * SEC);
    }
    let said: Vec<String> = o.talk.as_ref().unwrap().lines.iter().filter(|l| !l.mine).map(|l| l.text.clone()).collect();
    assert!(said.len() == 4 && said[2].contains("posted") && said[3].contains("3 bulletins a day"), "{said:?}");
    let v = b.view();
    let far: Vec<_> = v.bulletins.iter().filter(|x| x.radio == "hf").map(|x| (x.from.clone(), x.text.clone())).collect();
    assert!(far.len() == 4 && far.contains(&("Q1AA".into(), "From Q2BB: Lost dog 0\nbrown".into())), "{far:?}");
    assert!(!v.bulletins.iter().any(|x| x.radio == "fm" && x.text.contains("dog")));
    // blocked, or the gateway closed
    b.s().block(c("Q2BB"), true).unwrap();
    o.post_far("again").unwrap();
    both(&mut b, &mut o, 5 * SEC);
    assert!(o.talk.as_ref().unwrap().lines.last().unwrap().text.contains("doesn't take"));
    drop(o);
    // a station without an HF board says so, in words that an older one uses too
    let mut t = openqtc::talk::Talk::new("Q2BB".into(), 0, false, Stage::Up);
    t.want = Some((openqtc::talk::Want::Far, 0, 0));
    assert!(t.got(0, openqtc_core::wire::Rec::Say("Bulletin BOARD/0 isn't here.".into()), &d).is_none() && t.no_far && t.lines.is_empty());
    let _ = fs::remove_dir_all(&d);
}

#[test]
fn rewriting_bands_leaves_the_other_radios_alone() {
    let t = text(&PathBuf::from("x"), "40m.home = 7101.0\n2mfm.home = 145550\n");
    let n = config::rewrite("bands", &t, &[openqtc::bands::plan("30m").unwrap()]).unwrap();
    assert!(n.contains("\n#off 40m.home = 7101.0\n") && n.contains("\n2mfm.home = 145550\n") && n.contains("\nfm.bands = 2mfm\n"), "{n}");
}
