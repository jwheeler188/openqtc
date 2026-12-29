//! Local groups on 2 m FM, each its own little world, joined to an HF world by stations with two radios.
use crate::world::*;
use openqtc_core::call::Call;
use openqtc_core::node::*;
use openqtc_core::wire::Key;

pub struct Gate {
    /// Its number in the HF world, the group, and its number there.
    pub hf: usize,
    pub group: usize,
    pub fm: usize,
    pub joint: Joint,
}
pub struct Twin {
    pub hf: World,
    pub fm: Vec<World>,
    pub gates: Vec<Gate>,
}

/// Station `i` of group `g`.
pub fn local(g: usize, i: usize) -> Call {
    Call::parse(&format!("Q{}L{}{}", g % 10, (b'A' + (i / 26) as u8) as char, (b'A' + (i % 26) as u8) as char)).unwrap()
}
fn index(c: Call) -> usize {
    (0..).position(|i| call(i) == c).unwrap()
}

impl Twin {
    /// The first station of group `g` is also station `gates[g]` on HF.
    pub fn new(hf: Setup, groups: Vec<Setup>, gates: &[usize]) -> Twin {
        let fm = groups.into_iter().enumerate().map(|(g, s)| World::new(Setup { fm: true, ..s }, |c| {
            let i = index(c.call);
            c.call = if i == 0 { call(gates[g]) } else { local(g, i) };
        }));
        let gates = gates.iter().enumerate().map(|(group, &hf)| Gate { hf, group, fm: 0, joint: Joint::default() }).collect();
        Twin { hf: World::new(hf, |_| {}), fm: fm.collect(), gates }
    }
    pub fn now(&self) -> u64 {
        self.hf.now
    }
    fn join(&mut self) {
        for g in &mut self.gates {
            let (a, b) = (&mut self.fm[g.group].st[g.fm], &mut self.hf.st[g.hf]);
            if a.up && b.up {
                join(self.hf.now, &mut g.joint, &mut a.node, &mut b.node);
            }
        }
    }
    pub fn step(&mut self) {
        self.join();
        self.hf.step();
        self.join();
        self.fm.iter_mut().for_each(World::step);
    }
    pub fn run(&mut self, ms: u64) {
        let end = self.now() + ms;
        while self.now() < end {
            self.step();
        }
    }
    /// The program at gateway `k` stops and starts again: only its one file is left.
    pub fn restart(&mut self, k: usize, seed: u64) {
        let now = self.hf.now;
        let g = &mut self.gates[k];
        let (a, b) = (&mut self.fm[g.group], &mut self.hf);
        let file = pack(&g.joint, &a.st[g.fm].node.side(), &b.st[g.hf].node.side());
        let c = (a.st[g.fm].node.cfg.clone(), b.st[g.hf].node.cfg.clone());
        a.restart(g.fm);
        b.restart(g.hf);
        (g.joint, a.st[g.fm].node, b.st[g.hf].node) = restore(c.0, c.1, false, seed, now, &file).expect("the file can be read");
    }
    fn all(&self) -> impl Iterator<Item = &World> {
        self.fm.iter().chain([&self.hf])
    }
    pub fn arrived(&self, k: &Key) -> Option<(u64, usize)> {
        self.all().find_map(|w| w.arrived.get(k).copied())
    }
    pub fn confirmed(&self, k: &Key) -> bool {
        self.all().any(|w| w.confirmed.contains(k))
    }
    /// Messages shown twice, on whatever radio.
    pub fn doubles(&self) -> usize {
        let v: Vec<&Key> = self.all().flat_map(|w| w.arrived.keys()).collect();
        self.all().map(|w| w.doubles).sum::<usize>() + v.len() - v.iter().collect::<std::collections::HashSet<_>>().len()
    }
    pub fn held(&self) -> usize {
        self.all().flat_map(|w| &w.st).map(|s| s.node.held()).sum()
    }
    /// Someone still has it.
    pub fn holds(&self, k: &Key) -> bool {
        self.all().flat_map(|w| &w.st).any(|s| s.node.holds(k))
    }
}
