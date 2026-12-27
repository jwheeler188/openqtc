//! What the modem says it recovered from damaged copies must land on the right frame in the station's log.
use openqtc_core::wire::*;
use openqtc_modem::{Modem, runner::Tale};
use xara_lab::*;
fn repeats(snr: f64, seed: u64) -> (Vec<(f64, u8)>, Vec<(u8, f64)>, bool) {
    let mut w = Lab::new(&row(2, snr), true, seed, |_| {});
    w.st[1].tales = Some(vec![]);
    w.run(20_000);
    let m = Msg { kind: Kind::Private, attempt: 0, origin: call(0), num: 5, created: 1, dst: call(1), path: vec![call(0).code()], body: b"Hi".to_vec() };
    // the same frame again and again, as with a handover that isn't answered
    for _ in 0..40 {
        let f = Frame::Data { from: call(0), to: call(1), msg: m.clone() }.encode();
        w.st[0].modem.broadcast(&f);
        w.run(40_000);
    }
    let t = w.st[1].tales.take().unwrap().into_iter().filter_map(|t| if let Tale::In(s, n, _) = t { Some((s, n)) } else { None }).collect();
    let l = w.modem_lines(1);
    let said = l.iter().enumerate().filter_map(|(i, x)| Some((x.strip_prefix("RECOVERED ")?.parse().ok()?, l[i + 1].strip_prefix("SN ").expect("SN next").parse::<f64>().ok()?))).collect();
    (t, said, l.iter().any(|x| x == "WRONG"))
}
#[test]
fn copies_reach_the_log() {
    for (snr, seed) in [(10.0, 1), (-9.0, 2), (-11.0, 3), (-12.0, 4)] {
        let (t, said, wrong) = repeats(snr, seed);
        println!("{snr} dB: heard {}, recovered {:?}, modem said {}", t.len(), t.iter().filter(|x| x.1 > 0).map(|x| x.1).collect::<Vec<_>>(), said.len());
        assert!(!wrong);
        let mine: Vec<(u8, i64)> = t.iter().filter(|x| x.1 > 0).map(|x| (x.1, ((x.0 - 6.0) * 10.0).round() as i64)).collect();
        let theirs: Vec<(u8, i64)> = said.iter().map(|x| (x.0, (x.1 * 10.0).round() as i64)).collect();
        assert_eq!(mine, theirs, "each on its own frame");
        assert!(if snr > 0.0 { mine.is_empty() } else { snr > -11.0 || !mine.is_empty() }, "{snr} dB: {mine:?}");
    }
}
