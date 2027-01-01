//! Joins the station logic to a modem and a radio. Call `step` about ten times a second with the time in milliseconds.
use crate::{Event, Modem, Ready, Rig};
use openqtc_core::call::Call;
use openqtc_core::node::{Do, Node, MIN, SEC};
use openqtc_core::rng::Rng;
use openqtc_core::wire::{DIRECT, Frame};

/// xara calls a channel busy within 0.1 s but takes 1.5 s to call it clear again (tools/xara-lab, `busy`).
const SETTLE: u64 = 1800;
const LOOK: u64 = 2200;
/// So long the radio is asked nothing after a transmission. The modem says that it is over when the sound ends, and lets the
/// transmitter go a little later. Some radios don't answer while they transmit: a question in between would then hold up the
/// command that ends the transmission.
const REST: u64 = SEC;

/// What happened, for the operator.
#[derive(Clone, Debug)]
pub enum Tale {
    /// Signal, how many damaged copies it was put together from (0: none, read normally), and what it was.
    In(f64, u8, Frame),
    Out(Option<u8>, Frame),
    Other(u8, Vec<u8>),
    Note(String),
}

pub struct Runner<M: Modem, R: Rig> {
    pub node: Node,
    pub modem: M,
    pub rig: R,
    rng: Rng,
    channel: Option<u8>,
    /// As the modem last said. It only speaks when this changes, so tuning must not reset it.
    busy: bool,
    /// When the wait before transmitting is over.
    go: Option<u64>,
    /// A broadcast is with the modem, since when.
    sending: Option<u64>,
    ptt: bool,
    /// When the last transmission ended.
    quiet: u64,
    /// Go to this channel as soon as the radio may be asked again; with three: look which of them are free.
    next: Option<(u8, Option<[u8; 3]>)>,
    linked: bool,
    peer: Option<Call>,
    /// Call this station at this time.
    call: Option<(Call, u64)>,
    scan: Option<([u8; 3], usize, u64, [bool; 3])>,
    home_wanted: bool,
    tidied: u64,
    /// Puts the station's state on disk; false = it failed. Called before anything that depends on it is sent.
    pub save: Option<Box<dyn FnMut(&Node) -> bool + Send>>,
    saved: u64,
    /// Saving failed: nothing more is sent until it works again.
    pub halted: bool,
    /// Transmitting is allowed. Off at the start; only `transmit_on` changes it.
    tx: bool,
    /// Why it was switched off without being asked to.
    pub stopped: Option<String>,
    /// It went off because the radio was found elsewhere.
    pub taken: bool,
    /// Why nothing is sent just now although transmitting is on.
    pub blocked: Option<String>,
    checked: u64,
    answering: bool,
    holding: bool,
    /// Frequency and width of a direct connection.
    direct: (u32, bool),
    /// Bytes on their way in a connection.
    pub buffer: usize,
    /// Bytes written in this connection, and how many of them the other modem has confirmed for certain. `links` counts the
    /// connections, to tell whose figures these are.
    pub written: u64,
    pub arrived: u64,
    pub links: u64,
    /// The latest writes: when, and `written` before them.
    fresh: Vec<(u64, u64)>,
    /// Bits per second in the connection, as last told by the modem.
    pub speed: Option<u32>,
    /// When the transmitter was on lately, and how long it may be on in an hour while nobody is there.
    aired: Vec<(u64, u64)>,
    pub quota: u64,
    /// That time is used up: only connections already agreed go on.
    pub resting: bool,
    /// Broadcasts heard and their signal reports, for the log.
    pub trace: Option<Vec<String>>,
    pub tales: Option<Vec<Tale>>,
}

impl<M: Modem, R: Rig> Runner<M, R> {
    pub fn new(mut node: Node, mut modem: M, rig: R, seed: u64) -> Self {
        node.silence(0, true);
        modem.arm(false);
        Runner {
            node,
            modem,
            rig,
            rng: Rng::new(seed),
            channel: None,
            busy: false,
            go: None,
            sending: None,
            ptt: false,
            quiet: 0,
            next: None,
            linked: false,
            peer: None,
            call: None,
            scan: None,
            home_wanted: false,
            tidied: 0,
            save: None,
            saved: 0,
            halted: false,
            tx: false,
            stopped: None,
            taken: false,
            blocked: None,
            checked: 0,
            answering: false,
            holding: false,
            direct: (0, false),
            buffer: 0,
            written: 0,
            arrived: 0,
            links: 0,
            fresh: vec![],
            speed: None,
            aired: vec![],
            quota: u64::MAX,
            resting: false,
            trace: None,
            tales: None,
        }
    }

