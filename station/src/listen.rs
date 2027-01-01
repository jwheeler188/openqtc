//! Receive only. This opens one port of the modem, the one broadcasts arrive on, and has no way to write to it: `Ear`
//! holds the connection and offers nothing but reading. The modem's command port, with which it could be made to
//! transmit or to answer calls, is never opened.
use crate::aprs::{self, Packet};
use crate::disk::{Line, Log};
use crate::view::*;
use openqtc_core::{call::Call, place, wire::Frame};
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::io::{self, Read};
use std::net::TcpStream;
use std::time::Duration;

mod ear {
    use super::*;
    pub struct Ear(TcpStream);
    impl Ear {
        pub fn open(addr: &str) -> io::Result<Ear> {
            use std::net::ToSocketAddrs;
            let mut last = io::Error::new(io::ErrorKind::NotFound, "no such address");
            for a in addr.to_socket_addrs()? {
                match TcpStream::connect_timeout(&a, Duration::from_secs(5)) {
                    Ok(s) => {
                        s.set_read_timeout(Some(Duration::from_millis(500)))?;
                        return Ok(Ear(s));
                    }
                    Err(e) => last = e,
                }
            }
            Err(last)
        }
        /// None: nothing now.
        pub fn read(&mut self) -> io::Result<Option<Vec<u8>>> {
            let mut b = [0; 4096];
            match self.0.read(&mut b) {
                Ok(0) => Err(io::Error::new(io::ErrorKind::UnexpectedEof, "the modem closed the connection")),
                Ok(n) => Ok(Some(b[..n].to_vec())),
                Err(e) if matches!(e.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut | io::ErrorKind::Interrupted) => Ok(None),
                Err(e) => Err(e),
            }
        }
    }
}
pub use ear::Ear;

/// KISS stream to (type, bytes).
#[derive(Default)]
pub struct Deframer {
    buf: Vec<u8>,
    long: bool,
}
impl Deframer {
    pub fn feed(&mut self, b: &[u8]) -> Vec<(u8, Vec<u8>)> {
        let mut out = vec![];
        for &c in b {
            if c != 0xC0 {
                self.long |= self.buf.len() >= 5000;
                if !self.long {
                    self.buf.push(c);
                }
                continue;
            }
            let f = std::mem::take(&mut self.buf);
            if !std::mem::take(&mut self.long) && f.len() > 1 {
                let mut d = vec![];
                let mut it = f[1..].iter();
                while let Some(&x) = it.next() {
                    d.push(match x {
                        0xDB => match it.next() {
                            Some(0xDC) => 0xC0,
                            Some(0xDD) => 0xDB,
                            Some(&y) => y,
                            None => break,
                        },
                        _ => x,
                    });
                }
                out.push((f[0] & 15, d));
            }
        }
        out
    }
}

/// Everything heard, put together.
pub struct Listener {
    me: Option<Call>,
    grid: u16,
    pub state: String,
    pub ok: bool,
    stations: HashMap<String, Station>,
    messages: VecDeque<Message>,
    bulletins: VecDeque<Bulletin>,
    /// What each station says it hears: short code, dB, when. And whose code it is.
    lists: HashMap<String, HashMap<u16, (f64, u64)>>,
    names: HashMap<u16, (Call, u16)>,
    /// Parts of relay bulletins.
    parts: HashMap<(Call, [u8; 3], bool), (u64, BTreeMap<u8, Vec<u8>>)>,
    log: VecDeque<Entry>,
    n: u64,
    disk: Option<Log>,
}

const KEEP: usize = 500;
/// Seconds an entry in a neighbour list counts.
const FRESH: u64 = 7200;
pub const DAY: u64 = 86400;

impl Listener {
    pub fn new(me: Option<Call>, grid: u16) -> Listener {
        Listener {
            me,
            grid,
            state: "starting".into(),
            ok: false,
            stations: HashMap::new(),
            messages: VecDeque::new(),
            bulletins: VecDeque::new(),
            lists: HashMap::new(),
            names: HashMap::new(),
            parts: HashMap::new(),
            log: VecDeque::new(),
            n: 0,
            disk: None,
        }
    }

    /// Shows what an earlier run heard, and records from now on.
    pub fn record(&mut self, path: &std::path::Path, now: u64) -> io::Result<usize> {
        let (l, old) = Log::open(path, now.saturating_sub(2 * DAY))?;
        for x in &old {
            self.take(x);
        }
        self.disk = Some(l);
        Ok(old.len())
    }

