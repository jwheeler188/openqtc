//! One station with two radios, each with its own `Runner`, and one mailbox for both on disk.
//!
//! A message that goes from one side to the other must be on disk in exactly one of them at any moment. So everything is
//! always written together: after a `join` both sides as they are then, and when one side changes by itself, that side as it
//! is and the other one as it was after the last `join`. The two only touch each other in `join`, so these fit together.
use crate::{runner::Runner, Modem, Rig};
use openqtc_core::node::{join, pack, Joint, Node};
use std::sync::{Arc, Mutex};

/// Writes the notes of the nodes given and then the file, all or nothing. False: it failed.
pub type Write = Box<dyn FnMut(&[&Node], &[u8]) -> bool + Send>;

struct Mailbox {
    joint: Joint,
    /// FM, HF.
    sides: [Vec<u8>; 2],
    write: Write,
}
impl Mailbox {
    fn save(&mut self, nodes: &[&Node]) -> bool {
        let b = pack(&self.joint, &self.sides[0], &self.sides[1]);
        (self.write)(nodes, &b)
    }
}

pub struct Pair(Arc<Mutex<Mailbox>>);

impl Pair {
    /// From here on the two runners save through this mailbox.
    pub fn new<M: Modem, R: Rig, N: Modem, S: Rig>(joint: Joint, fm: &mut Runner<M, R>, hf: &mut Runner<N, S>, write: Write) -> Pair {
        let b = Arc::new(Mutex::new(Mailbox { joint, sides: [fm.node.side(), hf.node.side()], write }));
        let side = |i: usize| -> Box<dyn FnMut(&Node) -> bool + Send> {
            let b = b.clone();
            Box::new(move |n| {
                let mut b = b.lock().unwrap();
                b.sides[i] = n.side();
                b.save(&[n])
            })
        };
        (fm.save, hf.save) = (Some(side(0)), Some(side(1)));
        Pair(b)
    }

    /// Before every step of either side.
    pub fn join<M: Modem, R: Rig, N: Modem, S: Rig>(&mut self, now: u64, fm: &mut Runner<M, R>, hf: &mut Runner<N, S>) {
        let mut b = self.0.lock().unwrap();
        join(now, &mut b.joint, &mut fm.node, &mut hf.node);
        if fm.unsaved() || hf.unsaved() {
            b.sides = [fm.node.side(), hf.node.side()];
            let ok = b.save(&[&fm.node, &hf.node]);
            fm.was_saved(now, ok);
            hf.was_saved(now, ok);
        }
    }
    /// What the two sides share besides their messages: what may cross, and what did.
    pub fn joint<T>(&self, f: impl FnOnce(&mut Joint) -> T) -> T {
        f(&mut self.0.lock().unwrap().joint)
    }
    /// Messages that crossed from FM to HF and back since the start.
    pub fn crossed(&self) -> [u64; 2] {
        self.0.lock().unwrap().joint.crossed
    }
}
