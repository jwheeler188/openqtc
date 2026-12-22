use openqtc_core::node::*;
use xara_lab::*;
fn main() {
    let snr: f64 = std::env::args().nth(1).map_or(8.0, |a| a.parse().unwrap());
    let t = std::time::Instant::now();
    let mut w = Lab::new(&row(2, snr), true, 1, |_| {});
    w.print = true;
    w.run(12 * MIN);
    let a = w.send(0, 1, b"Hello from the lab".to_vec());
    let ok = w.until(5 * MIN, |w| w.confirmed.contains(&a));
    println!("short: {ok}");
    let b = w.send(1, 0, vec![b'x'; 1500]);
    let ok = w.until(15 * MIN, |w| w.confirmed.contains(&b));
    println!("long: {ok}, back home: {}", w.until(MIN, |w| w.st.iter().all(|s| s.node.at_home())));
    println!("{} min simulated in {:.1} s; faults {:?}", w.now() / MIN, t.elapsed().as_secs_f64(), w.faults);
    println!("{:?}", w.modem_lines(0).iter().rev().take(25).rev().collect::<Vec<_>>());
}
