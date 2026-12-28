//! Net mode as docs/NET.md proposes it, before any of it is built: who sends when, on a band with fading, stations that
//! can't hear each other, and a net control station that disappears. Station 0 is NCS, station 1 the backup (BNCS).
//! Transmissions have real start and end times, so a collision is an overlap at the receiver, not an assumption.
use openqtc_core::{phy, rng::Rng, wire::broadcast};
use std::collections::{HashMap, HashSet};

/// Seconds between one transmission and the next.
pub const GAP: f64 = 3.0;
/// A transmission that is one piece, and one that carries a line.
const SHORT: usize = 21;
const LINE: usize = 41;
/// Below this nobody notices a signal at all.
const AUDIBLE: f64 = -17.0;

pub fn air(n: usize) -> f64 {
    broadcast(n).unwrap().2 as f64 / 1000.0
}

#[derive(Clone)]
pub struct Case {
    pub n: usize,
    /// Average signal, dB in 3 kHz.
    pub snr: f64,
    /// Share of the pairs that can't hear each other at all.
    pub deaf: f64,
    pub rounds: usize,
    /// NCS goes off the air for good at this time.
    pub dies: f64,
    /// BNCS counts from the end of the turns it knows of and asks before it takes over; otherwise plainly from the last word of NCS.
    pub asks: bool,
    /// Seconds of silence before that.
    pub wait: f64,
    pub relay: bool,
}

#[derive(Default, Clone, Debug)]
pub struct Out {
    /// Stations that could take part (some chain of stations to NCS both ways), and that did.
    pub could: usize,
    pub joined: usize,
    pub relayed: usize,
    pub checkin: f64,
    pub round: f64,
    pub closing: f64,
    /// Lines wanted by a member, there at the end of the rounds, there after closing.
    pub wanted: usize,
    pub before: usize,
    pub after: usize,
    /// Turns given, lines that reached NCS.
    pub turns: usize,
    pub lines: usize,
    /// Overlaps between two members' turns.
    pub overlaps: usize,
    pub false_takeover: usize,
    pub takeover: Option<f64>,
    /// How often BNCS asked for NCS.
    pub asked: usize,
    /// Stations that hear the new NCS.
    pub kept: (usize, usize),
}

pub struct Net {
    c: Case,
    r: Rng,
    t: f64,
    base: Vec<Vec<f64>>,
    fade: HashMap<(usize, usize), (f64, f64)>,
    /// When each station last heard anything of the net, and of NCS.
    any: Vec<f64>,
    ncs: Vec<f64>,
    /// Each station's end of the turns it knows of.
    until: Vec<f64>,
    pub o: Out,
}

