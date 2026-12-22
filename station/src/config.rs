//! The settings file of a real station.
use crate::bands::{self, Band};
use openqtc_core::rules::{self, Sig};
use openqtc_core::{call::Call, place};
use openqtc_modem::rig::khz;

#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    pub call: Call,
    pub grid: u16,
    /// The first is used at the start.
    pub bands: Vec<Band>,
    pub modem: String,
    pub modem_ports: [u16; 3],
    pub rig: String,
    pub mode: String,
    pub relay: bool,
    pub boards: bool,
    /// Minutes without a sign of the operator until they count as gone.
    pub away: u64,
    /// Then go on alone instead of switching transmitting off.
    pub unattended: bool,
    /// Alone, also answer operators outside the segments for automatic stations.
    pub outside: bool,
    /// Minutes the transmitter may be on in an hour while alone.
    pub hourly: u64,
    pub folder: String,
}

pub const EXAMPLE: &str = "\
# Settings for OpenQTC. Everything after # is a remark.
# As they stand they are meant to keep a US station within Part 97 (General class or higher). The reasons, and what changes
# if you change them: docs/RULES.md. You are the control operator: what the station sends is your responsibility.

call     = N0CALL
grid     = EM12

# The bands to use, the first one at the start: 80m 40m 30m 20m 15m 12m 10m 6m 2m
# For 2 m FM write 2mfm alone, and start xara with --fm.
# The frequencies are a proposal, not an agreed plan: listen first, others use them too.
bands    = 30m 20m 40m 80m

# Your own frequencies for a band, in kHz (the dial, upper sideband). Every station of the network needs the same home
# frequency and the same channels in the same order. A w after a direct frequency means 2300 Hz wide.
# 30m.home     = 10143.0
# 30m.channels = 10141.25 10142.0 10147.0
# 30m.direct   = 10147.0

# Xara: its computer, and its command, data and KISS ports.
modem    = 127.0.0.1
ports    = 8300 8301 8100

# Hamlib's rigctld, or yaesu-netradio's CAT port. The modem keys the transmitter; this program only tunes.
rig      = 127.0.0.1:4533
mode     = PKTUSB   # PKTFM or FM for 2mfm

relay    = yes      # pass on other stations' messages
bulletins = yes

away     = 30       # minutes without the operator until they count as gone, 5 to 60
unattended = no     # then: no = stop transmitting, yes = go on alone, within the rules for automatic stations
outside  = no       # yes = alone, also answer operators outside the segments for automatic stations. Recommended: no.
                    # The rules allow that up to 500 Hz (97.221(c)), but xara's 500 Hz signal measures 580 to 1070 Hz.
                    # Yours to decide, for instance in an emergency (97.403): see docs/RULES.md
hourly   = 10       # minutes the transmitter may be on in an hour while alone, 1 to 30

folder   = station-data
";

