//! xara (or anything else with VARA HF's ports): commands and data on two TCP ports, broadcasts as KISS on a third.
use crate::{Event, Modem};
use std::io::{self, ErrorKind, Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::time::{Duration, Instant};

const FEND: u8 = 0xC0;
const FESC: u8 = 0xDB;
/// KISS command 2: any bytes, passed on unchanged.
const ANY: u8 = 2;
/// xara's SN reads this much below the signal-to-noise ratio in 3 kHz, which the routing uses. Measured in tools/xara-lab
/// with `calibrate`: 5 to 6 dB on steady signals, about 7 with fading, from -9 to 12 dB.
const SN_OFFSET: f64 = 6.0;
/// The signal report and the frame come on different ports: how long to wait for the report.
const SN_WAIT: Duration = Duration::from_millis(100);
/// A report without a frame, as for another program's broadcast, must not end up on a later one.
const SN_STALE: Duration = Duration::from_secs(1);

pub struct Xara {
    cmd: TcpStream,
    data: TcpStream,
    kiss: TcpStream,
    line: Vec<u8>,
    frame: Vec<u8>,
    /// When it came, the signal, and how many damaged copies the modem needed.
    sn: Option<(Instant, f64, u8)>,
    /// `RECOVERED n` comes right before the SN it belongs to.
    mended: u8,
    waiting: Vec<(Instant, Vec<u8>)>,
    pending: bool,
    calling: bool,
    linked: bool,
    lost: bool,
    armed: bool,
    wide: bool,
    /// Commands whose OK or WRONG is still to come.
    asked: std::collections::VecDeque<&'static str>,
    /// Every line that came from the modem, when wanted.
    pub log: Option<Vec<String>>,
}

pub fn kiss(data: &[u8]) -> Vec<u8> {
    let mut o = vec![FEND, ANY];
    for &b in data {
        match b {
            FEND => o.extend([FESC, 0xDC]),
            FESC => o.extend([FESC, 0xDD]),
            _ => o.push(b),
        }
    }
    o.push(FEND);
    o
}

fn unkiss(f: &[u8]) -> Vec<u8> {
    let mut o = vec![];
    let mut it = f.iter();
    while let Some(&b) = it.next() {
        o.push(match b {
            FESC => match it.next() {
                Some(0xDC) => FEND,
                Some(0xDD) => FESC,
                Some(&x) => x,
                None => break,
            },
            _ => b,
        });
    }
    o
}

impl Xara {
    pub fn open(cmd: SocketAddr, data: SocketAddr, kiss: SocketAddr, me: &str) -> io::Result<Xara> {
        let go = |a| {
            let s = TcpStream::connect_timeout(&a, Duration::from_secs(5))?;
            s.set_nodelay(true)?;
            s.set_nonblocking(true)?;
            io::Result::Ok(s)
        };
        let mut x = Xara {
            cmd: go(cmd)?,
            data: go(data)?,
            kiss: go(kiss)?,
            line: vec![],
            frame: vec![],
            sn: None,
            mended: 0,
            waiting: vec![],
            pending: false,
            calling: false,
            linked: false,
            lost: false,
            armed: false,
            wide: false,
            asked: Default::default(),
            log: None,
        };
        x.say("BW500", "BW500");
        x.say("COMPRESSION OFF", "COMPRESSION");
        x.say(&format!("MYCALL {me}"), "MYCALL");
        x.say("LISTEN OFF", "LISTEN");
        // not one of VARA's: a modem that doesn't know it says WRONG, and nothing changes
        x.say("RECOVERED ON", "RECOVERED");
        Ok(x)
    }

    pub fn lost(&self) -> bool {
        self.lost
    }

    fn put(s: &mut TcpStream, mut b: &[u8], lost: &mut bool) {
        let end = Instant::now() + Duration::from_secs(5);
        while !b.is_empty() && !*lost {
            match s.write(b) {
                Ok(0) => *lost = true,
                Ok(n) => b = &b[n..],
                Err(e) if e.kind() == ErrorKind::WouldBlock && Instant::now() < end => std::thread::sleep(Duration::from_millis(1)),
                Err(e) if e.kind() == ErrorKind::Interrupted => {}
                Err(_) => *lost = true,
            }
        }
    }

    fn say(&mut self, line: &str, what: &'static str) {
        self.asked.push_back(what);
        Self::put(&mut self.cmd, format!("{line}\r").as_bytes(), &mut self.lost);
    }

    fn get(s: &mut TcpStream, lost: &mut bool) -> Vec<u8> {
        let (mut all, mut b) = (vec![], [0; 4096]);
        while !*lost {
            match s.read(&mut b) {
                Ok(0) => *lost = true,
                Ok(n) => all.extend(&b[..n]),
                Err(e) if e.kind() == ErrorKind::WouldBlock => break,
                Err(e) if e.kind() == ErrorKind::Interrupted => {}
                Err(_) => *lost = true,
            }
        }
        all
    }

    fn line(&mut self, l: &str, out: &mut Vec<Event>) {
        let w: Vec<&str> = l.split_whitespace().collect();
        match w[..] {
            ["OK"] => {
                self.asked.pop_front();
            }
            ["WRONG"] => {
                if self.asked.pop_front() == Some("CONNECT") {
                    self.calling = false;
                    out.push(Event::CallRefused);
                }
            }
            ["RECOVERED", n] => self.mended = n.parse().unwrap_or(0),
            ["SN", v] => {
                let mended = std::mem::take(&mut self.mended);
                self.sn = v.parse().ok().map(|v: f64| (Instant::now(), v + SN_OFFSET, mended));
            }
            ["BUSY", v] => out.push(Event::Busy(v == "ON")),
            ["BUFFER", v] => out.extend(v.parse().ok().map(Event::Buffer)),
            ["BITRATE", _, v, "bps", ..] => out.extend(v.parse().ok().map(Event::Speed)),
            ["PTT", v] => out.push(Event::Ptt(v == "ON")),
            // also said around connection requests heard, so only when a broadcast of ours is out
            ["CANCELPENDING"] if self.pending => {
                self.pending = false;
                out.push(Event::Sent);
            }
            ["CONNECTED", a, b, ..] => {
                (self.linked, self.calling) = (true, false);
                out.push(Event::Connected { caller: a.into(), answerer: b.into() });
            }
            ["DISCONNECTED"] => {
                (self.linked, self.calling) = (false, false);
                out.push(Event::Disconnected);
            }
            _ => {}
        }
    }
}

impl Modem for Xara {
    fn arm(&mut self, on: bool) {
        if !on {
            self.abort();
            self.say("LISTEN OFF", "LISTEN");
        }
        self.armed = on;
    }
    fn answer(&mut self, on: bool) {
        if self.armed || !on {
            self.say(if on { "LISTEN ON" } else { "LISTEN OFF" }, "LISTEN");
        }
    }
    fn broadcast(&mut self, frame: &[u8]) {
        if !self.armed {
            return;
        }
        self.pending = true;
        Self::put(&mut self.kiss, &kiss(frame), &mut self.lost);
    }
    fn connect(&mut self, me: &str, peer: &str) {
        if !self.armed {
            return;
        }
        self.calling = true;
        self.say(&format!("CONNECT {me} {peer}"), "CONNECT");
    }
    fn wide(&mut self, on: bool) {
        if on != self.wide {
            self.wide = on;
            self.say(if on { "BW2300" } else { "BW500" }, "BW");
        }
    }
    fn write(&mut self, data: &[u8]) {
        if !self.armed {
            return;
        }
        Self::put(&mut self.data, data, &mut self.lost);
    }
    fn disconnect(&mut self) {
        self.say("DISCONNECT", "DISCONNECT");
    }
    fn abort(&mut self) {
        if self.linked || self.calling {
            self.say("ABORT", "ABORT");
        }
    }

    fn events(&mut self) -> Vec<Event> {
        let was_lost = self.lost;
        let mut out = vec![];
        // data before lines: what came in ahead of DISCONNECTED must be handed over first
        let mut lines = Self::get(&mut self.cmd, &mut self.lost);
        let d = Self::get(&mut self.data, &mut self.lost);
        let k = Self::get(&mut self.kiss, &mut self.lost);
        self.line.append(&mut lines);
        let mut ls = vec![];
        while let Some(i) = self.line.iter().position(|b| *b == b'\r') {
            let l: Vec<u8> = self.line.drain(..=i).collect();
            ls.push(String::from_utf8_lossy(&l[..i]).into_owned());
        }
        // ... but after CONNECTED
        let mut d = Some(d).filter(|d| !d.is_empty());
        if self.linked {
            out.extend(d.take().map(Event::Data));
        }
        for l in ls {
            if let Some(v) = &mut self.log {
                v.push(l.clone());
            }
            self.line(&l, &mut out);
            if self.linked {
                out.extend(d.take().map(Event::Data));
            }
        }
        out.extend(d.take().map(Event::Data));
        for b in k {
            if b != FEND {
                self.frame.push(b);
                continue;
            }
            let f = std::mem::take(&mut self.frame);
            match f.first() {
                Some(&ANY) => self.waiting.push((Instant::now(), unkiss(&f[1..]))),
                Some(&kind) => out.push(Event::Other { kind, frame: unkiss(&f[1..]) }),
                None => {}
            }
        }
        if self.sn.is_some_and(|s| s.0.elapsed() > SN_STALE) {
            self.sn = None;
        }
        if let (Some((_, snr, mended)), false) = (self.sn, self.waiting.is_empty()) {
            out.extend(self.waiting.drain(..).map(|(_, frame)| Event::Heard { frame, snr, mended }));
            self.sn = None;
        } else if self.waiting.first().is_some_and(|w| w.0.elapsed() > SN_WAIT) {
            out.extend(self.waiting.drain(..).map(|(_, frame)| Event::Heard { frame, snr: 0.0, mended: 0 }));
        }
        if self.lost && !was_lost {
            out.push(Event::Lost);
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn kiss_round_trip() {
        let all: Vec<u8> = (0..=255).chain([FEND, FESC, 0xDC, 0xDD, FESC, FEND]).collect();
        let k = kiss(&all);
        assert_eq!(k.iter().filter(|b| **b == FEND).count(), 2);
        assert_eq!(unkiss(&k[2..k.len() - 1]), all);
    }

    /// The count of damaged copies goes with the frame of the same signal report and no other.
    #[test]
    fn recovered_goes_with_its_own_frame() {
        let ports: Vec<_> = (0..3).map(|_| std::net::TcpListener::bind("127.0.0.1:0").unwrap()).collect();
        let at = |i: usize| ports[i].local_addr().unwrap();
        let mut x = Xara::open(at(0), at(1), at(2), "Q1AA").unwrap();
        let mut s: Vec<_> = ports.iter().map(|p| p.accept().unwrap().0).collect();
        let pause = || std::thread::sleep(Duration::from_millis(30));
        pause();
        let mut b = [0; 500];
        let n = s[0].read(&mut b).unwrap();
        assert!(String::from_utf8_lossy(&b[..n]).ends_with("LISTEN OFF\rRECOVERED ON\r"));
        // the answers of a modem that doesn't know the last one: a refused call is still told from it
        s[0].write_all(b"OK\rOK\rOK\rOK\rWRONG\r").unwrap();
        pause();
        assert_eq!(x.events(), []);
        x.arm(true);
        x.connect("Q1AA", "Q2BB");
        s[0].write_all(b"WRONG\r").unwrap();
        pause();
        assert_eq!(x.events(), [Event::CallRefused]);
        let mut heard = |lines: &str, frame: Option<&[u8]>| {
            s[0].write_all(lines.as_bytes()).unwrap();
            pause();
            s[2].write_all(&frame.map_or(vec![], kiss)).unwrap();
            pause();
            x.events().into_iter().map(|e| if let Event::Heard { frame, snr, mended } = e { (frame, snr, mended) } else { panic!("{e:?}") }).collect::<Vec<_>>()
        };
        assert_eq!(heard("RECOVERED 2\rSN -14.0\r", Some(b"one")), [(b"one".to_vec(), -8.0, 2)]);
        assert_eq!(heard("SN 1.0\r", Some(b"two")), [(b"two".to_vec(), 7.0, 0)]);
        // a report without a frame, then another one
        assert_eq!(heard("RECOVERED 3\rSN -15.0\r", None), []);
        assert_eq!(heard("SN 2.0\r", Some(b"three")), [(b"three".to_vec(), 8.0, 0)]);
        // ... and one that no other report follows
        assert_eq!(heard("RECOVERED 3\rSN -15.0\r", None), []);
        std::thread::sleep(SN_STALE);
        assert_eq!(heard("", Some(b"four")), []);
        std::thread::sleep(SN_WAIT);
        assert_eq!(heard("", None), [(b"four".to_vec(), 0.0, 0)]);
    }
}