    pub fn transmitting(&self) -> bool {
        self.tx
    }
    /// Switched off, but the modem still has something to send or the radio isn't back on the home frequency.
    pub fn finishing(&self) -> bool {
        !self.tx && self.holding
    }
    pub fn channel(&self) -> Option<u8> {
        self.channel
    }
    /// Milliseconds the transmitter was on in the last hour.
    pub fn aired(&self, now: u64) -> u64 {
        self.aired.iter().map(|(a, b)| (*b).min(now).saturating_sub((*a).max(now.saturating_sub(60 * MIN)))).sum()
    }
    /// The radio may be asked something: it isn't transmitting, and the last transmission is really over.
    pub fn listens(&self, now: u64) -> bool {
        !self.ptt && now >= self.quiet + REST
    }
    pub fn on_air(&self) -> bool {
        self.ptt
    }
    pub fn connected(&self) -> Option<Call> {
        self.peer.filter(|_| self.linked)
    }

    /// The operator switches the transmitter on. Fails if the radio can't be put on the home frequency.
    pub fn transmit_on(&mut self, now: u64) -> Result<(), String> {
        if self.tx {
            return Ok(());
        }
        if self.finishing() {
            return Err("Still finishing the last transmission. Try again in a moment.".into());
        }
        self.secure(now);
        if self.halted {
            return Err("Can't save to disk, so nothing may be sent.".into());
        }
        self.rig.hold(true);
        self.rig.tune(None);
        if let Ready::No(s) | Ready::Taken(s) = self.rig.ready() {
            self.rig.hold(false);
            return Err(s);
        }
        (self.tx, self.holding, self.channel, self.stopped, self.blocked, self.checked) = (true, true, None, None, None, now);
        self.taken = false;
        self.modem.arm(true);
        self.node.silence(now, false);
        self.note(now, "transmitting switched on".into());
        self.tell(Tale::Note("Transmitting switched on".into()));
        Ok(())
    }

    /// Nothing new goes to the modem from here on, and a connection is dropped at once.
    pub fn transmit_off(&mut self, now: u64, why: Option<String>) {
        if !self.tx {
            return;
        }
        self.tx = false;
        self.modem.arm(false);
        (self.answering, self.go, self.call, self.scan, self.next, self.blocked) = (false, None, None, None, None, None);
        self.node.silence(now, true);
        let s = format!("Transmitting switched off{}", why.as_ref().map_or(String::new(), |w| format!(": {w}")));
        self.note(now, s.clone());
        self.tell(Tale::Note(s));
        self.stopped = why;
    }

    fn tell(&mut self, t: Tale) {
        if let Some(v) = &mut self.tales {
            v.push(t);
        }
    }

    /// Asks the radio; false = don't transmit now.
    fn rig_ok(&mut self, now: u64) -> bool {
        self.checked = now;
        match self.rig.ready() {
            Ready::Yes => {
                self.blocked = None;
                true
            }
            Ready::No(s) => {
                if self.blocked.is_none() {
                    self.tell(Tale::Note(s.clone()));
                }
                self.blocked = Some(s);
                false
            }
            Ready::Taken(s) => {
                self.rig.hold(false);
                self.transmit_off(now, Some(s));
                self.taken = true;
                false
            }
        }
    }

    fn note(&mut self, now: u64, s: String) {
        if let Some(t) = &mut self.trace {
            t.push(format!("{:8.1} {} {s}", now as f64 / 1000.0, self.node.cfg.call));
        }
    }

    fn tune(&mut self, now: u64, c: Option<u8>) {
        if self.channel != c {
            self.note(now, format!("tunes to {}", c.map_or("home".into(), |c| format!("channel {c}"))));
            self.tell(Tale::Note(match c {
                None => "Back to the home frequency".into(),
                Some(DIRECT) => format!("Changing to {}{}", crate::rig::khz(self.direct.0), if self.direct.1 { ", 2300 Hz" } else { "" }),
                Some(c) => format!("Changing to channel {c}"),
            }));
            self.channel = c;
            self.rig.tune(c);
            self.modem.wide(c == Some(DIRECT) && self.direct.1);
        }
        self.go = None;
    }

    fn act(&mut self, now: u64, d: Do) {
        match d {
            Do::Scan(c) => self.next = Some((c[0], Some(c))),
            Do::Direct { hz, wide } => {
                self.direct = (hz, wide);
                self.rig.direct(hz);
            }
            Do::Tune(Some(c)) => self.next = Some((c, None)),
            Do::Tune(None) => (self.home_wanted, self.next) = (true, None),
            Do::Connect(p) => self.call = Some((p, now + 2 * SEC)),
            // may contain receipts for messages that aren't on disk
            Do::Write(_) if self.halted => self.modem.abort(),
            Do::Write(b) => {
                self.buffer += b.len();
                self.fresh.push((now, self.written));
                self.written += b.len() as u64;
                self.modem.write(&b);
            }
            Do::Disconnect => {
                self.call = None;
                if self.linked {
                    self.modem.disconnect();
                } else {
                    self.modem.abort();
                }
            }
        }
    }

