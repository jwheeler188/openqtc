//! A real station: modem, radio, disk, and the operator's switch. Transmitting is off whenever the program starts and
//! only the operator can switch it on; it goes off by itself when anything is not as it should be.
use crate::bands::Band;
use crate::config::{self, Settings};
use crate::desk::{Desk, Journal};
use crate::disk::Store;
use crate::listen::Listener;
use crate::json::J;
use crate::share::{self, Sharing};
use crate::shelf::{self, Shelf};
use crate::talk::{self, Stage};
use crate::view::*;
use openqtc_core::{call::Call, node::{self, *}, place, rules::{self, may_alone, Sig}, wire::{Key, Msg, Rec}};
use openqtc_modem::{rig::khz, runner::{Runner, Tale}, Modem, Rig};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

/// 2026-01-01 00:00 UTC in seconds since 1970: messages carry their time in minutes since then.
pub const EPOCH: u64 = 1_767_225_600;

/// Milliseconds since EPOCH that never run backwards, whatever happens to the computer's clock.
#[derive(Default)]
pub struct Clock {
    now: u64,
    wall: u64,
}
impl Clock {
    /// Also returns how far the clock moved since the last call.
    pub fn tick(&mut self, wall_ms: u64) -> (u64, u64) {
        let wall = wall_ms.saturating_sub(EPOCH * 1000);
        let step = if self.wall == 0 { 0 } else { wall.saturating_sub(self.wall) };
        if self.wall == 0 {
            self.now = wall;
        }
        self.wall = wall;
        self.now += step;
        (self.now, step)
    }
}

/// So long the radio must stay as it is before a station that may run alone takes it back; and how often in a day.
const QUIET: u64 = 10 * MIN;
const RETURNS: usize = 3;
/// A connection to the modem counts after this long.
const STEADY: u64 = 5 * SEC;
const DAY: u64 = 24 * HOUR;

/// The station found the radio elsewhere. It goes on, alone, when nobody has touched anything since.
struct Back {
    since: u64,
    shows: Option<String>,
    looked: u64,
}

/// In the folder: the kind of radio it is from, "hf", "fm" or "two".
pub(crate) const KIND: &str = "kind";

/// Two programs with one state would send different messages under the same number.
pub(crate) fn lock(dir: &Path) -> io::Result<std::fs::File> {
    std::fs::create_dir_all(dir)?;
    let lock = std::fs::File::create(dir.join("in-use"))?;
    lock.try_lock().map_err(|_| io::Error::new(io::ErrorKind::AlreadyExists, "another OpenQTC uses this folder"))?;
    Ok(lock)
}
pub(crate) fn node_config(set: &Settings) -> Config {
    let mut c = Config::new(set.call);
    (c.grid, c.relay, c.boards, c.stays) = (set.grid, set.relay, set.boards, !set.tune);
    (c.expiry, c.relay_expiry) = (set.give_up * DAY, set.give_up_relay * DAY);
    let b = &set.bands[0];
    (c.home, c.fm, c.home_auto, c.outside, c.extra) = (b.home, b.fm, config::auto(b), set.outside, set.extra);
    c.channels = b.channels.len() as u8;
    c.channel_auto = autos(b);
    if set.test {
        c.beacon = 15 * MIN;
    }
    c
}

pub struct Radio<M: Modem, R: Rig> {
    pub run: Runner<Option<M>, R>,
    set: Settings,
    /// The band in use, and the one to change to as soon as nothing is sent and no connection is open.
    pub here: Band,
    next_band: Option<Band>,
    /// The settings file, if the operator may change the bands from the page, and every band as it would be switched on.
    conf: Option<PathBuf>,
    known: Vec<Band>,
    /// For every band of `known`: where its home frequency may be.
    ranges: Vec<Vec<(u32, u32)>>,
    pub talk: Option<talk::Talk>,
    sharing: Sharing,
    /// The operator said they are leaving.
    gone: bool,
    back: Option<Back>,
    /// When it took the radio back lately.
    returns: Vec<u64>,
    pub desk: Desk,
    journal: Arc<Mutex<Journal>>,
    /// Other kinds of broadcasts, such as APRS.
    other: Listener,
    other_seen: u64,
    now: u64,
    touched: u64,
    connected: bool,
    pub modem_trouble: Option<String>,
    /// Since when the modem is connected, and whether that has been said: another program can let us in and close at once.
    up: u64,
    told: bool,
    /// Who was heard, for the next start: the file, what is in it, and when that was last compared.
    heard: (Store, Vec<u8>, u64),
    /// The last line of the list that is also in the file.
    logged: u64,
    /// "hf" or "fm" at a station with two, else "".
    pub name: &'static str,
    /// The station's folder, which two radios share.
    home: PathBuf,
    /// Where its bulletin board's news is kept: for the second radio not the same as the messages.
    board: Arc<Mutex<Journal>>,
    /// News of messages for the other radio's desk, and what a station on FM wants of the HF board.
    pub echo: Vec<Note>,
    pub far: Vec<(Call, Rec)>,
    /// What the page was told last when something was refused, and when.
    refusal: Option<(String, u64)>,
    pub lock: Option<std::fs::File>,
}

impl<M: Modem, R: Rig> Radio<M, R> {
    pub fn new(set: Settings, rig: R, seed: u64, now: u64, node: impl FnOnce(&mut Config)) -> io::Result<Self> {
        let dir = PathBuf::from(&set.folder);
        let lock = lock(&dir)?;
        let mut c = node_config(&set);
        node(&mut c);
        let store = Store::new(dir.join("state"));
        let n = store.node(c, seed, now)?;
        if std::fs::read_to_string(dir.join(KIND)).is_ok_and(|k| k == "two") {
            // the second radio is gone: from here on versions that know only one can read the file again
            store.save(&n.snapshot())?;
        }
        // should a second radio come later, it must be known what this folder is from
        let _ = std::fs::write(dir.join(KIND), if set.bands[0].fm { "fm" } else { "hf" });
        let mut desk = Desk::new(EPOCH);
        let logged = desk.earlier(earlier(&dir.join("radio.log"), desk.clock(now)));
        if logged > 0 {
            desk.line(now, "info", None, "OpenQTC was started again".into());
        }
        let journal = Arc::new(Mutex::new(Journal::open(&dir.join("messages.log"), &mut desk)?));
        let mut r = Radio::with(set, rig, seed, now, n, desk, [journal.clone(), journal.clone()], logged, dir.clone(), "");
        r.sharing = Sharing::read(&dir);
        r.lock = Some(lock);
        r.run.save = Some(Box::new(move |n: &Node| journal.lock().unwrap().notes(crate::unix(), &n.notes).and_then(|_| store.save(&n.snapshot())).is_ok()));
        Ok(r)
    }

