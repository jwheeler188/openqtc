//! What the page shows, the same for the demo and for the radio.
use crate::json::J;
use openqtc_core::place;
use openqtc_core::wire::{Frame, Msg};

#[derive(Clone, Default)]
pub struct Station {
    pub call: String,
    /// "relay" or "aprs".
    pub net: &'static str,
    pub pos: Option<(f64, f64)>,
    pub grid: Option<String>,
    pub snr: Option<f64>,
    /// Seconds since 1970.
    pub last: u64,
    pub hears_us: Option<f64>,
    /// We don't hear it: the neighbour that does.
    pub via: Option<String>,
    /// Its call sign isn't known yet; `call` is made up.
    pub nameless: bool,
    /// More stations in between.
    pub more: bool,
    /// Some only when we have a transmitter.
    pub two_way: Option<bool>,
    pub relay: bool,
    pub attended: bool,
    /// Never leaves the home frequency.
    pub stays: bool,
    pub hears: Vec<(String, f64)>,
    pub note: String,
    /// When we asked it for its location.
    pub asked: Option<u64>,
    pub radio: &'static str,
    /// How the other radio hears the same station.
    pub also: Option<Box<Station>>,
}

#[derive(Clone)]
pub struct Message {
    pub id: String,
    pub from: String,
    pub to: String,
    pub mine: bool,
    pub text: String,
    pub t: u64,
    /// waiting, sent, arrived, gave up, cancelled; "" for one received
    pub state: &'static str,
    /// It went out at least once since the program was started.
    pub aired: bool,
    /// Given up after this many days.
    pub days: Option<u64>,
    /// Who has it now.
    pub via: Option<String>,
    pub net: &'static str,
    /// "hf" or "fm" where there are two radios, else "".
    pub radio: &'static str,
}

#[derive(Clone)]
pub struct Bulletin {
    pub from: String,
    pub id: String,
    pub t: u64,
    pub text: String,
    pub net: &'static str,
    pub radio: &'static str,
    /// Other stations that have it, as far as this one knows, and those that probably have it.
    pub has: Vec<String>,
    pub maybe: Vec<String>,
}

#[derive(Clone)]
pub struct Entry {
    pub radio: &'static str,
    pub n: u64,
    pub t: u64,
    /// in, out, info
    pub way: &'static str,
    pub snr: Option<f64>,
    pub text: String,
}

/// The transmitter's switch, only for a station that has one.
#[derive(Clone)]
pub struct Switch {
    pub on: bool,
    pub sending: bool,
    pub finishing: bool,
    /// Why it went off by itself.
    pub why: Option<String>,
    /// Minutes until it goes on alone again, if nobody touches the radio or the page.
    pub back: Option<u64>,
    pub home: String,
    /// Minutes until the operator counts as gone.
    pub left: Option<u64>,
    /// Nobody is there and it goes on alone; whether it may; minutes used of those allowed in an hour.
    pub alone: bool,
    pub may_alone: bool,
    /// The home frequency is outside the segments for automatic stations: only with an operator.
    pub here_only: bool,
    pub used: f64,
    pub hourly: u64,
    pub band: String,
    /// The bands switched on, with their home frequencies.
    pub bands: Vec<(String, String)>,
    /// The band and home frequency it changes to as soon as nothing is sent.
    pub changing: Option<String>,
    /// When the next beacon is due by itself, and seconds until the operator may ask for one. Only while transmitting.
    pub next_beacon: Option<u64>,
    pub beacon_wait: Option<u64>,
    /// Test mode: beacons every 15 minutes.
    pub test: bool,
}

#[derive(Clone, Default)]
pub struct View {
    /// The radio's name where there are two, "hf" or "fm", and the second one: of it only what is about the radio itself.
    pub radio: &'static str,
    pub second: Option<Box<View>>,
    /// Between the two radios: ready for the page.
    pub gateway: Option<J>,
    /// The switch for the second radio, ready for the page.
    pub other_radio: Option<J>,
    pub tx: Option<Switch>,
    /// Direct connections, ready for the page.
    pub direct: Option<J>,
    /// The bands, for the settings pane.
    pub setup: Option<J>,
    pub mode: &'static str,
    pub me: String,
    pub grid: Option<String>,
    pub pos: Option<(f64, f64)>,
    pub now: u64,
    pub state: String,
    pub ok: bool,
    pub can_send: bool,
    pub speed: Option<f64>,
    pub share: Option<f64>,
    pub stations: Vec<Station>,
    pub messages: Vec<Message>,
    pub bulletins: Vec<Bulletin>,
    pub log: Vec<Entry>,
}

fn pair(p: Option<(f64, f64)>) -> J {
    p.map_or(J::Null, |p| vec![p.0, p.1].into())
}
fn r1(v: f64) -> f64 {
    (v * 10.0).round() / 10.0
}

