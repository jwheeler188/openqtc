//! Makes core/src/text.model: tools/text/README.md. Not part of the program.
#![allow(dead_code)]
#[path = "../../../core/src/text.rs"]
mod text;
use std::{collections::HashMap, thread, sync::Arc};
use text::*;
struct R(u64);
impl R { fn n(&mut self) -> u64 { self.0 = self.0.wrapping_add(0x9E3779B97F4A7C15); let mut z = self.0; z = (z ^ (z >> 30)).wrapping_mul(0xBF58476D1CE4E5B9); z = (z ^ (z >> 27)).wrapping_mul(0x94D049BB133111EB); z ^ (z >> 31) } fn f(&mut self) -> f64 { (self.n() >> 11) as f64 / (1u64 << 53) as f64 } }
/// Training text as messages: single sentences and short runs, some without the capital or the full stop, some all in capitals.
fn messages(t: &str, r: &mut R) -> Vec<Vec<u8>> {
    let mut o = vec![];
    for l in t.lines().map(str::trim).filter(|l| l.len() > 1 && !l.contains('\0')) {
        let l: String = l.chars().filter_map(|c| Some(match c { '\u{2019}' | '\u{2018}' => '\'', '\u{201c}' | '\u{201d}' => '"', '\u{2013}' | '\u{2014}' => '-', '\u{a0}' | '\u{200a}' | '\t' => ' ', c if (c as u32) < 32 => return None, c => c })).collect();
        let mut cur = String::new(); let mut want = 1 + (r.f() * 3.0) as usize; let mut have = 0;
        let mut put = |s: &str, r: &mut R| { let mut s = s.trim().to_string(); if s.len() < 2 { return; } let x = r.f();
            if x < 0.25 { while s.ends_with('.') { s.pop(); } } if r.f() < 0.25 { if let Some(c) = s.get(..1) { s = c.to_lowercase() + &s[1..]; } } if r.f() < 0.12 { s = s.to_uppercase(); } o.push(s.into_bytes()); };
        for w in l.split_inclusive(' ') { cur.push_str(w); if w.len() > 1 && w.trim_end().ends_with(['.', '?', '!']) { have += 1; if have >= want { put(&cur, r); cur.clear(); have = 0; want = 1 + (r.f() * 3.0) as usize; } } }
        put(&cur, r);
    } o
}
fn walk(m: &[u8], mut f: impl FnMut(&[u32; CTX], u32, u32, u32)) {
    let mut p = Past::default();
    for c in m.iter().copied().chain([b'\n']) { let h = p.hashes(); let mut d = 1; for n in 0..8 { let b = u32::from(c >> (7 - n) & 1); f(&h, p.node(d, n), n, b); d = d << 1 | b; } p.push(c); }
}
fn main() {
    let a: Vec<String> = std::env::args().collect(); let mut r = R(1);
    let mut all: Vec<(Vec<u8>, bool)> = vec![];
    let mut files: Vec<_> = std::fs::read_dir("raw").unwrap().map(|e| e.unwrap().path()).collect(); files.sort();
    for f in files { let t = std::fs::read_to_string(&f).unwrap(); let docs: Vec<&str> = t.split("\n\0\n").collect(); let cap = if f.ends_with("ham.txt") { usize::MAX } else { a[2].parse().unwrap() }; let mut used = 0;
        for d in docs { if used > cap { break; } used += d.len(); let held = r.f() < 0.06; for m in messages(d, &mut r) { all.push((m, held)); } } }
    let ham = std::fs::read_to_string("ham.txt").unwrap(); let hm: Vec<Vec<u8>> = ham.lines().map(|l| l.as_bytes().to_vec()).collect();
    for (i, m) in hm.iter().enumerate() { let rep = 40; for k in 0..rep { let mut m = m.clone(); match k { 0..=11 => m.make_ascii_uppercase(), 12..=19 => m.make_ascii_lowercase(), 20..=25 => { m.pop(); } _ => {} } all.push((m, false)); } if i % 3 == 0 { all.push((m.clone(), true)); } }
    let train: Arc<Vec<Vec<u8>>> = Arc::new(all.iter().filter(|x| !x.1).map(|x| x.0.clone()).collect()); let held: Vec<Vec<u8>> = all.iter().filter(|x| x.1).map(|x| x.0.clone()).collect();
    eprintln!("train {} messages {} chars, held out {} / {}", train.len(), train.iter().map(Vec::len).sum::<usize>(), held.len(), held.iter().map(Vec::len).sum::<usize>());
    let mut ents: Vec<(u32, u8, u32, u32, u32)> = vec![];                          // n, ctx, hash, node, ones
    for lot in (0..CTX).collect::<Vec<_>>().chunks(3) { let hs: Vec<_> = lot.iter().map(|&c| { let t = train.clone(); thread::spawn(move || {
        let mut v: Vec<u64> = vec![]; for m in t.iter() { walk(m, |h, node, _, b| v.push((h[c] as u64) << 16 | (node as u64) << 1 | b as u64)); } v.sort_unstable();
        let mut o = vec![]; let mut i = 0; while i < v.len() { let k = v[i] >> 1; let (mut n, mut ones) = (0, 0); while i < v.len() && v[i] >> 1 == k { n += 1; ones += (v[i] & 1) as u32; i += 1; } if n >= 2 { o.push((n, c as u8, (k >> 15) as u32, (k & 0x7fff) as u32, ones)); } } o }) }).collect(); for h in hs { ents.extend(h.join().unwrap()); } }
    ents.sort_unstable_by(|a, b| b.cmp(a)); eprintln!("{} contexts seen twice or more", ents.len());
    let tests: Vec<Vec<u8>> = std::fs::read_to_string("test.txt").unwrap().lines().map(|l| l.as_bytes().to_vec()).collect();
    for bits in a[1].split(',').map(|x| x.parse::<u32>().unwrap()) {
        let mut slots = vec![0u8; 8 << bits]; let mut put = 0;
        for &(n, c, h, node, ones) in &ents { let (g, ck) = place(c as usize, h, node, bits); let p = (ones as f64 + 0.4) / (n as f64 + 0.8); let st = ((p / (1.0 - p)).ln() * 256.0).round() as i32;
            let conf = match n { 0..=2 => 0, 3 => 1, 4..=5 => 2, 6..=9 => 3, 10..=19 => 4, 20..=59 => 5, 60..=299 => 6, _ => 7 };
            for k in 0..4 { let i = (g * 4 + k) * 2; let e = u16::from_le_bytes([slots[i], slots[i + 1]]); if e == 0 { slots[i..i + 2].copy_from_slice(&entry(ck, conf, st).to_le_bytes()); put += 1; break; } if e >> 10 == ck { break; } } }
        let zero = vec![0u8; WEIGHTS * 2]; let t = Table { slots: &slots, weights: &zero, bits };
        let mut w = vec![0.25f64; WEIGHTS]; 
        for ep in 0..5 { let lr = 0.004 / (1.0 + ep as f64); for m in &held { walk(m, |h, node, n, b| { let (o, set) = t.ask(h, node, n); let mut x = 0.0; for (i, v) in o.iter().enumerate() { if let Some((c, s)) = v { x += w[(set * CTX + i) * CONF + c] * *s as f64 / 256.0; } } let e = b as f64 - 1.0 / (1.0 + (-x).exp()); for (i, v) in o.iter().enumerate() { if let Some((c, s)) = v { w[(set * CTX + i) * CONF + c] += lr * e * *s as f64 / 256.0; } } }); } }
        let wb: Vec<u8> = w.iter().flat_map(|v| ((v * 4096.0).round().clamp(-32768.0, 32767.0) as i16).to_le_bytes()).collect();
        let model = [wb, slots.clone()].concat(); std::fs::write(format!("model{bits}"), &model).unwrap(); let t = Table::new(&model);
        let size = |v: &[Vec<u8>]| { let (mut a, mut b) = (0, 0); for m in v { let p = pack_with(&t, m).unwrap(); assert_eq!(unpack_with(&t, &p, 5000).as_ref(), Some(m)); a += m.len(); b += p.len(); } format!("{:.2} bits/char ({} -> {} bytes)", 8.0 * b as f64 / a as f64, a, b) };
        println!("table {} KB ({put} entries): typed messages {}; held-out Q&A {}", model.len() >> 10, size(&tests), size(&held[..held.len().min(4000)]));
        if a.len() > 3 { for s in ["Hello!", "Hope to hear you soon!", "Good evening from Ohio", "QSL 73", "CQ CQ DE N0CALL", "MEET ON 7.185 AT 8PM", "PLEASE CALL ME WHEN YOU GET THIS", "The generator is out of gas, can you bring some?", "Grüße aus Berlin"] { println!("  {:3} -> {:2}  {s}", s.len(), pack_with(&t, s.as_bytes()).unwrap().len()); } }
    }
}