    fn event(&mut self, now: u64, e: Event) {
        match e.clone() {
            Event::Heard { frame, snr, mended } => {
                if self.channel.is_none() || self.node.gathering() {
                    let f = Frame::decode(&frame).map(|f| self.node.named(now, f));
                    self.note(now, format!("hears {snr:.1} dB {f:?}"));
                    if let Some(f) = f {
                        self.tell(Tale::In(snr, mended, f));
                    } else {
                        self.tell(Tale::Other(2, frame.clone()));
                    }
                    self.node.heard(now, &frame, snr);
                }
            }
            Event::Other { kind, frame } => self.tell(Tale::Other(kind, frame)),
            Event::Sent => {
                if self.sending.take().is_some() {
                    self.node.frame_sent(now);
                }
            }
            Event::Busy(b) => self.busy = b,
            Event::Buffer(n) => {
                self.buffer = n;
                // The modem may have written this line before it saw what we gave it a moment ago: leave that out.
                self.fresh.retain(|f| f.0 + 2 * SEC > now);
                let sure = self.fresh.first().map_or(self.written, |f| f.1);
                self.arrived = self.arrived.max(sure.saturating_sub(n as u64));
            }
            Event::Speed(n) => self.speed = Some(n),
            Event::Ptt(on) => {
                if on && self.channel.is_some() && !self.linked && self.answering {
                    self.node.called();
                }
                if on && !self.ptt {
                    self.aired.retain(|a| a.1 + 60 * MIN > now);
                    self.aired.push((now, u64::MAX));
                } else if let (false, Some(a)) = (on, self.aired.last_mut()) {
                    a.1 = a.1.min(now);
                }
                if self.ptt && !on {
                    self.quiet = now;
                }
                self.ptt = on;
            }
            Event::Connected { caller, answerer } => {
                let me = self.node.cfg.call;
                let (a, b) = (Call::parse(&caller), Call::parse(&answerer));
                let calling = a == Some(me);
                self.linked = true;
                self.buffer = 0;
                (self.written, self.arrived) = (0, 0);
                self.links += 1;
                self.fresh.clear();
                self.speed = None;
                if !self.tx {
                    self.modem.abort();
                    return;
                }
                match if calling { b } else { a } {
                    Some(p) if self.channel.is_some() && self.node.expects(p) => {
                        self.note(now, format!("connected with {p}"));
                        self.tell(Tale::Note(format!("Connected with {p}")));
                        self.peer = Some(p);
                        self.call = None;
                        self.node.linked(now, p, calling);
                    }
                    _ => self.modem.disconnect(), // not one of ours
                }
            }
            Event::CallRefused => {
                if let Some(p) = self.peer.filter(|p| self.node.expects(*p)) {
                    self.call = Some((p, now + 2 * SEC));
                }
            }
            Event::Data(d) => {
                if self.linked && self.peer.is_some() {
                    self.node.bytes(now, &d);
                }
            }
            Event::Disconnected | Event::Lost => {
                let lost = e == Event::Lost;
                if self.linked {
                    self.note(now, "disconnected".into());
                }
                let ours = self.peer.take().is_some();
                self.linked = false;
                if ours {
                    self.node.unlinked(now);
                }
                if lost {
                    if let Some(a) = self.aired.last_mut() {
                        a.1 = a.1.min(now);
                    }
                    if self.ptt {
                        self.quiet = now;
                    }
                    (self.sending, self.ptt, self.busy, self.answering) = (None, false, false, false);
                    self.transmit_off(now, Some("the connection to the modem broke".into()));
                }
            }
        }
    }

