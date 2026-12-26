//! The whole network inside the computer: the operator is one of its stations. No modem, no radio.
use crate::desk::{id, Desk};
use crate::json::J;
use crate::share::{self, Sharing};
use crate::view::*;
use openqtc_core::{call::Call, node::*, place, rng::Rng, wire::{Frame, Key, Kind, Msg}};
use openqtc_sim::world::{Setup, World};

/// No country's call signs start with Q, so these can't be anyone's.
pub fn call(i: usize) -> Call {
    Call::parse(&format!("Q{}{}{}{}", i % 10, (b'A' + (i * 7 % 26) as u8) as char, (b'A' + (i * 11 % 26) as u8) as char, (b'A' + (i % 26) as u8) as char)).unwrap()
}

const N: usize = 16;
const CHAT: [&str; 8] = [
    "Good evening from the back porch",
    "Band is up and down tonight",
    "Did you get my last one?",
    "New vertical is up, 9 radials so far",
    "Net starts at 8, see you there",
    "Copied you fine through the relay",
    "Testing the 500 Hz mode",
    "Thanks for passing that along",
];
const NEWS: [&str; 5] = [
    "Swap meet Saturday\nDoors open at 8. Tables are free, bring a chair.",
    "Repeater maintenance\nThe machine will be off the air Sunday morning for a new power supply.",
    "Antenna party\nWe need four more people to help raise a beam. Lunch is provided.",
    "Net control wanted\nLooking for someone to run the Wednesday net next month.",
    "Solar report\nQuiet conditions expected. Low bands should be good after sunset.",
];

pub struct Demo {
    pub w: World,
    rng: Rng,
    desk: Desk,
    pub speed: f64,
    credit: f64,
    /// Answers other stations will write: when, from, to, text.
    replies: Vec<(u64, usize, Call, String)>,
    next: (u64, u64),
    was: Option<u8>,
}

impl Demo {
    pub fn new(me: Call, seed: u64, start: u64) -> Demo {
        let calls: Vec<Call> = (0..N).map(|i| if i == 0 { me } else { call(i) }).collect();
        let k = std::cell::Cell::new(0);
        let set = Setup { stations: N, seed, fixed: None, on_off: (0.0, 0.0), qrm_home: 1.0, qrm_channels: 0.2, relay: true, boards: true, weak: 8.0 };
        let mut w = World::new(set, |c| {
            c.call = calls[k.get()];
            // sooner than on the air, so that something happens while you look
            c.beacon = 5 * MIN;
            k.set(k.get() + 1);
        });
        (w.watch, w.sent) = (Some(0), Some(vec![]));
        for s in &mut w.st {
            let (x, y) = s.place();
            s.node.cfg.grid = place::grid_at(45.0 - y / 111.0, -112.0 + x / 88.0);
        }
        let mut rng = Rng::new(seed ^ 0x5eed);
        let next = (rng.below(20 * MIN), rng.below(HOUR));
        // the page shows the past hour as past
        let mut d = Demo { w, rng, desk: Desk::new(start - 3600), speed: 1.0, credit: 0.0, replies: vec![], next, was: None };
        d.run(HOUR);
        d
    }

    pub fn send(&mut self, to: Call, body: &str) -> Result<(), String> {
        let k = self.w.st[0].node.send(self.w.now, to, body.as_bytes().to_vec()).ok_or("Can't send that: too long, or to yourself.")?;
        self.desk.sent(self.w.now, &Msg { kind: Kind::Private, attempt: 0, origin: k.origin, num: k.num, created: 0, dst: to, path: vec![], body: body.as_bytes().to_vec() });
        Ok(())
    }

    pub fn cancel(&mut self, num: u16) -> Result<(), String> {
        let k = Key { origin: self.w.st[0].node.cfg.call, bulletin: false, num };
        if !self.w.st[0].node.cancel(&k) {
            return Err("That message isn't waiting any more.".into());
        }
        self.desk.cancelled(self.w.now, &k);
        Ok(())
    }

    /// Every third station also shares over the pretend internet, whether we hear it or not.
    pub fn shared(&self) -> Vec<u8> {
        let s = Sharing::default();
        let now = self.w.now;
        let list = self.w.st.iter().enumerate().filter(|(i, _)| i % 3 == 1).map(|(i, st)| {
            let on = share::Now { band: "40m".into(), hz: 7_102_750, on: true, alone: i % 2 == 0, test: false };
            J::O(vec![("t", self.desk.clock(now).into()), ("s", share::out(&s, &st.node, &Default::default(), now, on, |t| self.desk.clock(t)))])
        });
        J::O(vec![("state", "connected".into()), ("at", crate::unix().into()), ("stations", J::A(list.collect()))]).text().into_bytes()
    }

