// SPDX-License-Identifier: AGPL-3.0-or-later
//! The organs in Models/: each reads, every stop and General piston sounds, and the consoles are the ones documented.
mod common;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use classical_organ_core::document::BUILT_IN;
use classical_organ_core::{Engine, Organ, Registration, GENERALS};
use common::*;

fn folders() -> Vec<PathBuf> {
    let list = |p: &Path| -> Vec<PathBuf> { std::fs::read_dir(p).unwrap().map(|e| e.unwrap().path()).collect() };
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../Models");
    let mut all: Vec<PathBuf> = list(&root).iter().flat_map(|pack| list(pack)).collect();
    all.sort();
    all
}

fn read(folder: &Path) -> Organ {
    let text = std::fs::read_to_string(folder.join("model.json")).unwrap();
    Organ::read(&text).unwrap_or_else(|e| panic!("{}: {e}", folder.display()))
}

fn models() -> Vec<Arc<Organ>> {
    folders().iter().map(|f| Arc::new(read(f))).collect()
}

/// Over `seconds` from 0.2 s after the keys go down.
fn loudness(e: &mut Engine, drawn: Registration, keys: &[(usize, &[u8])], seconds: f32) -> (f32, f32) {
    e.silence();
    e.controls.drawn = drawn;
    keys.iter().for_each(|(channel, keys)| press(e, *channel, keys));
    let (l, r) = render(e, 9600 + (seconds * RATE) as usize);
    (rms(&l[9600..]).max(rms(&r[9600..])), peak(&l).max(peak(&r)))
}

#[test]
fn every_item_is_a_folder_with_its_document_and_an_id_and_name_of_its_own() {
    let folders = folders();
    let mut ids = std::collections::HashSet::new();
    for folder in &folders {
        assert_eq!(folder.extension().unwrap(), "oorgan-model");
        assert_eq!(std::fs::read_dir(folder).unwrap().count(), 1, "{}", folder.display());
        let organ = read(folder);
        assert_eq!(folder.file_stem().unwrap().to_str().unwrap(), organ.name);
        assert!(ids.insert(organ.id.clone()), "{}", organ.id);
    }
    assert_eq!(ids.len(), 7);
}

#[test]
fn every_stop_sounds_over_its_whole_compass() {
    for organ in models() {
        let mut e = Engine::new(organ.clone(), vec![], RATE).unwrap();
        for stop in &organ.stops {
            let mut drawn = Registration::default();
            drawn.stops.set(stop.slot.into(), true);
            let (low, high) = if usize::from(stop.division) == PEDAL { (36, 65) } else { (36, 96) };
            for key in [low, 60, high] {
                let (rms, peak) = loudness(&mut e, drawn, &[(stop.division.into(), &[key])], 0.3);
                assert!(rms > 3e-4 && peak < 0.5, "{} {} key {key}: rms {rms}, peak {peak}", organ.name, stop.name);
            }
        }
    }
}

#[test]
fn every_general_sounds_and_the_hymn_ones_build_up() {
    let chord: [(usize, &[u8]); 3] = [(GREAT, &[48, 55, 64, 72]), (SWELL, &[60, 64, 67]), (PEDAL, &[36])];
    for organ in models() {
        let mut e = Engine::new(organ.clone(), vec![], RATE).unwrap();
        assert_eq!(organ.generals.len(), GENERALS, "{}", organ.name);
        let levels: Vec<f32> = (organ.generals.iter().enumerate())
            .map(|(i, general)| {
                for division in [GREAT, SWELL, PEDAL] {
                    let has = |s: &classical_organ_core::document::Stop| general.stops.has(s.slot.into());
                    let any = organ.stops.iter().any(|s| usize::from(s.division) == division && has(s));
                    assert!(any, "{} General {}: nothing on division {division}", organ.name, i + 1);
                }
                // long enough for the beats between stops to even out
                let (rms, peak) = loudness(&mut e, *general, &chord, 1.0);
                assert!(rms > 0.005 && peak < 1.0, "{} General {}: rms {rms}, peak {peak}", organ.name, i + 1);
                db(rms)
            })
            .collect();
        // the 790C's first five are for prelude and choir
        let first = if organ.name == "Rodgers 790C" { 5 } else { 0 };
        assert!(levels[9] > levels[first] + 5.0, "{}: {levels:.1?}", organ.name);
        assert!(levels[first..].windows(2).all(|w| w[1] > w[0] - 1.0), "{}: {levels:.1?}", organ.name);
        // the crescendo ends as full, without a stop that beats
        e.controls.tutti = true;
        let (rms, peak) = loudness(&mut e, Registration::default(), &chord, 1.0);
        assert!(db(rms) > levels[9] - 3.0 && peak < 1.0, "{} Tutti: {rms}, {peak}", organ.name);
    }
}