    /// `books`: the journal of the messages, and that of this radio's board.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn with(set: Settings, rig: R, seed: u64, now: u64, mut n: Node, mut desk: Desk, books: [Arc<Mutex<Journal>>; 2], logged: u64, home: PathBuf, name: &'static str) -> Self {
        n.block(&set.block);
        let heard = Store::new(Path::new(&set.folder).join("heard"));
        if let Ok(Some(b)) = heard.load() {
            n.remember(now, &b);
        }
        for b in n.bulletins() {
            desk.board(b, u64::from(b.created) * MIN);
        }
        let mut run = Runner::new(n, None, rig, seed ^ 0xA5);
        run.tales = Some(vec![]);
        run.quota = set.hourly * MIN;
        let [journal, board] = books;
        Radio { run, other: Listener::new(Some(set.call), set.grid), other_seen: 0, here: set.bands[0].clone(), set, next_band: None, conf: None, known: vec![], ranges: vec![], talk: None, sharing: Sharing::default(), gone: false, back: None, returns: vec![], desk, journal, board, name, home, echo: vec![], far: vec![], now, touched: now, connected: false, modem_trouble: Some("Connecting to the modem".into()), up: now, told: false, heard: (heard, vec![], now), logged, refusal: None, lock: None }
    }

    /// Lets the operator change the bands from the page; they are saved in this file.
    pub fn settings_file(&mut self, p: PathBuf) -> io::Result<()> {
        let text = std::fs::read_to_string(&p)?;
        self.known = self.known_in(&text);
        for b in &self.set.bands {
            if let Some(k) = self.known.iter_mut().find(|k| k.name == b.name) {
                *k = b.clone();
            }
        }
        self.ranges = self.known.iter().map(config::home_ranges).collect();
        self.conf = Some(p);
        Ok(())
    }

    /// Of two radios each has its own kind of bands.
    fn known_in(&self, text: &str) -> Vec<Band> {
        let mut v = config::known(text, self.set.extra);
        v.retain(|b| self.name.is_empty() || b.fm == self.here.fm);
        v
    }

    pub fn connected(&self) -> bool {
        self.connected
    }
    /// Who we are to the modem, and where it is.
    pub fn modem_at(&self) -> (Call, String, [u16; 3]) {
        (self.set.call, self.set.modem.clone(), self.set.modem_ports)
    }
    pub fn plug(&mut self, m: M) {
        self.run.modem = Some(m);
        // it may have been left listening for calls
        self.run.modem.arm(false);
        (self.connected, self.modem_trouble) = (true, None);
        (self.up, self.told) = (self.now, false);
    }

    /// `gap`: how long the program was stopped, for instance because the computer slept.
    pub fn step(&mut self, now: u64, gap: u64) {
        self.now = now;
        if self.connected && !self.told && now >= self.up + STEADY {
            self.told = true;
            self.desk.line(now, "info", None, "Connected to the modem".into());
        }
        if gap > MIN {
            self.run.transmit_off(now, Some("the computer was asleep".into()));
            self.back = None;
        }
        if self.run.transmitting() && !self.alone() && (self.gone || now > self.touched + self.set.away * MIN) {
            if self.may_go_on() {
                self.run.node.attend(now, false);
                self.both("Nobody at the radio: going on alone".into());
            } else {
                let why = if self.gone { "you left".into() } else { format!("no sign of the operator for {} minutes", self.set.away) };
                let where_ = if self.set.unattended { format!(", and {} needs an operator", khz(self.here.home)) } else { String::new() };
                self.run.transmit_off(now, Some(why + &where_));
            }
        }
        if let Some(t) = &mut self.talk {
            if self.run.connected().is_some() {
                while let Some(r) = t.piece(self.run.buffer) {
                    if !self.run.node.say(now, r) {
                        break;
                    }
                    // hand it to the modem now, so that the next look at the buffer counts it
                    self.run.pass(now);
                }
            }
        }
        self.run.step(now);
        self.count_arrived();
        self.come_back(now);
        if self.next_band.is_some() && !self.run.transmitting() && !self.run.finishing() && self.run.connected().is_none() {
            self.here = self.next_band.take().unwrap();
            let b = &self.here;
            self.run.rig.plan(b.home, b.channels.clone());
            self.run.node.move_to(now, b.home, config::auto(b), autos(b));
            let s = format!("Band {}, home frequency {}", b.name, khz(b.home));
            self.both(s);
        }
        // a lost modem ends its own connection
        for t in std::mem::take(self.run.tales.as_mut().unwrap()) {
            match t {
                Tale::In(snr, mended, f) => {
                    let how = match mended {
                        0 => String::new(),
                        1 => " (recovered from a damaged copy)".into(),
                        n => format!(" (recovered from {n} damaged copies)"),
                    };
                    self.share("in", Some(snr), format!("{}{how}", outline(&f)));
                    self.desk.line(now, "in", Some(snr), format!("{}{how}", explain(&f)));
                }
                Tale::Out(c, f) => {
                    let place = c.map_or(String::new(), |c| format!(" (on channel {c})"));
                    self.share("out", None, format!("{}{place}", outline(&f)));
                    self.desk.line(now, "out", None, format!("{}{place}", explain(&f)));
                }
                Tale::Other(k, b) => self.other.heard(self.desk.clock(now), k, b),
                Tale::Note(s) => self.both(s),
            }
        }
        for e in self.other.log_after(self.other_seen) {
            self.other_seen = e.n;
            self.desk.line(now, e.way, None, e.text);
        }
        for n in std::mem::take(&mut self.run.node.notes) {
            if let Note::Direct(who, t) = n {
                self.direct_note(now, who, t);
            } else if let Note::NotMet(who, c, called) = n {
                self.both(if called { format!("{who} doesn't answer on channel {c}") } else { format!("{who} didn't come to channel {c}") });
            } else {
                self.desk.note(now, &n);
                if !self.name.is_empty() && !matches!(n, Note::Bulletin(..) | Note::Has { .. }) {
                    self.echo.push(n);
                }
            }
        }
        self.keep_log();
        self.keep_heard(now);
    }

    /// Who was heard goes to a file when it has changed. Without it only the next start knows less.
    fn keep_heard(&mut self, now: u64) {
        let at = &mut self.heard.2;
        if now < *at + 10 * SEC {
            return;
        }
        *at = now;
        self.keep_heard_now();
    }
    fn keep_heard_now(&mut self) {
        let (store, have, _) = &mut self.heard;
        let b = self.run.node.neighbourhood();
        if b != *have && store.save(&b).is_ok() {
            *have = b;
        }
    }

    /// Everything heard, sent and noted also goes to a file, with UTC times: for finding out afterwards what happened.
    fn keep_log(&mut self) {
        let last = self.desk.log.back().map_or(0, |e| e.n);
        if last == self.logged {
            return;
        }
        let p = Path::new(&self.set.folder).join("radio.log");
        if std::fs::metadata(&p).is_ok_and(|m| m.len() > 5_000_000) {
            let _ = std::fs::rename(&p, p.with_extension("log.old"));
        }
        let new: String = self.desk.log.iter().filter(|e| e.n > self.logged).map(|e| format!("{} {:4} {}{}\n", utc(e.t), e.way, e.text.replace('\n', " / "), e.snr.map_or(String::new(), |s| format!(" ({s:.0} dB)")))).collect();
        // a log that can't be written must not stop the station
        let _ = std::fs::OpenOptions::new().create(true).append(true).open(p).and_then(|mut f| f.write_all(new.as_bytes()));
        self.logged = last;
    }

    /// The radio changed: someone wants it, or it was bumped. Wait until nobody has touched it or the page for a while, then go on alone.
    /// Also when the operator was there: they may have left since.
    fn come_back(&mut self, now: u64) {
        if std::mem::take(&mut self.run.taken) && self.may_go_on() {
            self.returns.retain(|t| now < t + 24 * 60 * MIN);
            if self.returns.len() < RETURNS {
                self.back = Some(Back { since: now, shows: None, looked: 0 });
            } else {
                self.desk.line(now, "info", None, format!("That was the {}th time in a day: transmitting stays off. Something is wrong with the radio or its connection", RETURNS + 1));
            }
        }
        let Some(b) = &mut self.back else { return };
        if now < b.looked + 10 * SEC || !self.run.listens(now) {
            return;
        }
        b.looked = now;
        match (self.run.rig.shows(), &b.shows) {
            // not known what happened meanwhile
            (None, _) => (b.since, b.shows) = (now, None),
            (s, None) => (b.since, b.shows) = (now, s),
            (s, was) if s != *was => {
                self.back = None;
                self.desk.line(now, "info", None, "The radio was changed again, so someone is using it: transmitting stays off".into());
            }
            _ if now >= b.since + QUIET && self.connected && self.told && !self.run.finishing() => {
                self.back = None;
                self.both(format!("Nobody touched the radio for {} minutes: going on alone", QUIET / MIN));
                if let Err(e) = self.run.transmit_on(now) {
                    self.desk.line(now, "info", None, format!("{e}. Trying again in {} minutes", QUIET / MIN));
                    self.back = Some(Back { since: now, shows: None, looked: now });
                } else {
                    self.run.node.attend(now, false);
                    self.returns.push(now);
                }
            }
            _ => {}
        }
    }

    /// May the station go on without its operator? The settings say so, and the home frequency is one for automatic stations.
    fn may_go_on(&self) -> bool {
        self.set.unattended && config::auto(&self.here)
    }
    /// A line for others on the internet, if the operator shares the log.
    fn share(&mut self, way: &'static str, snr: Option<f64>, s: String) {
        if self.sharing.log && self.sharing.sends() {
            self.desk.share(self.now, way, snr, s);
        }
    }
    /// A line of the log that others may see as it is.
    fn both(&mut self, s: String) {
        self.share("info", None, s.clone());
        self.desk.line(self.now, "info", None, s);
    }
    /// The page asked for something and was told no: that goes into the log with the reason. Others see the reason only when it
    /// is about the radio, and never a file's name or what was typed.
    pub fn refused(&mut self, path: &str, why: &str) {
        let (what, open) = match path {
            "/api/tx" => ("transmitting on or off", true),
            "/api/beacon" => ("beacon now", true),
            "/api/band" => ("change of band", true),
            "/api/bands" => ("bands in the settings", true),
            "/api/direct" => ("direct connection", true),
            "/api/send" => ("message", false),
            "/api/post" => ("bulletin", false),
            "/api/remove" => ("removing a bulletin", false),
            "/api/cancel" => ("cancelling a message", false),
            "/api/limits" => ("time limits", false),
            "/api/block" => ("blocking a station", false),
            "/api/gateway" => ("passing on between the radios", false),
            "/api/sharing" => ("sharing", false),
            "/api/file" | "/api/files/add" | "/api/files/remove" => ("file", false),
            p if p.starts_with("/api/direct/") => ("in the direct connection", false),
            _ => return,
        };
        let why: String = why.chars().map(|c| if c.is_control() { ' ' } else { c }).take(300).collect();
        let s = format!("Refused, {what}: {why}");
        // pressing the button again and again must not push everything else out
        if self.refusal.as_ref().is_some_and(|(o, t)| *o == s && self.now < t + 5 * MIN) {
            return;
        }
        self.refusal = Some((s.clone(), self.now));
        let open = open && !why.contains(['/', '\\']) && !why.contains(" is not a ");
        self.share("info", None, if open { s.clone() } else { format!("Refused, {what}") });
        self.desk.line(self.now, "info", None, s);
    }
    fn alone(&self) -> bool {
        self.run.node.cfg.unattended
    }

    fn direct_note(&mut self, now: u64, who: Call, t: node::Talk) {
        let peer = who.to_string();
        let fm = self.run.node.cfg.fm;
        let start = |hz, wide, stage| {
            let t = talk::Talk::new(peer.clone(), hz, wide, stage);
            // FM is fast enough
            if fm { talk::Talk { most: talk::LARGEST, ..t } } else { t }
        };
        match t {
            node::Talk::Asked { hz, wide } => {
                self.desk.line(now, "info", None, format!("{who} wants a direct connection on {}", khz(hz)));
                self.talk = Some(start(hz, wide, Stage::Asked));
            }
            node::Talk::Up { hz, wide } => {
                self.keep_talk(now, &format!("connected with {who} on {}", khz(hz)));
                let ours = self.talk.as_ref().is_some_and(|t| t.ours && t.peer == peer && t.stage == Stage::Asking);
                self.talk = Some(talk::Talk { ours, since: now, link: self.run.links, ..start(hz, wide, Stage::Up) });
            }
            node::Talk::Got(r) => {
                if let Rec::Say(s) = &r {
                    self.keep_talk(now, &format!("{who}: {}", text(s.as_bytes())));
                }
                let dir = self.files_dir();
                if let Some((name, _)) = if let Rec::Fetch { num, .. } = r { self.shelf().read(num) } else { None } {
                    self.desk.line(now, "info", None, format!("{who} fetches your file {name}"));
                    self.keep_talk(now, &format!("{who} fetches {name}"));
                }
                if matches!(r, Rec::Post(_)) || matches!(r, Rec::Get { origin, .. } if origin == Call::board()) {
                    if self.name == "fm" {
                        self.far.push((who, r));
                    }
                    return;
                }
                // the list needs no talk: it is the same for everybody
                if let Rec::Get { num, .. } = r {
                    let (more, files) = self.shelf().page(num);
                    self.run.node.say(now, Rec::Files { more, files });
                } else if let Some(a) = self.talk.as_mut().and_then(|t| t.got(now, r, &dir)) {
                    self.run.node.say(now, a);
                }
            }
            node::Talk::Down(why) => {
                self.desk.line(now, "info", None, format!("Direct connection with {who} over: {why}"));
                let dir = self.files_dir();
                if let Some(t) = self.talk.as_mut().filter(|t| t.peer == peer) {
                    t.over(why, &dir);
                }
            }
        }
    }
    /// The modem says how much is still unconfirmed: what isn't any more has reached the other station. Costs no airtime.
    fn count_arrived(&mut self) {
        if let Some(t) = self.talk.as_mut().filter(|t| t.link == self.run.links) {
            t.arrived = self.run.arrived;
            for l in t.lines.iter_mut().filter(|l| l.mine && !l.sent) {
                // behind a file it takes a while until its turn comes
                l.sent = l.mark <= t.arrived || l.mark.saturating_sub(l.text.len() as u64) <= t.arrived + 300 && self.run.on_air_since(l.at);
            }
        }
    }
    /// What was said in direct connections also goes to a file: a message left while nobody was there must not get lost.
    fn keep_talk(&self, now: u64, s: &str) {
        let p = self.home.join("direct.log");
        let _ = std::fs::OpenOptions::new().create(true).append(true).open(p).and_then(|mut f| writeln!(f, "{} {}", self.desk.clock(now), s.replace('\n', " / ")));
    }

    /// The modem is gone.
    pub fn unplug(&mut self, why: String) {
        if self.connected && self.told {
            self.desk.line(self.now, "info", None, why.clone());
        }
        (self.connected, self.modem_trouble) = (false, Some(why));
        self.run.modem = None;
    }

    /// The operator did something.
    pub fn touch(&mut self) {
        (self.touched, self.gone) = (self.now, false);
        if self.back.take().is_some() {
            self.desk.line(self.now, "info", None, "You are here: transmitting stays off until you switch it on".into());
        }
        if self.alone() {
            self.run.node.attend(self.now, true);
            self.both("The operator is back".into());
        }
    }
    pub(crate) fn folder_settings(&self) -> &Settings {
        &self.set
    }
    /// What the settings say for both radios was changed at the other one, and is in the file already.
    pub(crate) fn same_as(&mut self, o: &Settings) {
        (self.set.extra, self.run.node.cfg.extra) = (o.extra, o.extra);
        (self.set.give_up, self.set.give_up_relay) = (o.give_up, o.give_up_relay);
        (self.run.node.cfg.expiry, self.run.node.cfg.relay_expiry) = (o.give_up * DAY, o.give_up_relay * DAY);
        if self.set.block != o.block {
            self.set.block = o.block.clone();
            self.run.node.block(&o.block);
        }
    }
    pub(crate) fn conf(&self) -> Option<&PathBuf> {
        self.conf.as_ref()
    }
    pub(crate) fn now(&self) -> u64 {
        self.now
    }
    /// The program is about to take over what this radio has, as after a restart: transmitting goes off, and all that is only
    /// in memory goes to its files. Not while something is going on.
    pub(crate) fn hand_over(&mut self) -> Result<(), String> {
        if self.run.on_air() || self.run.connected().is_some() || self.talk.is_some() || self.next_band.is_some() {
            return Err("Something is going on over the radio just now. Try again in a moment.".into());
        }
        self.run.transmit_off(self.now, None);
        self.run.secure(self.now);
        if self.run.unsaved() {
            return Err("The messages can't be saved just now, so nothing was changed.".into());
        }
        self.keep_heard_now();
        self.keep_log();
        Ok(())
    }
    /// Its log goes on with these numbers, so that a page that is open gets what is new. `n`: the last one given out before.
    pub(crate) fn number_from(&mut self, by: u64) {
        let started = self.logged;
        self.desk.log.retain(|e| e.n <= started || e.text != "OpenQTC was started again");
        self.desk.log.iter_mut().for_each(|e| e.n += by);
        self.logged += by;
    }
    pub(crate) fn logged(&self) -> u64 {
        self.logged
    }
    pub(crate) fn band(&self) -> String {
        self.here.name.clone()
    }
    pub(crate) fn read_sharing(&mut self) {
        self.sharing = Sharing::read(&self.home);
    }
    pub fn extra(&self) -> bool {
        self.set.extra
    }
    pub fn leave(&mut self) {
        self.gone = true;
    }

    /// Changes the band. Transmitting goes off: the operator listens there first and switches it on again.
    pub fn change_band(&mut self, name: &str) -> Result<(), String> {
        self.touch();
        let b = self.set.bands.iter().find(|b| b.name == name).ok_or("That band isn't switched on in the settings.")?.clone();
        self.go_to(b, "the band was changed");
        Ok(())
    }
    fn go_to(&mut self, b: Band, why: &str) {
        if *self.next_band.as_ref().unwrap_or(&self.here) == b {
            return;
        }
        self.run.transmit_off(self.now, Some(why.into()));
        self.next_band = Some(b);
    }

    /// The operator switches bands on or off, picks another home frequency for one, or gives their license class, in the page. `on`: the band names,
    /// the first one for the start; `home`: kHz for those that change. Checked like the settings file, then saved in it.
    /// If the band in use changes, transmitting goes off, as for a change of band.
    pub fn set_bands(&mut self, on: &[&str], home: &[(&str, &str)], extra: bool) -> Result<(), String> {
        self.touch();
        if !self.set.tune {
            return Err("This radio stays on one frequency (tune = no): change the band in the settings file and on the radio.".into());
        }
        let p = self.conf.clone().ok_or("This station's bands can only be changed in its settings file.")?;
        let mut all: Vec<Band> = vec![];
        for n in on {
            let mut b = self.known.iter().find(|b| b.name == *n).cloned().ok_or(format!("{n} is not a band."))?;
            if all.iter().any(|o| o.name == b.name) {
                return Err(format!("{n} is there twice."));
            }
            if let Some((_, k)) = home.iter().find(|h| h.0 == *n) {
                b.home = crate::bands::hz(k)?;
            }
            config::check(&b, extra)?;
            all.push(b);
        }
        if all.is_empty() {
            return Err("At least one band must stay on.".into());
        }
        if all.iter().any(|b| b.fm != self.here.fm) {
            return Err(if self.here.fm { "Only FM bands can be on now: xara is started for FM." } else { "FM needs xara started for FM and mode = PKTFM: change that in the settings file, by hand." }.into());
        }
        if all == self.set.bands && extra == self.set.extra {
            return Ok(());
        }
        let text = std::fs::read_to_string(&p).map_err(|e| format!("Can't read {}: {e}", p.display()))?;
        let text = if extra == self.set.extra { text } else { config::with(&text, "class", if extra { "extra" } else { "general" }, "grid") };
        let new = config::rewrite(if self.name == "fm" { "fm.bands" } else { "bands" }, &text, &all).map_err(|e| format!("Can't save that: {e}"))?;
        config::save(&p, &new)?;
        if extra != self.set.extra {
            (self.set.extra, self.run.node.cfg.extra) = (extra, extra);
            self.desk.line(self.now, "info", None, format!("License class now {}", if extra { "Extra" } else { "General" }));
            // what is kept for the bands that are off may not suit it any more
            self.known = self.known_in(&new);
            self.ranges = self.known.iter().map(config::home_ranges).collect();
        }
        self.desk.line(self.now, "info", None, format!("Bands now {}", all.iter().map(|b| format!("{} ({})", b.name, khz(b.home))).collect::<Vec<_>>().join(", ")));
        for b in &all {
            if let Some(k) = self.known.iter_mut().find(|k| k.name == b.name) {
                *k = b.clone();
            }
        }
        self.set.bands = all;
        // the band in use, or the one about to be: stays if it is unchanged, else the same band with its new frequencies,
        // else the first one
        let now_on = self.next_band.clone().unwrap_or(self.here.clone());
        let b = self.set.bands.iter().find(|b| b.name == now_on.name).unwrap_or(&self.set.bands[0]).clone();
        if b == self.here {
            self.next_band = None;
        } else {
            self.go_to(b, "the home frequency was changed");
        }
        Ok(())
    }

    // direct connections
    pub fn call(&mut self, to: Call, hz: u32, wide: bool) -> Result<(), String> {
        self.touch();
        if self.run.node.cfg.fm && wide {
            return Err("FM has only one width.".into());
        }
        self.run.node.direct(self.now, to, hz, wide).map_err(|e| format!("Can't connect: {e}."))?;
        self.talk = Some(talk::Talk::new(to.to_string(), hz, wide, Stage::Asking));
        Ok(())
    }
    pub fn answer(&mut self, yes: bool) {
        self.touch();
        self.run.node.answer_direct(self.now, yes);
    }
    pub fn hang_up(&mut self) {
        self.touch();
        self.run.node.hang_up(self.now, "you ended it");
    }
    fn tell(&mut self, r: Rec) -> Result<(), String> {
        if self.run.node.say(self.now, r) { Ok(()) } else { Err("There is no direct connection.".into()) }
    }
    pub fn say(&mut self, s: &str) -> Result<(), String> {
        self.touch();
        if s.is_empty() || s.len() > 2000 {
            return Err("1 to 2000 letters, please.".into());
        }
        self.tell(Rec::Say(s.into()))?;
        self.keep_talk(self.now, &format!("{}: {s}", self.set.call));
        let mark = self.handed();
        self.talk.as_mut().unwrap().lines.push(talk::Line { at: self.now, mine: true, text: s.into(), mark, sent: false });
        Ok(())
    }
    /// Gives the modem what waits for it; the mark at which that has arrived.
    fn handed(&mut self) -> u64 {
        self.run.pass(self.now);
        self.run.written
    }
    fn ask(&mut self, w: talk::Want, r: Rec) -> Result<(), String> {
        // pressed again, the same would only go over the air twice
        if self.talk.as_ref().is_some_and(|t| t.want.is_some_and(|w| self.now < w.2 + 10 * MIN)) {
            return Err("Still waiting for what you asked for before.".into());
        }
        self.tell(r)?;
        let mark = self.handed();
        self.talk.as_mut().unwrap().want = Some((w, mark, self.now));
        Ok(())
    }
    pub fn browse(&mut self) -> Result<(), String> {
        self.touch();
        self.ask(talk::Want::List, Rec::List)
    }
    pub fn read(&mut self, origin: Call, num: u16) -> Result<(), String> {
        self.touch();
        self.ask(talk::Want::Page(origin, num), Rec::Get { origin, num })
    }
    /// The HF board of a station with two radios: its list, a bulletin on it, or one of ours for it.
    pub fn browse_far(&mut self) -> Result<(), String> {
        self.touch();
        self.ask(talk::Want::Far, Rec::Get { origin: Call::board(), num: 0 })
    }
    pub fn read_far(&mut self, place: u16) -> Result<(), String> {
        self.touch();
        let v = self.talk.as_ref().and_then(|t| t.far.as_ref());
        let i = v.and_then(|v| v.get(usize::from(place).checked_sub(1)?)).ok_or("Which one?")?;
        let w = talk::Want::FarPage(place, i.origin, i.num);
        self.ask(w, Rec::Get { origin: Call::board(), num: place })
    }
    pub fn post_far(&mut self, s: &str) -> Result<(), String> {
        self.touch();
        if self.talk.as_ref().is_none_or(|t| t.far.is_none()) {
            return Err("Read their HF board first: that shows whether they have one.".into());
        }
        if s.is_empty() || s.len() > crate::shack::FAR_LONGEST {
            return Err(format!("1 to {} letters, please.", crate::shack::FAR_LONGEST));
        }
        self.tell(Rec::Post(s.into()))?;
        let title: String = s.lines().next().unwrap_or("").chars().take(60).collect();
        let mark = self.handed();
        self.talk.as_mut().unwrap().lines.push(talk::Line { at: self.now, mine: true, text: format!("For your HF board: {title}"), mark, sent: false });
        Ok(())
    }
    fn files_dir(&self) -> PathBuf {
        self.home.join("files")
    }
    fn shelf(&self) -> Shelf {
        Shelf(self.home.join("shared"))
    }
    /// The next names on their list of files, or from the start.
    pub fn look_files(&mut self, more: bool) -> Result<(), String> {
        self.touch();
        let have = self.talk.as_ref().and_then(|t| t.files.as_ref()).filter(|_| more).map_or(0, |f| f.1.len());
        let n = have.div_ceil(shelf::PAGE) as u16;
        self.ask(talk::Want::Files(n), Rec::Get { origin: Call::files(), num: n })
    }
    pub fn fetch(&mut self, num: u16) -> Result<(), String> {
        self.touch();
        let dir = self.files_dir();
        if self.run.node.direct_with().is_none() {
            return Err("There is no direct connection.".into());
        }
        let r = self.talk.as_mut().unwrap().fetch(num, &dir)?;
        self.ask(talk::Want::File(num), r)
    }
    pub fn put_file(&mut self, name: &str, data: &[u8]) -> Result<(), String> {
        self.touch();
        self.shelf().add(name, data)
    }
    pub fn drop_file(&mut self, num: u16) -> Result<(), String> {
        self.touch();
        self.shelf().remove(num)
    }
    /// One that came in, for the operator's browser.
    pub fn received(&self, name: &str) -> Option<Vec<u8>> {
        shelf::open(&self.files_dir(), name)
    }
    pub fn files_view(&self) -> J {
        let ours = self.shelf().list().into_iter().map(|e| J::O(vec![("num", u64::from(e.num).into()), ("fits", e.fits().into()), ("name", e.name.into()), ("size", e.size.into()), ("t", e.t.into())])).collect();
        let got = shelf::received(&self.files_dir()).into_iter().map(|(n, s, t)| J::O(vec![("name", n.into()), ("size", s.into()), ("t", t.into())])).collect();
        J::O(vec![("small", if self.run.node.cfg.fm { J::Null } else { (talk::SMALL as u64).into() }), ("folder", self.shelf().0.display().to_string().into()), ("ours", J::A(ours)), ("got", J::A(got))])
    }
    pub fn offer(&mut self, name: &str, data: Vec<u8>) -> Result<(), String> {
        self.touch();
        if self.run.node.direct_with().is_none() {
            return Err("There is no direct connection.".into());
        }
        let r = self.talk.as_mut().unwrap().offer(name, data)?;
        self.tell(r)
    }
    pub fn take(&mut self, yes: bool) -> Result<(), String> {
        self.touch();
        let r = self.talk.as_mut().and_then(|t| t.take(yes)).ok_or("There is no file to take.")?;
        self.tell(r)
    }

    fn direct_view(&self) -> J {
        let sig = if self.run.node.cfg.fm { Sig::Fm } else { Sig::Narrow };
        let auto = |hz: u32, wide: bool| !wide && may_alone(sig, hz);
        // those meant for it, then the channels where a station with nobody there may answer
        let mut places = self.here.direct.clone();
        for c in &self.here.channels {
            if auto(*c, false) && !places.contains(&(*c, false)) {
                places.push((*c, false));
            }
        }
        let place = |(hz, wide): &(u32, bool)| J::O(vec![("khz", (f64::from(*hz) / 1000.0).into()), ("wide", (*wide).into()), ("auto", auto(*hz, *wide).into())]);
        let key = |origin: Call, num: u16| format!("{origin}/{num}");
        let given = self.run.node.direct_given();
        let t = self.talk.as_ref().map_or(J::Null, |t| {
            J::O(vec![
                ("peer", t.peer.clone().into()),
                ("khz", khz(t.hz).into()),
                ("wide", t.wide.into()),
                ("stage", match t.stage { Stage::Asking => "asking", Stage::Asked => "asked", Stage::Up => "up", Stage::Over => "over" }.into()),
                ("ours", t.ours.into()),
                ("since", self.desk.clock(t.since).into()),
                ("why", t.why.into()),
                ("lines", J::A(t.lines.iter().map(|l| J::O(vec![("t", self.desk.clock(l.at).into()), ("mine", l.mine.into()), ("text", l.text.clone().into()), ("sent", l.sent.into()), ("there", (l.mine && l.mark <= t.arrived).into())])).collect())),
                ("want", t.want.map_or(J::Null, |(w, mark, at)| J::O(vec![("id", if let talk::Want::Page(c, n) | talk::Want::FarPage(_, c, n) = w { key(c, n).into() } else { J::Null }), ("files", matches!(w, talk::Want::Files(_)).into()), ("file", if let talk::Want::File(n) = w { u64::from(n).into() } else { J::Null }), ("there", (mark <= t.arrived).into()), ("since", self.desk.clock(at).into()), ("come", (self.run.node.direct_partial() as u64).into()), ("far", matches!(w, talk::Want::Far | talk::Want::FarPage(..)).into())]))),
                ("listing", t.listing.as_ref().map_or(J::Null, |v| J::A(v.iter().map(|i| J::O(vec![("id", key(i.origin, i.num).into()), ("from", i.origin.to_string().into()), ("t", (EPOCH + u64::from(i.created) * 60).into()), ("size", u64::from(i.size).into()), ("title", text(i.title.as_bytes()).into())])).collect()))),
                ("far", t.far.as_ref().map_or(J::Null, |v| J::A(v.iter().map(|i| J::O(vec![("id", key(i.origin, i.num).into()), ("from", i.origin.to_string().into()), ("t", (EPOCH + u64::from(i.created) * 60).into()), ("size", u64::from(i.size).into()), ("title", text(i.title.as_bytes()).into())])).collect()))),
                ("no_far", t.no_far.into()),
                ("no_files", t.no_files.into()),
                ("most", (t.most as u64).into()),
                ("files", t.files.as_ref().map_or(J::Null, |(more, v)| J::O(vec![("more", (*more).into()), ("list", J::A(v.iter().map(|f| J::O(vec![("num", u64::from(f.num).into()), ("name", f.name.clone().into()), ("size", u64::from(f.size).into())])).collect()))]))),
                ("page", t.page.as_ref().map_or(J::Null, |m| J::O(vec![("id", key(m.origin, m.num).into()), ("from", m.origin.to_string().into()), ("text", text(&m.body).into()), ("removed", m.body.is_empty().into())]))),
                ("out", t.out.as_ref().map_or(J::Null, |o| J::O(vec![("name", o.name.clone().into()), ("size", (t.out_size() as u64).into()), ("at", (o.at.saturating_sub(self.run.buffer) as u64).into()), ("taken", o.taken.into()), ("done", o.done.into())]))),
                ("coming", t.coming.as_ref().map_or(J::Null, |c| J::O(vec![
                    ("name", c.name.clone().into()),
                    ("size", (c.size as u64).into()),
                    ("at", (c.data.len() as u64).into()),
                    ("taken", c.taken.into()),
                    ("saved", c.saved.as_ref().and_then(|r| r.as_ref().ok().cloned()).into()),
                    ("bad", c.saved.as_ref().and_then(|r| r.as_ref().err().cloned()).into()),
                ]))),
            ])
        });
        let k = |hz: u32| J::N(f64::from(hz) / 1000.0);
        let pair = |r: Option<(u32, u32)>| r.map_or(J::Null, |(a, z)| J::A(vec![k(a), k(z)]));
        let wide = if self.run.node.cfg.fm { None } else { config::dials(&self.here, Sig::Wide, self.set.extra) };
        let own = J::O(vec![("auto", J::A(config::auto_ranges(&self.here).into_iter().map(|r| pair(Some(r))).collect())), ("dials", pair(config::attended_range(&self.here, self.set.extra))), ("wide", pair(wide))]);
        J::O(vec![("own", own), ("places", J::A(places.iter().map(place).collect())), ("fm", self.run.node.cfg.fm.into()), ("mail", self.run.connected().filter(|_| self.run.node.direct_with().is_none()).map(|c| c.to_string()).into()), ("left", (self.run.buffer as u64).into()), ("speed", self.run.speed.filter(|_| self.run.connected().is_some()).map(u64::from).into()), ("given", J::A(vec![(given.0 as u64).into(), (given.1 as u64).into()])), ("talk", t)])
    }

    fn setup_view(&self) -> J {
        let k = |hz: u32| J::N(f64::from(hz) / 1000.0);
        let list = self.known.iter().zip(&self.ranges).map(|(b, ranges)| {
            let on = self.set.bands.iter().position(|o| o.name == b.name);
            J::O(vec![
                ("name", b.name.clone().into()),
                ("on", on.is_some().into()),
                ("first", (on == Some(0)).into()),
                ("fm", b.fm.into()),
                ("home", k(b.home)),
                ("plan", crate::bands::plan(&b.name).map_or(J::Null, |p| k(p.home))),
                ("channels", J::A(b.channels.iter().map(|c| k(*c)).collect())),
                ("auto", config::auto(b).into()),
                ("dials", config::attended_range(b, self.set.extra).map_or(J::Null, |(a, z)| J::A(vec![k(a), k(z)]))),
                ("ranges", J::A(ranges.iter().map(|(a, z)| J::A(vec![k(*a), k(*z)])).collect())),
            ])
        });
        let limits = J::O(vec![("own", self.set.give_up.into()), ("relay", self.set.give_up_relay.into())]);
        J::O(vec![("file", self.conf.is_some().into()), ("extra", self.set.extra.into()), ("bands", J::A(list.collect())), ("limits", limits), ("blocked", J::A(self.set.block.iter().map(|c| c.to_string().into()).collect())), ("tune", self.set.tune.into()), ("sharing", self.sharing.view())])
    }

    pub fn switch(&mut self, on: bool) -> Result<(), String> {
        self.touch();
        if !on {
            self.run.transmit_off(self.now, None);
            return Ok(());
        }
        if !self.connected {
            return Err("The modem isn't connected.".into());
        }
        if self.next_band.is_some() {
            return Err("Still changing the band. Try again in a moment.".into());
        }
        self.run.transmit_on(self.now)
    }

    /// The operator asks for a beacon now.
    pub fn beacon(&mut self) -> Result<(), String> {
        if !self.run.transmitting() {
            return Err("Transmitting is off.".into());
        }
        self.touch();
        self.run.node.beacon_now(self.now).map_err(|e| format!("No beacon now: {e}."))
    }

    /// The operator asks a station for its location.
    pub fn locate(&mut self, who: Call) -> Result<(), String> {
        self.touch();
        self.run.node.ask_place(self.now, who).map_err(|e| format!("Can't ask: {e}."))
    }

    pub fn send(&mut self, to: Call, body: &str) -> Result<Msg, String> {
        self.touch();
        let now = self.now;
        let most = self.run.node.longest(to);
        if most < self.run.node.cfg.max_body && body.len() > most {
            let who = if self.set.tune { format!("{to} can't change its frequency") } else { "This radio stays on one frequency".into() };
            return Err(format!("{who}: {most} characters at most, this has {}.", body.len()));
        }
        let k = self.run.node.send(now, to, body.as_bytes().to_vec()).ok_or("Can't send that: too long, or to yourself.")?;
        self.run.secure(now);
        let me = self.set.call;
        let m = Msg { kind: openqtc_core::wire::Kind::Private, attempt: 0, origin: me, num: k.num, created: (now / MIN) as u32, dst: to, path: vec![], body: body.as_bytes().to_vec() };
        let r = self.journal.lock().unwrap().sent(crate::unix(), &m);
        self.desk.sent(now, &m);
        r.map_err(|e| format!("Can't save the message: {e}"))?;
        Ok(m)
    }

    /// Our own message: no more tries from here. A station that has taken it may still pass it on.
    pub fn cancel(&mut self, num: u16) -> Result<(), String> {
        self.touch();
        let k = Key { origin: self.set.call, bulletin: false, num };
        if !self.run.node.cancel(&k) {
            return Err("That message isn't waiting any more.".into());
        }
        self.cancelled(k)
    }
    pub(crate) fn cancelled(&mut self, k: Key) -> Result<(), String> {
        let r = self.journal.lock().unwrap().cancelled(crate::unix(), &k);
        self.run.secure(self.now);
        self.desk.cancelled(self.now, &k);
        r.map_err(|e| format!("Can't save that: {e}"))
    }

    /// Days until a message is given up, 1 to 14.
    pub fn set_limits(&mut self, own: u64, relay: u64) -> Result<(), String> {
        self.touch();
        if ![own, relay].iter().all(|d| (1..=14).contains(d)) {
            return Err("1 to 14 days.".into());
        }
        let p = self.conf.as_ref().ok_or("There is no settings file to save that in.")?;
        let old = std::fs::read_to_string(p).map_err(|e| format!("Can't read {}: {e}", p.display()))?;
        let new = config::with(&config::with(&old, "give_up", &own.to_string(), "relay"), "give_up_relay", &relay.to_string(), "give_up");
        config::save(p, &new)?;
        (self.set.give_up, self.set.give_up_relay) = (own, relay);
        (self.run.node.cfg.expiry, self.run.node.cfg.relay_expiry) = (own * DAY, relay * DAY);
        Ok(())
    }

    /// Whether to pass on what this station writes.
    pub fn block(&mut self, who: Call, on: bool) -> Result<(), String> {
        self.touch();
        let who = who.base();
        if on && who == self.set.call.base() {
            return Err("That is your own call sign.".into());
        }
        let mut v = self.set.block.clone();
        v.retain(|c| *c != who);
        if on {
            v.push(who);
            v.sort_by_key(|c| c.to_string());
        }
        let p = self.conf.as_ref().ok_or("There is no settings file to save that in.")?;
        let old = std::fs::read_to_string(p).map_err(|e| format!("Can't read {}: {e}", p.display()))?;
        let all = v.iter().map(|c| c.to_string()).collect::<Vec<_>>().join(" ");
        config::save(p, &config::with(&old, "block", &all, "give_up_relay"))?;
        let n = self.run.node.block(&v);
        self.set.block = v;
        let text = match (on, n) {
            (true, 0) => format!("Blocked {who}: what it writes isn't passed on"),
            (true, n) => format!("Blocked {who}: what it writes isn't passed on. {n} message{} from it dropped", if n == 1 { "" } else { "s" }),
            _ => format!("{who} is no longer blocked"),
        };
        self.desk.line(self.now, "info", None, text);
        Ok(())
    }

    pub fn set_sharing(&mut self, s: impl FnOnce(&Sharing) -> Result<Sharing, String>) -> Result<(), String> {
        self.touch();
        let new = s(&self.sharing)?;
        new.save(Path::new(&self.set.folder)).map_err(|e| format!("Can't save that: {e}"))?;
        self.sharing = new;
        if !self.sharing.log || !self.sharing.sends() {
            // what comes later starts afresh
            self.desk.open.clear();
        }
        Ok(())
    }
    /// What the sharing program may tell others now.
    pub fn shares(&self) -> J {
        if !self.sharing.sends() {
            return J::Null;
        }
        let on = self.run.transmitting() && self.connected;
        share::out(&self.sharing, &self.run.node, &self.desk.open, self.now, share::Now { band: self.here.name.clone(), hz: self.here.home, on, alone: self.alone(), test: self.set.test }, |t| self.desk.clock(t))
    }
    /// The operator looks at this station's log now: a note for the sharing program, renewed while the page shows it.
    pub fn look(&self, who: Call) {
        let p = Path::new(&self.set.folder).join(share::LOOK);
        let s = who.to_string();
        let fresh = |m: std::fs::Metadata| m.modified().ok().and_then(|t| t.elapsed().ok()).is_some_and(|e| e.as_secs() < 20);
        if !(std::fs::metadata(&p).is_ok_and(fresh) && std::fs::read_to_string(&p).is_ok_and(|o| o == s)) {
            // without it only that log is missing
            let _ = std::fs::write(p, s);
        }
    }
    /// What it heard from others: only for the page, never looked at here.
    pub fn shared(&self) -> Vec<u8> {
        let p = Path::new(&self.set.folder).join(share::HEARD);
        if std::fs::metadata(&p).is_ok_and(|m| m.len() > 3_000_000) {
            return b"null".to_vec();
        }
        std::fs::read(p).unwrap_or(b"null".to_vec())
    }

    pub fn post(&mut self, body: &str) -> Result<(), String> {
        self.touch();
        if !self.set.tune {
            return Err("Bulletins go out on other channels, and this radio stays on one frequency (tune = no).".into());
        }
        if body.len() > self.run.node.cfg.max_body {
            return Err("Too long.".into());
        }
        self.put_up(body);
        Ok(())
    }
    /// A bulletin of this station.
    pub(crate) fn put_up(&mut self, body: &str) {
        let k = self.run.node.post(self.now, body.as_bytes().to_vec());
        self.run.secure(self.now);
        let m = self.run.node.bulletins().iter().find(|b| b.key() == k).cloned().unwrap();
        self.desk.board(&m, self.now);
    }

    /// Our own bulletin: its text is deleted here. Another station's: off our list only, it is still passed on.
    pub fn remove(&mut self, from: Call, num: u16) -> Result<(), String> {
        self.touch();
        let k = openqtc_core::wire::Key { origin: from, bulletin: true, num };
        if !self.run.node.has_bulletin(&k) {
            return Err("That bulletin isn't here.".into());
        }
        self.board.lock().unwrap().hidden(crate::unix(), &k).map_err(|e| format!("Can't save that: {e}"))?;
        self.desk.hide(k);
        self.run.node.withdraw(&k);
        self.run.secure(self.now);
        Ok(())
    }

    pub fn view(&self) -> View {
        let (now, n, r, b) = (self.now, &self.run.node, &self.run, &self.here);
        let mut v = View {
            mode: "radio",
            me: self.set.call.to_string(),
            grid: place::grid_name(self.set.grid),
            pos: place::grid_middle(self.set.grid),
            now: self.desk.clock(now),
            ok: self.connected && r.blocked.is_none() && !r.halted,
            can_send: true,
            share: Some(n.load() * 100.0),
            stations: stations(n, now, |t| self.desk.clock(t)),
            messages: waiting(&self.desk.messages, n, now),
            bulletins: self.desk.boards(n),
            log: self.desk.log.iter().cloned().collect(),
            ..Default::default()
        };
        let place = match r.channel() {
            None => format!("Home frequency, {}", khz(b.home)),
            Some(openqtc_core::wire::DIRECT) => "Direct connection".into(),
            Some(c) => format!("Channel {c}, {}", khz(b.channels.get(usize::from(c)).copied().unwrap_or(0))),
        };
        v.state = if let Some(t) = &self.modem_trouble {
            t.clone()
        } else if r.halted {
            "Can't save to disk: nothing is sent".into()
        } else if let Some(b) = &r.blocked {
            b.clone()
        } else if r.resting {
            format!("Resting: {} minutes of transmitting in the last hour", self.set.hourly)
        } else if !r.transmitting() {
            "Receiving".into()
        } else if let Some(p) = r.connected() {
            // by itself, as opposed to one that the operators asked for
            let what = if n.direct_with().is_some() { "connected with" } else { "passing messages and bulletins with" };
            format!("{place}, {what} {p}")
        } else {
            place
        };
        let left = (self.touched + self.set.away * MIN).saturating_sub(now) / MIN;
        v.tx = Some(Switch { on: r.transmitting(), sending: r.on_air(), finishing: r.finishing(), why: r.stopped.clone(), back: self.back.as_ref().map(|b| (b.since + QUIET).saturating_sub(now).div_ceil(MIN)), home: khz(b.home), left: (r.transmitting() && !self.alone()).then_some(left), alone: self.alone() && r.transmitting(), may_alone: self.may_go_on(), here_only: !config::auto(b), used: r.aired(now) as f64 / MIN as f64, hourly: self.set.hourly, band: b.name.clone(), bands: self.set.bands.iter().map(|b| (b.name.clone(), khz(b.home))).collect(), changing: self.next_band.as_ref().map(|b| format!("{} ({})", b.name, khz(b.home))), next_beacon: r.transmitting().then(|| v.now + n.beacon_due().saturating_sub(now) / 1000), beacon_wait: (r.transmitting() && !self.alone()).then(|| n.beacon_wait(now).div_ceil(1000)), test: self.set.test });
        v.direct = Some(self.direct_view());
        v.setup = Some(self.setup_view());
        let o = self.other.view(v.now);
        for s in o.stations {
            if !v.stations.iter().any(|x| x.call == s.call) {
                v.stations.push(s);
            }
        }
        v.messages.extend(o.messages);
        v.messages.sort_by_key(|m| m.t);
        v.bulletins.extend(o.bulletins);
        v.bulletins.sort_by_key(|b| std::cmp::Reverse(b.t));
        v
    }
}

