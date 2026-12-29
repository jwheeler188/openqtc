//! Direct connections, stations left alone, other bands and FM: complete programs on real xara modems.
use openqtc_core::{node::*, wire::Rec};
use openqtc::talk::{Stage, Talk};
use xara_lab::{net::Net, *};

fn talk(n: &Net, i: usize) -> Option<&Talk> {
    n.s[i].p.as_ref().unwrap().talk.as_ref()
}
fn stage(n: &Net, i: usize) -> Option<Stage> {
    talk(n, i).map(|t| t.stage)
}
fn both(n: &Net, s: Stage) -> bool {
    stage(n, 0) == Some(s) && stage(n, 1) == Some(s)
}
fn heard(n: &Net, i: usize, s: &str) -> bool {
    talk(n, i).is_some_and(|t| t.lines.iter().any(|l| !l.mine && l.text == s))
}
/// Which of our lines the page marks as arrived. None may be before the other station has it.
fn marks(n: &Net, i: usize) -> Vec<bool> {
    let t = talk(n, i).unwrap();
    let v: Vec<bool> = t.lines.iter().filter(|l| l.mine).map(|l| l.mark <= t.arrived).collect();
    for (l, there) in t.lines.iter().filter(|l| l.mine).zip(&v) {
        assert!(!there || heard(n, 1 - i, &l.text), "marked as arrived too early: {}", l.text);
    }
    v
}
/// Two stations on a band, switched on, that have heard each other.
fn pair(band: &'static str, alone: bool, seed: u64) -> Net {
    let mut n = Net::new(&row(2, if band.ends_with("fm") { 25.0 } else { 12.0 }), seed, |i, t| {
        let t = t.replace("30m 20m 40m 80m", band).replace("PKTUSB", if band.ends_with("fm") { "PKTFM" } else { "PKTUSB" });
        if alone && i == 1 { t.replace("unattended = no", "unattended = yes").replace("away     = 30", "away = 5").replace("outside  = no", if seed == 3 { "outside = yes" } else { "outside = no" }) } else { t }
    });
    n.on();
    if alone {
        n.absent = vec![1];
        n.until(7 * MIN, |_| false);
    }
    assert!(n.until(40 * MIN, |n| [0, 1].iter().all(|i| n.s[*i].p.as_ref().unwrap().view().stations.iter().any(|s| s.net == "relay" && s.attended == !(alone && *i == 0)))), "never heard each other properly");
    n.until(30 * SEC, |_| false);
    n
}
fn ring(n: &mut Net, hz: u32, wide: bool) {
    for _ in 0..200 {
        if n.p(0).call(call(1), hz, wide).is_ok() {
            return;
        }
        n.until(5 * SEC, |_| false);
    }
    panic!("the station was never free: {:?}", n.p(0).call(call(1), hz, wide));
}