#[test]
fn the_consoles_are_the_documented_ones() {
    // stops of the Great, the Swell and the Pedal, those of a second voice or a Voice Palette not counted
    let consoles = [
        ("Allen AP-22", [12, 13, 13]),
        ("Allen LD-34", [12, 13, 13]),
        ("Johannus Opus 250", [14, 14, 8]),
        ("Johannus Studio 170", [10, 11, 7]),
        ("Rodgers 788L", [13, 14, 10]),
        ("Rodgers 790C", [10, 13, 10]),
        ("Rodgers Imagine 235", [12, 13, 9]),
    ];
    let models = models();
    assert_eq!(models.len(), consoles.len());
    for (organ, (name, wanted)) in models.iter().zip(consoles) {
        assert_eq!(organ.name, name);
        let engraved = organ.stops.iter().filter(|s| !s.name.ends_with("(VP)") && !s.name.ends_with("(2nd)"));
        let mut count = [0; 3];
        engraved.for_each(|s| count[usize::from(s.division)] += 1);
        assert_eq!(count, wanted, "{name}");
        let pairs: Vec<_> = organ.couplers.iter().filter_map(|c| Some((c.from as usize, c.to? as usize))).collect();
        assert_eq!(pairs, [(GREAT, SWELL), (PEDAL, GREAT), (PEDAL, SWELL)], "{name}");
        assert_eq!(organ.tremulants.len(), 2, "{name}");
    }
}

#[test]
fn every_organ_says_where_its_bass_coupler_stops() {
    let read = |f: PathBuf| std::fs::read_to_string(f.join("model.json")).unwrap();
    let texts: Vec<String> = folders().into_iter().map(read).chain([BUILT_IN.to_owned()]).collect();
    assert_eq!(texts.len(), 8);
    for text in &texts {
        assert!(text.contains(r#""bassCouplerTop": 59"#));
        assert_eq!(Organ::read(text).unwrap().bass_coupler_top, 59);
    }
    let with = |line: &str| Organ::read(&BUILT_IN.replacen("\"bassCouplerTop\": 59,", line, 1));
    assert_eq!(with("").unwrap().bass_coupler_top, 59, "a document from before the field");
    for top in [36, 67] {
        assert_eq!(with(&format!("\"bassCouplerTop\": {top},")).unwrap().bass_coupler_top, top);
    }
    for top in ["35", "68", "300", "-1", "59.5"] {
        assert!(with(&format!("\"bassCouplerTop\": {top},")).is_err(), "{top}");
    }
    let engine = Engine::new(Arc::new(with("\"bassCouplerTop\": 48,").unwrap()), vec![], RATE).unwrap();
    assert_eq!(engine.controls.bass_split, 48);
}

#[test]
fn bass_coupler_mode_is_optional_and_checked() {
    use classical_organ_core::BassCouplerMode;
    assert_eq!(Organ::built_in().bass_coupler_mode, BassCouplerMode::Lowest);
    let with = |extra: &str| {
        Organ::read(&BUILT_IN.replacen("\"bassCouplerTop\": 59,", &format!("\"bassCouplerTop\": 59, {extra}"), 1))
    };
    assert_eq!(with("\"bassCouplerMode\": \"lowest\",").unwrap().bass_coupler_mode, BassCouplerMode::Lowest);
    assert_eq!(with("\"bassCouplerMode\": \"noRetrigger\",").unwrap().bass_coupler_mode, BassCouplerMode::NoRetrigger);
    for bad in ["\"no_retrigger\"", "\"highest\"", "0", "true"] {
        assert!(with(&format!("\"bassCouplerMode\": {bad},")).is_err(), "{bad}");
    }
}
