// SPDX-License-Identifier: AGPL-3.0-or-later
//! What a full organ costs: a mixture's ranks as one pipe, a coupled pipe once, and the least heard pipes given up first.
mod common;
use std::path::Path;
use std::sync::Arc;

use classical_organ_core::document::{Organ, Source, BUILT_IN};
use classical_organ_core::Engine;
use common::*;

fn chapel(name: &str) -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../Models/chapel");
    std::fs::read_to_string(path.join(format!("{name}.oorgan-model/model.json"))).unwrap()
}
fn engine(organ: Organ) -> Engine {
    Engine::new(Arc::new(organ), vec![], RATE).unwrap()
}
/// The same organ with the ranks of its compound stops as stops of their own, drawn together by the stop's id: every rank
/// is a pipe, as none is played only in a compound.
fn apart(text: &str) -> Organ {
    let mut organ = Organ::read(text).unwrap();
    let mut slot = organ.stops.iter().map(|s| s.slot).max().unwrap();
    let mut more = vec![];
    for stop in organ.stops.iter().filter(|s| s.ranks.len() > 1) {
        for part in &stop.ranks {
            slot += 1;
            let mut one = stop.clone();
            (one.slot, one.ranks) = (slot, vec![*part]);
            more.push(one);
        }
    }
    organ.stops.extend(more);
    organ
}
/// Whether any pipe is asked for on a stop's ranks.
fn sounds(e: &Engine, stop: &str) -> bool {
    let organ = e.organ();
    let stop = organ.stops.iter().find(|s| s.id == stop).unwrap_or_else(|| panic!("no {stop}"));
    stop.ranks.iter().any(|r| e.sounding(r.0.into()) != 0)
}

#[test]
fn a_compound_stop_is_one_pipe_a_key_and_as_loud_as_its_ranks() {
    let names = ["Rodgers 790C", "Rodgers 788L", "Rodgers Imagine 235", "Allen AP-22", "Allen LD-34"];
    let names = names.into_iter().chain(["Johannus Studio 170", "Johannus Opus 250"]);
    let mut compounds = 0;
    for text in names.map(chapel).chain([BUILT_IN.to_owned()]) {
        let (mut one, mut many) = (engine(Organ::read(&text).unwrap()), engine(apart(&text)));
        let organ = one.organ().clone();
        for stop in organ.stops.iter().filter(|s| s.ranks.len() > 1) {
            let detuned = stop
                .ranks
                .iter()
                .any(|r| matches!(&organ.ranks[usize::from(r.0)].source, Source::Modeled(v) if v.detune != 0.0));
            for key in [36, 50, 60] {
                let play = |e: &mut Engine| {
                    e.silence();
                    draw(e, &[&stop.id]);
                    press(e, stop.division.into(), &[key]);
                    render(e, 24000);
                    let (l, r) = render(e, 144_000);
                    (e.active(), db(rms(&l)), db(rms(&r)))
                };
                let (pipes, l, r) = play(&mut one);
                let (ranks, l2, r2) = play(&mut many);
                let at = format!("{} {} key {key}: {pipes} for {ranks}, {l} {r} dB for {l2} {r2}", organ.name, stop.id);
                // a celeste's ranks are there to beat, and stay two pipes
                assert_eq!(pipes, if detuned { ranks } else { 1 }, "{at}");
                assert!(ranks > 1, "{at}");
                // the ranks beat a little against each other, slowly, which one cycle has the mean of
                assert!((l - l2).abs() < 1.5 && (r - r2).abs() < 1.5, "{at}");
                compounds += usize::from(!detuned);
            }
        }
    }
    assert_eq!(compounds, 3 * 25);
}

