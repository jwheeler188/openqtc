//! Seconds on the air for a message, with and without shorter text and a shorter header:
//! cargo run --release -p openqtc-core --example airtime
use openqtc_core::{call::Call, wire::{brief_part_bytes, broadcast, part_bytes, Frame, Kind, Msg, PAD_TO, TWO_PIECES}};
const TEXTS: [[&str; 3]; 5] = [
    ["Hello", "QSL 73", "Test?"],
    ["Good morning, all OK.", "What is your signal?", "Net tonight at 7 PM."],
    ["Power is out here, we are running on battery power.", "The antenna came down last night, back on Saturday.", "Please let me know what time works for a call today"],
    ["The bridge on the main road is closed because of flooding. Please take the north road, it is still open", "I got the new antenna up today and it works well. Heard stations in Europe on 20 meters this morning..", "We are all fine here. Could you call my sister and tell her we will stay at the shelter until tomorrow?"],
    ["The storm has passed and everybody is safe. Some trees are down and there is no power, but the generator runs. We have water and food for about four days.", "Thanks for the report. I changed the feed line and the noise is much lower now. Would you like to try again tonight at eight, on the same frequency? 73", "The meeting is moved to Thursday at seven in the library. Please bring your radio and a charged battery, we want to try the new program with everyone there."],
];
/// One frame if it is at most two pieces at the middle speed, which gets through on weak paths, otherwise parts.
fn cost(whole: usize, cut: usize, part: usize) -> (usize, f64) {
    let sec = |n: usize| broadcast(n.max(PAD_TO)).unwrap().2 as f64 / 1000.0;
    if whole <= TWO_PIECES {
        return (1, sec(whole));
    }
    let head = TWO_PIECES - part;
    let k = cut.div_ceil(part);
    (k, (0..k).map(|i| sec(head + (cut - i * part).min(part))).sum())
}
fn main() {
    let (a, b) = (Call::parse("N0CALL").unwrap(), Call::parse("Q0ABC").unwrap());
    println!("a message from its author straight to the addressee: frames, seconds on the air with the start signals");
    println!("letters | up to beta 14 | packed text | packed text, brief frame");
    for t in TEXTS {
        let n = t.iter().map(|x| x.len()).sum::<usize>() / 3;
        let mut sum = [(0, 0.0); 3];
        for x in t {
            let m = Msg { kind: Kind::Private, attempt: 0, origin: a, num: 1, created: 1, dst: b, path: vec![a.code()], body: x.as_bytes().to_vec() };
            let p = m.packed();
            let long = |p: Option<&[u8]>| cost(Frame::data(a, b, &m, p).len(), m.encode_with(p).len(), part_bytes(a));
            let whole = Frame::Brief { from: a, to: b.mark(), msg: m.brief(p.as_deref(), Some(1)).unwrap() }.encode().len();
            let brief = cost(whole, m.brief(p.as_deref(), None).unwrap().len(), brief_part_bytes(a));
            for (s, c) in sum.iter_mut().zip([long(None), long(p.as_deref()), brief]) {
                *s = (s.0 + c.0, s.1 + c.1);
            }
        }
        println!("{n:7} | {}", sum.map(|s| format!("{:.1} {:5.1} s", s.0 as f64 / 3.0, s.1 / 3.0)).join(" | "));
    }
}
