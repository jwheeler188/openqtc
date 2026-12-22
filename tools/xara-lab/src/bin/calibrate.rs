//! What xara's SN line says against the true signal-to-noise ratio (3 kHz), for broadcasts.
use openqtc_core::node::*;
use xara_lab::*;
fn main() {
    for fading in [false, true] {
        let v: Vec<_> = std::thread::scope(|s| {
            [-9i32, -6, -3, 0, 3, 6, 9, 12, 15, 20].map(|q| s.spawn(move || {
                let mut w = Lab::new(&row(2, q as f64), fading, 5 + q.unsigned_abs() as u64, |c| c.beacon = 40 * SEC);
                w.run(if fading { 25 } else { 10 } * MIN);
                let sn: Vec<f64> = (0..2).flat_map(|i| w.modem_lines(i).iter().filter_map(|l| l.strip_prefix("SN ")?.parse().ok()).collect::<Vec<f64>>()).collect();
                let m = sn.iter().sum::<f64>() / sn.len() as f64;
                (q, sn.len(), m, (sn.iter().map(|x| (x - m).powi(2)).sum::<f64>() / sn.len() as f64).sqrt())
            })).into_iter().map(|h| h.join().unwrap()).collect()
        });
        println!("{}", if fading { "fading" } else { "steady" });
        for (q, n, m, d) in v { println!("true {q:3} dB: {n:3} reports, mean {m:5.1}, spread {d:.1}, difference {:.1}", q as f64 - m); }
    }
}
