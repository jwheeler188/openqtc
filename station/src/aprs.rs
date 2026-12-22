//! Reads APRS: AX.25 frames, then positions (plain, compressed, Mic-E), messages, status, objects, items, weather.
//! Same results as ft897_aprs.py of yaesu-netradio; tests/aprs.py compares the two.

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Packet {
    pub src: String,
    pub dst: String,
    pub path: Vec<String>,
    pub info: String,
    /// position, weather, object, item, message, bulletin, ack, rej, status, other
    pub kind: &'static str,
    /// Object or item name.
    pub name: Option<String>,
    pub alive: bool,
    pub pos: Option<(f64, f64)>,
    /// Symbol table and symbol.
    pub symbol: Option<(char, char)>,
    pub to: Option<String>,
    pub msgno: Option<String>,
    /// Message text, status or comment.
    pub text: String,
    /// Degrees, km/h.
    pub motion: Option<(f64, f64)>,
    pub wx: Vec<(&'static str, f64)>,
}

/// AX.25 UI frame without a layer 3 protocol.
pub fn ax25(f: &[u8]) -> Option<Packet> {
    let mut a = vec![];
    let mut i = 0;
    while let Some(b) = f.get(i..i + 7) {
        let call: String = b[..6].iter().map(|c| (c >> 1) as char).collect();
        let ssid = b[6] >> 1 & 15;
        a.push((format!("{}{}", call.trim(), if ssid > 0 { format!("-{ssid}") } else { String::new() }), b[6] & 0x80 != 0));
        i += 7;
        if b[6] & 1 != 0 {
            break;
        }
    }
    if a.len() < 2 || f.get(i..i + 2)? != [3, 0xF0] {
        return None;
    }
    let info: String = f[i + 2..].iter().map(|b| *b as char).collect();
    let path = a[2..].iter().map(|(c, h)| format!("{c}{}", if *h { "*" } else { "" })).collect();
    Some(read(&a[1].0, &a[0].0, path, info.trim_end_matches(['\r', '\n'])))
}

pub fn tnc2(line: &str) -> Option<Packet> {
    let (head, info) = line.split_once(':')?;
    let (src, rest) = head.split_once('>')?;
    let mut p = rest.split(',').map(String::from);
    let dst = p.next()?;
    Some(read(src, &dst, p.collect(), info))
}

fn read(src: &str, dst: &str, path: Vec<String>, info: &str) -> Packet {
    let mut p = Packet { src: src.into(), dst: dst.into(), path, info: info.into(), kind: "other", ..Default::default() };
    let c: Vec<char> = info.chars().collect();
    if let Some(q) = fill(&mut p, &c) {
        return q;
    }
    if matches!(p.kind, "position" | "weather" | "object" | "item") {
        tidy(&mut p);
    }
    p
}

fn s(c: &[char]) -> String {
    c.iter().collect()
}
fn num(c: &[char]) -> Option<f64> {
    (!c.is_empty() && c.iter().all(|x| x.is_ascii_digit())).then(|| s(c).parse().ok()).flatten()
}

/// Some(packet) only for one inside another.
fn fill(p: &mut Packet, c: &[char]) -> Option<Packet> {
    let mut body: Option<&[char]> = None;
    match *c.first()? {
        '}' => return tnc2(&s(&c[1..])),
        ':' if c.len() >= 11 && c[10] == ':' => {
            let to = s(&c[1..10]).trim().to_string();
            let text = s(&c[11..]);
            p.kind = if to.to_uppercase().starts_with("BLN") || to.to_uppercase().starts_with("NWS") { "bulletin" } else { "message" };
            let id = |n: &str| !n.is_empty() && n.len() <= 5 && n.chars().all(|c| c.is_ascii_alphanumeric() || c == '}');
            for k in ["ack", "rej"] {
                if let Some(n) = text.strip_prefix(k).map(str::trim_end).filter(|n| id(n)) {
                    (p.kind, p.msgno) = (k, Some(n.into()));
                    p.to = Some(to);
                    return None;
                }
            }
            p.to = Some(to);
            p.text = text;
            if let Some((t, n)) = p.text.clone().rsplit_once('{').filter(|(_, n)| id(n.trim_end())) {
                (p.text, p.msgno) = (t.into(), Some(n.trim_end().into()));
            }
        }
        '>' => (p.kind, p.text) = ("status", s(&c[1..])),
        '`' | '\'' => mice(p, c),
        '!' | '=' => body = c.get(1..),
        '/' | '@' => body = c.get(8..),
        ';' if c.len() > 18 => {
            (p.kind, p.name, p.alive) = ("object", Some(s(&c[1..10]).trim().into()), c[10] == '*');
            body = c.get(18..);
        }
        ')' => {
            if let Some(i) = c.iter().skip(1).position(|x| matches!(x, '!' | '_')).filter(|i| (3..=9).contains(i)) {
                (p.kind, p.name, p.alive) = ("item", Some(s(&c[1..=i]).trim().into()), c[i + 1] == '!');
                body = c.get(i + 2..);
            }
        }
        '_' => {
            p.kind = "weather";
            let rest = weather(p, c.get(9..).unwrap_or(&[]), false);
            p.text = s(rest).trim().into();
        }
        _ => {}
    }
    let b = body.filter(|b| !b.is_empty())?;
    let own = p.kind == "other";
    if b[0] == '/' || b[0] == '\\' || b[0].is_alphabetic() {
        if packed(p, b) {
            let mut rest = &b[13..];
            if own {
                p.kind = "position";
            }
            if p.symbol.is_some_and(|x| x.1 == '_') {
                rest = weather(p, trim(rest), false);
                if let Some((d, v)) = p.motion.take() {
                    p.wx.retain(|w| w.0 != "wind_dir" && w.0 != "wind_mph");
                    p.wx.extend([("wind_dir", d), ("wind_mph", (v / 1.609).round_ties_even())]);
                }
                if own {
                    p.kind = "weather";
                }
            }
            p.text = s(rest).trim().into();
            return None;
        }
    }
    if plain(p, b) {
        let mut rest = &b[19..];
        if p.symbol.is_some_and(|x| x.1 == '_') {
            rest = weather(p, rest, true);
            if own {
                p.kind = "weather";
            }
        } else {
            if let (Some(d), Some(v), Some('/')) = (rest.get(..3).and_then(num), rest.get(4..7).and_then(num), rest.get(3)) {
                if d != 0.0 || v != 0.0 {
                    p.motion = Some((d, round(v * 1.852, 1)));
                    rest = &rest[7..];
                }
            }
            if own {
                p.kind = "position";
            }
        }
        p.text = s(rest).trim().into();
    }
    None
}

fn trim(c: &[char]) -> &[char] {
    let a = c.iter().position(|x| !x.is_whitespace()).unwrap_or(c.len());
    let b = c.iter().rposition(|x| !x.is_whitespace()).map_or(a, |i| i + 1);
    &c[a..b]
}
fn round(v: f64, n: i32) -> f64 {
    let k = 10f64.powi(n);
    (v * k).round() / k
}
fn valid(p: &mut Packet, lat: f64, lon: f64) -> bool {
    let ok = lat.abs() <= 90.0 && lon.abs() <= 180.0;
    if ok {
        p.pos = Some((lat, lon));
    }
    ok
}

/// 4903.50N/07201.75W-
fn plain(p: &mut Packet, b: &[char]) -> bool {
    if b.len() < 19 || b[4] != '.' || b[14] != '.' {
        return false;
    }
    let m = |r: &[char]| {
        let v: Vec<char> = r.iter().map(|c| if *c == ' ' { '0' } else { *c }).collect();
        num(&[&v[..2], &v[3..]].concat()).map(|x| x / 100.0)
    };
    let (Some(a), Some(am), Some(o), Some(om)) = (num(&b[..2]), m(&b[2..7]), num(&b[9..12]), m(&b[12..17])) else { return false };
    if !matches!(b[7], 'N' | 'S') || !matches!(b[17], 'E' | 'W') {
        return false;
    }
    let sign = |neg: bool, v: f64| if neg { -v } else { v };
    p.symbol = Some((b[8], b[18]));
    let ok = valid(p, sign(b[7] == 'S', a + am / 60.0), sign(b[17] == 'W', o + om / 60.0));
    if !ok {
        p.symbol = None;
    }
    ok
}

/// /YYYYXXXX$csT
fn packed(p: &mut Packet, b: &[char]) -> bool {
    if b.len() < 13 || !b[1..9].iter().all(|c| (33..=124).contains(&(*c as u32))) {
        return false;
    }
    let v = |r: &[char]| r.iter().fold(0.0, |a, c| a * 91.0 + f64::from(*c as u32 - 33));
    p.pos = Some((90.0 - v(&b[1..5]) / 380926.0, -180.0 + v(&b[5..9]) / 190463.0));
    p.symbol = Some((b[0], b[9]));
    let (c, sp, t) = (b[10] as i32 - 33, b[11] as i32 - 33, b[12] as i32 - 33);
    if (0..=89).contains(&c) && t >> 3 & 3 != 2 {
        p.motion = Some((f64::from(c * 4), round((1.08f64.powi(sp) - 1.0) * 1.852, 1)));
    }
    true
}

fn mice(p: &mut Packet, c: &[char]) {
    let d: Vec<char> = p.dst.split('-').next().unwrap_or("").chars().collect();
    if d.len() != 6 || c.len() < 9 {
        return;
    }
    let mut n = [0f64; 6];
    for (i, ch) in d.iter().enumerate() {
        n[i] = match ch {
            '0'..='9' => *ch as u32 - 48,
            'A'..='J' => *ch as u32 - 65,
            'P'..='Y' => *ch as u32 - 80,
            'K' | 'L' | 'Z' => 0,
            _ => return,
        }
        .into();
    }
    let up = |i: usize| ('P'..='Z').contains(&d[i]);
    let lat = n[0] * 10.0 + n[1] + (n[2] * 10.0 + n[3]) / 60.0 + (n[4] * 10.0 + n[5]) / 6000.0;
    let b: Vec<i32> = c[1..7].iter().map(|x| *x as i32 - 28).collect();
    let mut deg = b[0] + if up(4) { 100 } else { 0 };
    if (180..=189).contains(&deg) {
        deg -= 80;
    } else if (190..=199).contains(&deg) {
        deg -= 190;
    }
    let min = if b[1] >= 60 { b[1] - 60 } else { b[1] };
    let lon = f64::from(deg) + (f64::from(min) + f64::from(b[2]) / 100.0) / 60.0;
    let (mut v, mut dir) = (b[3] * 10 + b[4].div_euclid(10), b[4].rem_euclid(10) * 100 + b[5]);
    if v >= 800 {
        v -= 800;
    }
    if dir >= 400 {
        dir -= 400;
    }
    if !valid(p, if up(3) { lat } else { -lat }, if up(5) { -lon } else { lon }) {
        return;
    }
    p.symbol = Some((c[8], c[7]));
    p.motion = Some((dir.into(), round(f64::from(v) * 1.852, 1)));
    p.kind = "position";
    let t = &c[9..];
    p.text = s(if t.first().is_some_and(|x| ">]`'".contains(*x)) { &t[1..] } else { t }).trim().into();
}

/// Weather fields; returns what follows them.
fn weather<'a>(p: &mut Packet, c: &'a [char], wind: bool) -> &'a [char] {
    let blank = |r: &[char]| r.iter().all(|x| x.is_ascii_digit() || *x == '.' || *x == ' ');
    let value = |r: &[char]| num(&s(r).trim_matches([' ', '.']).chars().collect::<Vec<_>>()).map(|_| r).and_then(|r| s(r).trim().parse::<f64>().ok());
    let mut i = 0;
    let mut set = |k, v: Option<f64>| {
        if let Some(v) = v {
            p.wx.retain(|w: &(&str, f64)| w.0 != k);
            p.wx.push((k, v));
        }
    };
    let mut have_wind = false;
    if wind && c.len() >= 7 && c[3] == '/' && blank(&c[..3]) && blank(&c[4..7]) {
        set("wind_dir", value(&c[..3]));
        set("wind_mph", value(&c[4..7]));
        have_wind = value(&c[4..7]).is_some();
        i = 7;
    }
    while i < c.len() {
        let k = c[i];
        if k == 's' && !have_wind && c[..i].contains(&'c') && c.len() >= i + 4 && blank(&c[i + 1..i + 4]) {
            set("wind_mph", value(&c[i + 1..i + 4]));
            have_wind = value(&c[i + 1..i + 4]).is_some();
            i += 4;
            continue;
        }
        let (name, mut n, scale) = match k {
            'g' => ("gust_mph", 3, 1.0),
            't' => ("temp_f", 3, 1.0),
            'r' => ("rain_1h_in", 3, 0.01),
            'p' => ("rain_24h_in", 3, 0.01),
            'P' => ("rain_mid_in", 3, 0.01),
            'h' => ("humidity", 2, 1.0),
            'b' => ("pressure_mb", 5, 0.1),
            'L' | 'l' => ("lum_wm2", 3, 1.0),
            's' => ("snow_in", 3, 0.1),
            'c' => ("wind_dir", 3, 1.0),
            '#' => ("", 3, 1.0),
            _ => break,
        };
        let r = &c[i + 1..];
        let v;
        if k == 't' || k == 'b' {
            let neg = r.first() == Some(&'-');
            let q = &r[usize::from(neg)..];
            if q.len() >= n && num(&q[..n]).is_some() {
                n += usize::from(neg);
            } else if neg && q.len() >= n - 1 && num(&q[..n - 1]).is_some() {
            } else if !(r.len() >= n && r[..n].iter().all(|x| *x == '.' || *x == ' ')) {
                break;
            }
            v = s(&r[..n]).parse::<f64>().ok();
        } else {
            if r.len() < n || !blank(&r[..n]) {
                break;
            }
            v = value(&r[..n]);
        }
        if !name.is_empty() {
            set(name, v.map(|v| if k == 'h' && v == 0.0 { 100.0 } else { round(v * scale, 2) }));
        }
        i += 1 + n;
    }
    &c[i..]
}