    pub fn status(&mut self, now: u64, ok: bool, s: String) {
        if self.state != s {
            self.line(now, "info", s.clone());
        }
        (self.ok, self.state) = (ok, s);
    }

    fn line(&mut self, t: u64, way: &'static str, text: String) {
        self.n += 1;
        self.log.push_back(Entry { radio: "", n: self.n, t, way, snr: None, text });
        if self.log.len() > KEEP {
            self.log.pop_front();
        }
    }

    pub fn heard(&mut self, now: u64, kind: u8, data: Vec<u8>) {
        let l = (now, kind, data);
        self.take(&l);
        if let Some(Err(e)) = self.disk.as_mut().map(|d| d.add(&l)) {
            self.disk = None;
            self.line(now, "info", format!("Can't write what is heard to disk any more: {e}"));
        }
    }

    fn take(&mut self, (t, kind, data): &Line) {
        if *kind == 0 {
            if let Some(p) = aprs::ax25(data) {
                return self.aprs(*t, p);
            }
        }
        // Reticulum and others use the same broadcasts: a frame must read as ours in full
        if let Some(f) = Frame::decode(data).filter(|_| *kind == 2) {
            return self.relay(*t, f);
        }
        let s: String = data.iter().map(|&b| if (32..127).contains(&b) { b as char } else { '.' }).take(80).collect();
        self.line(*t, "in", format!("{} bytes of something else: {s}", data.len()));
    }

    fn station(&mut self, call: &str, net: &'static str, t: u64) -> &mut Station {
        if self.stations.len() >= 2000 && !self.stations.contains_key(call) {
            let oldest = self.stations.values().min_by_key(|s| s.last).map(|s| s.call.clone());
            self.stations.remove(&oldest.unwrap());
        }
        let s = self.stations.entry(call.into()).or_insert_with(|| Station { call: call.into(), net, ..Default::default() });
        s.last = s.last.max(t);
        s
    }

    fn message(&mut self, m: Message) {
        // the same one again: repeated because no receipt was heard
        let old = self.messages.iter().any(|o| (&o.id, &o.from, &o.to, &o.text) == (&m.id, &m.from, &m.to, &m.text) && m.t.saturating_sub(o.t) < DAY / 2);
        if !old {
            self.messages.push_back(m);
            if self.messages.len() > KEEP {
                self.messages.pop_front();
            }
        }
    }
    fn bulletin(&mut self, b: Bulletin) {
        self.bulletins.retain(|o| (&o.from, &o.id, o.net) != (&b.from, &b.id, b.net));
        self.bulletins.push_back(b);
        if self.bulletins.len() > KEEP {
            self.bulletins.pop_front();
        }
    }

    fn aprs(&mut self, t: u64, p: Packet) {
        let via = if p.path.is_empty() { String::new() } else { format!(" via {}", p.path.join(",")) };
        let what = match (p.kind, &p.to) {
            ("message", Some(to)) => format!("to {to}: {}", p.text),
            ("ack", Some(to)) => format!("tells {to}: got message {}", p.msgno.as_deref().unwrap_or("")),
            ("rej", Some(to)) => format!("tells {to}: refused message {}", p.msgno.as_deref().unwrap_or("")),
            ("bulletin", Some(to)) => format!("bulletin {to}: {}", p.text),
            ("other", _) => p.info.clone(),
            (k, _) => format!("{k}{}{} {}", p.name.as_ref().map_or(String::new(), |n| format!(" {n}")), if p.wx.is_empty() { String::new() } else { format!(" ({})", weather(&p.wx)) }, p.text),
        };
        self.line(t, "in", format!("{}{via}: {}", p.src, what.trim()));
        self.station(&p.src, "aprs", t);
        // an object is a thing of its own, put on the map by the sender
        let own = p.name.is_none();
        let s = self.station(p.name.as_ref().unwrap_or(&p.src), "aprs", t);
        if let Some(pos) = p.pos {
            s.pos = Some(pos);
            s.grid = place::grid_name(place::grid_at(pos.0, pos.1));
        }
        if matches!(p.kind, "position" | "weather" | "status" | "object" | "item") && !(p.text.is_empty() && p.wx.is_empty()) {
            s.note = [weather(&p.wx), p.text.clone(), if own { String::new() } else { format!("placed by {}", p.src) }].into_iter().filter(|x| !x.is_empty()).collect::<Vec<_>>().join(" · ");
        }
        match (p.kind, p.to) {
            ("message", Some(to)) => {
                let mine = self.me.is_some_and(|m| m.to_string() == to.to_uppercase());
                self.message(Message { id: p.msgno.unwrap_or_default(), from: p.src, to, mine, text: p.text, t, state: "", aired: false, days: None, via: None, net: "aprs", radio: "" });
            }
            ("bulletin", Some(to)) => self.bulletin(Bulletin { from: p.src, id: to, t, text: p.text, net: "aprs", has: vec![], maybe: vec![], radio: "" }),
            _ => {}
        }
    }

