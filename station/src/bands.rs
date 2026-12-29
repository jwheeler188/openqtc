//! Proposed frequencies, 2026-12-22, from Winlink's gateway list and the usual calling frequencies. Nobody has listened
//! on them yet. See DESIGN.md, section 11; 70 cm, 2026-12-28: docs/TWO-RADIOS.md.
#[derive(Clone, Debug, PartialEq)]
pub struct Band {
    pub name: String,
    pub fm: bool,
    /// Hz: the dial in upper sideband, or the FM channel.
    pub home: u32,
    pub channels: Vec<u32>,
    /// For direct connections: Hz, and whether 2300 Hz wide.
    pub direct: Vec<(u32, bool)>,
}

/// kHz; "w" = wide.
const PLAN: &[(&str, &str, &str, &str)] = &[
    ("80m", "3591.0", "3589.0 3592.0 3597.75", "3594.0 3595.0 3565.0 3567.0 3570.0w"),
    // the last channel is outside the segment for automatic stations: only used when an operator calls
    ("40m", "7102.75", "7099.5 7102.0 7119.0", "7100.25 7101.0 7114.0 7115.0 7116.0 7117.0 7118.0 7121.0w"),
    ("30m", "10143.0", "10141.25 10142.0 10147.0", "10144.0 10145.0 10147.0"),
    // below the beacons, since VarAC fills 14100.5 to 14112
    ("20m", "14097.0", "14094.5 14095.25 14096.0", "14114.0 14115.0 14116.0 14117.0 14118.0 14120.0w 14123.0w"),
    ("15m", "21092.0", "21093.5 21095.5 21097.5", "21109.0w 21111.5w"),
    // very little room beside WSPR and VarAC: two channels are outside the segment
    ("12m", "24925.0", "24925.75 24913.0 24909.0", "24911.0w"),
    ("10m", "28132.0", "28134.0 28137.0 28140.0", "28107.0w 28109.5w"),
    ("6m", "50345.0", "50348.0 50351.0 50354.0", "50360.0w 50365.0w"),
    ("2m", "144240.0", "144243.0 144246.0 144249.0", "144255.0w 144260.0w"),
    ("2mfm", "145570.0", "145510.0 145670.0 145690.0", "145510.0 145670.0 145690.0"),
    // packet channels suggested by the ARRL; packet uses 441.000 the most, so it comes last
    ("70cmfm", "441025.0", "441050.0 441075.0 441000.0", "441050.0 441075.0 441000.0"),
];

pub fn names() -> impl Iterator<Item = &'static str> {
    PLAN.iter().map(|p| p.0)
}

/// A dial as text to Hz: kHz (7093.0), MHz (7.093), or as many radios show it (7.093.00). A comma will do for the point.
pub fn hz(s: &str) -> Result<u32, String> {
    let t = s.trim().replace(',', ".");
    let p: Vec<&str> = t.split('.').collect();
    let khz = match p[..] {
        [m, k, rest] if k.len() == 3 && (1..=3).contains(&rest.len()) => format!("{m}{k}.{rest}").parse().ok(),
        _ => t.parse::<f64>().ok().map(|f| if f < 1000.0 { f * 1000.0 } else { f }),
    };
    khz.filter(|k| (1000.0..=450_000.0).contains(k)).map(|k| (k * 1000.0).round() as u32).ok_or(format!("{s} is not a frequency in kHz: write it like 7101.0"))
}
pub fn list(s: &str) -> Result<Vec<u32>, String> {
    s.split_whitespace().map(hz).collect()
}
pub fn places(s: &str) -> Result<Vec<(u32, bool)>, String> {
    s.split_whitespace().map(|p| Ok((hz(p.trim_end_matches('w'))?, p.ends_with('w')))).collect()
}

pub fn plan(name: &str) -> Option<Band> {
    let p = PLAN.iter().find(|p| p.0 == name)?;
    Some(Band { name: name.into(), fm: name.ends_with("fm"), home: hz(p.1).unwrap(), channels: list(p.2).unwrap(), direct: places(p.3).unwrap() })
}
