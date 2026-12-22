//! How well xara gets through, measured 2026-12-21 by running its real transmitter into its real receiver through
//! simulated two-path fading (0.5 Hz spread, 1 ms) and noise. SNR in 3 kHz of noise bandwidth.
use crate::wire::{broadcast, LEAD_MS};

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

/// Chance that a broadcast of `n` bytes arrives.
pub fn frame_ok(n: usize, snr: f64) -> f64 {
    match broadcast(n) {
        None => 0.0,
        Some((1, 1, _)) => at(ONE, snr),
        Some((0 | 1, _, _)) => at(TWO, snr),
        Some((_, c, _)) if c <= 3 => at(THREE, snr),
        Some((_, c, _)) => at(FIVE, snr).powf((c as f64 / 5.0).max(1.0)),
    }
}

pub fn link_rate(snr: f64) -> f64 {
    at(RATE, snr)
}

/// Airtime, retries included, to hand over a typical short message and get the receipt.
pub fn hop_seconds(snr: f64) -> Option<f64> {
    let (data, ack) = (60, 17);
    let p = frame_ok(data, snr) * frame_ok(ack, snr);
    // weak paths can still use the slower, sturdier speeds of a connection
    let by_link = link_rate(snr);
    let link = (by_link > 1.0).then(|| 60.0 + 120.0 / by_link);
    let cast = (p > 0.05).then(|| (broadcast(data).unwrap().2 + broadcast(ack).unwrap().2 + LEAD_MS) as f64 / 1000.0 / p);
    match (cast, link) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (a, b) => a.or(b),
    }
}