#[test]
fn wide_chat_and_files() {
    let mut n = pair("40m", false, 1);
    ring(&mut n, 7_121_000, true);
    assert!(n.until(3 * MIN, |n| stage(n, 1) == Some(Stage::Asked)), "the other operator wasn't asked");
    let before = n.w.sent.len();
    n.until(20 * SEC, |_| false);
    assert!(n.w.sent[before..].iter().all(|s| s.3 == 7_102_750), "went ahead without an answer");
    n.p(1).answer(true);
    assert!(n.until(4 * MIN, |n| both(n, Stage::Up)));
    n.p(0).say("hello there").unwrap();
    n.p(1).say("hello yourself").unwrap();
    assert!(n.until(3 * MIN, |n| heard(n, 1, "hello there") && heard(n, 0, "hello yourself")));
    assert!(n.until(2 * MIN, |n| marks(n, 0) == [true] && marks(n, 1) == [true]), "no check marks");
    // a file with every byte value, and a chat line overtaking it
    let data: Vec<u8> = (0..12_000u32).map(|i| (i * 7 + i / 256) as u8).collect();
    n.p(0).offer("../../evil name?.bin", data.clone()).unwrap();
    assert!(n.until(2 * MIN, |n| talk(n, 1).unwrap().coming.is_some()));
    n.until(30 * SEC, |_| false);
    assert!(talk(&n, 1).unwrap().coming.as_ref().unwrap().data.is_empty(), "sent before it was accepted");
    n.p(1).take(true).unwrap();
    n.until(20 * SEC, |_| false);
    n.p(0).say("while it runs").unwrap();
    assert!(n.until(20 * MIN, |n| marks(n, 0).len() == 2 && heard(n, 1, "while it runs")));
    assert!(n.until(5 * MIN, |n| marks(n, 0) == [true, true]));
    assert!(talk(&n, 0).unwrap().out.as_ref().unwrap().done.is_none(), "chat waited for the file");
    let t = n.w.now();
    assert!(n.until(20 * MIN, |n| talk(n, 0).unwrap().out.as_ref().unwrap().done == Some(true)));
    println!("the rest of 12 kB took {} s", (n.w.now() - t) / 1000);
    let p = talk(&n, 1).unwrap().coming.as_ref().unwrap().saved.clone().unwrap().unwrap();
    assert_eq!(std::path::Path::new(&p).parent().unwrap(), n.s[1].dir.join("files"));
    assert_eq!(std::fs::read(p).unwrap(), data);
    assert!(n.sent(0).iter().any(|s| s.3), "never used a wide signal");
    n.p(1).hang_up();
    assert!(n.until(3 * MIN, |n| both(n, Stage::Over) && n.dial(0) == 7_102_750 && n.dial(1) == 7_102_750));
    // and everything is narrow again
    let (k, t) = (n.w.sent.len(), n.w.now());
    n.until(20 * MIN, |_| false);
    assert!(n.w.sent.len() > k && n.sent(0).iter().chain(&n.sent(1)).filter(|s| s.0 > t).all(|s| !s.3));
    n.clean();
}

/// Messages written before and during a direct connection go over it, also one for a third station; nobody goes to a channel.
#[test]
fn waiting_messages_go_over_it() {
    let mut n = pair("40m", false, 44);
    for i in 0..2 {
        n.p(i).run.node.cfg.boards = false;
    }
    ring(&mut n, 7_118_000, false);
    n.p(0).send(call(1), &"written before. ".repeat(20)).unwrap();
    assert!(n.until(5 * MIN, |n| both(n, Stage::Up)));
    n.p(1).send(call(0), "written meanwhile").unwrap();
    let state = |n: &Net, i: usize| n.s[i].p.as_ref().unwrap().view().messages.iter().filter(|m| m.mine).map(|m| m.state.to_string()).collect::<Vec<_>>();
    let ok = n.until(8 * MIN, |n| (0..2).all(|i| state(n, i) == ["arrived"]));
    assert!(ok, "{:?} {:?}", state(&n, 0), state(&n, 1));
    assert!(both(&n, Stage::Up) && n.dial(0) == 7_118_000 && n.dial(1) == 7_118_000);
    let s = n.p(0).view();
    assert!(s.direct.unwrap().text().contains("\"given\":[0,1]"));
    // chat still works after it
    n.p(1).say("and chat").unwrap();
    n.p(1).say("and more, one after the other").unwrap();
    n.p(0).say("both at once").unwrap();
    assert!(n.until(5 * MIN, |n| marks(n, 1) == [true, true] && marks(n, 0) == [true]), "no check marks");
    n.p(0).hang_up();
    assert!(n.until(3 * MIN, |n| both(n, Stage::Over)));
    n.clean();
}