    fn relay(&mut self, t: u64, f: Frame) {
        let brief = matches!(f, Frame::BriefPart { .. });
        let f = f.named((t / 60) as u32, |m| self.me.into_iter().chain(self.names.get(&u16::from_be_bytes([m[0], m[1]])).map(|n| n.0)).find(|c| c.mark() == m));
        let to = f.to();
        self.line(t, "in", explain(&f));
        for c in [Some(f.from()), f.to(), match &f { Frame::Query { target, .. } => Some(*target), Frame::Data { msg, .. } => Some(msg.origin), _ => None }, match &f { Frame::Data { msg, .. } => Some(msg.dst), _ => None }].into_iter().flatten() {
            self.names.entry(c.code()).and_modify(|n| if n.0 != c { *n = (c, 0) }).or_insert((c, 0));
        }
        if let Frame::Beacon { intro: Some((c, g)), .. } = f {
            self.names.insert(c.code(), (c, g));
        }
        let s = self.station(&f.from().to_string(), "relay", t);
        s.net = "relay";
        match f {
            Frame::Beacon { grid, flags, ref heard, .. } => {
                (s.grid, s.pos) = (place::grid_name(grid), place::grid_middle(grid));
                s.relay = flags & openqtc_core::wire::F_RELAY != 0;
                s.attended = flags & openqtc_core::wire::F_ATTENDED != 0;
                s.stays = flags & openqtc_core::wire::F_STAYS != 0;
                let l = self.lists.entry(f.from().to_string()).or_default();
                l.extend(heard.iter().map(|h| (h.code, (f64::from(h.snr), t.saturating_sub(u64::from(h.age) * 900)))));
                l.retain(|_, v| v.1 + FRESH > t);
            }
            Frame::Data { msg, .. } if msg.kind == openqtc_core::wire::Kind::Private => {
                let mine = self.me == Some(msg.dst);
                self.message(Message { id: msg.num.to_string(), from: msg.origin.to_string(), to: msg.dst.to_string(), mine, text: text(&msg.body), t, state: "", aired: false, days: None, via: None, net: "relay", radio: "" });
            }
            // an empty one in `parts` 0 only says that it's over
            Frame::Post { from, tag, part, parts, body } | Frame::Part { from, tag, part, parts, body, .. } => {
                self.parts.retain(|_, (last, _)| *last + 600 > t);
                let e = self.parts.entry((from, tag, brief)).or_default();
                e.0 = t;
                e.1.insert(part, body);
                if e.1.len() == usize::from(parts) {
                    let b: Vec<u8> = self.parts.remove(&(from, tag, brief)).unwrap().1.into_values().flatten().collect();
                    let m = match to {
                        Some(to) if brief => openqtc_core::wire::Msg::from_brief(&b, from, to, (t / 60) as u32),
                        _ => openqtc_core::wire::Msg::from_bytes(&b),
                    };
                    if let Some(m) = m.as_ref().filter(|m| m.kind == openqtc_core::wire::Kind::Private) {
                        let mine = self.me == Some(m.dst);
                        self.message(Message { id: m.num.to_string(), from: m.origin.to_string(), to: m.dst.to_string(), mine, text: text(&m.body), t, state: "", aired: false, days: None, via: None, net: "relay", radio: "" });
                    }
                    if let Some(m) = m.filter(|m| m.kind == openqtc_core::wire::Kind::Bulletin) {
                        self.bulletin(Bulletin { from: m.origin.to_string(), id: m.num.to_string(), t, text: text(&m.body), net: "relay", has: vec![], maybe: vec![], radio: "" });
                    }
                }
            }
            _ => {}
        }
    }

