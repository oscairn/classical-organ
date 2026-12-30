// SPDX-License-Identifier: AGPL-3.0-or-later
//! Registration and couplers, the modeled pipes, wind, tremulants, enclosures and the crescendo.
mod common;
use std::sync::Arc;

use classical_organ_core::document::{Source, BUILT_IN, BUILT_IN_ID};
use classical_organ_core::{pipe, Controls, Engine, Organ, Registration, StopSet, STOPS};
use common::*;

fn rank(e: &Engine, id: &str) -> usize {
    e.organ().ranks.iter().position(|r| r.id == id).unwrap()
}
fn keys(keys: &[u8]) -> u128 {
    keys.iter().map(|k| 1 << k).sum()
}
/// The pipes asked for once the keys and stops have been followed.
fn sounding(e: &mut Engine, id: &str) -> u128 {
    render(e, 1);
    e.sounding(rank(e, id))
}

/// An organ of 512 stops, each with a rank of one harmonic of its own, in turn on the first `spread` of 8 divisions but
/// for the last 7, one on each of the last 7 divisions.
fn big_organ(spread: usize) -> Organ {
    let pipe = r#"{"kind":"flue","harmonics":[[0,[0]]],"speaking":{"ms":[[0,10]],"tilt":0},"release":[[0,20]]}"#;
    let ranks = (0..STOPS).map(|i| {
        format!(r#"{{"id":"r{i}","source":"modeled","footage":8,"low":60,"high":64,"chest":"c","pipe":{pipe}}}"#)
    });
    let stops = (0..STOPS).map(|i| {
        format!(
            r#"{{"slot":{i},"id":"s{i}","name":"Stop {i}","division":"d{}","ranks":[{{"rank":"r{i}"}}]}}"#,
            if i < 505 { i % spread } else { i % 8 }
        )
    });
    let divisions = (0..8).map(|i| format!(r#"{{"id":"d{i}","name":"Division {i}","channel":{}}}"#, i + 1));
    let join = |x: Vec<String>| x.join(",");
    let text = format!(
        r#"{{"format":"org.oscairn.classical-organ.model","version":1,"info":{{"id":"big","name":"Big"}},
        "chests":[{{"id":"c","capacity":300,"supply":2000}}],"divisions":[{}],"ranks":[{}],"stops":[{}]}}"#,
        join(divisions.collect()),
        join(ranks.collect()),
        join(stops.collect())
    );
    Organ::read(&text).unwrap()
}

#[test]
fn each_divisions_stops_have_a_block_of_slots_and_go_on_in_the_free_ones() {
    let slots = |o: &Organ, division| -> Vec<u16> {
        o.stops.iter().filter(|s| s.division == division).map(|s| s.slot).collect()
    };
    let built_in = Organ::built_in();
    assert_eq!(
        [0, 1, 2].map(|d| slots(&built_in, d)),
        [(0..8).collect(), (32..40).collect(), (64..70).collect::<Vec<_>>()]
    );
    // 64 in each of 8 divisions: the block of each, then one of the 8 no division has
    let big = big_organ(8);
    for d in 0..8u8 {
        let own = u16::from(d) * 32;
        let (first, more) = (slots(&big, d)[..32].to_vec(), slots(&big, d)[32..].to_vec());
        assert_eq!((first, more), ((own..own + 32).collect(), (own + 256..own + 288).collect()));
    }
    // 505 in one division and one in each of the others: its last have the slots the others leave
    let mut all: Vec<u16> = big_organ(1).stops.iter().map(|s| s.slot).collect();
    assert_eq!(big_organ(1).stops[..32].iter().map(|s| s.slot).collect::<Vec<_>>(), (0..32).collect::<Vec<_>>());
    all.sort_unstable();
    assert_eq!(all, (0..512).collect::<Vec<_>>());
}

#[test]
fn a_stop_set_holds_every_slot() {
    let mut set = StopSet::default();
    assert!(set.is_empty());
    for slot in 0..STOPS {
        set.set(slot, true);
        assert!(set.has(slot) && !set.has(slot + 1));
        assert_eq!(set.len(), slot + 1);
    }
    set.set(STOPS, true); // past the last: ignored
    assert_eq!((set.len(), set.has(STOPS)), (STOPS, false));
    set.set(511, false);
    assert_eq!((set.len(), set.has(511), set.has(510)), (STOPS - 1, false, true));
}

#[test]
fn each_of_512_stops_draws_its_own_rank_on_its_own_division() {
    let mut e = Engine::new(Arc::new(big_organ(8)), vec![], RATE).unwrap();
    for channel in 0..8 {
        press(&mut e, channel, &[60]);
    }
    for i in [0, 1, 63, 64, 127, 255, 256, 448, 511] {
        e.controls.drawn = Registration::default();
        let slot = usize::from(e.organ().stops[i].slot);
        e.controls.drawn.stops.set(slot, true);
        render(&mut e, 1);
        for r in 0..STOPS {
            assert_eq!(e.sounding(r), if r == i { keys(&[60]) } else { 0 }, "slot {slot} rank {r}");
        }
    }
    // the stop's division alone plays it
    lift(&mut e, 511 % 8, &[60]);
    render(&mut e, 1);
    assert_eq!(e.sounding(511), 0);
    // everything at once: more pipes than voices (5 keys * 512 stops = 2560 > 2048), and still nothing sticks
    (0..STOPS).for_each(|s| e.controls.drawn.stops.set(s, true));
    for channel in 0..8 {
        press(&mut e, channel, &[60, 61, 62, 63, 64]);
    }
    render(&mut e, 4800);
    assert_eq!(e.active(), classical_organ_core::engine::VOICES);
    e.held = [0; 16];
    render(&mut e, 48000);
    assert_eq!(e.active(), 0);
}

#[test]
fn couplers_route_the_keys_held_and_only_those() {
    let mut e = built_in();
    draw(&mut e, &["gt-principal-8", "sw-viola-8", "sw-gt-8"]);
    press(&mut e, GREAT, &[60, 64]);
    assert_eq!(sounding(&mut e, "gt-principal-8"), keys(&[60, 64]));
    assert_eq!(sounding(&mut e, "sw-viola-8"), keys(&[60, 64]));
    // the other way there is no coupler
    e.held = [0; 16];
    press(&mut e, SWELL, &[67]);
    assert_eq!(sounding(&mut e, "gt-principal-8"), 0);
    assert_eq!(sounding(&mut e, "sw-viola-8"), keys(&[67]));
    // octaves, joined with the unison, and gone past the rank's end
    draw(&mut e, &["sw-viola-8", "sw-sw-4", "sw-sw-16"]);
    assert_eq!(sounding(&mut e, "sw-viola-8"), keys(&[55, 67, 79]));
    e.held[SWELL] = keys(&[90]);
    assert_eq!(sounding(&mut e, "sw-viola-8"), keys(&[78, 90]));
    // unison off silences the keys' own pipes and leaves the couplers
    draw(&mut e, &["sw-viola-8", "sw-sw-4", "sw-unison-off"]);
    e.held[SWELL] = keys(&[60]);
    assert_eq!(sounding(&mut e, "sw-viola-8"), keys(&[72]));
    // a coupler does not carry what another coupler brought: Pedal to Great to Swell stays on the Great
    draw(&mut e, &["gt-principal-8", "sw-viola-8", "gt-pd-8", "sw-gt-8"]);
    e.held = [0; 16];
    press(&mut e, PEDAL, &[40]);
    assert_eq!(sounding(&mut e, "gt-principal-8"), keys(&[40]));
    assert_eq!(sounding(&mut e, "sw-viola-8"), 0);
    // a channel no division has plays the first one
    e.held = [0; 16];
    press(&mut e, 9, &[50]);
    assert_eq!(sounding(&mut e, "gt-principal-8"), keys(&[50]));
}

/// The bass (or melody) coupler plays one key of the Great, the outermost, on `rank` of the other division. The keys go
/// from the outermost in.
fn follows_the_outermost_key(rank: &str, set: fn(&mut Engine, bool), [outer, middle, inner]: [u8; 3]) {
    let mut e = built_in();
    draw(&mut e, &["gt-principal-8", rank]);
    let great = |e: &mut Engine| sounding(e, "gt-principal-8");
    press(&mut e, GREAT, &[middle, inner]);
    assert_eq!(sounding(&mut e, rank), 0, "off");
    // drawn under held keys, then a key further out, and back in one by one
    set(&mut e, true);
    assert_eq!((sounding(&mut e, rank), great(&mut e)), (keys(&[middle]), keys(&[middle, inner])));
    render(&mut e, 48000);
    assert_eq!(e.active(), 3);
    press(&mut e, GREAT, &[outer]);
    assert_eq!(sounding(&mut e, rank), keys(&[outer]));
    render(&mut e, 48000);
    assert_eq!(e.active(), 4, "the pipe it left has died away");
    lift(&mut e, GREAT, &[inner]);
    assert_eq!(sounding(&mut e, rank), keys(&[outer]), "another key let go moves nothing");
    lift(&mut e, GREAT, &[outer]);
    assert_eq!(sounding(&mut e, rank), keys(&[middle]));
    press(&mut e, GREAT, &[outer]);
    assert_eq!(sounding(&mut e, rank), keys(&[outer]), "pressed again");
    // off under held keys: its pipe alone ends
    set(&mut e, false);
    assert_eq!((sounding(&mut e, rank), great(&mut e)), (0, keys(&[outer, middle])));
    render(&mut e, 48000);
    assert_eq!(e.active(), 2);
    // a single key, and none
    e.held = [0; 16];
    set(&mut e, true);
    assert_eq!(sounding(&mut e, rank), 0);
    press(&mut e, GREAT, &[inner]);
    assert_eq!(sounding(&mut e, rank), keys(&[inner]));
    lift(&mut e, GREAT, &[inner]);
    render(&mut e, 96000);
    assert_eq!(e.active(), 0);
}

#[test]
fn the_bass_coupler_plays_the_greats_lowest_key_on_the_pedal() {
    follows_the_outermost_key("pd-octave-8", |e, on| e.controls.bass_coupler = on, [40, 48, 55]);
}

#[test]
fn the_bass_coupler_takes_no_key_above_its_split() {
    let mut e = built_in();
    draw(&mut e, &["pd-octave-8"]);
    e.controls.bass_coupler = true;
    let mut pedal = |split: Option<u8>, held: &[u8]| {
        e.controls.bass_split = split.unwrap_or(Controls::default().bass_split);
        e.held[GREAT] = keys(held);
        sounding(&mut e, "pd-octave-8")
    };
    // B3 at first: the lowest key alone decides, and a chord above it brings no pedal
    assert_eq!(pedal(None, &[59]), keys(&[59]));
    assert_eq!(pedal(None, &[60]), 0);
    assert_eq!(pedal(None, &[60, 64, 67]), 0);
    assert_eq!(pedal(None, &[59, 64, 67]), keys(&[59]));
    // moved under held keys
    assert_eq!(pedal(None, &[67, 71]), 0);
    assert_eq!(pedal(Some(67), &[67, 71]), keys(&[67]));
    assert_eq!(pedal(Some(67), &[68]), 0);
    assert_eq!(pedal(Some(36), &[37]), 0);
    assert_eq!(pedal(Some(36), &[36, 60]), keys(&[36]));
}

#[test]
fn the_bass_coupler_supports_lowest_and_no_retrigger_modes() {
    use classical_organ_core::document::BUILT_IN;
    use classical_organ_core::BassCouplerMode;
    const F2: u8 = 41;
    const G2: u8 = 43;
    const C3: u8 = 48;
    const E3: u8 = 52;
    const G3: u8 = 55;

    // Lowest mode: upward legato F2 -> G2 then lift F2 immediately switches pedal to G2.
    let mut e = built_in();
    draw(&mut e, &["pd-octave-8"]);
    e.controls.bass_coupler = true;
    e.controls.bass_mode = Some(BassCouplerMode::Lowest);
    press(&mut e, GREAT, &[F2]);
    assert_eq!(sounding(&mut e, "pd-octave-8"), keys(&[F2]));
    press(&mut e, GREAT, &[G2]);
    assert_eq!(sounding(&mut e, "pd-octave-8"), keys(&[F2]));
    lift(&mut e, GREAT, &[F2]);
    assert_eq!(sounding(&mut e, "pd-octave-8"), keys(&[G2]));
    lift(&mut e, GREAT, &[G2]);
    assert_eq!(sounding(&mut e, "pd-octave-8"), 0);

    // NoRetrigger mode: upward legato F2 -> G2 then lift F2 releases pedal (silent) until fresh G2 press.
    e.controls.bass_mode = Some(BassCouplerMode::NoRetrigger);
    press(&mut e, GREAT, &[F2]);
    assert_eq!(sounding(&mut e, "pd-octave-8"), keys(&[F2]));
    press(&mut e, GREAT, &[G2]);
    assert_eq!(sounding(&mut e, "pd-octave-8"), keys(&[F2]));
    lift(&mut e, GREAT, &[F2]);
    assert_eq!(sounding(&mut e, "pd-octave-8"), 0, "lifting F2 while G2 is held must not retrigger G2");
    lift(&mut e, GREAT, &[G2]);
    assert_eq!(sounding(&mut e, "pd-octave-8"), 0);
    press(&mut e, GREAT, &[G2]);
    assert_eq!(sounding(&mut e, "pd-octave-8"), keys(&[G2]), "fresh G2 press latches G2");

    // Downward legato G2 -> F2 immediately switches pedal to F2, and lifting G2 keeps F2 sounding.
    press(&mut e, GREAT, &[F2]);
    assert_eq!(sounding(&mut e, "pd-octave-8"), keys(&[F2]));
    lift(&mut e, GREAT, &[G2]);
    assert_eq!(sounding(&mut e, "pd-octave-8"), keys(&[F2]));

    // Lifting upper chord notes keeps latched bass sounding; lifting bass never stutters onto tenor note.
    press(&mut e, GREAT, &[C3, E3]);
    assert_eq!(sounding(&mut e, "pd-octave-8"), keys(&[F2]));
    lift(&mut e, GREAT, &[E3]);
    assert_eq!(sounding(&mut e, "pd-octave-8"), keys(&[F2]));
    press(&mut e, GREAT, &[E3]);
    lift(&mut e, GREAT, &[F2]);
    assert_eq!(sounding(&mut e, "pd-octave-8"), 0, "lifting bass of chord must not jump to tenor C3");
    // Pressing a higher note while C3+E3 are held does not latch; pressing a lower note G2 does.
    press(&mut e, GREAT, &[G3]);
    assert_eq!(sounding(&mut e, "pd-octave-8"), 0);
    press(&mut e, GREAT, &[G2]);
    assert_eq!(sounding(&mut e, "pd-octave-8"), keys(&[G2]));

    // Turning bass_coupler off or calling silence() clears the latch.
    e.controls.bass_coupler = false;
    assert_eq!(sounding(&mut e, "pd-octave-8"), 0);
    e.controls.bass_coupler = true;
    assert_eq!(sounding(&mut e, "pd-octave-8"), 0, "re-enabling under held keys waits for a fresh lowest press");
    e.silence();
    press(&mut e, GREAT, &[F2]);
    assert_eq!(sounding(&mut e, "pd-octave-8"), keys(&[F2]));

    // Model default (`bassCouplerMode: "noRetrigger"`) applies when `bass_mode` is `None`, and can be overridden.
    let doc = BUILT_IN.replacen(
        "\"bassCouplerTop\": 59,",
        "\"bassCouplerTop\": 59, \"bassCouplerMode\": \"noRetrigger\",",
        1,
    );
    let mut m = Engine::new(Arc::new(Organ::read(&doc).unwrap()), vec![], RATE).unwrap();
    draw(&mut m, &["pd-octave-8"]);
    m.controls.bass_coupler = true;
    assert_eq!(m.controls.bass_mode, None);
    press(&mut m, GREAT, &[F2]);
    assert_eq!(sounding(&mut m, "pd-octave-8"), keys(&[F2]));
    press(&mut m, GREAT, &[G2]);
    assert_eq!(sounding(&mut m, "pd-octave-8"), keys(&[F2]));
    lift(&mut m, GREAT, &[F2]);
    assert_eq!(sounding(&mut m, "pd-octave-8"), 0, "model default is noRetrigger");
    m.controls.bass_mode = Some(BassCouplerMode::Lowest);
    assert_eq!(sounding(&mut m, "pd-octave-8"), keys(&[G2]), "override switches live to Lowest");
}

#[test]
fn the_melody_coupler_plays_the_greats_highest_key_on_the_swell() {
    follows_the_outermost_key("sw-viola-8", |e, on| e.controls.melody_coupler = on, [79, 72, 60]);
}

#[test]
fn the_bass_and_melody_couplers_join_the_other_keys_and_couplers() {
    let mut e = built_in();
    let ranks = ["gt-principal-8", "sw-viola-8", "pd-octave-8"];
    let all = |e: &mut Engine| ranks.map(|r| sounding(e, r));
    draw(&mut e, &["gt-principal-8", "sw-viola-8", "pd-octave-8", "gt-pd-8", "sw-sw-4"]);
    (e.controls.bass_coupler, e.controls.melody_coupler) = (true, true);
    // only the Great's keys count, and what they bring goes through no other coupler
    press(&mut e, SWELL, &[50]);
    press(&mut e, PEDAL, &[36]);
    assert_eq!(all(&mut e), [keys(&[36]), keys(&[50, 62]), keys(&[36])]);
    press(&mut e, GREAT, &[43, 55, 64]);
    assert_eq!(all(&mut e), [keys(&[36, 43, 55, 64]), keys(&[50, 62, 64]), keys(&[36, 43])]);
    // a pedal key the player holds too sounds on when the coupler leaves it
    press(&mut e, PEDAL, &[43]);
    lift(&mut e, GREAT, &[43]);
    assert_eq!(all(&mut e)[2], keys(&[36, 43, 55]));
    // past the Pedal's last pipe there is none, and no higher key takes its place
    e.held = [0; 16];
    e.controls.bass_split = 127;
    press(&mut e, GREAT, &[72, 76]);
    assert_eq!(all(&mut e), [keys(&[72, 76]), keys(&[76]), 0]);
    // an organ without the divisions plays on without them
    let mut other = Engine::new(Arc::new(big_organ(8)), vec![], RATE).unwrap();
    other.controls.drawn.stops.set(0, true);
    (other.controls.bass_coupler, other.controls.melody_coupler) = (true, true);
    press(&mut other, 0, &[60]);
    render(&mut other, 480);
    assert_eq!(other.active(), 1);
}

#[test]
fn a_pipe_two_ask_for_sounds_once_and_until_the_last_lets_go() {
    let mut e = built_in();
    draw(&mut e, &["sw-viola-8", "sw-gt-8"]);
    press(&mut e, GREAT, &[60]);
    press(&mut e, SWELL, &[60]);
    render(&mut e, 480);
    assert_eq!(e.active(), 1);
    lift(&mut e, SWELL, &[60]);
    render(&mut e, 48000);
    assert_eq!(e.active(), 1, "the coupler still asks for it");
    lift(&mut e, GREAT, &[60]);
    render(&mut e, 48000);
    assert_eq!(e.active(), 0);
}

#[test]
fn nothing_sticks_whatever_changes_under_the_keys() {
    let mut e = built_in();
    let mut x = 7u32;
    let mut next = |n: u32| {
        x = x.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (x >> 16) % n
    };
    for _ in 0..4000 {
        match next(9) {
            0 | 1 => press(&mut e, next(3) as usize, &[next(128) as u8]),
            2 => lift(&mut e, next(3) as usize, &[next(128) as u8]),
            3 => {
                let slot = e.organ().stops[next(22) as usize].slot;
                e.controls.drawn.stops.set(slot.into(), next(2) == 0);
            }
            4 => e.controls.drawn.set_coupler(next(8) as usize, next(2) == 0),
            5 => e.controls.bass_coupler = next(2) == 0,
            6 => e.controls.melody_coupler = next(2) == 0,
            7 => e.controls.bass_split = 36 + next(32) as u8,
            _ => e.controls.crescendo = next(16) as f32 / 15.0,
        }
        render(&mut e, next(200) as usize);
    }
    e.held = [0; 16];
    render(&mut e, 2 * 48000);
    assert_eq!(e.active(), 0);
    let (l, r) = render(&mut e, 480);
    assert_eq!((peak(&l), peak(&r)), (0.0, 0.0));
}

/// Every stop, alone: it sounds at its pitch, starts from silence, holds steady and ends.
#[test]
fn every_modeled_stop_sounds_in_tune_and_ends() {
    let mut e = built_in();
    let organ = e.organ().clone();
    for stop in &organ.stops {
        e.silence();
        draw(&mut e, &[&stop.id]);
        let r = &organ.ranks[usize::from(stop.ranks[0].0)];
        press(&mut e, stop.division.into(), &[60]);
        let (l, _) = render(&mut e, 48000);
        assert!(peak(&l[..8]) < 0.01, "{}: starts at {}", stop.id, peak(&l[..8]));
        let steady = &l[24000..];
        let loud = db(rms(steady));
        assert!((-50.0..-15.0).contains(&loud), "{}: {loud} dB", stop.id);
        let (a, b) = (rms(&l[24000..36000]), rms(&l[36000..]));
        assert!((db(a) - db(b)).abs() < 1.5, "{}: {} then {} dB", stop.id, db(a), db(b));
        let want = 261.6256 * 8.0 / f64::from(r.footage);
        let hz = pitch(steady, want, 40.0, RATE);
        let detune = if stop.id == "sw-celeste-8" { 9.0 } else { 0.0 };
        let cents = 1200.0 * (hz / want).log2() - detune;
        assert!(cents.abs() < 5.0, "{}: {cents} cents off", stop.id);
        lift(&mut e, stop.division.into(), &[60]);
        let tail = e.tail() as usize;
        render(&mut e, tail);
        assert_eq!(e.active(), 0, "{} rings past its tail", stop.id);
    }
}

/// The families differ as pipes do, by their harmonics.
#[test]
fn flute_principal_string_and_reed_have_their_own_spectra() {
    let mut e = built_in();
    // harmonics' levels below the first, dB
    let mut spectrum = |id: &str, channel: usize| {
        e.silence();
        draw(&mut e, &[id]);
        press(&mut e, channel, &[48]);
        let (l, _) = render(&mut e, 72000);
        let h = |n: f64| db(level(&l[48000..], 130.8128 * n, RATE));
        (2..=12).map(|n| h(f64::from(n)) - h(1.0)).collect::<Vec<_>>()
    };
    let (flute, open) = (spectrum("sw-stopped-flute-8", SWELL), spectrum("gt-flute-8", GREAT));
    let (principal, string) = (spectrum("gt-principal-8", GREAT), spectrum("gt-gamba-8", GREAT));
    let reed = spectrum("gt-trumpet-8", GREAT);
    // a stopped pipe has odd harmonics: its third far over its second and fourth
    assert!(flute[1] > flute[0] + 10.0 && flute[1] > flute[2] + 10.0, "{flute:?}");
    // brighter from open flute to principal to string to reed, by the fifth to tenth harmonics
    let upper = |s: &[f32]| s[3..9].iter().sum::<f32>() / 6.0;
    let order = [upper(&open), upper(&principal), upper(&string), upper(&reed)];
    assert!(order.windows(2).all(|w| w[1] > w[0] + 4.0), "{order:?}");
}

#[test]
fn a_flue_pipe_chiffs_before_it_speaks_and_a_reed_does_not() {
    let mut e = built_in();
    // energy between the harmonics in the first 40 ms: noise
    let mut noise = |id: &str, channel: usize, chiff: f32| {
        e.silence();
        e.controls.chiff = chiff;
        draw(&mut e, &[id]);
        press(&mut e, channel, &[60]);
        let (l, _) = render(&mut e, 48000);
        let early: f32 = [2.5, 3.5].iter().map(|h| level(&l[..1920], 261.6256 * h, RATE)).sum();
        let late: f32 = [2.5, 3.5].iter().map(|h| level(&l[40000..41920], 261.6256 * h, RATE)).sum();
        (early, late)
    };
    let with = noise("sw-stopped-flute-8", SWELL, 1.0);
    let without = noise("sw-stopped-flute-8", SWELL, 0.0);
    assert!(with.0 > 3.0 * with.1, "{with:?}");
    assert!(with.0 > 2.0 * without.0, "{with:?} {without:?}");
    assert_eq!(noise("gt-trumpet-8", GREAT, 1.0), noise("gt-trumpet-8", GREAT, 0.0));
}

/// Coming to speech, a flue pipe's octave and twelfth are ahead of its fundamental; a reed's are not.
#[test]
fn a_flue_pipe_speaks_from_its_octave_and_twelfth_and_a_reed_does_not() {
    let mut e = built_in();
    e.controls.chiff = 0.0;
    // how much more of a harmonic, against the first, there is 10 to 30 ms after the key than later, dB
    let mut ahead = |id: &str, n: f64| {
        e.silence();
        draw(&mut e, &[id]);
        press(&mut e, GREAT, &[60]);
        let (l, _) = render(&mut e, 72000);
        let over = |x: &[f32]| db(level(x, 261.6256 * n, RATE)) - db(level(x, 261.6256, RATE));
        over(&l[480..1440]) - over(&l[48000..])
    };
    for (stop, n) in [("gt-principal-8", 2.0), ("gt-principal-8", 3.0), ("gt-gamba-8", 2.0)] {
        let by = ahead(stop, n);
        assert!((3.0..12.0).contains(&by), "{stop} {n}: {by} dB");
    }
    let by = ahead("gt-trumpet-8", 2.0);
    assert!(by < 0.5, "{by} dB");
}

/// Each pipe's upper harmonics stand at phases of their own, and its fundamental where every pipe's does: stops of one
/// pitch must not cancel.
#[test]
fn pipes_differ_in_the_phases_of_their_harmonics_but_not_of_their_fundamentals() {
    let organ = Organ::built_in();
    let rank = organ.ranks.iter().find(|r| r.id == "gt-principal-8").unwrap();
    let Source::Modeled(voicing) = &rank.source else { unreachable!() };
    let sine = pipe::sine();
    // the phase of harmonic `n` in the steady wave, in cycles
    let phase = |seed: u32, n: usize| {
        let mut waves = vec![];
        let p = pipe::prepare(pipe::voice(rank, voicing, 48, seed, RATE), &sine, &mut waves);
        let frames = 1 << p.bits;
        let steady = &waves[frames + pipe::PAST..][..frames];
        let sum = |f: fn(f64) -> f64| -> f64 {
            // the wave starts a frame early
            let at = |i: usize| std::f64::consts::TAU * n as f64 * (i as f64 - 1.0) / frames as f64;
            steady.iter().enumerate().map(|(i, x)| f64::from(*x) * f(at(i))).sum()
        };
        sum(f64::cos).atan2(sum(f64::sin)) / std::f64::consts::TAU
    };
    for n in 2..=5 {
        let all: Vec<f64> = (0..32).map(|seed| phase(seed, n)).collect();
        let mean = |f: fn(f64) -> f64| all.iter().map(|p| f(p * std::f64::consts::TAU)).sum::<f64>() / 32.0;
        assert!(mean(f64::cos).hypot(mean(f64::sin)) < 0.5, "harmonic {n} is spread over the cycle: {all:.2?}");
        assert_eq!(phase(7, n), phase(7, n), "one pipe is the same each time");
    }
    assert!((0..32).all(|seed| phase(seed, 1).abs() < 0.001));
}

#[test]
fn no_pipe_sounds_above_half_the_sample_rate() {
    // at 22,050 Hz the top octaves lose harmonics rather than fold them back
    let rate = 22050.0;
    let mut e = Engine::new(Arc::new(Organ::built_in()), vec![], rate).unwrap();
    draw(&mut e, &["gt-trumpet-8"]);
    e.controls.instability = 0.0;
    press(&mut e, GREAT, &[90]);
    let (l, _) = render(&mut e, 44100);
    let l = &l[22050..];
    let hz = pitch(l, 1479.98, 40.0, rate);
    let loudest = level(l, hz, rate);
    // where the 8th to 12th harmonics would fold to
    for h in 8..=12 {
        let folded = f64::from(rate) - hz * f64::from(h);
        assert!(db(level(l, folded, rate) / loudest) < -60.0, "harmonic {h} at {folded} Hz");
    }
}

#[test]
fn the_wind_sags_under_a_full_organ_and_recovers() {
    // no harmonic of these is near the pipe measured
    const LOAD: [u8; 10] = [37, 39, 40, 42, 45, 46, 47, 49, 50, 51];
    // every pipe of a key at one pitch, or the unison stops beat against the one measured
    let mut organ = Organ::built_in();
    for rank in &mut organ.ranks {
        if let Source::Modeled(v) = &mut rank.source {
            (v.variation, v.detune, v.drift) = (0.0, 0.0, 0.0);
        }
    }
    let mut e = Engine::new(Arc::new(organ), vec![], RATE).unwrap();
    e.controls.instability = 0.0;
    let mut sag = |flexibility: f32| {
        e.silence();
        e.controls.flexibility = flexibility;
        draw(&mut e, &["gt-principal-8"]);
        press(&mut e, GREAT, &[72]);
        let one = pitch(&render(&mut e, 72000).0[48000..], 523.2511, 20.0, RATE);
        draw(&mut e, &["gt-principal-8", "gt-flute-8", "gt-gamba-8", "gt-trumpet-8"]);
        press(&mut e, GREAT, &LOAD);
        let full = pitch(&render(&mut e, 72000).0[48000..], 523.2511, 20.0, RATE);
        lift(&mut e, GREAT, &LOAD);
        draw(&mut e, &["gt-principal-8"]);
        let after = pitch(&render(&mut e, 144_000).0[120_000..], 523.2511, 20.0, RATE);
        (1200.0 * (full / one).log2(), 1200.0 * (after / one).log2())
    };
    let (under, after) = sag(1.0);
    assert!((-8.0..-0.5).contains(&under), "{under} cents under load");
    assert!(after.abs() < 0.3, "{after} cents after it");
    let (rigid, _) = sag(0.0);
    assert!(rigid.abs() < 0.3, "{rigid} cents on a rigid supply");
}

/// The level of each 10 ms.
fn levels(x: &[f32]) -> Vec<f32> {
    x.chunks(480).map(|c| db(rms(c))).collect()
}

#[test]
fn a_tremulant_shakes_its_own_chest_alone() {
    let mut e = built_in();
    let mut swing = |id: &str, channel: usize, tremulant: &[&str]| {
        e.silence();
        draw(&mut e, &[&[id], tremulant].concat());
        press(&mut e, channel, &[72]);
        let (l, _) = render(&mut e, 144_000);
        let l = levels(&l[96000..]);
        l.iter().fold(f32::MIN, |m, x| m.max(*x)) - l.iter().fold(f32::MAX, |m, x| m.min(*x))
    };
    let still = swing("sw-flute-4", SWELL, &[]);
    let shaken = swing("sw-flute-4", SWELL, &["sw-tremulant"]);
    assert!(shaken > 2.0 && shaken > still + 1.5, "{still} then {shaken} dB");
    let other = swing("gt-flute-8", GREAT, &["sw-tremulant"]);
    assert!(other < still + 0.5, "the Great moves {other} dB");
}

#[test]
fn the_swell_shoe_closes_the_swell_alone_and_its_treble_more() {
    let mut e = built_in();
    let mut at = |id: &str, channel: usize, shoe: f32, harmonic: f64| {
        e.controls.shoes[0] = shoe;
        e.silence();
        draw(&mut e, &[id]);
        press(&mut e, channel, &[48]);
        let (l, _) = render(&mut e, 72000);
        db(level(&l[48000..], 130.8128 * harmonic, RATE))
    };
    let bass = at("sw-oboe-8", SWELL, 1.0, 1.0) - at("sw-oboe-8", SWELL, 0.0, 1.0);
    let treble = at("sw-oboe-8", SWELL, 1.0, 20.0) - at("sw-oboe-8", SWELL, 0.0, 20.0);
    assert!((14.0..19.0).contains(&bass), "{bass} dB");
    assert!(treble > bass + 6.0, "{treble} dB of treble, {bass} of bass");
    assert_eq!(at("gt-principal-8", GREAT, 1.0, 1.0), at("gt-principal-8", GREAT, 0.0, 1.0));
    // a moved shoe makes no step
    e.controls.shoes[0] = 1.0;
    e.silence();
    draw(&mut e, &["sw-flute-4"]);
    press(&mut e, SWELL, &[60]);
    render(&mut e, 48000);
    let before = render(&mut e, 4800).0;
    e.controls.shoes[0] = 0.0;
    let moved = render(&mut e, 4800).0;
    let jump = |x: &[f32]| x.windows(2).fold(0.0f32, |m, w| m.max((w[1] - w[0]).abs()));
    assert!(jump(&moved) < 1.2 * jump(&before));
}

#[test]
fn the_crescendo_adds_the_models_steps_over_what_is_drawn() {
    let mut e = built_in();
    let organ = e.organ().clone();
    let steps = organ.crescendo.len();
    assert_eq!(steps, 15);
    draw(&mut e, &["pd-trombone-16"]);
    let drawn = e.controls.drawn;
    assert_eq!(e.registration(), drawn);
    for step in 0..=steps {
        e.controls.crescendo = step as f32 / steps as f32;
        let now = e.registration();
        let want = step.checked_sub(1).map_or(drawn, |i| drawn.union(&organ.crescendo[i]));
        assert_eq!(now, want, "step {step}");
        assert!(now.stops.has(69), "the player's own stop stays");
    }
    let last = e.registration();
    e.controls.crescendo = 0.0;
    assert_eq!(e.registration(), drawn, "closing it takes back only what it added");
    e.controls.tutti = true;
    assert_eq!(e.registration(), last);
    assert_eq!(e.controls.drawn, drawn);
    // and it is heard, louder step by step
    e.controls.tutti = false;
    draw(&mut e, &[]);
    let mut loud = vec![];
    for step in [2, 6, 11, 15] {
        e.controls.crescendo = step as f32 / steps as f32;
        // unisons beat, slowly: over a few chords, a step is not hidden by where they are
        let chords = (0..6).flat_map(|up| {
            e.held[GREAT] = keys(&[48, 55, 60, 64]) << up;
            render(&mut e, 24000);
            render(&mut e, 24000).0
        });
        loud.push(db(rms(&chords.collect::<Vec<_>>())));
    }
    assert!(loud.windows(2).all(|w| w[1] > w[0] + 0.5), "{loud:?}");
}

#[test]
fn a_full_organ_stays_below_full_scale() {
    let mut e = built_in();
    e.controls.tutti = true;
    press(&mut e, GREAT, &[48, 52, 55, 60, 64, 67, 72, 76]);
    press(&mut e, PEDAL, &[36, 43]);
    let (l, r) = render(&mut e, 96000);
    let p = peak(&l).max(peak(&r));
    assert!((0.2..1.0).contains(&p), "peak {p}");
}

/// A score played in blocks of `block` samples, its events on their own samples.
fn play(block: usize) -> Vec<f32> {
    let mut e = built_in();
    draw(&mut e, &["gt-principal-8", "sw-oboe-8", "sw-gt-8", "sw-tremulant", "gt-flute-8"]);
    let mut out = vec![];
    let mut at = 0;
    for (time, keys, shoe) in [(100, 1u128 << 60, 1.0), (5003, 1 << 64, 0.3), (9001, 0, 0.3), (30011, 1 << 50, 0.9)] {
        while at < time {
            let n = block.min(time - at);
            out.extend(render(&mut e, n).0);
            at += n;
        }
        e.held[GREAT] = keys;
        e.controls.shoes[0] = shoe;
    }
    while at < 40000 {
        let n = block.min(40000 - at);
        out.extend(render(&mut e, n).0);
        at += n;
    }
    out
}

#[test]
fn the_block_size_does_not_change_a_sample() {
    let whole = play(40000);
    assert!(peak(&whole) > 0.01);
    for block in [1, 16, 37, 128, 1024] {
        assert!(play(block) == whole, "blocks of {block}");
    }
}

#[test]
fn a_cut_ends_in_a_few_milliseconds_without_a_step() {
    let mut e = built_in();
    draw(&mut e, &["pd-principal-16"]);
    press(&mut e, PEDAL, &[36]);
    render(&mut e, 48000);
    e.held = [0; 16];
    e.cut = true;
    let (l, _) = render(&mut e, 480);
    assert_eq!(e.active(), 0);
    assert!(peak(&l[240..]) < 0.002 * peak(&l[..20]).max(0.01), "{}", peak(&l[240..]));
}

#[test]
fn a_key_let_go_and_pressed_at_one_sample_speaks_again() {
    let mut e = built_in();
    draw(&mut e, &["gt-principal-8"]);
    press(&mut e, GREAT, &[60]);
    render(&mut e, 48000);
    lift(&mut e, GREAT, &[60]);
    e.follow();
    press(&mut e, GREAT, &[60]);
    render(&mut e, 16);
    assert_eq!(e.active(), 2, "the pipe that ends and the one that starts");
}

#[test]
fn silence_forgets_the_notes_and_keeps_the_controls() {
    let mut e = built_in();
    let controls = Controls { volume_db: -6.0, drawn: e.controls.drawn, ..Controls::default() };
    e.controls = controls.clone();
    press(&mut e, GREAT, &[60]);
    render(&mut e, 4800);
    e.silence();
    assert_eq!((e.active(), &e.controls), (0, &controls));
    assert_eq!(peak(&render(&mut e, 480).0), 0.0);
    press(&mut e, GREAT, &[60]);
    assert!(peak(&render(&mut e, 4800).0) > 0.0, "it plays again");
}

#[test]
fn the_built_in_document_is_the_organ_it_says() {
    let o = Organ::built_in();
    assert_eq!((o.id.as_str(), o.name.as_str()), (BUILT_IN_ID, "Oscairn"));
    let names: Vec<_> = o.divisions.iter().map(|d| d.name.as_str()).collect();
    assert_eq!(names, ["Great", "Swell", "Pedal"]);
    assert_eq!((o.stops.len(), o.couplers.len(), o.tremulants.len()), (22, 8, 2));
    assert!(o.samples().is_empty(), "it needs no sample");
}

#[test]
fn a_document_that_is_wrong_is_refused_with_the_reason() {
    for (from, to, why) in [
        (r#""version": 1"#, r#""version": 2"#, "version 2"),
        (r#""format": "org"#, r#""format": "com"#, "format is"),
        (r#""slot": 21"#, r#""slot": 512"#, "stop slot 512"),
        (r#""slot": 21"#, r#""slot": 20"#, "two stops take slot 20"),
        (r#""to": "swell""#, r#""to": "choir""#, "no division 'choir'"),
        (r#""rank": "gt-principal-8""#, r#""rank": "nothing""#, "no rank 'nothing'"),
        (r#""unison_off": true"#, r#""unison_off": false"#, "either `to` or `unison_off`"),
        (r#""supply": 2000"#, r#""supply": 1e30"#, "supply"),
        (r#""channel": 2"#, r#""channel": 1"#, "channel 1"),
        (r#""channel": 2"#, r#""loudness": 2"#, "unknown field"),
        (r#""source": "modeled""#, r#""source": "sampled""#, "a sampled rank has `pipes`"),
        (r#""initial": ["#, r#""initial": ["ghost", "#, "'ghost'"),
        (r#""name": "Swell Tremulant""#, r#""name": """#, "a tremulant's name"),
    ] {
        assert!(BUILT_IN.contains(from), "{from}");
        let error = Organ::read(&BUILT_IN.replacen(from, to, 1)).unwrap_err();
        assert!(error.contains(why), "{from} -> {to}: {error}");
    }
    for cut in (0..BUILT_IN.len()).step_by(997) {
        assert!(Organ::read(&BUILT_IN[..cut]).is_err());
    }
}

#[test]
fn the_documents_example_is_an_organ() {
    let page = include_str!("../../../docs/models.md");
    let example = page.split("```json\n").nth(1).unwrap().split("```").next().unwrap();
    let organ = Organ::read(example).unwrap();
    let mut e = Engine::new(Arc::new(organ), vec![], RATE).unwrap();
    press(&mut e, 0, &[60]);
    assert!(peak(&render(&mut e, 24000).0) > 0.001);
}

#[test]
fn engines_of_one_organ_and_rate_share_their_pipes_and_sound_the_same() {
    let (mut a, mut b) = (built_in(), built_in());
    assert!(Arc::ptr_eq(a.prepared(), b.prepared()));
    let other_rate = Engine::new(Arc::new(Organ::built_in()), vec![], 44100.0).unwrap();
    assert!(!Arc::ptr_eq(a.prepared(), other_rate.prepared()));
    // the same id, another voicing
    let mut edited = Organ::built_in();
    edited.ranks[0].footage = 4.0;
    let edited = Engine::new(Arc::new(edited), vec![], RATE).unwrap();
    assert!(!Arc::ptr_eq(a.prepared(), edited.prepared()));
    let play = |e: &mut Engine| {
        e.controls.tutti = true;
        press(e, GREAT, &[48, 60, 64, 67]);
        let mut sound = render(e, 24000);
        lift(e, GREAT, &[48, 60, 64, 67]);
        let end = render(e, 12000);
        sound.0.extend(end.0);
        sound.1.extend(end.1);
        sound
    };
    let first = play(&mut a);
    assert!(peak(&first.0) > 0.01);
    assert_eq!(first, play(&mut b));
    // pipes no engine plays now are kept for the next one
    let kept = Arc::downgrade(a.prepared());
    drop((a, b));
    assert!(Arc::ptr_eq(&kept.upgrade().unwrap(), built_in().prepared()));
}

#[test]
fn a_struck_pipe_dies_away_under_its_key() {
    let mut organ = Organ::built_in();
    let Source::Modeled(voicing) = &mut organ.ranks[0].source else { unreachable!() };
    voicing.struck = true;
    voicing.release.0 = vec![(36, 1000.0)];
    let mut e = Engine::new(Arc::new(organ), vec![], RATE).unwrap();
    draw(&mut e, &["gt-principal-8"]);
    press(&mut e, GREAT, &[60]);
    let (sound, _) = render(&mut e, 144000);
    let at = |s: f32| rms(&sound[(s * RATE) as usize..][..4800]);
    assert!(at(0.05) > 0.003 && at(0.6) < at(0.05) * 0.3, "{} then {}", at(0.05), at(0.6));
    assert_eq!(e.active(), 0, "it has ended, its key still held");
    lift(&mut e, GREAT, &[60]);
    render(&mut e, 480);
    press(&mut e, GREAT, &[60]);
    assert!(peak(&render(&mut e, 4800).0) > 0.003, "struck again");
}

#[test]
fn the_built_in_organs_waves_fit_in_little_memory() {
    // 16-bit and as short as each pipe's harmonics allow: about a ninth of two 1027-frame float waves a pipe; the
    // mixture's are longer, one for the three pipes of a key
    let e = built_in();
    assert!(e.bytes().0 < 1_300_000, "{} bytes", e.bytes().0);
}

#[test]
fn a_voice_limit_keeps_every_key_sounding_and_gives_up_released_pipes_first() {
    let kept = |e: &Engine| e.pipes().count();
    let of = |e: &Engine, key: u8| e.pipes().filter(|p| p.0 == key).count();
    let mut e = built_in();
    e.controls.tutti = true;
    e.set_limit(30);
    press(&mut e, GREAT, &[60, 64, 67]);
    render(&mut e, 4800);
    assert_eq!([60, 64, 67].map(|k| of(&e, k)), [10; 3], "each key as many pipes");
    // a new key takes pipes of the held ones
    press(&mut e, GREAT, &[72]);
    render(&mut e, 4800);
    assert!([60, 64, 67, 72].iter().all(|&k| (7..=8).contains(&of(&e, k))) && kept(&e) == 30, "a new key sounds");
    // released pipes make room for new ones
    lift(&mut e, GREAT, &[60, 64, 67, 72]);
    render(&mut e, 64);
    assert!(kept(&e) == 30 && e.pipes().all(|p| p.1 < 1.0), "they die away");
    press(&mut e, GREAT, &[48]);
    render(&mut e, 64);
    let new = of(&e, 48);
    assert!(new > 10 && kept(&e) <= 30, "{new} of the new key, {} in all", kept(&e));
    // a lower limit fades pipes down to it, and they end
    e.set_limit(5);
    render(&mut e, 64);
    assert_eq!((kept(&e), of(&e, 48)), (5, 5));
    render(&mut e, 4800);
    assert_eq!(e.active(), 5);
    // with no limit, all of them come back
    e.set_limit(0);
    render(&mut e, 64);
    assert_eq!(of(&e, 48), new);
    press(&mut e, GREAT, &[50]);
    render(&mut e, 64);
    assert!(of(&e, 48) == new && of(&e, 50) == new, "no limit");
}

#[test]
fn mismatched_buffers_block_sizes_sample_rates_and_nan_inf_controls_stay_finite() {
    let organ = std::sync::Arc::new(classical_organ_core::Organ::built_in());
    for rate in [44_100.0f32, 48_000.0, 88_200.0, 96_000.0, 176_400.0, 192_000.0] {
        let mut e = Engine::new(organ.clone(), vec![], rate).unwrap();
        press(&mut e, GREAT, &[60, 64, 67]);
        for block in [0usize, 1, 128, 4096] {
            let (mut l, mut r) = (vec![0.0f32; block], vec![0.0f32; block]);
            e.render(&mut l, &mut r);
            assert!(l.iter().all(|x| x.is_finite()) && r.iter().all(|x| x.is_finite()), "rate={rate}, block={block}");
        }
        // Mismatched L/R buffer lengths must not panic and must stay finite.
        let (mut l, mut r) = (vec![0.0f32; 64], vec![0.0f32; 17]);
        e.render(&mut l, &mut r);
        assert!(l.iter().all(|x| x.is_finite()) && r.iter().all(|x| x.is_finite()));
        assert!(l[17..].iter().all(|&x| x == 0.0));
        let (mut l2, mut r2) = (vec![0.0f32; 13], vec![0.0f32; 64]);
        e.render(&mut l2, &mut r2);
        assert!(l2.iter().all(|x| x.is_finite()) && r2.iter().all(|x| x.is_finite()));
        assert!(r2[13..].iter().all(|&x| x == 0.0));
    }

    // Non-finite Controls (NaN / Inf) must never poison audio output or internal state.
    let mut e = built_in();
    press(&mut e, GREAT, &[60]);
    for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        e.controls.volume_db = bad;
        e.controls.tuning = bad;
        e.controls.crescendo = bad;
        e.controls.flexibility = bad;
        e.controls.instability = bad;
        e.controls.chiff = bad;
        e.controls.tremulant_rate = bad;
        e.controls.tremulant_depth = bad;
        e.controls.shoes.fill(bad);
        let (l, r) = render(&mut e, 512);
        assert!(l.iter().all(|x| x.is_finite()) && r.iter().all(|x| x.is_finite()), "bad={bad:?}");
    }
}
