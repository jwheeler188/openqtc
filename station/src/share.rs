//! Sharing between testers over the internet: what may leave this station, and the settings for it. The connection itself is
//! made by a separate program, openqtc-share.py: it asks here for `Out`'s few fields, and what it hears from others it puts in
//! a file that only the page shows. Nothing of that reaches the station: it can't change what is sent, or where to.
use crate::json::J;
use openqtc_core::{node::Node, place, wire::Kind};
use crate::view::Entry;
use std::collections::{BTreeMap, VecDeque};
use std::io::{self, Write};
use std::path::Path;

#[derive(Clone, Debug, PartialEq)]
pub struct Sharing {
    /// off, both, share (only send) or view (only look)
    pub mode: String,
    /// host or host:port
    pub server: String,
    pub login: String,
    password: String,
    /// Tell when the next beacon is due.
    pub schedule: bool,
    /// Tell for whom messages wait here, and how many.
    pub waiting: bool,
    /// Show others the log: what was sent and heard, without what messages say. Off unless the operator wants it.
    pub log: bool,
    /// "no" only for tests with a server in this computer.
    tls: bool,
}

/// The testers' own server. It lets nobody in without a login; configure.sh has its name too.
pub const SERVER: &str = "u9409243.aka.us-east-1.emqxsl.com";

/// On while the network is being tested, but nothing goes out before there is a login: setup puts it in when the operator
/// agrees, or they do so on the page.
impl Default for Sharing {
    fn default() -> Self {
        Sharing { mode: "both".into(), server: SERVER.into(), login: String::new(), password: String::new(), schedule: true, waiting: true, log: false, tls: true }
    }
}

pub const FILE: &str = "sharing.conf";
pub const HEARD: &str = "shared.json";
/// Whose log the operator looks at now: the sharing program fetches only that one.
pub const LOOK: &str = "looking";

impl Sharing {
    /// Missing or unreadable: no login, so nothing is shared.
    pub fn read(folder: &Path) -> Sharing {
        let mut s = Sharing::default();
        for l in std::fs::read_to_string(folder.join(FILE)).unwrap_or_default().lines() {
            let Some((k, v)) = l.split_once('=') else { continue };
            let v = v.trim();
            match k.trim() {
                "mode" if ["off", "both", "share", "view"].contains(&v) => s.mode = v.into(),
                "server" => s.server = v.into(),
                "login" => s.login = v.into(),
                "password" => s.password = v.into(),
                "schedule" => s.schedule = v == "yes",
                "waiting" => s.waiting = v == "yes",
                "log" => s.log = v == "yes",
                "tls" => s.tls = v != "no",
                _ => {}
            }
        }
        s
    }

    /// An empty password keeps the old one, but only for the same server and login: it must not go to another server just
    /// because someone at the page changed the address.
    #[allow(clippy::too_many_arguments)]
    pub fn change(&self, mode: &str, server: &str, login: &str, password: &str, schedule: bool, waiting: bool, log: bool) -> Result<Sharing, String> {
        if !["off", "both", "share", "view"].contains(&mode) {
            return Err("Sharing is off, both, share or view.".into());
        }
        if server.is_empty() && mode != "off" {
            return Err("Put in the server you were given, or switch sharing off.".into());
        }
        if login.is_empty() && mode != "off" {
            return Err("Put in the login you were given, or switch sharing off.".into());
        }
        let (host, port) = server.rsplit_once(':').unwrap_or((server, "8883"));
        let fine = !host.is_empty() && host.len() < 254 && host.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'.') && port.parse::<u16>().is_ok_and(|p| p > 0);
        if !(fine || server.is_empty() && mode == "off") {
            return Err("The server is a name such as mqtt.example.org, or name:port.".into());
        }
        if [login, password].iter().any(|s| s.len() > 200 || s.chars().any(char::is_control)) {
            return Err("The login or the password is too long, or has odd characters.".into());
        }
        let same = server == self.server && login == self.login;
        if password.is_empty() && !same && !self.password.is_empty() && !login.is_empty() {
            return Err("Another server or login: type the password again.".into());
        }
        let password = if password.is_empty() && same { self.password.clone() } else { password.into() };
        Ok(Sharing { mode: mode.into(), server: server.into(), login: login.into(), password, schedule, waiting, log, tls: self.tls })
    }

    /// The file holds the password: only for the owner's eyes, from the start.
    pub fn save(&self, folder: &Path) -> io::Result<()> {
        let yes = |b| if b { "yes" } else { "no" };
        let t = format!("# Written by the Settings tab of the page. Holds your password for the server.\nmode = {}\nserver = {}\nlogin = {}\npassword = {}\nschedule = {}\nwaiting = {}\nlog = {}\n{}", self.mode, self.server, self.login, self.password, yes(self.schedule), yes(self.waiting), yes(self.log), if self.tls { "" } else { "tls = no\n" });
        let tmp = folder.join("sharing.new");
        let _ = std::fs::remove_file(&tmp);
        let mut o = std::fs::OpenOptions::new();
        o.write(true).create_new(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
        let mut f = o.open(&tmp)?;
        f.write_all(t.as_bytes())?;
        f.sync_all()?;
        std::fs::rename(tmp, folder.join(FILE))
    }

    /// For the page. The password is never shown again.
    pub fn view(&self) -> J {
        J::O(vec![
            ("mode", self.mode.clone().into()),
            ("server", self.server.clone().into()),
            ("login", self.login.clone().into()),
            ("password", (!self.password.is_empty()).into()),
            ("schedule", self.schedule.into()),
            ("waiting", self.waiting.into()),
            ("log", self.log.into()),
        ])
    }

    pub fn sends(&self) -> bool {
        !self.server.is_empty() && !self.login.is_empty() && (self.mode == "both" || self.mode == "share")
    }
}