impl Net {
    pub fn new(c: Case, seed: u64) -> Net {
        let mut r = Rng::new(seed);
        let n = c.n;
        let power: Vec<f64> = (0..n).map(|_| 3.0 * r.normal()).collect();
        let floor: Vec<f64> = (0..n).map(|_| 3.0 * r.normal()).collect();
        let mut base = vec![vec![-99.0; n]; n];
        for i in 0..n {
            for j in 0..i {
                let (path, deaf) = (c.snr + 4.0 * r.normal(), r.f() < c.deaf);
                if !deaf {
                    base[i][j] = path + power[i] - floor[j];
                    base[j][i] = path + power[j] - floor[i];
                }
            }
        }
        Net { any: vec![0.0; n], ncs: vec![0.0; n], until: vec![0.0; n], c, r, t: 0.0, base, fade: HashMap::new(), o: Out::default() }
    }
    /// The signal of i at j now: slow fading of 3 dB with a memory of 5 minutes, the same both ways. Fast fading is in phy's tables.
    fn snr(&mut self, i: usize, j: usize, t: f64) -> f64 {
        let f = self.fade.entry((i.min(j), i.max(j))).or_insert((t, 3.0 * self.r.normal()));
        if t > f.0 {
            let k = (-(t - f.0) / 300.0).exp();
            *f = (t, f.1 * k + 3.0 * (1.0 - k * k).sqrt() * self.r.normal());
        }
        self.base[i][j] + f.1
    }
    /// Sends all of (station, start, bytes); who got which, and who noticed that something was sent.
    fn send(&mut self, v: &[(usize, f64, usize)]) -> (Vec<Vec<bool>>, Vec<Vec<bool>>) {
        let n = self.c.n;
        let v: Vec<_> = v.iter().copied().filter(|x| x.0 != 0 || x.1 < self.c.dies).collect();
        let (mut got, mut seen) = (vec![vec![false; n]; v.len()], vec![vec![false; n]; v.len()]);
        for j in 0..n {
            let s: Vec<f64> = v.iter().map(|x| self.snr(x.0, j, x.1)).collect();
            let over = |a: usize, b: usize| v[a].1 < v[b].1 + air(v[b].2) && v[b].1 < v[a].1 + air(v[a].2);
            for k in 0..v.len() {
                seen[k][j] = v[k].0 != j && s[k] > AUDIBLE;
                let clash = (0..v.len()).any(|m| m != k && over(m, k) && (v[m].0 == j || s[m] > AUDIBLE));
                got[k][j] = v[k].0 == j || seen[k][j] && !clash && self.r.f() < phy::frame_ok(v[k].2, s[k], false);
                if got[k][j] {
                    let e = v[k].1 + air(v[k].2);
                    self.any[j] = self.any[j].max(e);
                    if v[k].0 == 0 {
                        self.ncs[j] = self.ncs[j].max(e);
                    }
                }
            }
        }
        (got, seen)
    }
    /// One transmission now.
    fn one(&mut self, from: usize, bytes: usize) -> Vec<bool> {
        let dead = from == 0 && self.t >= self.c.dies;
        let g = self.send(&[(from, self.t, bytes)]).0;
        self.t += air(bytes) + GAP;
        if dead { vec![false; self.c.n] } else { g.into_iter().next().unwrap() }
    }
    /// Whether NCS would pick station 1 as its backup: they hear each other well.
    pub fn good_backup(&self) -> bool {
        self.base[0][1].min(self.base[1][0]) > self.c.snr.min(-3.0)
    }
    /// How exactly a program knows when a transmission ended: its modem and network take a moment.
    fn late(&mut self) -> f64 {
        self.r.f() * 1.0
    }

    /// `from` calls for check-ins until nobody new comes. Those it heard.
    fn check_in(&mut self, from: usize, known: &HashSet<usize>, rounds: usize, first: usize) -> HashSet<usize> {
        let (mut list, mut acked, mut fresh): (HashSet<usize>, HashSet<usize>, Vec<usize>) = (HashSet::new(), known.clone(), vec![]);
        acked.insert(from);
        let (mut w, mut quiet) = (first, 0);
        for _ in 0..rounds {
            // names those just heard, two bytes each
            let bytes = (11 + 2 * fresh.len()).clamp(17, LINE);
            let h = self.one(from, bytes);
            for x in fresh.drain(..) {
                if h[x] {
                    acked.insert(x);
                }
            }
            let start = self.t;
            let mut v = vec![];
            for j in 0..self.c.n {
                if h[j] && !acked.contains(&j) {
                    let k = self.r.below(w as u64) as f64;
                    let l = self.late();
                    v.push((j, start + l + k * (air(SHORT) + GAP), SHORT));
                }
            }
            let (got, seen) = self.send(&v);
            self.t = start + w as f64 * (air(SHORT) + GAP);
            let mut lost = HashSet::new();
            let mut new = 0;
            for (k, x) in v.iter().enumerate() {
                if got[k][from] {
                    new += usize::from(list.insert(x.0));
                    fresh.push(x.0);
                } else if seen[k][from] {
                    lost.insert(((x.1 - start) / (air(SHORT) + GAP)) as usize);
                }
            }
            quiet = if new == 0 && lost.is_empty() { quiet + 1 } else { 0 };
            if quiet == 2 {
                break;
            }
            // about 2.4 stations share a window that was lost
            w = ((lost.len() as f64 * 2.4).ceil() as usize + 1).clamp(2, 10);
        }
        if !fresh.is_empty() {
            self.one(from, (11 + 2 * fresh.len()).clamp(17, LINE));
        }
        list
    }

