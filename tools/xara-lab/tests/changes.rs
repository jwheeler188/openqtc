//! Changing to another channel when packets that arrange it get lost.
use openqtc_core::{node::*, wire::Key};
use xara_lab::*;

/// Two stations that know each other; from now on `lose` decides: station, "Invite" or "Accept", how many of those it sent before.
fn pair(snr: f64, seed: u64, lose: impl Fn(usize, &str, usize) -> bool + 'static) -> Lab {
    let mut w = Lab::new(&row(2, snr), false, seed, |c| c.boards = false);
    w.run(11 * MIN);
    let mut n = [[0usize; 2]; 2];
    w.lose = Some(Box::new(move |i, l| {
        let Some(k) = ["Invite {", "Accept {"].iter().position(|x| l.contains(x)) else { return false };
        n[i][k] += 1;
        lose(i, ["Invite", "Accept"][k], n[i][k] - 1)
    }));
    w
}
fn arrives(w: &mut Lab, k: Key, within: u64) -> u64 {
    let t = w.now();
    assert!(w.until(within, |w| w.confirmed.contains(&k)), "not there in time");
    let took = w.now() - t;
    assert!(w.until(2 * MIN, |w| w.st.iter().all(|s| s.node.at_home())), "not home again");
    assert!(w.faults.is_empty(), "{:?}", w.faults);
    assert_eq!(w.doubles, 0);
    took
}

#[test]
fn one_answer_lost() {
    for s in 1..=3 {
        let mut w = pair(4.0, s, |_, f, n| f == "Accept" && n == 0);
        let k = w.send(0, 1, vec![b'x'; 700]);
        let t = arrives(&mut w, k, 3 * MIN);
        println!("one answer lost: {} s", t / 1000);
        assert_eq!(w.links(), 1);
    }
}

#[test]
fn two_answers_lost() {
    let mut w = pair(4.0, 1, |_, f, n| f == "Accept" && n < 2);
    let k = w.send(0, 1, vec![b'x'; 700]);
    println!("two answers lost: {} s", arrives(&mut w, k, 4 * MIN) / 1000);
    assert_eq!(w.links(), 1);
}

#[test]
fn the_question_and_an_answer_lost() {
    let mut w = pair(4.0, 1, |_, _, n| n == 0);
    let k = w.send(0, 1, vec![b'x'; 700]);
    println!("one of each lost: {} s", arrives(&mut w, k, 4 * MIN) / 1000);
    assert_eq!(w.links(), 1);
}

#[test]
fn every_answer_to_the_first_question_lost() {
    let mut w = pair(4.0, 1, |_, f, n| f == "Accept" && n < 3);
    let k = w.send(0, 1, vec![b'x'; 700]);
    println!("three answers lost: {} s", arrives(&mut w, k, 5 * MIN) / 1000);
    assert_eq!(w.links(), 1);
}

#[test]
fn both_ask_each_other() {
    // neither hears the other's first question
    let mut w = pair(4.0, 1, |_, f, n| f == "Invite" && n == 0);
    let a = w.send(0, 1, vec![b'a'; 700]);
    let b = w.send(1, 0, vec![b'b'; 700]);
    println!("both ask: {} s", arrives(&mut w, a, 6 * MIN) / 1000);
    arrives(&mut w, b, 10 * MIN);
}

#[test]
fn no_change_ever_works_out() {
    // too long for one piece at this strength, short enough for parts
    let mut w = pair(-7.0, 1, |_, f, _| f == "Accept");
    let k = w.send(0, 1, vec![b'x'; 100]);
    assert!(w.until(MIN, |w| w.st[1].channel().is_some()), "no change was tried");
    println!("on the home frequency after all: {} s", arrives(&mut w, k, 15 * MIN) / 1000);
    assert_eq!(w.links(), 0);
}

#[test]
fn a_partner_that_is_gone_is_not_called_for_ever() {
    let mut w = pair(4.0, 1, |_, _, _| false);
    w.send(0, 1, vec![b'x'; 700]);
    assert!(w.until(MIN, |w| w.st[1].channel().is_some()));
    w.cut(1);
    let (k, t) = (w.sent.len(), w.now());
    assert!(w.until(2 * MIN, |w| w.now() > t + 30 * SEC && w.st.iter().all(|s| s.node.at_home())));
    w.run(4 * MIN);
    let on: u64 = w.sent[k..].iter().filter(|s| s.3 == -1).map(|s| s.1 - s.0).sum();
    println!("on the air in vain: {} s", on / 1000);
    assert!(on < 100 * SEC, "{on}");
}
