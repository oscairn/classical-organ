// SPDX-License-Identifier: AGPL-3.0-or-later
//! A General pressed while a chord sounds, just after it or from silence: every pipe it asks for speaks on the first note,
//! and the host's voice limit costs the inner keys their pipes before the bass and the melody.
mod common;
use std::path::Path;
use std::sync::Arc;

use classical_organ_core::{Engine, Organ};
use common::*;

const BEFORE: [u8; 4] = [48, 55, 60, 64];
const CHORD: [u8; 5] = [43, 55, 59, 62, 67];

fn rodgers() -> Engine {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../Models/chapel/Rodgers 790C.oorgan-model/model.json");
    let organ = Organ::read(&std::fs::read_to_string(path).unwrap()).unwrap();
    let mut e = Engine::new(Arc::new(organ), vec![], RATE).unwrap();
    e.controls.bass_coupler = true;
    e
}
fn general(e: &mut Engine, number: usize) {
    e.controls.drawn = e.organ().generals[number - 1];
}
fn asked(e: &Engine) -> Vec<u128> {
    (0..e.organ().ranks.len()).map(|r| e.sounding(r)).collect()
}
fn rank(e: &Engine, id: &str) -> usize {
    e.organ().ranks.iter().position(|r| r.id == id).unwrap()
}
/// The pipes that are not dying away: they get no softer over the next block.
fn speaking(e: &mut Engine) -> usize {
    render(e, 480);
    let before: Vec<_> = e.pipes().collect();
    render(e, 16);
    assert_eq!(before.len(), e.pipes().count(), "no pipe ended between the two");
    before.iter().zip(e.pipes()).filter(|(a, b)| b.1 >= a.1).count()
}

#[test]
fn every_pipe_of_a_general_speaks_on_the_first_note() {
    for to in [2, 4, 8, 10] {
        let mut fresh = rodgers();
        general(&mut fresh, to);
        press(&mut fresh, GREAT, &CHORD);
        let pipes = speaking(&mut fresh);
        assert_eq!(pipes, fresh.active());
        for from in [1, 4, 10] {
            // under the chord, 0 and 50 ms after it, and once it has died away
            for gap in [None, Some(0), Some(2400), Some(192_000)] {
                let at = format!("General {from} to {to}, gap {gap:?}");
                let mut e = rodgers();
                general(&mut e, from);
                press(&mut e, GREAT, if gap.is_none() { &CHORD } else { &BEFORE });
                render(&mut e, 24000);
                if let Some(gap) = gap {
                    lift(&mut e, GREAT, &BEFORE);
                    render(&mut e, gap);
                    assert!(gap < 192_000 || e.active() == 0, "{at}: silence");
                }
                general(&mut e, to);
                press(&mut e, GREAT, &CHORD);
                e.follow();
                assert_eq!(asked(&e), asked(&fresh), "{at}");
                assert_eq!(speaking(&mut e), pipes, "{at}");
            }
        }
    }
    let mut e = rodgers();
    general(&mut e, 10);
    press(&mut e, GREAT, &CHORD);
    e.follow();
    for id in ["pedal-violone-32", "pedal-principal-16", "pedal-subbass-16", "pedal-posaune-16"] {
        assert_eq!(e.sounding(rank(&e, id)), 1 << 43, "{id}");
    }
}

#[test]
fn a_limit_that_rises_gives_a_held_chord_its_pipes_back() {
    let mut e = rodgers();
    general(&mut e, 10);
    press(&mut e, GREAT, &CHORD);
    e.follow();
    let (all, pipes) = (asked(&e), e.active());
    // what a host gives after a few last pipes have died away, and then as it learns what a pipe costs
    e.silence();
    e.set_limit(8);
    press(&mut e, GREAT, &CHORD);
    render(&mut e, 128);
    assert_eq!(e.pipes().count(), 8);
    for limit in [9, 11, 8, 10] {
        let before = asked(&e);
        e.set_limit(limit);
        render(&mut e, 128);
        assert_eq!(asked(&e), before, "{limit}: a host's small changes move nothing");
    }
    e.set_limit(12);
    render(&mut e, 128);
    assert_eq!(e.pipes().count(), 12);
    e.set_limit(pipes + pipes.div_ceil(8));
    render(&mut e, 128);
    assert_eq!((asked(&e), e.pipes().count()), (all.clone(), pipes));
    // a limit just short of the chord, then none at all
    e.set_limit(pipes - 1);
    render(&mut e, 128);
    assert_eq!(e.pipes().count(), pipes - 1);
    e.set_limit(0);
    render(&mut e, 128);
    assert_eq!(asked(&e), all);
    // nothing comes back once the keys are up
    e.set_limit(8);
    e.held = [0; 16];
    render(&mut e, 128);
    e.set_limit(0);
    render(&mut e, 192_000);
    assert_eq!(e.active(), 0);
}

#[test]
fn a_limit_takes_the_inner_keys_before_the_bass_and_the_melody() {
    let mut e = rodgers();
    e.controls.bass_coupler = false;
    draw(&mut e, &["great-diapason-8"]);
    let diapason = rank(&e, "great-diapason-8");
    press(&mut e, GREAT, &CHORD);
    let kept = [(5, &CHORD[..]), (4, &[43, 59, 62, 67]), (3, &[43, 62, 67]), (2, &[43, 67]), (1, &[43])];
    for (limit, keys) in kept {
        e.set_limit(limit);
        e.follow();
        assert_eq!(e.sounding(diapason), keys.iter().fold(0, |all, k| all | 1 << k), "{limit} pipes");
    }
}

#[test]
fn under_a_limit_the_old_generals_ranks_have_no_preference_and_the_pedal_keeps_its_pipe() {
    for (from, to) in [(4, 10), (8, 10), (9, 10), (10, 8)] {
        for limit in [6, 12, 20, 40, 60] {
            let play = |from: Option<usize>| {
                let mut e = rodgers();
                e.set_limit(limit);
                if let Some(from) = from {
                    general(&mut e, from);
                    press(&mut e, GREAT, &CHORD);
                    render(&mut e, 24000);
                }
                general(&mut e, to);
                press(&mut e, GREAT, &CHORD);
                e.follow();
                e
            };
            let (e, fresh) = (play(Some(from)), play(None));
            assert_eq!(asked(&e), asked(&fresh), "General {from} to {to}, {limit} pipes");
            let organ = e.organ();
            let pedal = organ.ranks.iter().zip(asked(&e)).filter(|(r, _)| r.id.starts_with("pedal-"));
            let keys = pedal.fold(0, |all, (_, keys)| all | keys);
            assert_eq!(keys, 1 << 43, "General {from} to {to}, {limit} pipes: the coupled bass");
        }
    }
}