    /// Repeats lines (and who lacks each) in at most `most` transmissions: five together at the fast speed if all who lack them
    /// are strong enough for it, as the signals they arrive with suggest, otherwise one by one.
    fn again(&mut self, by: usize, lack: HashMap<usize, Vec<usize>>, most: usize, have: &mut [(usize, Vec<bool>)]) {
        let weak = |s: &Net, x: &usize| s.base[*x][by].min(s.base[by][*x]) < -1.0;
        let (mut fast, mut slow): (Vec<_>, Vec<_>) = (vec![], vec![]);
        for (k, who) in lack {
            let (w, s): (Vec<usize>, Vec<usize>) = who.iter().partition(|x| weak(self, x));
            // someone strong gets a slow one too
            if w.is_empty() { fast.push((s.len(), k)) } else { slow.push((w.len() + s.len(), k)) }
        }
        fast.sort_by(|a, b| b.cmp(a));
        slow.sort_by(|a, b| b.cmp(a));
        let mut packs: Vec<(usize, Vec<usize>, usize)> = fast.chunks(5).map(|c| (c.iter().map(|x| x.0).sum(), c.iter().map(|x| x.1).collect(), if c.len() == 1 { LINE } else { 10 + 34 * c.len() })).collect();
        packs.extend(slow.into_iter().map(|(n, k)| (n, vec![k], LINE)));
        packs.sort_by(|a, b| b.cmp(a));
        for (_, ks, bytes) in packs.into_iter().take(most) {
            let g = self.one(by, bytes);
            for k in ks {
                (0..self.c.n).for_each(|j| have[k].1[j] |= g[j]);
            }
        }
    }