/// Without what makes each pipe a little different, so that ranks apart do not beat: every harmonic of the mixture, breaks
/// included, is where the ranks have it and as loud.
#[test]
fn a_mixtures_harmonics_are_its_ranks() {
    let still = |mut organ: Organ| {
        for rank in &mut organ.ranks {
            if let Source::Modeled(v) = &mut rank.source {
                (v.variation, v.drift, v.breath, v.chiff) = (0.0, 0.0, None, None);
            }
        }
        let mut e = engine(organ);
        e.controls.flexibility = 0.0;
        e
    };
    let text = chapel("Rodgers 790C");
    let (mut one, mut many) = (still(Organ::read(&text).unwrap()), still(apart(&text)));
    for (key, base, numbers) in [
        // 1 1/3', 1', 2/3', 1/2' and, an octave of keys up, 2', 1 1/3', 1', 2/3': harmonics of the 8' key
        (40u8, 2.0, [3usize, 4, 6, 8]),
        (52, 2.0, [2, 3, 4, 6]),
        (76, 1.0, [2, 3, 4, 6]),
    ] {
        let play = |e: &mut Engine| {
            e.silence();
            draw(e, &["great-fourniture-iv"]);
            press(e, GREAT, &[key]);
            render(e, 24000);
            render(e, 48000).0
        };
        let (a, b) = (play(&mut one), play(&mut many));
        let hz = 440.0 * ((f64::from(key) - 69.0) / 12.0).exp2() * base;
        let sums = |n: usize| numbers.iter().filter(|m| n.is_multiple_of(**m)).count();
        for n in (1..=24).filter(|&n| hz * (n as f64) < 20000.0) {
            let (x, y) = (db(level(&a, hz * n as f64, RATE)), db(level(&b, hz * n as f64, RATE)));
            match sums(n) {
                0 => assert!(x < -90.0, "key {key} {n}: {x} dB from nothing"),
                _ if y < -90.0 => assert!(x < -90.0, "key {key} {n}: {x} dB for next to nothing"),
                // two pipes' harmonics on one frequency add by their phases when apart, by their powers here
                1 => assert!((x - y).abs() < 0.1, "key {key} {n}: {x} for {y} dB"),
                _ => {}
            }
        }
    }
}

#[test]
fn a_mixture_speaks_and_ends_as_its_ranks_do() {
    let text = chapel("Rodgers 790C");
    let (mut one, mut many) = (engine(Organ::read(&text).unwrap()), engine(apart(&text)));
    let envelope = |e: &mut Engine| {
        e.silence();
        draw(e, &["great-fourniture-iv"]);
        press(e, GREAT, &[48]);
        let mut x = render(e, 9600).0;
        e.held = [0; 16];
        x.extend(render(e, 9600).0);
        x.chunks(480).map(|c| db(rms(c))).collect::<Vec<_>>()
    };
    let (a, b) = (envelope(&mut one), envelope(&mut many));
    for (i, (x, y)) in a.iter().zip(&b).enumerate().filter(|(_, (_, y))| **y > -75.0) {
        assert!((x - y).abs() < 4.0, "{} ms: {x} for {y} dB", i * 10);
    }
}

#[test]
fn ranks_another_stop_plays_too_stay_pipes_of_their_own() {
    // a Twelfth drawn from the mixture's rank: with both drawn, the pipe they share sounds once
    let organ = |shared: bool| {
        let mut organ = Organ::built_in();
        let mixture = organ.stops.iter().find(|s| s.id == "gt-mixture-3").unwrap().ranks.clone();
        let other = organ.stops.iter_mut().find(|s| s.id == "gt-gamba-8").unwrap();
        if shared {
            other.ranks = vec![mixture[0]];
        }
        organ
    };
    let pipes = |shared| {
        let mut e = engine(organ(shared));
        draw(&mut e, &["gt-mixture-3", "gt-gamba-8"]);
        press(&mut e, GREAT, &[60]);
        render(&mut e, 480);
        e.active()
    };
    assert_eq!((pipes(false), pipes(true)), (2, 3));
}