    pub fn step(&mut self, now: u64) {
        for e in self.modem.events() {
            self.event(now, e);
        }
        if now >= self.tidied + MIN {
            self.tidied = now;
            self.node.tidy(now);
        }
        self.pass(now);
        // Not just before the modem transmits, either. In a call or connection the pauses take up to 1.6 or at least 3.8 seconds.
        let soon = self.sending.is_some() && !self.busy || (self.linked || self.channel.is_some()) && now < self.quiet + 2 * REST;
        if self.tx && self.listens(now) && !soon && now >= self.checked + 3 * SEC {
            self.rig_ok(now);
        }
        // never touch the dial while transmitting or connected
        if self.home_wanted && !self.ptt && self.sending.is_none() {
            if self.linked {
                self.modem.abort();
            } else if self.listens(now) {
                self.home_wanted = false;
                self.scan = None;
                self.tune(now, None);
            }
        }
        if let Some((c, all)) = self.next.filter(|_| self.listens(now)) {
            self.next = None;
            self.tune(now, Some(c));
            if let Some(all) = all {
                self.scan = Some((all, 0, now + SETTLE, [true; 3]));
            }
        }
        if let Some((c, k, since, mut clear)) = self.scan.filter(|_| self.listens(now)) {
            if now >= since {
                clear[k] &= !self.busy;
            }
            self.scan = Some((c, k, since, clear));
            if now >= since + LOOK || !clear[k] {
                if !clear[k] && k < 2 {
                    self.tune(now, Some(c[k + 1]));
                    self.scan = Some((c, k + 1, now + SETTLE, clear));
                } else {
                    for x in &mut clear[k + 1..] {
                        *x = false; // not looked at
                    }
                    self.scan = None;
                    self.tune(now, None);
                    self.node.scanned(now, clear, c);
                }
            }
        }
        if self.holding && !self.tx && !self.home_wanted && self.channel.is_none() && self.listens(now) && self.sending.is_none() && !self.linked {
            self.holding = false;
            self.rig.hold(false);
        }
        // the modem answers calls only while we wait for one; changing this in a connection would end it
        let want = self.tx && self.node.awaits_call() && !self.halted;
        if want != self.answering && !self.linked && (!want || self.next.is_none() && self.listens(now) && self.rig_ok(now)) {
            self.answering = want;
            self.modem.answer(want);
        }
        if let Some((p, t)) = self.call {
            if now >= t && self.next.is_none() && self.listens(now) && !self.busy && !self.halted && !self.resting && self.rig_ok(now) {
                self.call = None;
                self.peer = Some(p);
                self.modem.connect(&self.node.cfg.call.to_string(), &p.to_string());
            }
        }
        self.transmit(now);
    }

    /// Carries out what the station wants done.
    /// Has the transmitter been switched on since then?
    pub fn on_air_since(&self, t: u64) -> bool {
        self.aired.last().is_some_and(|a| a.0 >= t)
    }
    pub fn pass(&mut self, now: u64) {
        self.secure(now);
        self.node.modem_empty = self.buffer == 0;
        for d in self.node.poll(now) {
            self.act(now, d);
        }
    }

    /// Something changed since it was last saved, or saving failed.
    pub fn unsaved(&self) -> bool {
        self.node.changes() != self.saved || self.halted
    }
    /// Saves if anything changed.
    pub fn secure(&mut self, now: u64) {
        if !self.unsaved() {
            return;
        }
        let Some(f) = &mut self.save else { return };
        let ok = f(&self.node);
        self.was_saved(now, ok);
    }
    /// The node as it is now is on disk, or saving it failed.
    pub(crate) fn was_saved(&mut self, now: u64, ok: bool) {
        if ok {
            self.saved = self.node.changes();
        }
        if ok == self.halted {
            self.halted = !ok;
            self.note(now, if ok { "saving works again".into() } else { "CAN'T SAVE: not transmitting".to_string() });
        }
    }

    fn transmit(&mut self, now: u64) {
        self.secure(now);
        self.resting = self.node.cfg.unattended && self.aired(now) >= self.quota;
        if self.halted || !self.tx || self.resting {
            self.go = None;
            return;
        }
        if self.sending.is_some_and(|t| now > t + 10 * MIN) {
            // the modem never got it out (channel always busy, or it was restarted)
            self.sending = None;
            self.node.frame_sent(now);
        }
        if self.channel.is_some() && !self.node.posting() || self.scan.is_some() || self.next.is_some() || self.sending.is_some() || self.ptt || self.busy || !self.node.wants_air(now) {
            self.go = None;
            return;
        }
        match self.go {
            None => {
                let w = if self.node.urgent(now) { 400 + self.rng.below(600) } else { 1500 + self.rng.below(12 * SEC) };
                self.go = Some(now + w);
            }
            Some(t) if t <= now && self.listens(now) => {
                self.go = None;
                if !self.rig_ok(now) {
                    return;
                }
                if let Some(b) = self.node.take_frame(now) {
                    let f = Frame::decode(&b).map(|f| self.node.named(now, f));
                    self.note(now, format!("sends {f:?}"));
                    if let Some(f) = f {
                        self.tell(Tale::Out(self.channel, f));
                    }
                    self.sending = Some(now);
                    self.modem.broadcast(&b);
                }
            }
            _ => {}
        }
    }
}
