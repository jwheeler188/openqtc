//! The settings file of a real station.
use crate::bands::{self, Band};
use openqtc_core::rules::{self, Sig};
use openqtc_core::{call::Call, place};
use openqtc_modem::rig::khz;

#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    pub call: Call,
    pub grid: u16,
    /// The operator's license: Extra class, or General.
    pub extra: bool,
    /// The first is used at the start.
    pub bands: Vec<Band>,
    pub modem: String,
    pub modem_ports: [u16; 3],
    pub rig: String,
    pub mode: String,
    /// The program can change the radio's frequency. If not, there is one band, no channels, and longer messages go in parts.
    pub tune: bool,
    pub relay: bool,
    pub boards: bool,
    /// Days until an own message without a receipt is given up, and until another station's is no longer kept.
    pub give_up: u64,
    pub give_up_relay: u64,
    /// Whose messages and bulletins aren't passed on.
    pub block: Vec<Call>,
    /// Minutes without a sign of the operator until they count as gone.
    pub away: u64,
    /// Then go on alone instead of switching transmitting off.
    pub unattended: bool,
    /// Alone, also answer operators outside the segments for automatic stations.
    pub outside: bool,
    /// Minutes the transmitter may be on in an hour while alone.
    pub hourly: u64,
    /// Test mode: a beacon every 15 minutes instead of every hour.
    pub test: bool,
    pub folder: String,
    /// Other stations' messages may go from one radio to the other.
    pub gateway: bool,
    /// The second radio, on FM, while the first is on HF. It has what it doesn't say itself from the first.
    pub fm: Option<Box<Settings>>,
}

pub const EXAMPLE: &str = "\
# Settings for OpenQTC. Everything after # is a remark.
# As they stand they are meant to keep a US station within Part 97 (General class or higher). The reasons, and what changes
# if you change them: docs/RULES.md. You are the control operator: what the station sends is your responsibility.

call     = N0CALL
grid     = EM12
class    = general  # your license: general or extra. extra also allows the first 25 kHz of 80, 40, 20 and 15 m

# The bands to use, the first one at the start: 80m 40m 30m 20m 15m 12m 10m 6m 2m
# FM: 2mfm, 70cmfm or both, but none of the others beside them, and start xara with --fm.
# The frequencies are a proposal, not an agreed plan: listen first, others use them too.
bands    = 30m 20m 40m 80m

# Your own frequencies for a band, in kHz (the dial, upper sideband). Every station of the network needs the same home
# frequency and the same channels in the same order. A w after a direct frequency means 2300 Hz wide.
# Outside the segments for automatic stations a home frequency works only while you are there: then the station never goes on
# alone, whatever the line unattended says.
# 30m.home     = 10143.0
# 30m.channels = 10141.25 10142.0 10147.0
# 30m.direct   = 10144.0 10145.0 10147.0

# Xara: its computer, and its command, data and KISS ports.
modem    = 127.0.0.1
ports    = 8300 8301 8100

# Hamlib's rigctld, or yaesu-netradio's CAT port. The modem keys the transmitter; this program only tunes.
rig      = 127.0.0.1:4533
mode     = PKTUSB   # PKTFM or FM for the FM bands
tune     = yes      # no = the radio only gets keyed and stays on the home frequency: messages up to 150 characters, no
                    # bulletins, no direct links. Then list one band only.

relay    = yes      # pass on other stations' messages
bulletins = yes
give_up       = 14  # days until a message of yours that brought no receipt is given up, 1 to 14
give_up_relay = 14  # days this station keeps another station's message that it can't pass on, 1 to 14
# block  = Q1AA Q2BB  # don't pass on what these stations wrote. Messages from them to you still arrive

away     = 30       # minutes without the operator until they count as gone, 5 to 60
unattended = yes    # then: yes = go on alone, within the rules for automatic stations, no = stop transmitting
outside  = no       # yes = alone, also answer operators outside the segments for automatic stations. Recommended: no.
                    # The rules allow that up to 500 Hz (97.221(c)), but xara's 500 Hz signal measures 580 to 1070 Hz.
                    # Yours to decide, for instance in an emergency (97.403): see docs/RULES.md
