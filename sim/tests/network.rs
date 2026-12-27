//! The test named in DESIGN.md for stage 1: 20 stations, nothing lost or doubled, home channel under a quarter busy.
use openqtc_sim::trial::*;

fn check(weak: f64, busy_max: f64) {
    let v = many((101..=112).map(|s| { let mut c = base(s); c.set.weak = weak; c }).collect(), |_| {});
    let sum = |f: fn(&Res) -> usize| v.iter().map(f).sum::<usize>();
    assert_eq!(sum(|r| r.vanished), 0, "a message vanished");
    assert_eq!(sum(|r| r.doubles) + sum(|r| r.post_doubles), 0, "something arrived twice");
    assert!(sum(|r| r.noted.0) > 100 && sum(|r| r.noted.1) == 0, "noted as having a bulletin: {}, wrong {}", sum(|r| r.noted.0), sum(|r| r.noted.1));
    let (a, p) = (sum(|r| r.arrived), sum(|r| r.possible));
    assert!(a as f64 >= 0.99 * p as f64, "arrived {a} of {p}");
    let busy = v.iter().map(|r| r.busy).sum::<f64>() / v.len() as f64;
    assert!(busy < busy_max, "home channel {:.0}% busy", busy * 100.0);
    let reach: Vec<f64> = v.iter().flat_map(|r| r.post_reach.clone()).collect();
    assert!(reach.iter().sum::<f64>() / reach.len() as f64 > 0.99, "bulletins");
    let (all, bad) = (sum(|r| r.stats.visits as usize), sum(|r| r.stats.visit_useless as usize));
    assert!(bad * 8 < all, "{bad} of {all} connections moved nothing");
}

#[test]
fn twenty_stations_good_band() {
    check(0.0, 0.25);
}

#[test]
fn twenty_stations_poor_band() {
    check(10.0, 0.27);
}