/// The modem gives up after about 90 seconds without data. Two people who think before they type need longer than that.
#[test]
fn a_quiet_connection_stays_up() {
    let mut n = pair("40m", false, 45);
    for i in 0..2 {
        n.p(i).run.node.cfg.boards = false;
    }
    ring(&mut n, 7_118_000, false);
    assert!(n.until(5 * MIN, |n| both(n, Stage::Up)));
    let up = n.w.now();
    assert!(!n.until(8 * MIN, |n| !both(n, Stage::Up)), "ended after {} s: {:?} {:?}", (n.w.now() - up) / 1000, talk(&n, 0).map(|t| t.why), talk(&n, 1).map(|t| t.why));
    n.p(1).say("still there?").unwrap();
    assert!(n.until(3 * MIN, |n| heard(n, 0, "still there?")));
    // but not for ever
    let t = n.w.now();
    assert!(n.until(14 * MIN, |n| both(n, Stage::Over)));
    assert!(n.w.now() - t > 8 * MIN && (0..2).any(|i| talk(&n, i).unwrap().why.contains("ten minutes")), "{} s, {}", (n.w.now() - t) / 1000, talk(&n, 0).unwrap().why);
    let air: u64 = n.w.sent.iter().filter(|s| s.0 > up && s.3 == 7_118_000).map(|s| s.1 - s.0).sum();
    println!("{}% of the time on the air", 100 * air / (n.w.now() - up));
    n.clean();
}

#[test]
fn the_other_operator_says_no_or_nothing() {
    let mut n = pair("40m", false, 2);
    ring(&mut n, 7_121_000, true);
    assert!(n.until(3 * MIN, |n| stage(n, 1) == Some(Stage::Asked)));
    n.p(1).answer(false);
    assert!(n.until(2 * MIN, |n| stage(n, 0) == Some(Stage::Over)));
    n.until(MIN, |_| false);
    ring(&mut n, 7_121_000, true);
    assert!(n.until(3 * MIN, |n| stage(n, 1) == Some(Stage::Asked)));
    assert!(n.until(8 * MIN, |n| both(n, Stage::Over)), "still waiting");
    assert!(n.w.sent.iter().all(|s| s.3 != 7_121_000));
    // what isn't allowed isn't even asked for
    for (hz, wide) in [(7_123_000, true), (7_177_000, false), (14_097_000, false)] {
        assert!(n.p(0).call(call(1), hz, wide).is_err());
    }
    n.clean();
}

#[test]
fn an_operator_reads_an_unattended_board() {
    let mut n = pair("40m", true, 3);
    n.p(1).run.node.cfg.boards = false; // only for reading here
    n.p(0).run.node.cfg.boards = false;
    let now = n.now();
    n.p(1).run.node.post(now, b"Net on Friday\nat 0100 UTC, all welcome".to_vec());
    assert!(n.p(1).view().tx.unwrap().alone);
    // wide: refused here already, and by the other side too if it is asked
    assert!(n.p(0).call(call(1), 7_121_000, true).unwrap_err().contains("operator at both"));
    // 7118 is outside the segment: allowed, since an operator calls
    ring(&mut n, 7_118_000, false);
    assert!(n.until(5 * MIN, |n| both(n, Stage::Up)), "{:?}", talk(&n, 0).map(|t| t.why));
    n.p(0).browse().unwrap();
    assert!(n.until(4 * MIN, |n| talk(n, 0).unwrap().listing.is_some()));
    let i = talk(&n, 0).unwrap().listing.clone().unwrap().remove(0);
    assert_eq!(i.title, "Net on Friday");
    n.p(0).read(i.origin, i.num).unwrap();
    assert!(n.until(4 * MIN, |n| talk(n, 0).unwrap().page.is_some()));
    assert_eq!(talk(&n, 0).unwrap().page.as_ref().unwrap().body, b"Net on Friday\nat 0100 UTC, all welcome");
    n.p(0).say("please call me").unwrap();
    n.p(0).offer("x.txt", vec![1; 50]).unwrap();
    assert!(n.until(5 * MIN, |n| heard(n, 1, "please call me") && talk(n, 0).unwrap().out.as_ref().unwrap().taken == Some(false)));
    assert!(n.until(3 * MIN, |n| talk(n, 0).unwrap().lines.iter().any(|l| l.text.starts_with("Nobody is at the radio"))));
    assert!(std::fs::read_to_string(n.s[1].dir.join("direct.log")).unwrap().contains("please call me"));
    assert!(n.sent(1).iter().any(|s| s.2 == 7_118_000));
    n.p(0).hang_up();
    assert!(n.until(3 * MIN, |n| both(n, Stage::Over) && n.dial(1) == 7_102_750));
    n.clean();
}