/// Takes altitude, extra precision and telemetry out of the comment, and drops impossible values.
fn tidy(p: &mut Packet) {
    let mut c: Vec<char> = p.text.chars().collect();
    let find = |c: &[char], n: usize, f: &dyn Fn(&[char]) -> bool| c.windows(n).position(f);
    let alt = |n: usize| move |w: &[char]| w[..3] == ['/', 'A', '='] && num(&w[n - 6..]).is_some() && (n == 9 || w[3] == '-');
    if let Some(i) = [9, 10].iter().filter_map(|&n| find(&c, n, &alt(n)).map(|i| (i, n))).min() {
        c.drain(i.0..i.0 + i.1);
    }
    if p.pos.is_some() {
        if let Some(i) = find(&c, 5, &|w| w[0] == '!' && w[4] == '!' && matches!(w[1], 'W' | 'w')) {
            let f = |x: char| match (c[i + 1], x) {
                ('W', '0'..='9') => Some(f64::from(x as u32 - 48) * 0.001),
                ('w', '!'..='{') => Some(f64::from(x as u32 - 33) / 91.0 * 0.01),
                _ => None,
            };
            if let (Some(a), Some(o), Some(q)) = (f(c[i + 2]), f(c[i + 3]), &mut p.pos) {
                q.0 += if q.0 >= 0.0 { a } else { -a } / 60.0;
                q.1 += if q.1 >= 0.0 { o } else { -o } / 60.0;
                c.drain(i..i + 5);
            }
        }
    }
    let tele = (0..c.len()).filter(|&i| c[i] == '|').find_map(|i| {
        let n = c[i + 1..].iter().take_while(|x| ('!'..='{').contains(x)).count();
        (c.get(i + 1 + n) == Some(&'|') && n % 2 == 0 && (4..=14).contains(&n)).then_some((i, i + 2 + n))
    });
    if let Some((a, b)) = tele {
        c.drain(a..b);
    }
    if p.kind == "weather" {
        let t = trim(&c);
        if (3..=5).contains(&t.len()) && (t[0] == '.' || t[0].is_ascii_alphabetic()) && t[1..].iter().all(|x| x.is_ascii_alphabetic()) {
            c.clear();
        }
    }
    if p.motion.is_some_and(|m| !(0.0..=360.0).contains(&m.0)) {
        p.motion = None;
    }
    let mut out = String::new();
    let mut k = 0;
    while k < c.len() {
        let n = c[k..].iter().take_while(|x| x.is_whitespace()).count();
        if n >= 2 {
            out.push(' ');
            k += n;
        } else {
            out.push(c[k]);
            k += 1;
        }
    }
    p.text = out.trim().into();
    if p.symbol.is_some_and(|(t, _)| !(t == '/' || t == '\\' || t.is_ascii_digit() || t.is_alphabetic())) {
        p.symbol = None;
    }
}
