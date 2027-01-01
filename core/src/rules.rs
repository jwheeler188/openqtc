//! Where a data station may transmit: with its operator there, and with nobody there. United States only; 47 CFR 97.221,
//! 97.301, 97.305 and 97.307, read 2026-12-22. Check before relying on it.
//!
//! 70 cm is allowed from 420 MHz. By our own choice only 438 to 450 here: below are weak signals, satellites and links, and
//! 420 to 430 is closed near the Canadian border (97.303(m)).
//!
//! With nobody there a station may start transmissions only in the segments of 97.221(b). Anywhere else it may only answer
//! a station that has an operator, in 500 Hz or less (97.221(c)). xara's 500 Hz signal is wider than that by the letter of
//! 97.3(a)(8): 580 to 720 Hz, about 1070 at its fastest. So the station only does it if the settings say so. By our own
//! choice a wide signal always needs both operators.

/// How much room a signal takes. For the first two the frequency is the dial of an upper sideband radio.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Sig {
    /// 500 Hz.
    Narrow,
    /// 2300 Hz.
    Wide,
    Fm,
}

/// Hz.
const ALONE: &[(u32, u32)] = &[
    (3_585_000, 3_600_000),
    (7_100_000, 7_105_000),
    (10_140_000, 10_150_000),
    (14_095_000, 14_099_500),
    (14_100_500, 14_112_000),
    (18_105_000, 18_110_000),
    (21_090_000, 21_100_000),
    (24_925_000, 24_930_000),
    (28_120_000, 28_189_000),
    (50_100_000, 54_000_000),
    (144_100_000, 148_000_000),
    (438_000_000, 450_000_000),
];
/// Extra class. General class starts `EXTRA_ONLY` higher in four of them.
pub const DATA: &[(u32, u32)] = &[
    (3_500_000, 3_600_000),
    (7_000_000, 7_125_000),
    (10_100_000, 10_150_000),
    (14_000_000, 14_150_000),
    (18_068_000, 18_110_000),
    (21_000_000, 21_200_000),
    (24_890_000, 24_930_000),
    (28_000_000, 28_300_000),
    (50_100_000, 54_000_000),
    (144_100_000, 148_000_000),
    (438_000_000, 450_000_000),
];

/// Where the first 25 kHz are for Extra class only (97.301).
const EXTRA_ONLY: u32 = 25_000;
const EXTRA_AT: [u32; 4] = [3_500_000, 7_000_000, 14_000_000, 21_000_000];

/// 144.390 MHz, the APRS frequency in North America, as wide as an FM signal: not ours to use, whatever the rules allow.
const APRS: (u32, u32) = (144_380_000, 144_400_000);

/// The lowest and highest frequency used, with some room for a dial that is a little off.
fn span(sig: Sig, hz: u32) -> (u32, u32) {
    match sig {
        // Measured on xara's own output (tools/xara-lab, `width`): the data reach from 1050 to 2140 Hz at the fastest speed,
        // 1130 to 1870 otherwise, and the Morse call sign at the end of a connection is at 750.
        Sig::Narrow => (hz.saturating_add(700), hz.saturating_add(2150)),
        Sig::Wide => (hz.saturating_add(200), hz.saturating_add(2800)),
        Sig::Fm => (hz.saturating_sub(10_000), hz.saturating_add(10_000)),
    }
}
fn within(t: &[(u32, u32)], (lo, hi): (u32, u32)) -> Option<usize> {
    t.iter().position(|(a, b)| *a <= lo && hi <= *b)
}