/// A rank two keys, couplers or divisions ask for is one pipe, till the last lets go; and every way of letting go ends it.
#[test]
fn a_coupled_pipe_sounds_once_until_its_last_key_lets_go() {
    // the mixture as well: a compound is a pipe like any other
    let mut e = engine(Organ::read(&chapel("Rodgers 790C")).unwrap());
    let couplers = ["great-swell-to-great-8", "pedal-swell-to-pedal-8", "pedal-great-to-pedal-8"];
    draw(&mut e, &[&["swell-bourdon-8", "swell-plein-jeu-iv"][..], &couplers].concat());
    e.controls.melody_coupler = true;
    for channel in [SWELL, GREAT, PEDAL] {
        press(&mut e, channel, &[60]);
        render(&mut e, 4800);
        assert_eq!(e.active(), 2, "one pipe a stop");
    }
    let held = rms(&render(&mut e, 48000).0);
    for channel in [GREAT, SWELL] {
        lift(&mut e, channel, &[60]);
        let still = rms(&render(&mut e, 48000).0);
        assert_eq!(e.active(), 2);
        assert!(db(still / held).abs() < 0.5, "it sounds on: {held} then {still}");
        assert!(e.pipes().all(|p| p.1 == 1.0), "and never began to die away");
    }
    lift(&mut e, PEDAL, &[60]);
    render(&mut e, 48000);
    assert_eq!(e.active(), 0);
    // a coupler taken off, the keys still down, leaves the pipe to the key that holds it
    press(&mut e, SWELL, &[60]);
    press(&mut e, GREAT, &[60]);
    render(&mut e, 4800);
    draw(&mut e, &["swell-bourdon-8", "swell-plein-jeu-iv"]);
    e.controls.melody_coupler = false;
    render(&mut e, 48000);
    assert_eq!((e.active(), e.pipes().all(|p| p.1 == 1.0)), (2, true));
    // every key up at once (All Notes Off), and a pipe pressed again while it dies away speaks again and ends
    e.held = [0; 16];
    render(&mut e, 480);
    press(&mut e, GREAT, &[60]);
    press(&mut e, SWELL, &[60]);
    render(&mut e, 48000);
    assert_eq!(e.active(), 2, "what died away is gone, and one pipe a stop holds");
    e.held = [0; 16];
    render(&mut e, 48000);
    assert_eq!(e.active(), 0);
}

#[test]
fn a_shared_pipe_counts_once_for_the_limit_and_is_not_given_up_with_one_of_its_keys() {
    let mut e = built_in();
    draw(&mut e, &["sw-stopped-flute-8", "sw-oboe-8", "sw-gt-8"]);
    e.set_limit(4);
    press(&mut e, GREAT, &[60, 64]);
    press(&mut e, SWELL, &[60, 64]);
    render(&mut e, 4800);
    assert_eq!(e.active(), 4, "both stops of both keys fit");
    e.set_limit(3);
    render(&mut e, 4800);
    assert_eq!(e.active(), 3);
    lift(&mut e, GREAT, &[60, 64]);
    render(&mut e, 4800);
    assert_eq!(e.active(), 3, "the Swell's keys hold them still");
    e.held = [0; 16];
    render(&mut e, 48000);
    assert_eq!(e.active(), 0);
}

/// The stops of `e`'s registration that have given up every pipe, as the limit falls from what they ask for to one a note.
fn given_up(e: &mut Engine, least: usize) -> Vec<String> {
    let organ = e.organ().clone();
    e.set_limit(0);
    let registration = e.follow();
    let drawn: Vec<_> = organ.stops.iter().filter(|s| registration.stops.has(s.slot.into())).collect();
    let mut gone: Vec<String> = vec![];
    for limit in (least..=e.active()).rev() {
        e.set_limit(limit);
        e.follow();
        assert!(e.pipes().count() <= limit);
        for stop in &drawn {
            if !sounds(e, &stop.id) && !gone.contains(&stop.id) {
                gone.push(stop.id.clone());
            }
        }
    }
    gone
}