fn tx(t: &Switch) -> J {
    J::O(vec![
        ("on", t.on.into()),
        ("sending", t.sending.into()),
        ("finishing", t.finishing.into()),
        ("why", t.why.clone().into()),
        ("back", t.back.into()),
        ("home", t.home.clone().into()),
        ("left", t.left.into()),
        ("alone", t.alone.into()),
        ("may_alone", t.may_alone.into()),
        ("here_only", t.here_only.into()),
        ("used", r1(t.used).into()),
        ("hourly", t.hourly.into()),
        ("band", t.band.clone().into()),
        ("bands", J::A(t.bands.iter().map(|(b, k)| J::O(vec![("name", b.clone().into()), ("home", k.clone().into())])).collect())),
        ("changing", t.changing.clone().into()),
        ("next_beacon", t.next_beacon.into()),
        ("beacon_wait", t.beacon_wait.into()),
        ("test", t.test.into()),
    ])
}

impl View {
    /// What is about one radio.
    fn own(&self) -> J {
        J::O(vec![
            ("id", self.radio.into()),
            ("ok", self.ok.into()),
            ("state", self.state.clone().into()),
            ("tx", self.tx.as_ref().map_or(J::Null, tx)),
            ("direct", self.direct.clone().unwrap_or(J::Null)),
            ("setup", self.setup.clone().unwrap_or(J::Null)),
            ("share", self.share.map(r1).into()),
        ])
    }
    fn station(&self, s: &Station) -> J {
        let far = self.pos.zip(s.pos).map(|(a, b)| place::distance(a, b));
        J::O(vec![
            ("call", s.call.clone().into()),
            ("net", s.net.into()),
            ("pos", pair(s.pos)),
            ("grid", s.grid.clone().into()),
            ("km", far.map(|f| f.0.round()).into()),
            ("deg", far.map(|f| f.1.round()).into()),
            ("snr", s.snr.map(r1).into()),
            ("last", s.last.into()),
            ("hears_us", s.hears_us.map(r1).into()),
            ("two_way", s.two_way.into()),
            ("via", s.via.clone().into()),
            ("nameless", s.nameless.into()),
            ("more", s.more.into()),
            ("relay", s.relay.into()),
            ("attended", s.attended.into()),
            ("stays", s.stays.into()),
            ("hears", J::A(s.hears.iter().map(|(c, v)| J::A(vec![c.clone().into(), r1(*v).into()])).collect())),
            ("note", s.note.clone().into()),
            ("asked", s.asked.into()),
            ("radio", s.radio.into()),
            ("also", s.also.as_ref().map_or(J::Null, |a| self.station(a))),
        ])
    }
    /// `since`: the last log line the page has.
    pub fn json(&self, since: u64) -> J {
        J::O(vec![
            ("mode", self.mode.into()),
            ("me", self.me.clone().into()),
            ("grid", self.grid.clone().into()),
            ("pos", pair(self.pos)),
            ("now", self.now.into()),
            ("state", self.state.clone().into()),
            ("ok", self.ok.into()),
            ("can_send", self.can_send.into()),
            ("tx", self.tx.as_ref().map_or(J::Null, tx)),
            ("direct", self.direct.clone().unwrap_or(J::Null)),
            ("setup", self.setup.clone().unwrap_or(J::Null)),
            ("radios", self.second.as_ref().map_or(J::Null, |s| J::A(vec![self.own(), s.own()]))),
            ("second_radio", self.other_radio.clone().unwrap_or(J::Null)),
            ("gateway", self.gateway.clone().unwrap_or(J::Null)),
            ("speed", self.speed.into()),
            ("share", self.share.map(r1).into()),
            ("stations", J::A(self.stations.iter().map(|s| self.station(s)).collect())),
            ("messages", J::A(self.messages.iter().map(|m| J::O(vec![
                ("id", m.id.clone().into()),
                ("from", m.from.clone().into()),
                ("to", m.to.clone().into()),
                ("mine", m.mine.into()),
                ("text", m.text.clone().into()),
                ("t", m.t.into()),
                ("state", m.state.into()),
                ("aired", m.aired.into()),
                ("days", m.days.into()),
                ("via", m.via.clone().into()),
                ("net", m.net.into()),
                ("radio", m.radio.into()),
            ])).collect())),
            ("bulletins", J::A(self.bulletins.iter().map(|b| J::O(vec![
                ("radio", b.radio.into()),
                ("from", b.from.clone().into()),
                ("id", b.id.clone().into()),
                ("t", b.t.into()),
                ("text", b.text.clone().into()),
                ("net", b.net.into()),
                ("has", J::A(b.has.iter().map(|c| c.clone().into()).collect())),
                ("maybe", J::A(b.maybe.iter().map(|c| c.clone().into()).collect())),
            ])).collect())),
            ("log", J::A(self.log.iter().filter(|e| e.n > since).map(|e| J::O(vec![
                ("n", e.n.into()),
                ("t", e.t.into()),
                ("way", e.way.into()),
                ("radio", e.radio.into()),
                ("snr", e.snr.map(r1).into()),
                ("text", e.text.clone().into()),
            ])).collect())),
        ])
    }
}