    /// The whole evening.
    pub fn run(mut self) -> Out {
        let n = self.c.n;
        // who could take part at all, by what works at least every third time
        let ok = |s: &Net, i: usize, j: usize| i == j || s.base[i][j] > -12.0;
        let mut way: Vec<Option<usize>> = vec![None; n];
        for x in 1..n {
            way[x] = if ok(&self, 0, x) && ok(&self, x, 0) { Some(0) } else { (1..n).find(|&r| r != x && ok(&self, 0, r) && ok(&self, r, 0) && ok(&self, x, r) && ok(&self, r, x)) };
        }
        self.o.could = way.iter().flatten().count();

        let mut list: Vec<usize> = self.check_in(0, &HashSet::new(), 10, 4).into_iter().collect();
        list.sort();
        // two members call for those that NCS can't reach; what they find they report
        let mut via: HashMap<usize, usize> = HashMap::new();
        if self.c.relay && !list.is_empty() {
            for _ in 0..2 {
                let r = list[self.r.below(list.len() as u64) as usize];
                let known: HashSet<usize> = list.iter().copied().chain(via.keys().copied()).chain([0]).collect();
                self.one(0, 17);
                let f = self.check_in(r, &known, 4, 3);
                if !f.is_empty() {
                    for _ in 0..3 {
                        if self.one(r, SHORT)[0] {
                            via.extend(f.iter().map(|x| (*x, r)));
                            break;
                        }
                    }
                }
            }
        }
        self.o.checkin = self.t;
        self.o.joined = list.len() + via.len();
        self.o.relayed = via.len();
        let mut all: Vec<usize> = list.iter().copied().chain(via.keys().copied()).collect();
        all.sort();

        let mut have: Vec<(usize, Vec<bool>)> = vec![];
        let begin = self.t;
        for _ in 0..self.c.rounds {
            let mut todo = all.clone();
            let mut told: HashSet<usize> = HashSet::new();
            let first = have.len();
            for _ in 0..3 {
                if todo.is_empty() {
                    break;
                }
                // a turn: (sender, whose line, is it the list for someone who doesn't hear NCS)
                let mut e: Vec<(usize, usize, bool)> = vec![];
                for &x in &todo {
                    if let Some(&r) = via.get(&x) {
                        // its check-in said whether it hears NCS
                        if self.base[0][x] < -9.0 {
                            e.push((r, x, true));
                        }
                        e.extend([(x, x, false), (r, x, false)]);
                    } else {
                        e.push((x, x, false));
                    }
                }
                let h = self.one(0, (12 + e.len()).clamp(17, LINE));
                let start = self.t;
                let mut at = 0.0;
                let mut plan = vec![];
                for &(s, x, l) in &e {
                    plan.push((s, x, l, at));
                    at += air(if l { SHORT } else { LINE }) + GAP;
                }
                for j in 0..n {
                    if h[j] {
                        self.until[j] = start + at;
                    }
                }
                let late: Vec<f64> = (0..n).map(|_| self.late()).collect();
                self.t = start + at;
                let (mut list_ok, mut line_ok) = (HashSet::new(), HashSet::new());
                let mut sent: Vec<(usize, f64, f64)> = vec![];
                for (s, x, l, at) in plan {
                    let may = if l { h[s] } else if s == x { h[x] || list_ok.contains(&x) } else { h[s] && line_ok.contains(&x) };
                    self.o.turns += usize::from(!l && s == x);
                    if !may {
                        continue;
                    }
                    let (b, t) = (if l { SHORT } else { LINE }, start + at + late[s]);
                    if sent.iter().any(|p| p.0 != s && p.1 < t + air(b) && t < p.2) {
                        self.o.overlaps += 1;
                    }
                    sent.push((s, t, t + air(b)));
                    let g = self.send(&[(s, t, b)]).0.into_iter().next().unwrap();
                    if l {
                        if g[x] {
                            list_ok.insert(x);
                        }
                        continue;
                    }
                    if s == x && via.get(&x).is_some_and(|r| g[*r]) {
                        line_ok.insert(x);
                    }
                    if g[0] {
                        told.insert(x);
                    }
                    let k = (first..have.len()).find(|k| have[*k].0 == x).unwrap_or_else(|| {
                        have.push((x, vec![false; n]));
                        have.len() - 1
                    });
                    for j in 0..n {
                        have[k].1[j] |= g[j];
                    }
                }
                todo.retain(|x| !told.contains(x));
            }
            self.o.lines += told.len();
            // lines of the round before that somebody said it lacks: NCS repeats up to three, one by one
            if first >= all.len() {
                let mut lack: HashMap<usize, Vec<usize>> = HashMap::new();
                for k in first - all.len()..first {
                    for x in &all {
                        if have[k].1[0] && !have[k].1[*x] && !via.contains_key(x) && told.contains(x) {
                            lack.entry(k).or_default().push(*x);
                        }
                    }
                }
                self.again(0, lack, 2, &mut have);
            }
        }
        self.o.round = (self.t - begin) / self.c.rounds as f64;
        let count = |have: &Vec<(usize, Vec<bool>)>| (have.iter().map(|h| all.iter().chain([&0]).filter(|x| h.1[**x]).count()).sum::<usize>(), have.len() * (all.len() + 1));
        (self.o.before, self.o.wanted) = count(&have);
        // closing: number of lines and checksum; who lacks something says so in one of a few windows
        let begin = self.t;
        let mut quiet = 0;
        let w = (all.len() / 3).clamp(3, 8);
        for _ in 0..12 {
            let h = self.one(0, 17);
            let start = self.t;
            let mut v = vec![];
            for &x in &all {
                let hears = h[x] || via.contains_key(&x);
                if hears && have.iter().any(|k| k.1[0] && !k.1[x]) {
                    let (k, l) = (self.r.below(w as u64) as f64, self.late());
                    v.push((x, start + l + k * (air(SHORT) + GAP), SHORT));
                }
            }
            let (got, seen) = self.send(&v);
            self.t = start + w as f64 * (air(SHORT) + GAP);
            let mut want: HashMap<usize, HashMap<usize, Vec<usize>>> = HashMap::new();
            for (k, x) in v.iter().enumerate() {
                let by = via.get(&x.0).copied().unwrap_or(0);
                if got[k][by] {
                    for (i, l) in have.iter().enumerate().filter(|l| l.1.1[0] && !l.1.1[x.0]) {
                        if by == 0 || l.1[by] {
                            want.entry(by).or_default().entry(i).or_default().push(x.0);
                        }
                    }
                }
            }
            quiet = if seen.iter().any(|s| s[0]) { 0 } else { quiet + 1 };
            if quiet == 2 {
                break;
            }
            let mut want: Vec<_> = want.into_iter().collect();
            want.sort_by_key(|w| w.0);
            for (by, w) in want {
                self.again(by, w, 4, &mut have);
            }
        }
        self.o.closing = self.t - begin;
        self.o.after = count(&have).0;
        self.o
    }

