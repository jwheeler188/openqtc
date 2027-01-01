//! Complete station programs, settings file to disk, on the lab's modems, with radios tuned over the network.
use crate::{rig::FakeRig, *};
use openqtc_core::rules::{self, Sig};
use openqtc_modem::rig::RigCtl;
use openqtc::{config::{EXAMPLE, Settings}, radio::Radio};
use std::sync::atomic::Ordering::SeqCst;

pub struct Site {
    pub p: Option<Radio<Xara, RigCtl>>,
    pub rig: FakeRig,
    pub dir: std::path::PathBuf,
}
pub struct Net {
    pub w: Lab,
    pub s: Vec<Site>,
    pub t0: u64,
    /// The settings each station uses.
    text: Vec<String>,
    /// Stations whose operator isn't at the page.
    pub absent: Vec<usize>,
    /// For everything sent: nobody was there, and it was the one to call.
    alone: Vec<(bool, bool)>,
    fm: bool,
}
impl Net {
    /// `edit` changes the example settings of station i.
    pub fn new(snr: &[Vec<f64>], seed: u64, edit: impl Fn(usize, String) -> String) -> Net {
        let text: Vec<String> = (0..snr.len()).map(|i| edit(i, EXAMPLE.into())).collect();
        let fm = text[0].lines().any(|l| l.starts_with("bands") && l.contains("fm"));
        let w = Lab::air_of(snr, !fm, seed, fm);
        let mut s = vec![];
        for i in 0..snr.len() {
            let rig = FakeRig::new(w.dial[i].clone());
            rig.dial.store(14_200_000 + i as i32 * 10_000, SeqCst);
            // never shared: tests run at the same time, and may use the same seed
            static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
            let k = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let dir = std::env::temp_dir().join(format!("relay-lab-{}-{k}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            s.push(Site { p: None, rig, dir });
        }
        let mut n = Net { w, s, t0: 1000 * HOUR, text, absent: vec![], alone: vec![], fm };
        (0..snr.len()).for_each(|i| n.start(i, seed));
        n
    }
    pub fn start(&mut self, i: usize, seed: u64) {
        let [a, b] = self.w.ports[i];
        let text = self.text[i].replace("N0CALL", &call(i).to_string()).replace("127.0.0.1:4533", &self.s[i].rig.addr.to_string()).replace("station-data", self.s[i].dir.to_str().unwrap());
        let s = Settings::read(&text).unwrap();
        let rig = RigCtl::new(&s.rig, s.bands[0].home, s.bands[0].channels.clone(), &s.mode);
        let mut p = Radio::new(s.clone(), rig, seed * 10 + i as u64, self.now(), |c| c.beacon = 5 * MIN).unwrap();
        p.plug(Xara::open(a, b, self.w.kiss[i], &s.call.to_string()).unwrap());
        self.w.wait_for(i);
        self.s[i].p = Some(p);
    }
    pub fn now(&self) -> u64 {
        self.t0 + self.w.now()
    }
    pub fn until(&mut self, ms: u64, f: impl Fn(&Net) -> bool) -> bool {
        let end = self.w.now() + ms;
        while self.w.now() < end {
            self.w.step();
            while self.alone.len() < self.w.sent.len() {
                let n = &self.s[self.w.sent[self.alone.len()].2].p.as_ref().map(|p| &p.run.node);
                self.alone.push((n.is_some_and(|n| n.cfg.unattended), n.is_some_and(|n| n.is_caller())));
            }
            if self.w.now() % 100 == 0 {
                let now = self.now();
                for (i, s) in self.s.iter_mut().enumerate() {
                    if let Some(p) = &mut s.p {
                        if !self.absent.contains(&i) {
                            p.touch();
                        }
                        p.step(now, 100);
                        if s.rig.asked.swap(false, SeqCst) {
                            self.w.asked[i].store(true, SeqCst);
                        }
                        self.w.radio_left_alone(i);
                    }
                }
                if f(self) {
                    return true;
                }
            }
        }
        f(self)
    }
    pub fn p(&mut self, i: usize) -> &mut Radio<Xara, RigCtl> {
        self.s[i].p.as_mut().unwrap()
    }
    pub fn on(&mut self) {
        (0..self.s.len()).for_each(|i| self.p(i).switch(true).unwrap());
    }
    pub fn state(&self, i: usize, text: &str) -> &'static str {
        self.s[i].p.as_ref().unwrap().desk.messages.iter().find(|m| m.text == text).map_or("none", |m| m.state)
    }
    pub fn has(&self, i: usize, text: &str) -> bool {
        self.s[i].p.as_ref().unwrap().desk.messages.iter().filter(|m| m.text == text && !m.mine).count() == 1
    }
    pub fn linked(&self) -> bool {
        self.s.iter().flat_map(|s| &s.p).all(|p| p.run.connected().is_some())
    }
    pub fn dial(&self, i: usize) -> i32 {
        self.w.dial[i].load(SeqCst)
    }
    /// When station i last had its transmitter on.
    pub fn last(&self, i: usize) -> u64 {
        self.w.sent.iter().filter(|s| s.2 == i).map(|s| s.1.max(s.0)).max().unwrap_or(0)
    }
    /// Everything sent was allowed where, how wide and by whom it was sent.
    pub fn clean(&self) {
        assert!(self.w.faults.is_empty(), "{:?}", self.w.faults);
        for ((s, (out, all)), (alone, caller)) in self.w.sent.iter().zip(&self.w.spread).zip(&self.alone) {
            let share = out / all.max(1e-9);
            let sig = if self.fm { Sig::Fm } else if share > 0.04 { Sig::Wide } else { Sig::Narrow };
            let hz = s.3 as u32;
            assert!(rules::may_send(sig, hz, true), "{sig:?} on {hz}: {s:?}");
            // answering an operator's call is allowed anywhere, but not wide
            assert!(!alone || rules::may_alone(sig, hz) || sig == Sig::Narrow && !caller, "alone with {sig:?} on {hz}, caller {caller}: {s:?} {share}");
        }
    }
    /// Transmissions of station i as (from, to, Hz, wide).
    pub fn sent(&self, i: usize) -> Vec<(u64, u64, i32, bool)> {
        self.w.sent.iter().zip(&self.w.spread).filter(|(s, _)| s.2 == i).map(|(s, (o, a))| (s.0, s.1, s.3, o / a.max(1e-9) > 0.04)).collect()
    }
}
impl Drop for Net {
    fn drop(&mut self) {
        for s in &mut self.s {
            s.p = None;
            let _ = std::fs::remove_dir_all(&s.dir);
        }
    }
}