hourly   = 10       # minutes the transmitter may be on in an hour while alone, 1 to 30
test     = no       # yes = a beacon every 15 minutes instead of every hour, while you try things out

folder   = station-data

# A second radio for FM nearby, while the one above is on HF: one station, one mailbox. See docs/TWO-RADIOS.md. It needs a copy
# of xara of its own, started with --fm, on other ports. Switched on and off under Settings in the page, or here: take the # away.
# second_radio = yes           # no = these lines stay, but the second radio isn't used
# fm.bands  = 2mfm             # 2mfm, 70cmfm or both
# fm.modem  = 127.0.0.1
# fm.ports  = 8320 8321 8322
# fm.rig    = 127.0.0.1:4538
# fm.mode   = PKTFM            # or FM
# fm.tune   = yes
# Also possible with fm. in front, for another value than above: relay bulletins away unattended hourly test
# gateway   = yes              # pass other stations' messages from one radio to the other. What goes out on HF is your responsibility
";

type Lines = std::collections::HashMap<String, String>;
/// What the second radio can have for itself.
const OWN: &[&str] = &["bands", "modem", "ports", "rig", "mode", "tune", "relay", "bulletins", "away", "unattended", "hourly", "test"];

impl Settings {
    pub fn read(text: &str) -> Result<Settings, String> {
        let mut m: Lines = Lines::new();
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
        let own: Lines = m.iter().filter_map(|(k, v)| Some((k.strip_prefix("fm.")?.to_string(), v.clone()))).collect();
        m.retain(|k, _| !k.starts_with("fm."));
        let gateway = m.remove("gateway");
        let second = match m.remove("second_radio").as_deref() {
            None | Some("") => !own.is_empty(),
            Some("yes") => true,
            Some("no") => false,
            _ => return Err("second_radio is yes or no".into()),
        };
        let mut s = Settings::one(m.clone())?;
        s.gateway = match gateway.as_deref() {
            None | Some("" | "yes") => true,
            Some("no") => false,
            _ => return Err("gateway is yes or no".into()),
        };
        if !second {
            return Ok(s);
        }
        if own.get("bands").is_none_or(|b| b.is_empty()) {
            return Err("fm.bands is missing: the second radio needs it".into());
        }
        if s.bands[0].fm {
            return Err("bands: with a second radio (fm.bands) the first one is for HF".into());
        }
        if let Some(k) = own.keys().find(|k| !OWN.contains(&k.as_str())) {
            return Err(format!("fm.{k} is unknown"));
        }
        for k in ["ports", "rig"] {
            if !own.contains_key(k) {
                return Err(format!("fm.{k} is missing: the second radio needs its own"));
            }
        }
        // what belongs to the first radio alone isn't taken over
        for k in ["mode", "tune", "hourly"] {
            m.remove(k);
        }
        m.extend(own);
        let mut f = Settings::one(m).map_err(|e| format!("second radio (fm.): {e}"))?;
        if !f.bands[0].fm {
            return Err("fm.bands: the second radio is for FM: 2mfm, 70cmfm or both".into());
        }
        if f.modem == s.modem && f.modem_ports.iter().any(|p| s.modem_ports.contains(p)) {
            return Err("fm.ports: each radio needs a xara of its own, on other ports".into());
        }
        if f.rig == s.rig {
            return Err("fm.rig: that is the first radio".into());
        }
        f.folder = std::path::Path::new(&s.folder).join("fm").display().to_string();
        s.fm = Some(Box::new(f));
        Ok(s)
    }