    pub fn post(&mut self, body: &str) -> Result<(), String> {
        if body.len() > self.w.st[0].node.cfg.max_body {
            return Err("Too long.".into());
        }
        let k = self.w.st[0].node.post(self.w.now, body.as_bytes().to_vec());
        let m = self.w.st[0].node.bulletins().iter().find(|b| b.key() == k).cloned().unwrap();
        self.desk.board(&m, self.w.now);
        Ok(())
    }

    /// Lets `ms` of real time pass.
    pub fn pass(&mut self, ms: f64) {
        self.credit += ms * self.speed;
        let n = self.credit.max(0.0) as u64 / 100;
        self.credit -= n as f64 * 100.0;
        self.run(n * 100);
    }

    pub fn run(&mut self, ms: u64) {
        let end = self.w.now + ms;
        while self.w.now < end {
            self.traffic();
            self.w.step();
            self.collect();
        }
    }

    fn traffic(&mut self) {
        let now = self.w.now;
        if now >= self.next.0 {
            self.next.0 = now + 5 * MIN + self.rng.below(20 * MIN);
            let (a, b) = (1 + self.rng.below(N as u64 - 1) as usize, 1 + self.rng.below(N as u64 - 1) as usize);
            if a != b {
                let t = CHAT[self.rng.below(CHAT.len() as u64) as usize];
                self.w.st[a].node.send(now, call(b), t.as_bytes().to_vec());
            }
        }
        if now >= self.next.1 {
            self.next.1 = now + HOUR + self.rng.below(2 * HOUR);
            let a = 1 + self.rng.below(N as u64 - 1) as usize;
            let t = NEWS[self.rng.below(NEWS.len() as u64) as usize];
            self.w.st[a].node.post(now, t.as_bytes().to_vec());
        }
        while let Some(i) = self.replies.iter().position(|r| r.0 <= now) {
            let (_, from, to, t) = self.replies.swap_remove(i);
            self.w.st[from].node.send(now, to, t.into_bytes());
        }
    }

    fn collect(&mut self) {
        let me = self.w.st[0].node.cfg.call;
        for (t, i, ch, f) in std::mem::take(self.w.sent.as_mut().unwrap()) {
            if i == 0 {
                let place = ch.map_or(String::new(), |c| format!(" (on channel {c})"));
                self.desk.line(t, "out", None, format!("{}{place}", explain(&f)));
            }
        }
        for (t, snr, b) in std::mem::take(&mut self.w.heard) {
            if let Some(f) = Frame::decode(&b).map(|f| self.w.st[0].node.named(t, f)) {
                self.desk.line(t, "in", Some(snr), explain(&f));
            }
        }
        let ch = self.w.st[0].channel();
        if ch != self.was {
            self.was = ch;
            self.desk.line(self.w.now, "info", None, ch.map_or("Back on the home frequency".into(), |c| format!("Changed to channel {c}")));
        }
        // what others received, to write answers to our messages
        let mut told = vec![];
        for (t, n) in std::mem::take(&mut self.w.notes) {
            self.desk.note(t, &n);
            if let Note::Confirmed(k) = n {
                told.push(k);
            }
        }
        for k in told {
            if let Some((to, t)) = self.desk.messages.iter().find(|m| m.mine && m.id == id(&k)).map(|m| (m.to.clone(), m.text.clone())) {
                if let Some(i) = self.w.st.iter().position(|s| s.node.cfg.call.to_string() == to) {
                    let short: String = t.chars().take(40).collect();
                    self.replies.push((self.w.now + 20 * SEC + self.rng.below(40 * SEC), i, me, format!("Simulated answer: got \"{short}\"")));
                }
            }
        }
    }

    pub fn view(&self) -> View {
        let (now, n) = (self.w.now, &self.w.st[0].node);
        View {
            mode: "demo",
            me: n.cfg.call.to_string(),
            grid: place::grid_name(n.cfg.grid),
            pos: place::grid_middle(n.cfg.grid),
            now: self.desk.clock(now),
            state: match (self.w.st[0].channel(), self.w.st[0].sending()) {
                (None, false) => "On the home frequency".into(),
                (None, true) => "Sending on the home frequency".into(),
                (Some(c), _) => format!("On channel {c}"),
            },
            ok: true,
            can_send: true,
            speed: Some(self.speed),
            share: Some(self.w.stats.busy_ms as f64 / now.max(1) as f64 * 100.0),
            stations: crate::radio::stations(n, now, |t| self.desk.clock(t)),
            messages: crate::radio::waiting(&self.desk.messages, n, now),
            bulletins: self.desk.bulletins.iter().rev().cloned().collect(),
            log: self.desk.log.iter().cloned().collect(),
            ..Default::default()
        }
    }
}