#[test]
fn alone_it_stays_inside_the_segments_unless_told() {
    let mut n = pair("40m", true, 8);
    ring(&mut n, 7_118_000, false);
    assert!(n.until(3 * MIN, |n| stage(n, 0) == Some(Stage::Over)), "it answered");
    n.until(MIN, |_| false);
    ring(&mut n, 7_099_500, false);
    assert!(n.until(5 * MIN, |n| both(n, Stage::Up)), "{:?}", talk(&n, 0).map(|t| t.why));
    // mail goes over a channel of the list; the one outside must not be used
    n.p(0).hang_up();
    for k in 0..6 {
        n.p(0).send(call(1), &format!("{k} {}", "long ".repeat(150))).unwrap();
        n.until(12 * MIN, |_| false);
    }
    assert!(n.sent(1).iter().all(|s| s.2 < 7_105_000), "{:?}", n.sent(1));
    assert!((0..6).filter(|k| n.has(1, &format!("{k} {}", "long ".repeat(150)))).count() >= 4);
    n.clean();
}

#[test]
fn leaving_ends_a_wide_connection() {
    let mut n = Net::new(&row(2, 12.0), 4, |_, t| t.replace("30m 20m 40m 80m", "40m").replace("unattended = no", "unattended = yes"));
    n.on();
    n.until(8 * MIN, |_| false);
    ring(&mut n, 7_121_000, true);
    assert!(n.until(3 * MIN, |n| stage(n, 1) == Some(Stage::Asked)));
    n.p(1).answer(true);
    assert!(n.until(4 * MIN, |n| both(n, Stage::Up)));
    n.p(1).say(&"a lot to say ".repeat(150)).unwrap();
    n.until(15 * SEC, |_| false);
    // the other one isn't asked again, though it goes on being there
    n.absent = vec![1];
    n.p(1).leave();
    let t = n.w.now();
    n.until(15 * MIN, |_| false);
    let after = n.sent(1).iter().filter(|s| s.3).map(|s| s.1).max().unwrap().saturating_sub(t);
    println!("wide signal gone {after} ms after leaving");
    assert_eq!(talk(&n, 1).unwrap().why, "nobody is at the radio here");
    assert!(after < 8000 && n.p(1).view().tx.unwrap().alone && both(&n, Stage::Over));
    assert!(n.sent(1).iter().any(|s| s.0 > t + 20_000 && s.2 == 7_102_750), "it should go on alone at home");
    // and the station that stayed can't get it wide again
    assert!(n.until(20 * MIN, |n| n.s[0].p.as_ref().unwrap().view().stations.iter().any(|s| s.net == "relay" && !s.attended)));
    assert!(n.p(0).call(call(1), 7_121_000, true).is_err());
    for (s, w) in n.w.sent.iter().zip(&n.w.spread).filter(|(s, _)| s.2 == 1 && s.0 > t + 1000) {
        assert!(w.0 / w.1 < 0.04, "wide after leaving: {s:?}");
    }
}