impl Settings {
    pub fn read(text: &str) -> Result<Settings, String> {
        let mut m = std::collections::HashMap::new();
        for (n, l) in text.lines().enumerate() {
            let l = l.split('#').next().unwrap().trim();
            if l.is_empty() {
                continue;
            }
            let (k, v) = l.split_once('=').ok_or(format!("line {}: expected name = value", n + 1))?;
            if m.insert(k.trim().to_string(), v.trim().to_string()).is_some() {
                return Err(format!("line {}: {} is there twice", n + 1, k.trim()));
            }
        }
        let mut get = |k: &str| m.remove(k).filter(|v| !v.is_empty());
        let yes = |k: &str, v: Option<String>, other: bool| match v.as_deref() {
            None => Ok(other),
            Some("yes") => Ok(true),
            Some("no") => Ok(false),
            _ => Err(format!("{k} is yes or no")),
        };
        let number = |k: &str, v: Option<String>, other: u64, lo: u64, hi: u64| {
            v.map_or(Ok(other), |v| v.parse()).ok().filter(|v| (lo..=hi).contains(v)).ok_or(format!("{k}: {lo} to {hi} minutes"))
        };
        let c = get("call").ok_or("call is missing")?.to_uppercase();
        let call = Call::parse(&c).filter(|_| c != "N0CALL").ok_or(format!("call: put your own call sign, not {c}"))?;
        let g = get("grid").ok_or("grid is missing")?;
        let grid = Some(place::grid_code(&g)).filter(|c| *c > 0).ok_or(format!("grid: {g} is not a grid square"))?;
        let mut all: Vec<Band> = vec![];
        for name in get("bands").ok_or("bands is missing")?.split_whitespace() {
            let mut b = bands::plan(name).ok_or(format!("bands: {name} is unknown; there are {}", bands::names().collect::<Vec<_>>().join(" ")))?;
            if all.iter().any(|o| o.name == name) {
                return Err(format!("bands: {name} is there twice"));
            }
            if let Some(v) = get(&format!("{name}.home")) {
                b.home = bands::hz(&v)?;
            }
            if let Some(v) = get(&format!("{name}.channels")) {
                b.channels = bands::list(&v)?;
            }
            if let Some(v) = get(&format!("{name}.direct")) {
                b.direct = bands::places(&v)?;
            }
            check(&b)?;
            all.push(b);
        }
        let fm = all.first().ok_or("bands is empty")?.fm;
        if fm && all.len() > 1 || all.iter().any(|b| b.fm != fm) {
            return Err("bands: 2mfm must be alone, since xara is started for FM or for sideband".into());
        }
        let p: Vec<u16> = get("ports").unwrap_or("8300 8301 8100".into()).split_whitespace().map(|p| p.parse().map_err(|_| format!("ports: {p}"))).collect::<Result<_, _>>()?;
        let s = Settings {
            call,
            grid,
            bands: all,
            modem: get("modem").unwrap_or("127.0.0.1".into()),
            modem_ports: p.try_into().map_err(|_| "ports: command, data and KISS port")?,
            rig: get("rig").ok_or("rig is missing")?,
            mode: get("mode").unwrap_or(if fm { "PKTFM" } else { "PKTUSB" }.into()),
            relay: yes("relay", get("relay"), true)?,
            boards: yes("bulletins", get("bulletins"), true)?,
            away: number("away", get("away"), 30, 5, 60)?,
            unattended: yes("unattended", get("unattended"), false)?,
            outside: yes("outside", get("outside"), false)?,
            hourly: number("hourly", get("hourly"), 10, 1, 30)?,
            folder: get("folder").unwrap_or("station-data".into()),
        };
        if s.mode.is_empty() || !s.mode.bytes().all(|b| b.is_ascii_alphanumeric()) {
            return Err("mode: Hamlib's name, such as PKTUSB or USB".into());
        }
        if s.mode.contains("FM") != fm {
            return Err(format!("mode: {} doesn't suit {}", s.mode, s.bands[0].name));
        }
        match m.keys().next() {
            Some(k) => Err(format!("{k} is unknown, or for a band that isn't listed in bands")),
            None => Ok(s),
        }
    }
}

fn check(b: &Band) -> Result<(), String> {
    let n = &b.name;
    let sig = if b.fm { Sig::Fm } else { Sig::Narrow };
    let band = rules::band(sig, bands::plan(n).unwrap().home);
    if rules::band(sig, b.home) != band || !rules::may_alone(sig, b.home) {
        return Err(format!("{n}.home: {} is outside the segments for automatic stations (97.221(b))", khz(b.home)));
    }
    if let Some(c) = b.channels.iter().find(|c| rules::band(sig, **c) != band) {
        return Err(format!("{n}.channels: {} is outside the part of the band for data (General class)", khz(*c)));
    }
    if !(3..=32).contains(&b.channels.len()) {
        return Err(format!("{n}.channels: 3 to 32 are needed"));
    }
    if !b.channels.iter().any(|c| rules::may_alone(sig, *c)) {
        return Err(format!("{n}.channels: at least one must be inside a segment for automatic stations"));
    }
    if let Some((f, _)) = b.direct.iter().find(|(f, w)| b.fm && *w || rules::band(if *w { Sig::Wide } else { sig }, *f) != band) {
        return Err(format!("{n}.direct: {} doesn't suit a signal that wide", khz(*f)));
    }
    let mut all = b.channels.clone();
    all.push(b.home);
    all.sort();
    let least = if b.fm { 15_000 } else { 750 };
    if all.windows(2).any(|w| w[1] - w[0] < least) {
        return Err(format!("{n}: home and channels must be at least {} kHz apart", f64::from(least) / 1000.0));
    }
    Ok(())
}