#[test]
fn soft_stops_go_before_principals_reeds_mixtures_and_the_pedals_16() {
    let chord = [48, 52, 55, 60, 64, 67, 72, 76];
    let before = |gone: &[String], soft: &[&str], loud: &[&str]| {
        let at = |id: &&str| gone.iter().position(|g| g == id).unwrap_or(usize::MAX);
        let (last, first) = (soft.iter().map(at).max(), loud.iter().map(at).min());
        assert!(last < first, "{soft:?} before {loud:?}: {gone:?}");
    };
    let mut e = built_in();
    e.controls.tutti = true;
    press(&mut e, GREAT, &chord);
    press(&mut e, PEDAL, &[36]);
    let gone = given_up(&mut e, 9);
    before(
        &gone,
        &["gt-flute-8", "gt-gamba-8", "sw-stopped-flute-8", "sw-viola-8", "sw-flute-4", "sw-piccolo-2"],
        &["gt-principal-8", "gt-octave-4", "gt-mixture-3", "gt-trumpet-8", "pd-principal-16"],
    );
    // the Fifteenth, nearly a pure tone under the reeds' fourth harmonic, is about as well hidden as the Swell's 8'
    before(&gone, &["gt-flute-8", "gt-gamba-8", "sw-flute-4", "sw-piccolo-2"], &["gt-fifteenth-2"]);
    // with every stop out, the celestes and the borrowed soft 16' too
    let mut e = engine(Organ::read(&chapel("Rodgers 790C")).unwrap());
    let organ = e.organ().clone();
    let couplers = organ.couplers.iter().filter(|c| c.to.is_some()).map(|c| c.id.as_str());
    let all: Vec<_> = organ.stops.iter().map(|s| s.id.as_str()).chain(couplers).collect();
    draw(&mut e, &all);
    press(&mut e, GREAT, &chord);
    press(&mut e, PEDAL, &[36]);
    let gone = given_up(&mut e, 9);
    before(
        &gone,
        &[
            "great-flute-celeste-ii-8",
            "great-erzahler-celeste-ii-8",
            "swell-viole-celeste-ii-8",
            "great-gemshorn-8",
            "swell-viole-8",
            "swell-bourdon-8",
            "great-rohrflote-8",
            "great-harmonic-flute-8",
        ],
        &[
            "great-diapason-8",
            "great-octave-4",
            "great-fifteenth-2",
            "great-trompete-8",
            "swell-trompette-8",
            "swell-plein-jeu-iv",
            "pedal-principal-16",
            "pedal-posaune-16",
        ],
    );
}

#[test]
fn every_note_of_every_division_keeps_a_pipe() {
    let mut e = built_in();
    // the Pedal has soft stops alone, and its key is held on the Great too
    let stops = ["gt-principal-8", "gt-octave-4", "gt-trumpet-8", "gt-mixture-3", "sw-viola-8", "pd-bourdon-16"];
    draw(&mut e, &stops);
    let rank = |e: &Engine, id: &str| e.organ().ranks.iter().position(|r| r.id == id).unwrap();
    press(&mut e, GREAT, &[36, 48, 52, 55, 60]);
    press(&mut e, SWELL, &[60, 64]);
    press(&mut e, PEDAL, &[36]);
    e.set_limit(8);
    render(&mut e, 4800);
    let (viola, bourdon) = (rank(&e, "sw-viola-8"), rank(&e, "pd-bourdon-16"));
    assert_eq!((e.sounding(viola), e.sounding(bourdon)), (1 << 60 | 1 << 64, 1 << 36));
    assert_eq!(e.active(), 8);
    // a new key at the limit sounds, and so does one that only an octave coupler plays
    press(&mut e, GREAT, &[67]);
    e.set_limit(9);
    render(&mut e, 4800);
    assert_eq!(e.pipes().filter(|p| p.0 == 67).count(), 1);
    e.held = [0; 16];
    draw(&mut e, &["gt-principal-8", "gt-trumpet-8", "sw-viola-8", "sw-sw-4", "sw-unison-off"]);
    press(&mut e, GREAT, &[48, 52]);
    press(&mut e, SWELL, &[60]);
    e.set_limit(3);
    render(&mut e, 4800);
    assert_eq!(e.sounding(viola), 1 << 72);
}

#[test]
fn what_dies_away_goes_before_what_is_held_the_softest_first() {
    let mut e = built_in();
    draw(&mut e, &["gt-principal-8", "sw-viola-8"]);
    press(&mut e, GREAT, &[48, 60]);
    press(&mut e, SWELL, &[50, 60]);
    render(&mut e, 48000);
    lift(&mut e, GREAT, &[48]);
    lift(&mut e, SWELL, &[50]);
    let keys = |e: &mut Engine, limit| {
        e.set_limit(limit);
        e.follow();
        let mut keys: Vec<_> = e.pipes().map(|p| p.0).collect();
        keys.sort_unstable();
        keys
    };
    assert_eq!(keys(&mut e, 4), [48, 50, 60, 60]);
    // both die away from full, and the Principal's is the louder
    assert_eq!(keys(&mut e, 3), [48, 60, 60]);
    assert_eq!(keys(&mut e, 2), [60, 60]);
}
