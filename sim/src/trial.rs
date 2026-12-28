//! A few days of traffic on the made-up band, measured against a perfect network that knows every path and needs no airtime.
use crate::world::*;
use openqtc_core::node::*;
use openqtc_core::rng::Rng;
use openqtc_core::wire::Key;

#[derive(Clone)]
pub struct Case {
    pub set: Setup,
    /// Messages and bulletins a day, whole network.
    pub mail: f64,
    pub posts: f64,
    pub days: u64,
    /// Only messages of up to 150 characters.
    pub short: bool,
}

pub fn base(seed: u64) -> Case {
    Case {
        set: Setup { stations: 20, seed, fixed: None, on_off: (16.0, 6.0), qrm_home: 3.0, qrm_channels: 0.25, relay: true, boards: true, weak: 0.0, fm: false },
        mail: 60.0,
        posts: 6.0,
        days: 2,
        short: false,
    }
}

struct Track {
    key: Key,
    from: usize,
    to: usize,
    at: u64,
    size: usize,
    /// Perfect network: who could have it by now, and when it could have arrived.
    could: u64,
    ideal: Option<u64>,
    /// Same, straight from the author only.
    direct: Option<u64>,
}

#[derive(Default, Clone, Debug)]
pub struct Res {
    pub sent: usize,
    pub arrived: usize,
    pub possible: usize,
    pub direct_possible: usize,
    pub delays: Vec<f64>,
    pub ideal_delays: Vec<f64>,
    pub hops: Vec<usize>,
    pub told: usize,
    pub wrong_expired: usize,
    pub vanished: usize,
    pub doubles: usize,
    pub busy: f64,
    pub busy_worst: f64,
    pub post_reach: Vec<f64>,
    pub post_hours: Vec<f64>,
    pub post_doubles: usize,
    pub noted: (usize, usize),
    pub stats: Stats,
    pub neighbours: f64,
    pub tx_share: f64,
    pub hours: f64,
}