pub fn text(b: &[u8]) -> String {
    String::from_utf8_lossy(b).chars().filter(|c| !c.is_control() || *c == '\n').collect()
}

/// The same for others on the internet: without what a message says, its size, or who wrote it. Every kind of frame is named
/// here, so that a new one can't slip through.
pub fn outline(f: &Frame) -> String {
    match f {
        Frame::Data { from, to, msg } => format!("{from} to {to}: a {} for {}", if msg.kind == openqtc_core::wire::Kind::Receipt { "receipt" } else { "message" }, msg.dst),
        Frame::Invite { size, .. } if *size < 0xFF00 => {
            let t = explain(f);
            t.rsplit_once(" for ").map_or(String::new(), |t| t.0.to_string())
        }
        Frame::Beacon { .. } | Frame::Invite { .. } | Frame::Direct { .. } | Frame::Accept { .. } | Frame::Decline { .. } | Frame::Ack { .. } | Frame::Part { .. } | Frame::Got { .. } | Frame::Query { .. } | Frame::Route { .. } | Frame::Call { .. } | Frame::Post { .. } | Frame::Brief { .. } | Frame::BriefPart { .. } => explain(f),
    }
}

/// One frame in plain words.
pub fn explain(f: &Frame) -> String {
    let m = |m: &Msg| match m.kind {
        openqtc_core::wire::Kind::Receipt => format!("receipt from {} for {}", m.origin, m.dst),
        _ => format!("message from {} for {}: {}", m.origin, m.dst, text(&m.body)),
    };
    match f {
        Frame::Beacon { from, grid, heard, intro, .. } => {
            let new = intro.map_or(String::new(), |(c, g)| format!(", introduces {c}{}", place::grid_name(g).map_or(String::new(), |g| format!(" in {g}"))));
            format!("{from} is on the air{}{}{new}", place::grid_name(*grid).map_or(String::new(), |g| format!(" in {g}")), if heard.is_empty() { String::new() } else { format!(" and lists {} it hears", heard.len()) })
        }
        Frame::Invite { from, to, channels: [a, b, c], size, .. } => {
            let list = if a == b { format!("{a}") } else if b == c || a == c { format!("{a} or {b}") } else { format!("{a}, {b} or {c}") };
            format!("{from} asks {to} to change to channel {list}{}", if *size >= 0xFF00 { " to compare bulletins".into() } else { format!(" for {size} bytes") })
        }
        Frame::Direct { from, to, freq, flags, .. } => format!("{from} asks {to} for a direct connection on {}{}", openqtc_modem::rig::khz(freq.saturating_mul(100)), if flags & openqtc_core::wire::F_WIDE != 0 { ", 2300 Hz" } else { "" }),
        Frame::Accept { from, to, channel: openqtc_core::wire::DIRECT, .. } => format!("{from} agrees with {to}"),
        Frame::Accept { from, to, channel, .. } => format!("{from} agrees with {to} on channel {channel}"),
        Frame::Decline { from, to, id: 0 } => format!("{from} tells {to}: same bulletins, nothing to do"),
        Frame::Decline { from, to, .. } => format!("{from} tells {to}: not now"),
        Frame::Data { from, to, msg } => format!("{from} to {to}: {}", m(msg)),
        Frame::Ack { from, to, ok: true, .. } => format!("{from} to {to}: got it"),
        Frame::Ack { from, to, .. } => format!("{from} to {to}: had that one already"),
        Frame::Part { from, to, part, parts, .. } => format!("{from} to {to}: part {} of {parts} of a message", part + 1),
        Frame::Brief { from, .. } => format!("{from} to a station not known here: a message"),
        Frame::BriefPart { from, part, parts, .. } => format!("{from} to a station not known here: part {} of {parts} of a message", part + 1),
        Frame::Got { from, to, tag: openqtc_core::wire::STAYS, .. } => format!("{from} tells {to}: I can't change my frequency"),
        Frame::Got { from, to, have: 0, .. } => format!("{from} to {to}: no part of that message is here yet"),
        Frame::Got { from, to, have, .. } => {
            let l: Vec<String> = (0..8).filter(|i| have >> i & 1 == 1).map(|i| (i + 1).to_string()).collect();
            format!("{from} to {to}: got part{} {}, send the rest", if l.len() == 1 { "" } else { "s" }, l.join(", "))
        }
        Frame::Query { from, target, .. } => format!("{from} asks: who can reach {target}?"),
        Frame::Route { from, to, .. } if f.asks_place() => format!("{from} asks {to} for its location"),
        Frame::Route { from, to, .. } => format!("{from} tells {to}: I can reach it"),
        Frame::Call { from, channel, secs, .. } => format!("{from} calls everyone to channel {channel} for new bulletins, {secs} seconds"),
        Frame::Post { from, parts: 0, .. } => format!("{from} has sent all its new bulletins"),
        Frame::Post { from, part, parts, .. } => format!("{from} sends a bulletin, part {} of {parts}", part + 1),
    }
}
