//! Two real modems and two pretend radios, joined by simulated air in real time, for trying the station program by hand:
//! `air <folder>` writes one.conf and two.conf there; run `openqtc radio --settings <folder>/one.conf` and so on.
use openqtc::config::EXAMPLE;
use std::time::{Duration, Instant};
use xara_lab::{rig::FakeRig, *};

fn main() {
    let dir = std::path::PathBuf::from(std::env::args().nth(1).expect("a folder for the settings"));
    std::fs::create_dir_all(&dir).unwrap();
    let mut w = Lab::air(&row(2, 9.0), true, 5);
    let mut rigs = vec![];
    // no country's call signs start with Q
    for (i, (name, call, grid)) in [("one", "Q1ONE", "EM12"), ("two", "Q2TWO", "EN34")].into_iter().enumerate() {
        let r = FakeRig::new(w.dial[i].clone());
        r.dial.store(14_200_000 + 10_000 * i as i32, std::sync::atomic::Ordering::SeqCst);
        let ports = format!("{} {} {}", w.ports[i][0].port(), w.ports[i][1].port(), w.kiss[i].port());
        let s = EXAMPLE.replace("N0CALL", call).replace("EM12", grid).replace("8300 8301 8100", &ports).replace("127.0.0.1:4533", &r.addr.to_string()).replace("station-data", dir.join(name).to_str().unwrap());
        std::fs::write(dir.join(format!("{name}.conf")), s).unwrap();
        rigs.push(r);
    }
    println!("ready");
    let (t, mut n) = (Instant::now(), 0);
    loop {
        let due = Duration::from_millis(w.now());
        if let Some(d) = due.checked_sub(t.elapsed()) {
            std::thread::sleep(d);
        }
        w.step();
        for s in &w.sent[n..] {
            println!("{:7.1} s: station {} sends on {} Hz", s.0 as f64 / 1000.0, s.2 + 1, s.3);
        }
        n = w.sent.len();
        for f in w.faults.drain(..) {
            println!("FAULT {f}");
        }
    }
}