    fn one(mut m: Lines) -> Result<Settings, String> {
        let mut get = |k: &str| m.remove(k).filter(|v| !v.is_empty());
        let yes = |k: &str, v: Option<String>, other: bool| match v.as_deref() {
            None => Ok(other),
            Some("yes") => Ok(true),
            Some("no") => Ok(false),
            _ => Err(format!("{k} is yes or no")),
        };
        let number = |k: &str, v: Option<String>, other: u64, lo: u64, hi: u64| {
            let unit = if k.starts_with("give_up") { "days" } else { "minutes" };
            v.map_or(Ok(other), |v| v.parse()).ok().filter(|v| (lo..=hi).contains(v)).ok_or(format!("{k}: {lo} to {hi} {unit}"))
        };
        let c = get("call").ok_or("call is missing")?.to_uppercase();
        let call = Call::parse(&c).filter(|_| c != "N0CALL").ok_or(format!("call: put your own call sign, not {c}"))?;
        let g = get("grid").ok_or("grid is missing")?;
        let grid = Some(place::grid_code(&g)).filter(|c| *c > 0).ok_or(format!("grid: {g} is not a grid square"))?;
        let extra = match get("class").map(|v| v.to_lowercase()).as_deref() {
            None | Some("general") => false,
            Some("extra") => true,
            _ => return Err("class is general or extra".into()),
        };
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
            check(&b, extra)?;
            all.push(b);
        }
        let fm = all.first().ok_or("bands is empty")?.fm;
        if all.iter().any(|b| b.fm != fm) {
            return Err("bands: 2mfm and 70cmfm can't be together with the others, since xara is started for FM or for sideband".into());
        }
        let p: Vec<u16> = get("ports").unwrap_or("8300 8301 8100".into()).split_whitespace().map(|p| p.parse().map_err(|_| format!("ports: {p}"))).collect::<Result<_, _>>()?;
        let s = Settings {
            call,
            grid,
            extra,
            bands: all,
            modem: get("modem").unwrap_or("127.0.0.1".into()),
            modem_ports: p.try_into().map_err(|_| "ports: command, data and KISS port")?,
            rig: get("rig").ok_or("rig is missing")?,
            mode: get("mode").unwrap_or(if fm { "PKTFM" } else { "PKTUSB" }.into()),
            tune: yes("tune", get("tune"), true)?,
            relay: yes("relay", get("relay"), true)?,
            boards: yes("bulletins", get("bulletins"), true)?,
            give_up: number("give_up", get("give_up"), 14, 1, 14)?,
            give_up_relay: number("give_up_relay", get("give_up_relay"), 14, 1, 14)?,
            block: get("block").unwrap_or_default().split_whitespace().map(|c| Call::parse(c).map(Call::base).ok_or(format!("block: {c} is not a call sign"))).collect::<Result<_, _>>()?,
            away: number("away", get("away"), 30, 5, 60)?,
            unattended: yes("unattended", get("unattended"), true)?,
            outside: yes("outside", get("outside"), false)?,
            hourly: number("hourly", get("hourly"), 10, 1, 30)?,
            test: yes("test", get("test"), false)?,
            folder: get("folder").unwrap_or("station-data".into()),
            gateway: true,
            fm: None,
        };
        if s.mode.is_empty() || !s.mode.bytes().all(|b| b.is_ascii_alphanumeric()) {
            return Err("mode: Hamlib's name, such as PKTUSB or USB".into());
        }
        if !s.tune && s.bands.len() > 1 {
            return Err("bands: with tune = no list one band only, the one the radio is on".into());
        }
        if s.mode.contains("FM") != fm {
            return Err(format!("mode: {} doesn't suit {}", s.mode, s.bands[0].name));
        }
        // frequencies kept for a band that isn't in use do no harm; a misspelt name must be noticed
        m.retain(|k, _| !k.split_once('.').is_some_and(|(n, f)| bands::plan(n).is_some() && ["home", "channels", "direct"].contains(&f)));
        match m.keys().next() {
            Some(k) => Err(format!("{k} is unknown")),
            None => Ok(s),
        }
    }
}

fn sig(b: &Band) -> Sig {
    if b.fm { Sig::Fm } else { Sig::Narrow }
}
/// May a station with nobody there send on this home frequency (97.221(b))? Elsewhere it works only with an operator.
pub fn auto(b: &Band) -> bool {
    rules::may_alone(sig(b), b.home)
}