    /// Rounds go on; BNCS watches. With `dies` in the future NCS is there all the time, and every takeover is wrong.
    pub fn watch(mut self, minutes: f64) -> Out {
        let n = self.c.n;
        let wait = self.c.wait;
        while self.t < minutes * 60.0 {
            // the turns of one round, and before each of them BNCS looks at its clock
            let h = self.one(0, (12 + n).clamp(17, LINE));
            let start = self.t;
            let turn = air(LINE) + GAP;
            for j in 0..n {
                if h[j] {
                    self.until[j] = start + turn * (n - 1) as f64;
                }
            }
            for x in 1..n {
                self.t = start + turn * (x - 1) as f64;
                if h[x] {
                    self.send(&[(x, self.t, LINE)]);
                }
                let now = self.t + turn;
                let since = if self.c.asks { self.any[1].max(self.until[1]) } else { self.ncs[1] };
                if now - since < wait {
                    continue;
                }
                self.t = now;
                if self.c.asks {
                    // "is NCS there?", twice; whoever heard it lately answers, and any signal at all counts as an answer
                    self.o.asked += 1;
                    let mut there = false;
                    for _ in 0..2 {
                        let q = self.one(1, 17);
                        let s = self.t;
                        let mut v = vec![];
                        for j in 0..n {
                            if j != 1 && q[j] && (j == 0 && s < self.c.dies || j > 0 && s - self.ncs[j] < 240.0) {
                                let (k, l) = (self.r.below(3) as f64, self.late());
                                v.push((j, s + l + k * (air(17) + GAP), 17));
                            }
                        }
                        let (_, seen) = self.send(&v);
                        self.t = s + 3.0 * (air(17) + GAP);
                        there |= seen.iter().any(|k| k[1]);
                        if there {
                            break;
                        }
                    }
                    if there {
                        self.any[1] = self.t;
                        self.ncs[1] = self.t;
                        break;
                    }
                }
                if self.t < self.c.dies {
                    self.o.false_takeover += 1;
                    self.any[1] = self.t;
                    self.ncs[1] = self.t;
                    break;
                }
                self.o.takeover = Some(self.t - self.c.dies);
                let mut back = HashSet::new();
                for _ in 0..3 {
                    let g = self.one(1, SHORT);
                    back.extend((2..n).filter(|j| g[*j]));
                }
                self.o.kept = (back.len(), n - 2);
                return self.o;
            }
            self.t = self.t.max(start + turn * (n - 1) as f64);
        }
        self.o
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    pub fn case(n: usize, snr: f64) -> Case {
        Case { n, snr, deaf: 0.15, rounds: 3, dies: f64::MAX, asks: true, wait: 60.0, relay: true }
    }
    #[test]
    fn turns_never_overlap_and_logs_fill_up() {
        let (mut want, mut got) = (0, 0);
        for s in 0..200 {
            let o = Net::new(case(4 + s as usize % 27, 2.0), s).run();
            assert_eq!(o.overlaps, 0);
            (want, got) = (want + o.wanted, got + o.after);
        }
        assert!(got as f64 > 0.95 * want as f64, "{got} of {want}");
    }
}