/// Seconds since 1970 as 2026-12-22 15:04:05Z.
pub(crate) fn utc(t: u64) -> String {
    // days counted from 1 March of the year 0, so that leap days come last
    let z = t / 86400 + 719_468;
    let (era, doe) = (z / 146_097, z % 146_097);
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let m = (5 * doy + 2) / 153;
    let (d, m) = (doy - (153 * m + 2) / 5 + 1, if m < 10 { m + 3 } else { m - 9 });
    format!("{}-{m:02}-{d:02} {:02}:{:02}:{:02}Z", era * 400 + yoe + u64::from(m < 3), t / 3600 % 24, t / 60 % 60, t % 60)
}
/// The other way round.
fn from_utc(s: &str) -> Option<u64> {
    let p = |a: usize, b: usize| s.get(a..b)?.parse::<u64>().ok();
    let (y, m, d) = (p(0, 4)?, p(5, 7)?, p(8, 10)?);
    if s.len() != 20 || y < 1970 || !(1..=12).contains(&m) || !(1..=31).contains(&d) {
        return None;
    }
    let (y, m) = if m < 3 { (y - 1, m + 9) } else { (y, m - 3) };
    let days = y * 365 + y / 4 - y / 100 + y / 400 + (153 * m + 2) / 5 + d - 1;
    Some(days.checked_sub(719_468)? * 86400 + p(11, 13)? * 3600 + p(14, 16)? * 60 + p(17, 19)?)
}