#[test]
fn alone_it_relays_within_its_hour() {
    let mut n = Net::new(&row(3, 10.0), 5, |i, t| if i == 1 { t.replace("unattended = no", "unattended = yes").replace("away     = 30", "away = 5").replace("hourly   = 10", "hourly = 2") } else { t });
    n.on();
    n.absent = vec![1];
    n.until(6 * MIN, |_| false);
    for k in 0..12 {
        n.p(0).send(call(2), &format!("through the middle {k}")).unwrap();
    }
    assert!(n.until(3 * HOUR, |n| n.has(2, "through the middle 0")), "it doesn't relay alone");
    let mut rested = false;
    for _ in 0..90 {
        n.until(MIN, |_| false);
        rested |= n.p(1).run.resting;
        let now = n.now();
        let used = n.p(1).run.aired(now);
        // a connection already agreed may finish
        assert!(used < 5 * MIN, "{used}");
    }
    assert!(rested, "the limit was never reached, so nothing was tested");
    n.p(1).touch();
    n.absent.clear();
    assert!(n.until(4 * HOUR, |n| (0..12).all(|k| n.has(2, &format!("through the middle {k}")))));
    n.clean();
}

#[test]
fn both_change_the_band() {
    let mut n = Net::new(&row(2, 9.0), 6, |_, t| t);
    n.on();
    n.until(6 * MIN, |_| false);
    n.p(0).send(call(1), "on twenty").unwrap();
    for i in 0..2 {
        n.p(i).change_band("20m").unwrap();
    }
    n.until(2 * MIN, |_| false);
    let t = n.w.now();
    n.until(10 * MIN, |_| false);
    assert!(n.w.sent.iter().all(|s| s.0 < t), "sent before it was switched on again");
    n.on();
    assert!(n.until(60 * MIN, |n| n.state(0, "on twenty") == "arrived" && n.has(1, "on twenty")));
    assert!(n.w.sent.iter().filter(|s| s.0 > t).all(|s| (14_094_500..=14_097_000).contains(&s.3)));
    n.clean();
}

#[test]
fn two_metre_fm() {
    fm("2mfm", 145_510_000, 7);
}
#[test]
fn seventy_centimetre_fm() {
    fm("70cmfm", 441_050_000, 8);
}
fn fm(band: &'static str, direct: u32, seed: u64) {
    let mut n = pair(band, true, seed);
    let long = "a longer message for FM ".repeat(60);
    n.p(0).send(call(1), &long).unwrap();
    n.p(0).post("FM bulletin").unwrap();
    assert!(n.until(60 * MIN, |n| n.state(0, &long) == "arrived" && n.has(1, &long)), "{}", n.state(0, &long));
    assert!(n.until(60 * MIN, |n| n.s[1].p.as_ref().unwrap().desk.bulletins.len() == 1));
    ring(&mut n, direct, false);
    assert!(n.until(5 * MIN, |n| both(n, Stage::Up)), "{:?}", talk(&n, 0).map(|t| t.why));
    n.p(0).browse().unwrap();
    assert!(n.until(4 * MIN, |n| talk(n, 0).unwrap().listing.as_ref().is_some_and(|l| l[0].title == "FM bulletin")));
    n.p(0).hang_up();
    assert!(n.until(3 * MIN, |n| both(n, Stage::Over)));
    let v: Vec<u64> = n.sent(0).iter().map(|s| s.1 - s.0).collect();
    println!("FM transmissions, ms: {:?}", &v[..v.len().min(12)]);
    n.clean();
    let _ = Rec::Bye;
}

