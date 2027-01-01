//! Some radios don't answer while they transmit. A question at that moment, or before the modem has let the transmitter go,
//! would hold up the command that ends the transmission.
use openqtc_core::{call::Call, node::*};
use openqtc_modem::{runner::Runner, Event, Modem, Ready, Rig};
use std::sync::{Arc, Mutex};

/// What the two stations have in common: the time, and the sound.
#[derive(Default)]
struct Air {
    now: u64,
    /// Everything that happens later: when, to which station.
    later: Vec<(u64, usize, Event)>,
    /// Transmitter on from, to; to: when the modem really lets it go.
    keyed: [Vec<(u64, u64)>; 2],
    channel: [Option<u8>; 2],
    answering: [bool; 2],
    asked: [Vec<u64>; 2],
    linked: bool,
    faults: Vec<String>,
}
type Shared = Arc<Mutex<Air>>;
impl Air {
    /// A transmission of `ms`, as xara reports it: over when the sound ends, released 100 ms and some later.
    fn key(&mut self, me: usize, at: u64, ms: u64) -> u64 {
        let end = at + ms;
        self.later.extend([(at, me, Event::Ptt(true)), (end, me, Event::Ptt(false))]);
        self.keyed[me].push((at, end + 500));
        end
    }
}

struct Xara(usize, Shared);
impl Modem for Xara {
    fn arm(&mut self, _: bool) {}
    fn answer(&mut self, on: bool) {
        self.1.lock().unwrap().answering[self.0] = on;
    }
    fn broadcast(&mut self, f: &[u8]) {
        let mut a = self.1.lock().unwrap();
        let end = { let t = a.now + 200; a.key(self.0, t, 5000) };
        a.later.push((end, self.0, Event::Sent));
        if a.channel[0] == a.channel[1] {
            a.later.push((end, 1 - self.0, Event::Heard { frame: f.to_vec(), snr: 10.0, mended: 0 }));
        }
    }
    fn connect(&mut self, me: &str, peer: &str) {
        let mut a = self.1.lock().unwrap();
        let end = { let t = a.now + 200; a.key(self.0, t, 2000) };
        if a.channel[0] == a.channel[1] && a.answering[1 - self.0] {
            let end = a.key(1 - self.0, end + 300, 2000);
            a.linked = true;
            for i in 0..2 {
                a.later.push((end, i, Event::Connected { caller: me.into(), answerer: peer.into() }));
            }
        }
    }
    fn write(&mut self, d: &[u8]) {
        let mut a = self.1.lock().unwrap();
        // the sound, and the other one's short confirmation
        let busy = a.keyed.iter().flatten().map(|k| k.1).max().unwrap_or(0).max(a.now);
        let end = a.key(self.0, busy + 800, 4000);
        a.later.extend([(end, 1 - self.0, Event::Data(d.to_vec())), (end, self.0, Event::Buffer(0))]);
        a.key(1 - self.0, end + 300, 700);
    }
    fn disconnect(&mut self) {
        let mut a = self.1.lock().unwrap();
        if std::mem::take(&mut a.linked) {
            let t = a.keyed.iter().flatten().map(|k| k.1).max().unwrap_or(0).max(a.now) + 200;
            let end = a.key(self.0, t, 1000);
            a.later.extend([(end, 0, Event::Disconnected), (end, 1, Event::Disconnected)]);
        }
    }
    fn abort(&mut self) {
        self.disconnect();
    }
    fn events(&mut self) -> Vec<Event> {
        let mut a = self.1.lock().unwrap();
        let now = a.now;
        a.later.sort_by_key(|e| e.0); // stable: what happens at the same moment stays in order
        let (v, rest) = std::mem::take(&mut a.later).into_iter().partition(|e| e.0 <= now && e.1 == self.0);
        a.later = rest;
        v.into_iter().map(|e| e.2).collect()
    }
}

struct Radio(usize, Shared);
impl Radio {
    fn asked(&self, what: &str) {
        let mut a = self.1.lock().unwrap();
        let now = a.now;
        if a.keyed[self.0].iter().any(|k| k.0 <= now && now < k.1) {
            a.faults.push(format!("station {} at {now}: {what} while transmitting", self.0));
        }
        a.asked[self.0].push(now);
    }
}
impl Rig for Radio {
    fn tune(&mut self, c: Option<u8>) {
        self.asked("tuned");
        self.1.lock().unwrap().channel[self.0] = c;
    }
    fn ready(&mut self) -> Ready {
        self.asked("asked");
        Ready::Yes
    }
}

#[test]
fn the_radio_is_left_alone_until_the_transmission_is_really_over() {
    let air = Shared::default();
    let names = ["Q1AA", "Q2BB"].map(|s| Call::parse(s).unwrap());
    let mut st: Vec<_> = (0..2)
        .map(|i| {
            let mut c = Config::new(names[i]);
            c.beacon = 5 * MIN;
            Runner::new(Node::new(c, i as u64, 0), Xara(i, air.clone()), Radio(i, air.clone()), i as u64)
        })
        .collect();
    st.iter_mut().for_each(|s| s.transmit_on(0).unwrap());
    let mut got = vec![];
    let mut moved = false;
    for t in (100..40 * MIN).step_by(100) {
        air.lock().unwrap().now = t;
        if t == 15 * MIN {
            // too long for the home frequency: they agree on a channel, connect there and come back
            st[0].node.send(t, names[1], (0..900).map(|i| b'a' + (i * i % 23) as u8).collect()).unwrap();
        }
        for s in &mut st {
            s.step(t);
            got.extend(std::mem::take(&mut s.node.notes).into_iter().filter_map(|n| match n {
                Note::Arrived(m) => Some(m.body.len()),
                _ => None,
            }));
        }
        moved |= air.lock().unwrap().channel[1].is_some();
    }
    let a = air.lock().unwrap();
    assert!(a.faults.is_empty(), "{:#?}", a.faults);
    assert!(moved && got == [900] && a.channel == [None, None], "{moved} {got:?} {:?}", a.channel);
    // and it is still looked at: somebody may have turned the dial
    for i in 0..2 {
        let gap = a.asked[i].windows(2).map(|w| w[1] - w[0]).max().unwrap();
        assert!(gap < 20 * SEC, "not asked for {gap} ms");
    }
}