/// Would this reach into the APRS frequency?
pub fn on_aprs(sig: Sig, hz: u32) -> bool {
    let (lo, hi) = span(sig, hz);
    lo < APRS.1 && hi > APRS.0
}
/// May an operator who is present send this? `extra`: they have an Extra class license, not General.
pub fn may_send(sig: Sig, hz: u32, extra: bool) -> bool {
    !on_aprs(sig, hz) && band(sig, hz).is_some_and(|b| extra || span(sig, hz).0 >= lowest(b, false))
}
/// Where that band's data part starts for this class.
pub fn lowest(band: usize, extra: bool) -> u32 {
    let lo = DATA[band].0;
    if !extra && EXTRA_AT.contains(&lo) { lo + EXTRA_ONLY } else { lo }
}
/// Which band that is, for comparing.
pub fn band(sig: Sig, hz: u32) -> Option<usize> {
    within(DATA, span(sig, hz)).filter(|_| sig != Sig::Fm || hz > 50_000_000)
}
/// May a station with nobody there start sending this?
pub fn may_alone(sig: Sig, hz: u32) -> bool {
    sig != Sig::Wide && !on_aprs(sig, hz) && band(sig, hz).is_some() && within(ALONE, span(sig, hz)).is_some()
}

#[cfg(test)]
mod tests {
    use super::{Sig::*, *};
    #[test]
    fn alone() {
        let a = |hz| may_alone(Narrow, hz);
        assert!(!a(7_083_500) && a(7_101_000));
        // the whole signal counts, not the dial
        assert!(a(7_099_300) && !a(7_099_200) && a(7_102_800) && !a(7_102_900));
        assert!(a(14_102_000) && !a(14_097_400) && a(144_240_000) && !a(144_098_000));
        assert!(!may_alone(Wide, 14_105_000) && !may_alone(Wide, 144_255_000));
        assert!(may_alone(Fm, 145_570_000) && may_alone(Fm, 441_025_000) && !may_alone(Wide, 441_025_000) && !may_alone(Fm, 7_110_000));
    }
    #[test]
    fn nothing_on_the_aprs_frequency() {
        for hz in [144_390_000, 144_375_000, 144_380_000, 144_400_000, 144_405_000] {
            assert!(!may_send(Fm, hz, true) && !may_alone(Fm, hz), "{hz}");
        }
        assert!(may_send(Fm, 144_370_000, true) && may_alone(Fm, 144_410_000));
        for sig in [Narrow, Wide] { assert!(!may_send(sig, 144_390_000, true) && may_send(sig, 144_240_000, true)); }
        assert!(!may_alone(Narrow, 144_378_000) && may_alone(Narrow, 144_377_000) && may_alone(Narrow, 144_400_000));
    }
    #[test]
    fn operator() {
        let d = |hz| may_send(Narrow, hz, false);
        assert!(d(7_083_500) && d(7_101_000) && d(14_103_000));
        assert!(d(7_122_800) && !d(7_122_900) && !d(7_177_000) && !d(7_020_000));
        assert!(!d(10_149_000) && !d(27_185_000) && !d(5_357_000) && !d(u32::MAX) && !d(0));
        assert!(may_send(Wide, 7_122_200, false) && !may_send(Wide, 7_122_300, true));
        assert!(may_send(Fm, 145_510_000, false) && !may_send(Fm, 144_105_000, false) && !may_send(Fm, 28_100_000, false));
        let uhf = |hz| may_send(Fm, hz, false);
        assert!(uhf(438_010_000) && uhf(449_990_000) && !uhf(438_005_000) && !uhf(449_995_000) && !uhf(436_000_000) && !uhf(425_000_000));
        assert!(band(Fm, 441_025_000) != band(Fm, 145_570_000));
        // the first 25 kHz of 80, 40, 20 and 15 m: the whole signal above it for General, above the band edge for Extra
        for edge in [3_500_000, 7_000_000, 14_000_000, 21_000_000] {
            let x = |hz, e| may_send(Narrow, hz, e);
            assert!(!x(edge - 750, true) && x(edge - 700, true) && x(edge + 10_000, true) && !x(edge + 10_000, false));
            assert!(!x(edge + 24_250, false) && x(edge + 24_300, false));
            assert!(!may_alone(Narrow, edge + 10_000));
        }
        // no difference elsewhere
        assert!(d(10_100_000) && d(18_070_000) && d(24_891_000) && !may_send(Narrow, 10_099_000, true));
        assert!(band(Wide, 7_121_000) == band(Narrow, 7_101_000) && band(Narrow, 14_097_000) != band(Narrow, 7_101_000));
    }
}