pub fn run(c: &Case, cfg: impl Fn(&mut Config)) -> Res {
    let mut w = World::new(c.set.clone(), cfg);
    let n = c.set.stations;
    let mut rng = Rng::new(c.set.seed ^ 0xABCDEF);
    let mut tr: Vec<Track> = vec![];
    let mut posts: Vec<(Key, usize, u64)> = vec![];
    let mut res = Res::default();
    let (warm, stop, end) = (3 * HOUR, 3 * HOUR + c.days * 24 * HOUR, 3 * HOUR + c.days * 24 * HOUR + 49 * HOUR);
    let gap = |per_day: f64, r: &mut Rng| if per_day > 0.0 { (r.exp(24.0 / per_day) * HOUR as f64) as u64 } else { u64::MAX / 2 };
    let (mut next_mail, mut next_post) = (warm + gap(c.mail, &mut rng), warm + gap(c.posts, &mut rng));
    let (mut near, mut near_n) = (0.0, 0.0);
    let mut busy_before = 0;
    while w.now < end {
        w.step();
        let now = w.now;
        if now >= next_mail && now < stop {
            next_mail = now + gap(c.mail, &mut rng);
            let from = rng.below(n as u64) as usize;
            let to = (from + 1 + rng.below(n as u64 - 1) as usize) % n;
            let size = match rng.f() {
                x if x < 0.8 || c.short => 20 + rng.below(130),
                x if x < 0.97 => 300 + rng.below(1200),
                _ => 3000,
            } as usize;
            if w.st[from].up {
                let key = w.st[from].node.send(now, call(to), vec![b'x'; size]).unwrap();
                tr.push(Track { key, from, to, at: now, size, could: 1 << from, ideal: None, direct: None });
            }
        }
        if now >= next_post && now < stop {
            next_post = now + gap(c.posts, &mut rng);
            let from = rng.below(n as u64) as usize;
            if w.st[from].up {
                posts.push((w.st[from].node.post(now, vec![b'b'; 300 + rng.below(600) as usize]), from, now));
            }
        }
        if now % (10 * MIN) == 0 {
            let good: Vec<u64> = (0..n)
                .map(|i| (0..n).filter(|&j| j != i && w.st[i].up && w.st[j].up && w.snr(i, j) > -6.0 && w.snr(j, i) > -6.0).fold(0, |a, j| a | 1 << j))
                .collect();
            near += good.iter().map(|g| g.count_ones() as f64).sum::<f64>() / w.st.iter().filter(|s| s.up).count().max(1) as f64;
            near_n += 1.0;
            for t in &mut tr {
                if now > t.at + 48 * HOUR {
                    continue;
                }
                if t.ideal.is_none() {
                    t.could |= (0..n).filter(|i| t.could >> i & 1 == 1).fold(0, |a, i| a | good[i]);
                    if t.could >> t.to & 1 == 1 {
                        t.ideal = Some(now);
                    }
                }
                if t.direct.is_none() && good[t.from] >> t.to & 1 == 1 {
                    t.direct = Some(now);
                }
            }
        }
        if now % HOUR == 0 && now < stop && now > warm {
            let b = (w.stats.busy_ms - busy_before) as f64 / HOUR as f64;
            res.busy_worst = res.busy_worst.max(b);
        }
        if now % HOUR == 0 {
            busy_before = w.stats.busy_ms;
            // nothing may disappear: undelivered and not too old = someone still has it
            for t in &tr {
                if now < t.at + 47 * HOUR && !w.arrived.contains_key(&t.key) && !w.st.iter().any(|s| s.node.holds(&t.key)) {
                    res.vanished += 1;
                }
            }
        }
        if now == stop {
            res.busy = w.stats.busy_ms as f64 / now as f64;
            res.stats = w.stats.clone();
            res.hours = now as f64 / HOUR as f64;
            res.tx_share = w.stats.tx_home as f64 / now as f64 / n as f64;
        }
    }
    for t in &tr {
        res.sent += 1;
        res.possible += usize::from(t.ideal.is_some());
        res.direct_possible += usize::from(t.direct.is_some());
        res.told += usize::from(w.confirmed.contains(&t.key));
        if let Some((at, hops)) = w.arrived.get(&t.key) {
            res.arrived += 1;
            res.delays.push((at - t.at) as f64 / MIN as f64);
            res.hops.push(*hops);
            res.wrong_expired += usize::from(w.expired.contains(&t.key));
        } else if std::env::var("MISSED").is_ok() && t.ideal.is_some() {
            println!("missed {:?} {}->{} size {} sent {:.1} h ideal +{:.1} h; now up {} {}", t.key, t.from, t.to, t.size, t.at as f64 / 3.6e6, (t.ideal.unwrap() - t.at) as f64 / 3.6e6, w.st[t.from].up, w.st[t.to].up);
        }
        if let Some(i) = t.ideal {
            res.ideal_delays.push((i - t.at) as f64 / MIN as f64);
        }
    }
    for (k, _, at) in &posts {
        let v = w.boards.get(k).cloned().unwrap_or_default();
        res.post_reach.push(v.len() as f64 / (n - 1) as f64);
        res.post_hours.extend(v.iter().map(|x| (x.0 - at) as f64 / HOUR as f64));
    }
    (res.doubles, res.post_doubles, res.noted, res.neighbours) = (w.doubles, w.board_doubles, w.noted, near / near_n);
    res
}

pub fn quantile(v: &mut [f64], q: f64) -> f64 {
    if v.is_empty() {
        return f64::NAN;
    }
    v.sort_by(f64::total_cmp);
    v[((v.len() - 1) as f64 * q) as usize]
}

pub fn many(cases: Vec<Case>, cfg: impl Fn(&mut Config) + Sync) -> Vec<Res> {
    let next = std::sync::atomic::AtomicUsize::new(0);
    let out = std::sync::Mutex::new(vec![]);
    std::thread::scope(|s| {
        for _ in 0..std::thread::available_parallelism().map_or(4, |n| n.get().saturating_sub(2).max(1)) {
            s.spawn(|| loop {
                let i = next.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                let Some(c) = cases.get(i) else { break };
                let r = run(c, &cfg);
                out.lock().unwrap().push((i, r));
            });
        }
    });
    let mut v = out.into_inner().unwrap();
    v.sort_by_key(|x| x.0);
    v.into_iter().map(|x| x.1).collect()
}