/// Checks one band's frequencies against the rules (97.301, 97.305) and against each other. `extra`: the operator's class.
pub fn check(b: &Band, extra: bool) -> Result<(), String> {
    let n = &b.name;
    let sig = sig(b);
    let band = rules::band(sig, bands::plan(n).unwrap().home);
    let wrong = |what: &str, s: Sig, hz: u32| {
        if rules::band(s, hz) != band {
            Err(format!("{n}.{what}: {} is outside the part of the band for data{}", khz(hz), if s == Sig::Wide { ", for a signal that wide" } else { "" }))
        } else if rules::on_aprs(s, hz) {
            Err(format!("{n}.{what}: {} is on the APRS frequency, 144390 kHz, or too close to it", khz(hz)))
        } else if !rules::may_send(s, hz, extra) {
            Err(format!("{n}.{what}: {} is for Extra class only. If you have that license, choose Extra under Settings (class = extra)", khz(hz)))
        } else {
            Ok(())
        }
    };
    wrong("home", sig, b.home)?;
    for c in &b.channels {
        wrong("channels", sig, *c)?;
    }
    if !(3..=32).contains(&b.channels.len()) {
        return Err(format!("{n}.channels: 3 to 32 are needed"));
    }
    if !b.channels.iter().any(|c| rules::may_alone(sig, *c)) {
        return Err(format!("{n}.channels: at least one must be inside a segment for automatic stations"));
    }
    for (f, w) in &b.direct {
        wrong("direct", if *w { Sig::Wide } else { sig }, *f)?;
    }
    if let Some((f, _)) = b.direct.iter().find(|(_, w)| b.fm && *w) {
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

/// The dials where a band's home frequency may be and the station may go on alone: the whole signal inside a segment for
/// automatic stations, and far enough from the band's channels. Steps of 50 Hz, or 5 kHz in FM; Hz, lowest and highest of
/// each stretch.
pub fn home_ranges(b: &Band) -> Vec<(u32, u32)> {
    let least = if b.fm { 15_000 } else { 750 };
    alone_ranges(b, |f| b.channels.iter().all(|c| c.abs_diff(f) >= least))
}
/// The same without the distance from the channels: where such a station may answer a direct connection.
pub fn auto_ranges(b: &Band) -> Vec<(u32, u32)> {
    alone_ranges(b, |_| true)
}
fn alone_ranges(b: &Band, ok: impl Fn(u32) -> bool) -> Vec<(u32, u32)> {
    let sig = sig(b);
    let step = if b.fm { 5000 } else { 50 };
    let Some(band) = bands::plan(&b.name).and_then(|p| rules::band(sig, p.home)) else { return vec![] };
    let &(lo, hi) = rules::DATA.get(band).unwrap();
    let mut v: Vec<(u32, u32)> = vec![];
    for f in (lo.div_ceil(step) * step..=hi).step_by(step as usize) {
        if rules::may_alone(sig, f) && ok(f) {
            match v.last_mut() {
                Some(r) if r.1 + step == f => r.1 = f,
                _ => v.push((f, f)),
            }
        }
    }
    v
}

/// The lowest and highest dial for a home frequency while the operator is there.
pub fn attended_range(b: &Band, extra: bool) -> Option<(u32, u32)> {
    dials(b, sig(b), extra)
}
/// The same for any signal.
pub fn dials(b: &Band, sig: Sig, extra: bool) -> Option<(u32, u32)> {
    let step = if b.fm { 5000 } else { 50 };
    let band = rules::band(self::sig(b), bands::plan(&b.name)?.home)?;
    let (lo, hi) = rules::DATA[band];
    let ok = |f: &u32| rules::band(sig, *f) == Some(band) && rules::may_send(sig, *f, extra);
    let from = (lo - 5000).div_ceil(step) * step;
    Some(((from..=hi).step_by(step as usize).find(ok)?, (from..=hi).rev().filter(|f| f % step == 0).find(ok)?))
}

fn key(l: &str) -> Option<String> {
    l.split('#').next().unwrap().split_once('=').map(|(k, _)| k.trim().to_string())
}
/// The new value where the old one was: spacing and remark stay.
fn put(l: &str, v: &str) -> String {
    let l = l.strip_prefix("#off ").unwrap_or(l);
    let (head, rest) = l.split_once('=').unwrap();
    match rest.find('#') {
        Some(r) => format!("{head}= {v:<w$}{}", &rest[r..], w = (r.max(2) - 2).max(v.len() + 1)),
        None => format!("{head}= {v}"),
    }
}

/// The old file stays beside it, and the new one replaces it in one go.
pub fn save(p: &std::path::Path, new: &str) -> Result<(), String> {
    let tmp = p.with_extension("conf.new");
    std::fs::copy(p, p.with_extension("conf.bak")).and_then(|_| std::fs::write(&tmp, new)).and_then(|_| std::fs::rename(&tmp, p)).map_err(|e| format!("Can't save {}: {e}", p.display()))
}

/// The settings file with one other value. A line that isn't there yet comes after the line `after`, or at the end.
pub fn with(text: &str, k: &str, v: &str, after: &str) -> String {
    let mut lines: Vec<String> = text.lines().map(String::from).collect();
    let at = |lines: &[String], k: &str| lines.iter().rposition(|l| key(l).as_deref() == Some(k));
    match at(&lines, k) {
        Some(i) => lines[i] = put(&lines[i], v),
        None => {
            let i = at(&lines, after).map_or(lines.len(), |i| i + 1);
            lines.insert(i, format!("{k:<13} = {v}"));
        }
    }
    lines.join("\n") + "\n"
}

/// What a line says, without its remark.
pub fn value(text: &str, k: &str) -> Option<String> {
    let l = text.lines().rfind(|l| key(l).as_deref() == Some(k))?;
    Some(l.split('#').next().unwrap().split_once('=')?.1.trim().to_string()).filter(|v| !v.is_empty())
}

/// What the page asks about the second radio: the line in the settings, and what stands there at first.
pub const SECOND: [(&str, &str); 4] = [("bands", "2mfm"), ("ports", "8320 8321 8322"), ("rig", "127.0.0.1:4538"), ("mode", "PKTFM")];

/// The settings file with the second radio switched on or off. Switched off its lines stay. `want`: values for `SECOND`; the
/// others keep what they have.
pub fn with_second(text: &str, on: bool, want: &[(&str, &str)]) -> Result<String, String> {
    let mut t = with(text, "second_radio", if on { "yes" } else { "no" }, "");
    if !on {
        return Ok(t);
    }
    let mut after = "second_radio".to_string();
    for (k, first) in SECOND {
        let line = format!("fm.{k}");
        let new = want.iter().find(|w| w.0 == k).map(|w| w.1.trim()).filter(|v| !v.is_empty());
        if new.is_some_and(|v| v.len() > 80 || v.chars().any(|c| c.is_control() || c == '#' || c == '=')) {
            return Err(format!("{line}: that can't be right"));
        }
        let old = value(&t, &line);
        t = with(&t, &line, new.or(old.as_deref()).unwrap_or(first), &after);
        after = line;
    }
    Ok(t)
}

/// The second radio's settings. `start`: the file the program was started with; `file`: the one the page's changes go to, often the
/// same. With the package that one has lines only its scripts know, so only what belongs here is taken from it.
pub fn second(start: &str, file: &str) -> Result<Settings, String> {
    let ours = |l: &&str| key(l).is_some_and(|k| {
        ["bands", "class", "second_radio"].contains(&k.as_str()) || k.starts_with("fm.") || k.split_once('.').is_some_and(|(b, f)| bands::plan(b).is_some() && ["home", "channels", "direct"].contains(&f))
    });
    let t: Vec<&str> = start.lines().filter(|l| !ours(l)).chain(file.lines().filter(ours)).collect();
    Settings::read(&t.join("\n"))?.fm.map(|f| *f).ok_or("There is no second radio in the settings.".into())
}

/// The settings file with other bands, or other frequencies for them. Remarks and everything else stay as they are. A band
/// switched off keeps its own frequencies, as a line that starts with "#off ", for when it is switched on again. `line`: which
/// radio's bands, "bands" or "fm.bands".
pub fn rewrite(line: &str, text: &str, all: &[Band]) -> Result<String, String> {
    let off_key = |l: &str| l.strip_prefix("#off ").and_then(key);
    let khz = |hz: u32| {
        let s = format!("{:.3}", f64::from(hz) / 1000.0);
        let s = s.trim_end_matches('0');
        if s.ends_with('.') { format!("{s}0") } else { s.to_string() }
    };
    let mut lines: Vec<String> = text.lines().map(String::from).collect();
    let names: Vec<&str> = all.iter().map(|b| b.name.as_str()).collect();
    let at = lines.iter().position(|l| key(l).as_deref() == Some(line)).ok_or(format!("{line} is missing"))?;
    lines[at] = put(&lines[at], &names.join(" "));
    let two = lines.iter().any(|l| key(l).as_deref() == Some("fm.bands"));
    // a band switched off: its own frequencies become remarks
    for l in lines.iter_mut() {
        let whose = key(l).and_then(|k| bands::plan(k.split_once('.')?.0));
        // the other radio's stay as they are
        if whose.is_some_and(|b| !names.contains(&b.name.as_str()) && (!two || Some(b.fm) == all.first().map(|a| a.fm))) {
            *l = format!("#off {l}");
        }
    }
    for b in all {
        let p = bands::plan(&b.name).ok_or(format!("bands: {} is unknown", b.name))?;
        let fields = [
            ("home", khz(b.home), b.home == p.home),
            ("channels", b.channels.iter().map(|f| khz(*f)).collect::<Vec<_>>().join(" "), b.channels == p.channels),
            ("direct", b.direct.iter().map(|(f, w)| format!("{}{}", khz(*f), if *w { "w" } else { "" })).collect::<Vec<_>>().join(" "), b.direct == p.direct),
        ];
        for (field, v, plain) in fields {
            let k = format!("{}.{field}", b.name);
            let mine = |l: &String| key(l).as_deref() == Some(k.as_str());
            let old = lines.iter().position(mine).or_else(|| lines.iter().position(|l| off_key(l).as_deref() == Some(k.as_str())));
            match old {
                Some(j) => lines[j] = put(&lines[j], &v),
                // the plan's own needs no line
                None if plain => {}
                None => {
                    // after the other bands' own frequencies, or else after the remarks about them, or else after bands
                    let theirs = lines.iter().rposition(|l| key(l).is_some_and(|k| k.contains('.')));
                    let remarks = (at + 1..lines.len()).take_while(|j| lines[*j].trim_start().starts_with('#') || lines[*j].trim().is_empty()).filter(|j| lines[*j].contains(".direct")).last();
                    let j = theirs.or(remarks).unwrap_or(at);
                    lines.insert(j + 1, format!("{k:<13}= {v}"));
                }
            }
        }
    }
    let mut out = lines.join("\n");
    if text.ends_with('\n') {
        out.push('\n');
    }
    // what is written must read back as the same bands; the file may hold other things too (the package's my-station.conf)
    let only: String = out.lines().filter(|l| key(l).is_some_and(|k| ["bands", "class", "modem", "ports", "rig"].contains(&k.as_str()) || k.contains('.'))).map(|l| format!("{l}\n")).collect();
    let rig = if only.lines().any(|l| key(l).as_deref() == Some("rig")) { "" } else { "rig = 127.0.0.1:4532\n" };
    let s = Settings::read(&format!("call = Q0AAA\ngrid = AA00\n{rig}{only}"))?;
    if (if line == "bands" { Some(s.bands) } else { s.fm.map(|f| f.bands) }).as_deref() != Some(all) {
        return Err("the settings file can't be written so that it reads back the same".into());
    }
    Ok(out)
}

/// Every band, with the frequencies the file gives it: in use, or kept from when it was switched off. The plan's otherwise.
pub fn known(text: &str, extra: bool) -> Vec<Band> {
    let mut m = std::collections::HashMap::new();
    for l in text.lines() {
        let l = l.strip_prefix("#off ").unwrap_or(l).split('#').next().unwrap();
        if let Some((k, v)) = l.split_once('=') {
            m.insert(k.trim().to_string(), v.trim().to_string());
        }
    }
    bands::names()
        .map(|n| {
            let mut b = bands::plan(n).unwrap();
            let get = |f: &str| m.get(&format!("{n}.{f}"));
            let mut c = b.clone();
            if let Some(v) = get("home").and_then(|v| bands::hz(v).ok()) {
                c.home = v;
            }
            if let Some(v) = get("channels").and_then(|v| bands::list(v).ok()) {
                c.channels = v;
            }
            if let Some(v) = get("direct").and_then(|v| bands::places(v).ok()) {
                c.direct = v;
            }
            if check(&c, extra).is_ok() {
                b = c;
            }
            b
        })
        .collect()
}
