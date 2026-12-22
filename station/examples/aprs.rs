//! Lines "SRC>DST,PATH:info" in, one tab separated result a line out: for tests/aprs.py.
use std::io::Read;
fn main() {
    let mut b = vec![];
    std::io::stdin().read_to_end(&mut b).unwrap();
    for l in b.split(|c| *c == b'\n').filter(|l| !l.is_empty()) {
        let l: String = l.iter().map(|c| *c as char).collect();
        let p = openqtc::aprs::tnc2(&l).unwrap();
        let mut wx: Vec<String> = p.wx.iter().map(|(k, v)| format!("{k}={v:.2}")).collect();
        wx.sort();
        let f = [
            p.kind.to_string(),
            p.pos.map_or(String::new(), |q| format!("{:.5},{:.5}", q.0 + 0.0, q.1 + 0.0)),
            p.symbol.map_or(String::new(), |q| format!("{}{}", q.0, q.1)),
            p.name.unwrap_or_default(),
            p.to.unwrap_or_default(),
            p.msgno.unwrap_or_default(),
            p.text,
            p.motion.map_or(String::new(), |m| format!("{:.0},{:.0}", m.0, m.1)),
            wx.join(" "),
        ];
        println!("{}", f.map(|x| format!("{x:?}")).join("\t"));
    }
}