/// Nobody at the station with the files: they are listed and fetched all the same. The connection ends early; the second one
/// brings only the rest.
#[test]
fn files_from_an_unattended_station() {
    let mut n = pair("40m", true, 21);
    for i in 0..2 {
        n.p(i).run.node.cfg.boards = false;
    }
    let data: Vec<u8> = (0..4_000u32).map(|i| (i * 7 + i / 256) as u8).collect();
    let shared = n.s[1].dir.join("shared");
    std::fs::create_dir_all(&shared).unwrap();
    std::fs::write(shared.join("plan.bin"), &data).unwrap();
    std::fs::write(shared.join("notes.txt"), "short").unwrap();
    let mut from = vec![];
    for round in 0..2 {
        ring(&mut n, 7_100_250, false);
        assert!(n.until(5 * MIN, |n| both(n, Stage::Up)), "{:?}", talk(&n, 0).map(|t| t.why));
        n.p(0).look_files(false).unwrap();
        assert!(n.until(4 * MIN, |n| talk(n, 0).unwrap().files.is_some()), "no list");
        let v = talk(&n, 0).unwrap().files.clone().unwrap();
        assert_eq!((v.0, v.1.iter().map(|f| f.name.as_str()).collect::<Vec<_>>()), (false, vec!["notes.txt", "plan.bin"]));
        n.p(0).fetch(v.1[1].num).unwrap();
        assert!(n.until(4 * MIN, |n| talk(n, 0).unwrap().coming.is_some()), "it doesn't come");
        from.push(talk(&n, 0).unwrap().coming.as_ref().unwrap().data.len());
        let t = n.w.now();
        if round == 0 {
            assert!(n.until(15 * MIN, |n| talk(n, 0).unwrap().coming.as_ref().unwrap().data.len() >= 1400));
            n.p(0).hang_up();
        } else {
            assert!(n.until(18 * MIN, |n| talk(n, 1).unwrap().out.as_ref().unwrap().done == Some(true)), "{:?}", talk(&n, 0).map(|t| t.why));
            println!("the rest of 4 kB took {} s", (n.w.now() - t) / 1000);
            let p = talk(&n, 0).unwrap().coming.as_ref().unwrap().saved.clone().unwrap().unwrap();
            assert_eq!(std::fs::read(p).unwrap(), data);
            n.p(0).hang_up();
        }
        assert!(n.until(4 * MIN, |n| both(n, Stage::Over) && n.dial(0) == 7_102_750 && n.dial(1) == 7_102_750));
        n.until(MIN, |_| false);
    }
    assert!(from[0] == 0 && from[1] >= 1400, "{from:?}");
    assert!(n.p(1).view().tx.unwrap().alone);
    n.clean();
}

/// Too large for 500 Hz, though it is on the list there; at 2300 Hz it comes.
#[test]
fn large_files_only_over_a_wide_connection() {
    let mut n = pair("40m", false, 22);
    for i in 0..2 {
        n.p(i).run.node.cfg.boards = false;
    }
    let data: Vec<u8> = (0..12_000u32).map(|i| (i * 7 + i / 256) as u8).collect();
    let shared = n.s[1].dir.join("shared");
    std::fs::create_dir_all(&shared).unwrap();
    std::fs::write(shared.join("large.bin"), &data).unwrap();
    for wide in [false, true] {
        ring(&mut n, if wide { 7_121_000 } else { 7_100_250 }, wide);
        if wide {
            assert!(n.until(5 * MIN, |n| stage(n, 1) == Some(Stage::Asked)));
            n.p(1).answer(true);
        }
        assert!(n.until(5 * MIN, |n| both(n, Stage::Up)), "{:?}", talk(&n, 0).map(|t| t.why));
        n.p(0).look_files(false).unwrap();
        assert!(n.until(4 * MIN, |n| talk(n, 0).unwrap().files.is_some()), "no list");
        let num = talk(&n, 0).unwrap().files.as_ref().unwrap().1[0].num;
        let r = n.p(0).fetch(num);
        assert_eq!(r.is_ok(), wide, "{r:?}");
        if wide {
            let t = n.w.now();
            assert!(n.until(30 * MIN, |n| talk(n, 1).unwrap().out.as_ref().is_some_and(|o| o.done == Some(true))), "{:?}", talk(&n, 0).map(|t| t.why));
            println!("12 kB at 2300 Hz took {} s", (n.w.now() - t) / 1000);
            let p = talk(&n, 0).unwrap().coming.as_ref().unwrap().saved.clone().unwrap().unwrap();
            assert_eq!(std::fs::read(p).unwrap(), data);
        }
        n.p(0).hang_up();
        assert!(n.until(4 * MIN, |n| both(n, Stage::Over)));
        n.until(MIN, |_| false);
    }
    n.clean();
}
