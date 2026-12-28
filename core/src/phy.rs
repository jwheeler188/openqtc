//! How well xara gets through, measured 2026-12-21 by running its real transmitter into its real receiver through
//! simulated two-path fading (0.5 Hz spread, 1 ms) and noise. SNR in 3 kHz of noise bandwidth.
use crate::wire::{broadcast, LEAD_MS, TWO_PIECES};

type Table = [(f64, f64)];
/// Whole broadcast received, 60 trials a point: 1-2 pieces at the middle speed, 3 and 5 pieces at the top speed.
const ONE: &Table = &[(-16.0, 0.0), (-14.0, 0.10), (-12.0, 0.31), (-10.0, 0.71), (-8.0, 0.91), (-6.0, 0.96), (-2.0, 0.98)];
const TWO: &Table = &[(-15.0, 0.0), (-14.0, 0.03), (-12.0, 0.15), (-10.0, 0.55), (-8.0, 0.91), (-6.0, 0.98)];
const THREE: &Table = &[(-8.0, 0.01), (-6.0, 0.33), (-4.0, 0.70), (-2.0, 0.90), (0.0, 0.99)];
const FIVE: &Table = &[(-8.0, 0.0), (-6.0, 0.10), (-4.0, 0.63), (-2.0, 0.95), (0.0, 0.99)];
/// Bytes a second inside a 500 Hz connection, climbing time included: from the time 600 bytes took.
const RATE: &Table = &[(-12.0, 0.0), (-9.0, 1.5), (-6.0, 3.6), (-3.0, 6.5), (0.0, 10.7), (3.0, 15.4), (6.0, 20.0), (9.0, 25.0), (12.0, 33.0), (15.0, 44.0)];

fn at(t: &Table, x: f64) -> f64 {
    if x <= t[0].0 {
        return t[0].1;
    }
    for w in t.windows(2) {
        if x <= w[1].0 {
            return w[0].1 + (w[1].1 - w[0].1) * (x - w[0].0) / (w[1].0 - w[0].0);
        }
    }
    t[t.len() - 1].1
}

/// The same in FM (xara `--fm narrow`), measured 2026-12-28 with `tools/xara-lab`, `fm`: SNR as Xara reports it, no fading.
/// One piece of a broadcast; bytes a second in a connection.
const FM_PIECE: &Table = &[(0.0, 0.0), (2.0, 0.78), (4.0, 0.98)];
const FM_RATE: &Table = &[(0.0, 0.0), (2.0, 49.0), (4.0, 67.0), (6.0, 67.0), (9.0, 108.0), (12.0, 148.0), (15.0, 380.0), (20.0, 570.0), (30.0, 1130.0)];
const FM_BYTES: usize = 106;

fn fm_pieces(n: usize) -> usize {
    (n + 2).div_ceil(FM_BYTES)
}
/// How long a broadcast of `n` bytes takes, in ms. None: too long for one.
pub fn air_ms(n: usize, fm: bool) -> Option<u64> {
    let hf = broadcast(n)?.2;
    Some(if fm { 1860 * fm_pieces(n) as u64 } else { hf })
}

/// Chance that a broadcast of `n` bytes arrives.
pub fn frame_ok(n: usize, snr: f64, fm: bool) -> f64 {
    match broadcast(n) {
        None => 0.0,
        Some(_) if fm => at(FM_PIECE, snr).powi(fm_pieces(n) as i32),
        Some((1, 1, _)) => at(ONE, snr),
        Some((0 | 1, _, _)) => at(TWO, snr),
        Some((_, c, _)) if c <= 3 => at(THREE, snr),
        Some((_, c, _)) => at(FIVE, snr).powf((c as f64 / 5.0).max(1.0)),
    }
}

pub fn link_rate(snr: f64, fm: bool) -> f64 {
    at(if fm { FM_RATE } else { RATE }, snr)
}

/// Below this many bytes a second a connection isn't worth calling for.
pub const LINK_MIN: f64 = 1.0;

/// Airtime, retries included, to hand over a typical short message and get the receipt. `there`: how well the other hears us,
/// which the message needs; `back`: how well we hear it, which the short receipt needs.
pub fn hop_seconds(there: f64, back: f64, fm: bool) -> Option<f64> {
    let ack = 17;
    let cast = |n: usize, frames: f64| {
        let p = frame_ok(n, there, fm) * frame_ok(ack, back, fm);
        (p > 0.15).then(|| frames * (air_ms(n, fm).unwrap() + air_ms(ack, fm).unwrap() + LEAD_MS) as f64 / 1000.0 / p)
    };
    // weak paths can still use the slower, sturdier speeds of a connection
    let rate = link_rate(there.min(back), fm);
    let link = (rate > LINK_MIN).then(|| if fm { 20.0 } else { 60.0 } + 120.0 / rate);
    // the weakest still work for short frames, down to about -11 dB both ways: the same message in two parts
    [cast(60, 1.0), cast(TWO_PIECES, 2.0), link].into_iter().flatten().min_by(f64::total_cmp)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_weak_path_costs_more_but_counts_until_minus_eleven() {
        assert_eq!(broadcast(TWO_PIECES).map(|b| (b.0, b.1)), Some((1, 2)));
        let c: Vec<f64> = (0..=22).map(|i| hop_seconds(11.0 - f64::from(i), 11.0 - f64::from(i), false).unwrap()).collect();
        assert!(c.windows(2).all(|w| w[1] >= w[0] - 1e-9), "{c:?}");
        assert!(hop_seconds(-12.0, -12.0, false).is_none());
        // the receipt is short: it may come back weaker than the message must arrive
        assert!(hop_seconds(-2.0, -13.0, false).is_some() && hop_seconds(-13.0, -2.0, false).is_none() && hop_seconds(9.0, -14.0, false).is_none());
    }
    #[test]
    fn fm_is_several_times_faster() {
        // as measured
        for (n, ms) in [(16, 1860), (100, 1860), (150, 3720), (200, 3720), (236, 5580), (400, 7440)] {
            assert_eq!(air_ms(n, true), Some(ms));
        }
        assert!(hop_seconds(15.0, 15.0, true).unwrap() * 2.5 < hop_seconds(15.0, 15.0, false).unwrap());
        assert!(hop_seconds(-2.0, -2.0, true).is_none());
    }
}