    pub fn log_after(&self, n: u64) -> Vec<Entry> {
        self.log.iter().filter(|e| e.n > n).cloned().collect()
    }

    pub fn view(&self, now: u64) -> View {
        let mut stations: Vec<Station> = self.stations.values().cloned().collect();
        let here = |c: u16| self.names.get(&c).and_then(|c| self.stations.get(&c.0.to_string())).is_some_and(|s| s.net == "relay" && s.last + FRESH > now);
        let mut far: HashMap<u16, (f64, u64, &String)> = HashMap::new();
        for s in &mut stations {
            let Some((via, l)) = self.lists.get_key_value(&s.call) else { continue };
            for (&c, &(snr, t)) in l.iter().filter(|(_, v)| v.1 + FRESH > now) {
                if let Some(n) = self.names.get(&c) {
                    s.hears.push((n.0.to_string(), snr));
                }
                if s.last + FRESH > now && !here(c) && self.me.is_none_or(|m| m.code() != c) && far.get(&c).is_none_or(|o| (snr, &o.2) > (o.0, &via)) {
                    far.insert(c, (snr, t, via));
                }
            }
        }
        for (c, (snr, t, via)) in far {
            let (call, grid) = self.names.get(&c).map_or((None, 0), |n| (Some(n.0), n.1));
            let old = call.and_then(|c| stations.iter().position(|s| s.call == c.to_string() && s.net == "relay")).map(|i| stations.remove(i));
            let mut s = crate::radio::through(call, c, via.clone(), Some(snr), t, grid);
            if let Some(o) = old.filter(|o| o.pos.is_some()) {
                (s.pos, s.grid) = (o.pos, o.grid);
            }
            stations.push(s);
        }
        stations.sort_by(|a, b| b.last.cmp(&a.last).then(a.call.cmp(&b.call)));
        View {
            mode: "listen",
            me: self.me.map_or(String::new(), |m| m.to_string()),
            grid: place::grid_name(self.grid),
            pos: place::grid_middle(self.grid),
            now,
            state: self.state.clone(),
            ok: self.ok,
            can_send: false,
            stations,
            messages: self.messages.iter().cloned().collect(),
            bulletins: self.bulletins.iter().rev().cloned().collect(),
            log: self.log.iter().cloned().collect(),
            ..Default::default()
        }
    }
}

fn weather(w: &[(&'static str, f64)]) -> String {
    let g = |k: &str| w.iter().find(|x| x.0 == k).map(|x| x.1);
    let mut v = vec![];
    if let Some(t) = g("temp_f") {
        v.push(format!("{t:.0} °F"));
    }
    if let Some(s) = g("wind_mph") {
        v.push(format!("wind {s:.0} mph{}", g("wind_dir").map_or(String::new(), |d| format!(" from {d:.0}°"))));
    }
    if let Some(h) = g("humidity") {
        v.push(format!("humidity {h:.0} %"));
    }
    if let Some(p) = g("pressure_mb") {
        v.push(format!("{p:.0} mb"));
    }
    v.join(", ")
}

/// Reads until `stop`; connects again when the modem goes away.
pub fn run(l: &std::sync::Mutex<Listener>, addr: &str, stop: &std::sync::atomic::AtomicBool) {
    use std::sync::atomic::Ordering::Relaxed;
    let mut wait = 2;
    while !stop.load(Relaxed) {
        let r = (|| -> io::Result<()> {
            let mut e = Ear::open(addr)?;
            l.lock().unwrap().status(crate::unix(), true, format!("Listening to the modem at {addr}"));
            wait = 2;
            let mut d = Deframer::default();
            while !stop.load(Relaxed) {
                if let Some(b) = e.read()? {
                    for (k, f) in d.feed(&b) {
                        l.lock().unwrap().heard(crate::unix(), k, f);
                    }
                }
            }
            Ok(())
        })();
        if let Err(e) = r {
            l.lock().unwrap().status(crate::unix(), false, format!("No modem at {addr}: {e}. Trying again."));
            for _ in 0..wait * 10 {
                if !stop.load(Relaxed) {
                    std::thread::sleep(Duration::from_millis(100));
                }
            }
            wait = (wait * 2).min(30);
        }
    }
}
