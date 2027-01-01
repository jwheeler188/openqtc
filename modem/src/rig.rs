//! Tunes the radio through Hamlib's rigctld protocol: rigctld itself, or the CAT port of yaesu-netradio. It never keys
//! the transmitter; the modem does that.
use crate::{Ready, Rig};
use std::io::{self, BufRead, BufReader, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::time::{Duration, Instant};

/// Hz the dial may be off, since some radios tune in steps of 10.
const NEAR: u32 = 25;

pub struct RigCtl {
    addr: String,
    home: u32,
    channels: Vec<u32>,
    direct: Option<u32>,
    /// Hamlib's name, e.g. PKTUSB.
    mode: String,
    con: Option<BufReader<TcpStream>>,
    ours: bool,
    want: u32,
    /// The radio has said it is at `want`, in our mode.
    there: bool,
    trouble: String,
    /// Just taken over, on FM: it may still have a repeater shift, which the frequency it tells doesn't show. Setting the
    /// frequency again takes that off.
    afresh: bool,
    /// So long it is left alone after it didn't answer in time: a program that runs two radios mustn't wait for a dead one
    /// again and again.
    pub pause: Duration,
    silent: Option<Instant>,
}

impl RigCtl {
    pub fn new(addr: &str, home: u32, channels: Vec<u32>, mode: &str) -> RigCtl {
        RigCtl { addr: addr.into(), home, channels, direct: None, mode: mode.into(), con: None, ours: false, want: home, there: false, trouble: String::new(), afresh: false, pause: Duration::ZERO, silent: None }
    }

    fn ask(&mut self, cmd: &str, lines: usize) -> io::Result<Vec<String>> {
        if self.silent.is_some_and(|t| t.elapsed() < self.pause) {
            return Err(io::Error::new(io::ErrorKind::TimedOut, "no answer in time"));
        }
        self.silent = None;
        let r = self.try_ask(cmd, lines);
        if let Err(e) = &r {
            if matches!(e.kind(), io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock) {
                self.silent = Some(Instant::now());
            }
            // a late answer would be taken for the next one's
            self.con = None;
        }
        r
    }
    fn try_ask(&mut self, cmd: &str, lines: usize) -> io::Result<Vec<String>> {
        if self.con.is_none() {
            let a = self.addr.to_socket_addrs()?.next().ok_or(io::ErrorKind::NotFound)?;
            let s = TcpStream::connect_timeout(&a, Duration::from_secs(2))?;
            s.set_read_timeout(Some(Duration::from_secs(2)))?;
            s.set_write_timeout(Some(Duration::from_secs(2)))?;
            s.set_nodelay(true)?;
            self.con = Some(BufReader::new(s));
        }
        let c = self.con.as_mut().unwrap();
        c.get_mut().write_all(format!("{cmd}\n").as_bytes())?;
        let mut v = vec![];
        while v.len() < lines {
            let mut l = String::new();
            if c.read_line(&mut l)? == 0 {
                return Err(io::ErrorKind::UnexpectedEof.into());
            }
            let l = l.trim().to_string();
            if let Some(e) = l.strip_prefix("RPRT ").filter(|e| *e != "0") {
                return Err(io::Error::other(format!("it answered error {e} to \"{cmd}\"")));
            }
            v.push(l);
        }
        Ok(v)
    }

    /// Frequency and mode as the radio has them.
    pub fn read(&mut self) -> io::Result<(u32, String)> {
        let f = self.ask("f", 1)?.remove(0);
        let f = f.parse::<f64>().map_err(|_| io::Error::other(format!("no frequency: {f}")))? as u32;
        Ok((f, self.ask("m", 2)?.remove(0)))
    }

    fn right(&self, (f, m): &(u32, String)) -> bool {
        f.abs_diff(self.want) <= NEAR && same(m, &self.mode)
    }

    fn go(&mut self) {
        let r = (|| {
            let is = self.read()?;
            if !same(&is.1, &self.mode) {
                self.ask(&format!("M {} 0", self.mode), 1)?;
            }
            if self.afresh || is.0.abs_diff(self.want) > NEAR {
                self.ask(&format!("F {}", self.want), 1)?;
                self.afresh = false;
            }
            self.read()
        })();
        self.there = false;
        self.trouble = match r {
            Ok(is) if self.right(&is) => {
                self.there = true;
                return;
            }
            Ok((f, m)) => format!("The radio stays on {} {m}", khz(f)),
            Err(e) => format!("The radio doesn't answer: {e}"),
        };
    }
}

/// Newer Hamlib takes PKTFM and answers FM-D: two names for one mode.
fn same(a: &str, b: &str) -> bool {
    let plain = |m: &str| m.strip_suffix("-D").map_or(m.into(), |k| format!("PKT{k}"));
    plain(a) == plain(b)
}

pub fn khz(hz: u32) -> String {
    format!("{}.{:02} kHz", hz / 1000, hz % 1000 / 10)
}

impl Rig for RigCtl {
    fn tune(&mut self, channel: Option<u8>) {
        if !self.ours {
            return;
        }
        let hz = match channel {
            None => Some(self.home),
            Some(openqtc_core::wire::DIRECT) => self.direct,
            Some(c) => self.channels.get(usize::from(c)).copied(),
        };
        match hz {
            Some(f) => {
                self.want = f;
                self.go();
            }
            None => (self.there, self.trouble) = (false, format!("There is no channel {channel:?}")),
        }
    }

    fn ready(&mut self) -> Ready {
        if !self.ours {
            return Ready::No("The radio isn't ours".into());
        }
        if !self.there {
            self.go(); // once more
            return if self.there { Ready::Yes } else { Ready::No(self.trouble.clone()) };
        }
        match self.read() {
            Ok(is) if self.right(&is) => Ready::Yes,
            Ok((f, m)) => Ready::Taken(format!("the radio was changed to {} {m}", khz(f))),
            Err(e) => Ready::No(format!("The radio doesn't answer: {e}")),
        }
    }

    fn shows(&mut self) -> Option<String> {
        self.read().ok().map(|(f, m)| format!("{f} {m}"))
    }

    fn direct(&mut self, hz: u32) {
        self.direct = Some(hz);
    }

    fn plan(&mut self, home: u32, channels: Vec<u32>) {
        (self.home, self.channels, self.direct, self.want, self.there) = (home, channels, None, home, false);
    }

    fn hold(&mut self, on: bool) {
        self.ours = on;
        // the operator wants it now
        self.silent = self.silent.filter(|_| !on);
        self.there = false;
        self.afresh = on && self.mode.contains("FM");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn on_fm_the_frequency_is_always_set_when_taken_over() {
        for (mode, want) in [("FM", vec!["F 145570000", "F 145510000", "F 145570000"]), ("PKTUSB", vec!["F 145510000"])] {
            let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let at = l.local_addr().unwrap().to_string();
            let t = std::thread::spawn(move || {
                let (mut s, _) = l.accept().unwrap();
                let (mut f, mut set) = ("145570000".to_string(), vec![]);
                for c in BufReader::new(s.try_clone().unwrap()).lines().map_while(Result::ok) {
                    let a = match c.split_once(' ') {
                        Some((_, hz)) => {
                            f = hz.into();
                            set.push(c);
                            "RPRT 0".into()
                        }
                        None if c == "f" => f.clone(),
                        None => format!("{mode}\n15000"),
                    };
                    writeln!(s, "{a}").unwrap();
                }
                set
            });
            let mut r = RigCtl::new(&at, 145_570_000, vec![145_510_000], mode);
            r.hold(true);
            r.tune(None);
            assert!(r.ready() == Ready::Yes && r.ready() == Ready::Yes);
            r.tune(Some(0));
            if mode == "FM" {
                r.hold(false);
                r.hold(true);
                r.tune(None);
                assert!(r.ready() == Ready::Yes);
            }
            drop(r);
            assert_eq!(t.join().unwrap(), want);
        }
    }

    #[test]
    fn two_names_for_one_mode() {
        let s = super::same;
        assert!(s("FM-D", "PKTFM") && s("PKTFM", "PKTFM") && s("USB-D", "PKTUSB") && s("FM", "FM") && s("FM-D", "FM-D"));
        assert!(!s("FM", "PKTFM") && !s("FM-D", "FM") && !s("USB", "PKTUSB") && !s("LSB-D", "PKTUSB") && !s("USB-D1", "PKTUSB"));
    }
}