/// The station's own state, as far as others get to see it.
pub struct Now {
    pub band: String,
    /// Dial, Hz.
    pub hz: u32,
    pub on: bool,
    pub alone: bool,
    pub test: bool,
}

/// Everything that may leave this station, with `open` the lines made for others. Never a message's text, title, size or sender, nor a place more exact than the
/// grid square. `clock`: milliseconds to seconds since 1970. openqtc-share.py divides it among the topics on the server.
pub fn out(s: &Sharing, n: &Node, open: &VecDeque<Entry>, now: u64, st: Now, clock: impl Fn(u64) -> u64) -> J {
    let recent = n.neighbours(now);
    let near: Vec<_> = n.stations(now).into_iter().filter(|x| recent.contains(&x.call)).take(40).collect();
    let mut wait: BTreeMap<String, (u64, u64, u64)> = BTreeMap::new();
    for m in n.messages_held().filter(|m| m.kind == Kind::Private) {
        let t = clock(u64::from(m.created) * openqtc_core::node::MIN);
        let e = wait.entry(m.dst.to_string()).or_insert((0, 0, t));
        *(if m.origin == n.cfg.call { &mut e.0 } else { &mut e.1 }) += 1;
        e.2 = e.2.min(t);
    }
    let beacons = s.schedule && st.on;
    // only when: not what it says, nor its title
    let news = n.bulletins().iter().filter(|m| m.origin == n.cfg.call && !m.body.is_empty()).map(|m| clock(u64::from(m.created) * openqtc_core::node::MIN)).max();
    J::O(vec![
        ("v", 2u64.into()),
        ("call", n.cfg.call.to_string().into()),
        ("grid", place::grid_name(n.cfg.grid).into()),
        ("ver", env!("CARGO_PKG_VERSION").to_string().into()),
        ("band", st.band.into()),
        ("khz", (f64::from(st.hz) / 1000.0).into()),
        ("on", st.on.into()),
        ("alone", (st.on && st.alone).into()),
        ("test", st.test.into()),
        ("next", beacons.then(|| clock(n.beacon_due())).into()),
        ("last", n.beaconed().filter(|_| beacons).map(&clock).into()),
        ("bulletin", news.into()),
        ("heard", J::A(near.iter().map(|x| J::A(vec![x.call.to_string().into(), x.latest.0.round().into(), clock(x.last).into(), x.latest.1.into()])).collect())),
        ("by", J::A(near.iter().filter_map(|x| Some(J::A(vec![x.call.to_string().into(), x.hears_us?.round().into()]))).collect())),
        ("wait", if s.waiting { J::A(wait.into_iter().take(50).map(|(c, (own, relay, t))| J::A(vec![c.into(), own.into(), relay.into(), t.into()])).collect()) } else { J::Null }),
        // [when, in/out/info, dB, text]
        ("log", if s.log { J::A(open.iter().map(|e| J::A(vec![e.t.into(), e.way.to_string().into(), e.snr.map(f64::round).into(), e.text.chars().take(200).collect::<String>().into()])).collect()) } else { J::Null }),
    ])
}