/// The last lines of radio.log, for the page: of the last 24 hours, at most 200. Lines that aren't as `keep_log` writes them are skipped.
pub(crate) fn earlier(p: &Path, now: u64) -> Vec<Entry> {
    let Ok(b) = std::fs::read(p) else { return vec![] };
    let text = String::from_utf8_lossy(&b[b.len().saturating_sub(200_000)..]).into_owned();
    let mut v: Vec<Entry> = vec![];
    for l in text.lines() {
        let Some((t, rest)) = l.split_at_checked(20).and_then(|(t, r)| Some((from_utc(t)?, r.strip_prefix(' ')?))) else { continue };
        let Some((way, mut text)) = rest.split_once(' ').map(|(w, x)| (w, x.trim_start())) else { continue };
        let Some(way) = ["in", "out", "info"].into_iter().find(|w| *w == way) else { continue };
        let mut snr = None;
        if let Some((a, s)) = text.rsplit_once(" (").filter(|_| way == "in").and_then(|(a, s)| Some((a, s.strip_suffix(" dB)")?.parse::<f64>().ok()?))) {
            (text, snr) = (a, Some(s));
        }
        // a modem that was tried again and again fills the list with the same two lines
        let again = way == "info" && v.iter().rev().take(2).any(|e| e.text == text);
        if t + 86_400 > now && t <= now && !again {
            v.push(Entry { radio: "", n: 0, t, way, snr, text: text.into() });
        }
    }
    v.split_off(v.len().saturating_sub(200))
}

