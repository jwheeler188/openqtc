//! A radio's tuning port for the lab: the dial is the frequency in Hz.
use std::io::{BufRead, BufReader, Write};
use std::net::{SocketAddr, TcpListener};
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering::SeqCst};
use std::sync::{Arc, Mutex};

pub struct FakeRig {
    pub addr: SocketAddr,
    pub dial: Arc<AtomicI32>,
    pub mode: Arc<Mutex<String>>,
    /// Takes commands but doesn't answer.
    pub mute: Arc<AtomicBool>,
    /// Refuses to change frequency.
    pub stuck: Arc<AtomicBool>,
    /// Like openqtc-rig-adapter.py --fixed: refuses any other frequency than the present one.
    pub stays: Arc<AtomicBool>,
    /// Somebody talked to it since this was last looked at.
    pub asked: Arc<AtomicBool>,
    /// Every command that changes something.
    pub changes: Arc<Mutex<Vec<String>>>,
}

impl FakeRig {
    pub fn new(dial: Arc<AtomicI32>) -> FakeRig {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let r = FakeRig { addr: l.local_addr().unwrap(), dial, mode: Arc::new(Mutex::new("USB".into())), mute: Default::default(), stuck: Default::default(), stays: Default::default(), asked: Default::default(), changes: Default::default() };
        let asked = r.asked.clone();
        let (dial, mode, mute, stuck, stays, changes) = (r.dial.clone(), r.mode.clone(), r.mute.clone(), r.stuck.clone(), r.stays.clone(), r.changes.clone());
        std::thread::spawn(move || {
            for s in l.incoming() {
                let asked = asked.clone();
                let (dial, mode, mute, stuck, stays, changes) = (dial.clone(), mode.clone(), mute.clone(), stuck.clone(), stays.clone(), changes.clone());
                std::thread::spawn(move || {
                    let mut s = s.unwrap();
                    s.set_nodelay(true).unwrap();
                    for l in BufReader::new(s.try_clone().unwrap()).lines() {
                        let Ok(l) = l else { return };
                        asked.store(true, SeqCst);
                        if mute.load(SeqCst) {
                            continue;
                        }
                        let w: Vec<&str> = l.split_whitespace().collect();
                        if matches!(w[0], "F" | "M") {
                            changes.lock().unwrap().push(l.clone());
                        }
                        let a = match w[..] {
                            ["f"] => format!("{}\n", dial.load(SeqCst)),
                            ["m"] => format!("{}\n2200\n", mode.lock().unwrap()),
                            ["F", _] if stuck.load(SeqCst) => "RPRT -9\n".into(),
                            ["F", f] if stays.load(SeqCst) && f.parse() != Ok(dial.load(SeqCst)) => "RPRT -5\n".into(),
                            ["F", f] => {
                                dial.store(f.parse().unwrap(), SeqCst);
                                "RPRT 0\n".into()
                            }
                            ["M", m, _] => {
                                *mode.lock().unwrap() = m.into();
                                "RPRT 0\n".into()
                            }
                            // above all: nothing may ever key the transmitter here
                            _ => panic!("unexpected command {l}"),
                        };
                        if s.write_all(a.as_bytes()).is_err() {
                            return;
                        }
                    }
                });
            }
        });
        r
    }
}
