//! How fast xara's busy detector follows a change of channel.
use xara_lab::*;
fn main() {
    let mut w = Lab::new(&row(2, 10.0), false, 1, |c| c.beacon = 10 * 3_600_000);
    w.run(20_000);
    for round in 0..3 {
        for jam in [true, false] {
            w.jam = if jam { vec![-1] } else { vec![] };
            let (t, want, n) = (w.now(), format!("BUSY {}", if jam { "ON" } else { "OFF" }), w.modem_lines(0).len());
            let ok = w.until(15_000, |w| w.modem_lines(0)[n..].contains(&want));
            println!("{round}: {want} after {} ms {ok}", w.now() - t);
            w.run(8_000);
        }
    }
}
