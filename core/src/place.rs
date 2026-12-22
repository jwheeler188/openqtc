//! Grid squares, distance and bearing.

/// "EM12" (or longer) to the number a beacon carries; 0 = unknown.
pub fn grid_code(g: &str) -> u16 {
    let b = g.trim().to_ascii_uppercase().into_bytes();
    match b[..] {
        [a, c, d, e, ..] if (b'A'..=b'R').contains(&a) && (b'A'..=b'R').contains(&c) && d.is_ascii_digit() && e.is_ascii_digit() => {
            let n = |x: u8, z: u8| u16::from(x - z);
            1 + ((n(a, b'A') * 18 + n(c, b'A')) * 10 + n(d, b'0')) * 10 + n(e, b'0')
        }
        _ => 0,
    }
}

pub fn grid_name(code: u16) -> Option<String> {
    let n = u32::from(code.checked_sub(1)?);
    (n < 32400).then(|| {
        let f = |v: u32| (b'A' + v as u8) as char;
        format!("{}{}{}{}", f(n / 1800), f(n / 100 % 18), n / 10 % 10, n % 10)
    })
}

/// Middle of the square: latitude, longitude.
pub fn grid_middle(code: u16) -> Option<(f64, f64)> {
    let n = u32::from(code.checked_sub(1)?);
    (n < 32400).then(|| (f64::from(n / 100 % 18 * 10 + n % 10) - 89.5, f64::from(n / 1800 * 20 + n / 10 % 10 * 2) - 179.0))
}

pub fn grid_at(lat: f64, lon: f64) -> u16 {
    let (a, o) = ((lat + 90.0).clamp(0.0, 179.999) as u16, (lon + 180.0).rem_euclid(360.0).min(359.999) as u16);
    1 + ((o / 20 * 18 + a / 10) * 10 + o % 20 / 2) * 10 + a % 10
}

/// Kilometres and degrees from north.
pub fn distance(a: (f64, f64), b: (f64, f64)) -> (f64, f64) {
    let ((p, l), (q, m)) = ((a.0.to_radians(), a.1.to_radians()), (b.0.to_radians(), b.1.to_radians()));
    let h = ((q - p) / 2.0).sin().powi(2) + p.cos() * q.cos() * ((m - l) / 2.0).sin().powi(2);
    let brg = ((m - l).sin() * q.cos()).atan2(p.cos() * q.sin() - p.sin() * q.cos() * (m - l).cos());
    (2.0 * 6371.0 * h.sqrt().min(1.0).asin(), (brg.to_degrees() + 360.0) % 360.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn squares() {
        for g in ["AA00", "RR99", "EM12", "JO62", "FN31"] {
            let c = grid_code(g);
            assert_eq!(grid_name(c).unwrap(), g);
            let (a, o) = grid_middle(c).unwrap();
            assert_eq!(grid_at(a, o), c, "{g}");
        }
        assert_eq!((grid_code("em12kx"), grid_code("ZZ11"), grid_code("E")), (grid_code("EM12"), 0, 0));
        assert_eq!((grid_name(0), grid_name(32401)), (None, None));
        assert_eq!(grid_middle(grid_code("JO62")), Some((52.5, 13.0)));
        let (d, b) = distance((52.5, 13.0), (48.86, 2.35));
        assert!((d - 850.0).abs() < 20.0 && (b - 245.0).abs() < 6.0, "{d} {b}");
    }
}