#[test]
fn dates() {
    for (t, s) in [(0, "1970-01-01 00:00:00Z"), (951_782_400, "2000-02-29 00:00:00Z"), (1_797_953_715, "2026-12-22 15:35:15Z"), (1_798_761_599, "2026-12-31 23:59:59Z")] {
        assert_eq!(utc(t), s);
        assert_eq!(from_utc(s), Some(t));
    }
}

fn autos(b: &crate::bands::Band) -> Vec<bool> {
    b.channels.iter().map(|f| rules::may_alone(if b.fm { Sig::Fm } else { Sig::Narrow }, *f)).collect()
}

pub fn stations(n: &Node, now: u64, clock: impl Fn(u64) -> u64) -> Vec<Station> {
    let far = n.far(now);
    let mut v: Vec<Station> = n
        .stations(now)
        .into_iter()
        .filter(|s| !far.iter().any(|f| f.call == Some(s.call)))
        .map(|s| Station {
            call: s.call.to_string(),
            net: "relay",
            pos: place::grid_middle(s.grid),
            grid: place::grid_name(s.grid),
            snr: Some(s.snr),
            last: clock(s.last),
            hears_us: s.hears_us,
            two_way: Some(s.two_way),
            relay: s.relay,
            attended: s.attended,
            stays: s.stays,
            hears: s.hears.iter().map(|(c, v)| (c.to_string(), *v)).collect(),
            note: if s.away { "busy on another channel".into() } else { String::new() },
            asked: s.asked.map(&clock),
            ..Default::default()
        })
        .collect();
    v.extend(far.into_iter().map(|f| through(f.call, f.code, f.via.to_string(), f.snr, clock(f.last), f.grid)));
    v
}

/// A station that only a neighbour hears.
pub fn through(call: Option<Call>, code: u16, via: String, snr: Option<f64>, last: u64, grid: u16) -> Station {
    let how = snr.map_or(format!("{via} has a way there"), |s| format!("{via} hears it at {s:.0} dB"));
    Station {
        call: call.map_or(format!("?{code:04X}"), |c| c.to_string()),
        net: "relay",
        pos: place::grid_middle(grid),
        grid: place::grid_name(grid),
        last,
        nameless: call.is_none(),
        more: snr.is_none(),
        note: format!("Not heard here. {how}.{}", if call.is_none() { " Its call sign hasn't been read yet." } else { "" }),
        via: Some(via),
        ..Default::default()
    }
}

/// Adds where the waiting ones will go.
pub fn waiting(v: &[Message], n: &Node, now: u64) -> Vec<Message> {
    v.iter()
        .map(|m| {
            let mut m = m.clone();
            if m.mine && m.state == "waiting" {
                let k = Key { origin: n.cfg.call, bulletin: false, num: m.id.rsplit('/').next().unwrap().parse().unwrap() };
                m.via = n.plan(&k, now).map(|c| c.to_string());
            }
            m
        })
        .collect()
}
