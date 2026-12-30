// SPDX-License-Identifier: AGPL-3.0-or-later
//! The plugin through its CLAP interface: parameters, notes, the model picker and saved states.
mod common;
use common::*;

use classical_organ_core::document::FORMAT;
use classical_organ_core::Organ;
use oscairn_classical_organ::params::{self, TABLE};
use oscairn_plugin::clap_sys::ext::params::{
    CLAP_PARAM_IS_HIDDEN, CLAP_PARAM_RESCAN_INFO, CLAP_PARAM_RESCAN_TEXT, CLAP_PARAM_RESCAN_VALUES,
};
use oscairn_plugin::clap_sys::process::{CLAP_PROCESS_CONTINUE, CLAP_PROCESS_SLEEP};
use oscairn_plugin::testing::Send;

const STOP: u32 = params::STOP;
const RESCAN: u32 = CLAP_PARAM_RESCAN_INFO | CLAP_PARAM_RESCAN_TEXT | CLAP_PARAM_RESCAN_VALUES;

#[test]
fn every_slot_has_a_parameter_of_its_own_and_the_table_starts_as_the_built_in_organ() {
    let ids: Vec<u32> = TABLE.iter().map(|p| p.id).collect();
    let wanted = (0..8).chain(10..13).chain(20..22).chain(30..41).chain(2200..2208).chain(2100..2116).chain(2000..2064);
    assert_eq!(ids, wanted.chain(1000..1512).collect::<Vec<_>>());
    let name = |id| TABLE.iter().find(|p| p.id == id).unwrap().name;
    assert_eq!(
        [name(1000), name(1511), name(2063), name(2207)],
        ["Stop 001", "Stop 512", "Coupler 64", "Expression 8"]
    );
    let initial = Organ::built_in().initial;
    for p in &TABLE {
        if let Some(on) = params::drawn(&initial, p.id) {
            assert_eq!(p.default, f64::from(on), "{}", p.name);
        }
    }
}

#[test]
fn the_parameters_have_the_models_names() {
    let p = plugin();
    let is = |id, name_: &str, module: &str| assert_eq!(name(&p, id), (name_.into(), module.into()));
    is(STOP, "Principal 8'", "Stops/Great");
    is(STOP + 32, "Stopped Flute 8'", "Stops/Swell");
    is(STOP + 64, "Principal 16'", "Stops/Pedal");
    is(STOP + 8, "Stop 009", "Stops/Unused");
    is(params::COUPLER, "Swell to Great", "Couplers");
    is(params::TREMULANT, "Swell Tremulant", "Tremulants");
    is(params::SHOE, "Swell", "Expression");
    is(params::VOLUME, "Volume", "Main");
}

/// The parameters as the UI gives them to the layout reader.
fn listed(p: &oscairn_plugin::testing::Harness) -> Vec<oscairn_layout::Param> {
    let read = |t: &oscairn_plugin::Param| {
        let ((name, module), info) = (name(p, t.id), p.param_info(t.id).unwrap());
        let hidden = info.flags & CLAP_PARAM_IS_HIDDEN != 0;
        oscairn_layout::Param { id: t.id, name, module, stepped: t.is_stepped(), hidden, ..Default::default() }
    };
    TABLE.iter().map(read).collect()
}

#[test]
fn the_layouts_show_the_divisions_and_the_controls_the_organ_has() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let shown = |p: &oscairn_plugin::testing::Harness, first: u32| -> Vec<u32> {
        let ids = listed(p).into_iter().filter(|x| !x.hidden).map(|x| x.id);
        ids.filter(|id| (first..first + 100).contains(id) || (first == STOP && (1000..1512).contains(id))).collect()
    };
    let titles = |p: &oscairn_plugin::testing::Harness, wanted: [&str; 3]| {
        for file in ["classical-organ.json", "classical-organ-compact.json"] {
            let text = std::fs::read(root.join("Layouts").join(file)).unwrap();
            let pages = oscairn_layout::read(&text, file, &listed(p)).unwrap().pages;
            let top: Vec<&str> = pages.iter().skip(1).take(wanted.len()).map(|x| x.title.as_str()).collect();
            assert_eq!(top, wanted, "{file} top-level divisions");
            assert!(pages.iter().all(|x| x.title != "Switches"), "{file} should not have a Switches page");
        }
    };
    let mut p = plugin();
    titles(&p, ["Great", "Swell", "Pedal"]);
    assert_eq!(shown(&p, STOP), (1000..1008).chain(1032..1040).chain(1064..1070).collect::<Vec<_>>());
    assert_eq!(shown(&p, params::COUPLER), (2000..2008).collect::<Vec<_>>());
    assert_eq!((shown(&p, params::TREMULANT), shown(&p, params::SHOE)), (vec![2100, 2101], vec![2200]));
    // another organ's divisions, at once
    let text = std::fs::read_to_string(root.join("Models/chapel/Johannus Opus 250.oorgan-model/model.json")).unwrap();
    choose(&p, Some(&item("divisions", &sha('a'), &text))).unwrap();
    assert_eq!(p.main_thread(), RESCAN);
    titles(&p, ["Hoofdwerk", "Zwelwerk", "Pedaal"]);
    assert_eq!(shown(&p, STOP), (1000..1014).chain(1032..1046).chain(1064..1072).collect::<Vec<_>>());
}

#[test]
fn the_stop_tabs_are_fed_and_the_host_is_told_when_the_organ_changes() {
    let p = plugin();
    // SAFETY: the extension's own table type.
    let table = unsafe { p.extension::<FeedTable>(c"oscairn.widget-data/draft-1".to_bytes_with_nul()) }.unwrap();
    let read = |feed: u32| {
        let mut out = [f32::NAN; 4096];
        // SAFETY: the plugin's function and our buffer, on this (the main) thread.
        let n = unsafe { (table.read)(p.plugin(), feed, out.as_mut_ptr(), 4096) };
        out[..n as usize].to_vec()
    };
    // SAFETY: as above.
    let count = unsafe { (table.count)(p.plugin()) };
    assert_eq!(count, 16);
    let mut all = 0;
    for i in 0..=count {
        let mut info = FeedInfo { id: 0, name: [0; 64], max_length: 0, follows: 9 };
        // SAFETY: as above.
        assert_eq!(unsafe { (table.info)(p.plugin(), i, &mut info) }, i < count);
        all += info.max_length;
        if i < count {
            assert_eq!((get(&info.name), info.id, info.follows), (format!("stops-{i}"), i, 1));
            assert_eq!(read(i).len(), info.max_length as usize);
        }
    }
    assert!(all <= 16384, "{all} numbers: the host leaves out feeds past its limit");
    assert!(read(count).is_empty());
    let (great, empty) = (read(0), read(5));
    assert!(great[0] == 1.0 && empty.iter().all(|n| *n == 0.0));
    FED.set(0);
    choose(&p, Some(&item("fed", &sha('a'), &other_organ()))).unwrap();
    assert_eq!(FED.get(), 0xffff, "every feed changed");
    assert_ne!(read(0), great);
}

#[test]
fn a_state_from_before_the_divisions_blocks_draws_the_same_stops() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/states");
    for version in ["0.1.0", "0.2.0", "0.3.0"] {
        let drawn = |file: &str| -> Vec<String> {
            let mut p = plugin();
            assert!(p.load(&std::fs::read(dir.join(version).join(file)).unwrap()));
            let on = TABLE.iter().filter(|t| params::slot(t.id).is_some_and(|s| !matches!(s, params::Slot::Shoe(_))));
            on.filter(|t| value(&p, t.id) == 1.0).map(|t| name(&p, t.id).0).collect()
        };
        let swell = ["Stopped Flute 8'", "Flute 4'", "Bourdon 16'", "Octave 8'"];
        let great = ["Swell to Great", "Principal 8'", "Open Flute 8'", "Gamba 8'", "Octave 4'"];
        assert_eq!(drawn("default-oscairn.state"), [&["Principal 8'", "Octave 4'"][..], &swell].concat(), "{version}");
        assert_eq!(drawn("full-great-coupled.state"), [&great[..], &swell].concat(), "{version}");
        let tremulant = ["Swell Tremulant", "Swell to Great", "Principal 8'", "Octave 4'"];
        assert_eq!(drawn("swell-tremulant.state"), [&tremulant[..], &swell].concat(), "{version}");
    }
}

#[test]
fn an_old_state_saved_again_without_its_organ_still_draws_its_stops() {
    let body = format!(
        r#"{{"model":{{"type":"{FORMAT}","id":"test.other","sha256":"{}"}},"drawn":["gt-principal-8","sw-oboe-8"]}}"#,
        sha('a')
    );
    // the slots of version 0.3.1
    let old = oscairn_plugin::write_state(1, [(STOP + 100, 1.0), (STOP + 15, 1.0)], body.as_bytes());
    ITEMS.set(vec![]);
    let mut p = plugin();
    assert!(p.load(&old));
    let again = p.save().unwrap();
    ITEMS.set(vec![item("unplaced", &sha('a'), &other_organ())]);
    for state in [old, again] {
        let mut q = plugin();
        assert!(q.load(&state));
        let on = (0..512).filter(|i| value(&q, STOP + i) == 1.0).collect::<Vec<_>>();
        assert_eq!(on.iter().map(|i| name(&q, STOP + i).0).collect::<Vec<_>>(), ["Montre 8'", "Oboe 8'"]);
        assert!(!String::from_utf8_lossy(&q.save().unwrap()).contains("unplaced"));
    }
}

#[test]
fn a_note_sounds_ends_and_lets_the_host_sleep() {
    let mut p = plugin();
    assert_eq!(play(&mut p, BLOCK, &[]).2, CLAP_PROCESS_SLEEP);
    let (sound, ended, status) = play(&mut p, 24000, &[on(7, 60)]);
    assert!(peak(&sound[12000..]) > 0.005, "{}", peak(&sound));
    assert_eq!((ended, status), (vec![], CLAP_PROCESS_CONTINUE));
    let (sound, ended, status) = play(&mut p, 96000, &[off(7, 60)]);
    assert_eq!((ended.len(), ended[0].0, status), (1, 7, CLAP_PROCESS_SLEEP));
    assert_eq!(peak(&sound[ended[0].1..]), 0.0, "sound after the note's end");
}

#[test]
fn a_choke_and_all_sound_off_end_in_ten_milliseconds() {
    let all_off = Send::Midi { time: 0, data: [0xb0, 120, 0] };
    for end in [Send::Choke { time: 0, id: 1, key: 60 }, all_off] {
        let mut p = plugin();
        play(&mut p, 24000, &[on(1, 60)]);
        let (sound, ended, status) = play(&mut p, 960, &[end]);
        assert!(peak(&sound[480..]) < 1e-4, "{end:?}: {}", peak(&sound[480..]));
        assert_eq!((ended.len(), status), (1, CLAP_PROCESS_SLEEP), "{end:?}");
    }
}

#[test]
fn stops_crescendo_and_shoe_reach_the_engine() {
    let mut p = plugin();
    let set = |id, value| Send::Param { time: 0, id, value };
    let none: Vec<Send> = [0, 3, 32, 36, 65, 66].map(|i| set(STOP + i, 0.0)).to_vec();
    play(&mut p, BLOCK, &none);
    assert_eq!(peak(&play(&mut p, 4800, &[on(1, 60)]).0), 0.0, "a key with nothing drawn");
    assert!(peak(&play(&mut p, 24000, &[set(params::CRESCENDO, 100.0)]).0) > 0.02);
    play(&mut p, 96000, &[set(params::CRESCENDO, 0.0), off(1, 60)]);
    // the swell, through its coupler: closing its shoe makes it softer
    play(&mut p, BLOCK, &[set(STOP + 39, 1.0), set(params::COUPLER, 1.0)]);
    let open = peak(&play(&mut p, 48000, &[on(2, 60)]).0[24000..]);
    let closed = peak(&play(&mut p, 48000, &[set(params::SHOE, 0.0)]).0[24000..]);
    assert!(open > 0.001 && closed < open * 0.3, "{open} open, {closed} closed");
}

#[test]
fn the_bass_and_melody_couplers_play_from_the_great_and_let_go() {
    let set = |id, value| Send::Param { time: 0, id, value };
    for (id, stop) in [(params::BASS_COUPLER, STOP + 66), (params::MELODY_COUPLER, STOP + 39)] {
        let mut p = plugin();
        let mut events: Vec<Send> = [0, 3, 32, 36, 65, 66].map(|i| set(STOP + i, 0.0)).to_vec();
        events.extend([set(stop, 1.0), on(1, 48)]);
        assert_eq!(peak(&play(&mut p, 24000, &events).0), 0.0, "{id}: off at first");
        assert!(peak(&play(&mut p, 24000, &[set(id, 1.0)]).0[12000..]) > 0.001, "{id}");
        let (sound, ended, _) = play(&mut p, 96000, &[set(id, 0.0)]);
        assert_eq!((peak(&sound[90000..]), ended), (0.0, vec![]), "{id}: off under a held key");
        play(&mut p, 24000, &[set(id, 1.0)]);
        // saved with the sound
        let mut q = plugin();
        assert!(q.load(&p.save().unwrap()));
        assert_eq!(value(&q, id), 1.0);
        let (_, ended, status) = play(&mut p, 96000, &[off(1, 48)]);
        assert_eq!((ended.len(), status), (1, CLAP_PROCESS_SLEEP), "{id}");
    }
}

#[test]
fn the_bass_coupler_stops_at_its_split() {
    let set = |id, value| Send::Param { time: 0, id, value };
    let mut p = plugin();
    let mut events: Vec<Send> = [0, 3, 8, 12, 17, 18].map(|i| set(STOP + i, 0.0)).to_vec();
    events.extend([set(STOP + 18, 1.0), set(params::BASS_COUPLER, 1.0)]);
    play(&mut p, BLOCK, &events);
    let sounds = |p: &mut oscairn_plugin::testing::Harness, chord: [i16; 2]| {
        let sound = play(p, 24000, &[on(1, chord[0]), on(2, chord[1])]).0;
        play(p, 96000, &[off(1, chord[0]), off(2, chord[1])]);
        peak(&sound) > 0.001
    };
    assert_eq!(value(&p, params::BASS_SPLIT), 59.0);
    assert_eq!([[59, 64], [60, 64], [67, 71]].map(|c| sounds(&mut p, c)), [true, false, false]);
    play(&mut p, BLOCK, &[set(params::BASS_SPLIT, 67.0)]);
    assert_eq!([[60, 64], [67, 71], [68, 71]].map(|c| sounds(&mut p, c)), [true, true, false]);
    // saved with the sound
    let mut q = plugin();
    assert!(q.load(&p.save().unwrap()));
    assert_eq!(value(&q, params::BASS_SPLIT), 67.0);
    assert_eq!([[67, 71], [68, 71]].map(|c| sounds(&mut q, c)), [true, false]);
    let split = TABLE.iter().find(|t| t.id == params::BASS_SPLIT).unwrap();
    assert_eq!([36.0, 58.0, 59.0, 60.0, 67.0].map(|v| split.text(v)), ["C2", "A#3", "B3", "C4", "G4"]);
}

#[test]
fn the_bass_mode_parameter_overrides_or_follows_the_model() {
    let set = |id, value| Send::Param { time: 0, id, value };
    let mode = TABLE.iter().find(|t| t.id == params::BASS_MODE).unwrap();
    assert_eq!([0.0, 1.0, 2.0].map(|v| mode.text(v)), ["Model", "Lowest", "No Retrigger"]);

    let mut p = plugin();
    let mut events: Vec<Send> = [0, 3, 8, 12, 17, 18].map(|i| set(STOP + i, 0.0)).to_vec();
    events.extend([set(STOP + 18, 1.0), set(params::BASS_COUPLER, 1.0)]);
    play(&mut p, BLOCK, &events);
    assert_eq!(value(&p, params::BASS_MODE), 0.0);

    // Default (Model -> Lowest): upward legato F2 -> G2 then lift F2 keeps pedal sounding on G2.
    play(&mut p, 4096, &[on(1, 41)]);
    play(&mut p, 4096, &[on(2, 43)]);
    play(&mut p, 48000, &[off(1, 41)]);
    let sound = play(&mut p, 8192, &[]).0;
    assert!(peak(&sound) > 0.001, "Lowest mode retriggers G2 after lifting F2");
    play(&mut p, 96000, &[off(2, 43)]);

    // Switch live to No Retrigger (2.0): lifting F2 while G2 is held lets pedal die away to silence.
    play(&mut p, BLOCK, &[set(params::BASS_MODE, 2.0)]);
    play(&mut p, 4096, &[on(1, 41)]);
    play(&mut p, 4096, &[on(2, 43)]);
    play(&mut p, 96000, &[off(1, 41)]);
    let sound = play(&mut p, 8192, &[]).0;
    assert!(peak(&sound) < 0.0005, "No Retrigger mode stays silent after lifting F2 while G2 is held");
    play(&mut p, 4096, &[off(2, 43)]);

    // Saved with the sound.
    let mut q = plugin();
    assert!(q.load(&p.save().unwrap()));
    assert_eq!(value(&q, params::BASS_MODE), 2.0);
}

#[test]
fn an_organ_brings_its_own_bass_split() {
    let set = |value| Send::Param { time: 0, id: params::BASS_SPLIT, value };
    let organ = other_organ().replace(r#""bassCouplerTop": 59"#, r#""bassCouplerTop": 48"#);
    let organ = item("split", &sha('a'), &organ);
    let mut p = plugin();
    let pedal_at = |p: &mut oscairn_plugin::testing::Harness, key| {
        let events = TABLE.iter().filter(|t| params::drawn(&Default::default(), t.id).is_some());
        let mut events: Vec<Send> = events.map(|t| Send::Param { time: 0, id: t.id, value: 0.0 }).collect();
        events.extend([STOP + 64, params::BASS_COUPLER].map(|id| Send::Param { time: 0, id, value: 1.0 }));
        play(p, BLOCK, &events);
        let sound = play(p, 24000, &[on(1, key)]).0;
        play(p, 96000, &[off(1, key)]);
        peak(&sound) > 0.001
    };
    play(&mut p, BLOCK, &[set(67.0)]);
    choose(&p, Some(&organ)).unwrap();
    assert_eq!((value(&p, params::BASS_SPLIT), p.param_default(params::BASS_SPLIT)), (48.0, Some(48.0)));
    assert_eq!([48, 49].map(|key| pedal_at(&mut p, key)), [true, false]);
    // a state from before the parameter gets the organ's, one with it its own
    ITEMS.set(vec![organ]);
    let state = p.save().unwrap();
    let state = oscairn_plugin::read_state(&state).unwrap().unwrap();
    let mut body: serde_json::Value = serde_json::from_slice(state.body).unwrap();
    body.as_object_mut().unwrap().remove("bassSplit").unwrap();
    let values = state.values.iter().copied().filter(|v| v.0 != params::BASS_SPLIT);
    let old = oscairn_plugin::write_state(state.version, values, body.to_string().as_bytes());
    let mut q = plugin();
    assert!(q.load(&old));
    assert_eq!(value(&q, params::BASS_SPLIT), 48.0);
    assert_eq!([48, 49].map(|key| pedal_at(&mut q, key)), [true, false]);
    play(&mut q, BLOCK, &[set(55.0)]);
    assert!(p.load(&q.save().unwrap()));
    assert_eq!(value(&p, params::BASS_SPLIT), 55.0);
    // and back to the built-in one
    choose(&p, None).unwrap();
    assert_eq!((value(&p, params::BASS_SPLIT), p.param_default(params::BASS_SPLIT)), (59.0, Some(59.0)));
}

/// 0.1.0 had no Bass and Melody Couplers, and no version before this one a Bass Split or Set.
#[test]
fn a_state_from_before_a_parameter_has_it_at_its_default() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/states/0.1.0");
    for file in ["default-oscairn.state", "full-great-coupled.state", "swell-tremulant.state"] {
        let added = [params::BASS_COUPLER, params::MELODY_COUPLER, params::SET, params::BASS_SPLIT, params::BASS_MODE];
        let mut p = plugin();
        play(&mut p, BLOCK, &added.map(|id| Send::Param { time: 0, id, value: 1.0 }));
        assert!(p.load(&std::fs::read(dir.join(file)).unwrap()));
        assert_eq!(added.map(|id| value(&p, id)), [0.0, 0.0, 0.0, 59.0, 0.0], "{file}");
    }
}

#[test]
fn the_picker_changes_the_organ_under_held_keys() {
    let mut p = plugin();
    play(&mut p, 24000, &[on(1, 60)]);
    assert_eq!(chosen(&p), None);
    let other = item("other", &sha('a'), &other_organ());
    DIRTY.set(0);
    assert_eq!(choose(&p, Some(&other)), Ok(()));
    assert_eq!((DIRTY.get(), p.main_thread()), (1, RESCAN));
    assert_eq!(chosen(&p), Some(("test.other".into(), sha('a'))));
    assert_eq!(name(&p, STOP + 7), ("Montre 8'".into(), "Stops/Great".into()));
    assert_eq!(name(&p, STOP), ("Open Flute 8'".into(), "Stops/Great".into()));
    // its own stops are drawn, and are the defaults now
    assert_eq!([value(&p, STOP), value(&p, STOP + 7), value(&p, STOP + 2)], [0.0, 1.0, 1.0]);
    assert_eq!([p.param_default(STOP), p.param_default(STOP + 7)], [Some(0.0), Some(1.0)]);
    let (sound, ended, _) = play(&mut p, 24000, &[]);
    assert!(ended.is_empty() && peak(&sound[12000..]) > 0.005, "the key goes on sounding on the new organ");
    p.main_thread();
    assert_eq!(play(&mut p, 96000, &[off(1, 60)]).2, CLAP_PROCESS_SLEEP);
    // and back to the built-in one
    assert_eq!(choose(&p, None), Ok(()));
    assert_eq!((chosen(&p), name(&p, STOP).0, value(&p, STOP)), (None, "Principal 8'".into(), 1.0));
}

#[test]
fn a_refused_choice_changes_nothing_and_says_why() {
    let p = plugin();
    let other = item("refused", &sha('a'), &other_organ());
    let state = p.save().unwrap();
    let says = |result: Result<(), String>, why: &str| {
        let message = result.unwrap_err();
        assert!(message.contains(why), "{message}");
        assert_eq!((chosen(&p), p.save().unwrap()), (None, state.clone()));
    };
    says(choose_for(&p, c"voicing", FORMAT, Some(&other)), "picker");
    says(choose_for(&p, c"model", "org.example.other", Some(&other)), "type");
    let mut newer = other;
    newer.version = 2;
    says(choose(&p, Some(&newer)), "version 2");
    says(choose(&p, Some(&item("broken", &sha('b'), r#"{"format": "x", "id": "test.broken"}"#))), "unknown field");
    let mut renamed = other;
    renamed.id[0] = b'b' as _;
    says(choose(&p, Some(&renamed)), "its id is test.other");
    let sampled = sampled_organ(&sha('0'));
    says(choose(&p, Some(&item("no-sample", &sha('c'), &sampled))), "not installed");
    let mut gone = other;
    gone.path[1] = b'?' as _;
    says(choose(&p, Some(&gone)), "model.json");
}

#[test]
fn a_state_brings_back_the_organ_and_everything_drawn() {
    let other = item("state", &sha('a'), &other_organ());
    let mut p = plugin();
    choose(&p, Some(&other)).unwrap();
    let set = |id, value| Send::Param { time: 0, id, value };
    let values = [(STOP + 7, 0.0), (STOP + 6, 1.0), (params::COUPLER + 3, 1.0), (params::TREMULANT + 1, 1.0)];
    let values = values.into_iter().chain([(params::CRESCENDO, 40.0), (params::SHOE, 25.0), (params::TUNING, 415.0)]);
    let values: Vec<(u32, f64)> = values.chain([(STOP + 500, 1.0)]).collect();
    play(&mut p, BLOCK, &values.iter().map(|(id, v)| set(*id, *v)).collect::<Vec<_>>());
    let state = p.save().unwrap();
    assert_eq!(assets(&p), [format!("{FORMAT}:test.other")]);

    ITEMS.set(vec![other]);
    let mut q = plugin();
    assert!(q.load(&state));
    assert_eq!(q.main_thread(), RESCAN);
    assert_eq!(chosen(&q), Some(("test.other".into(), sha('a'))));
    values.iter().for_each(|(id, v)| assert_eq!(value(&q, *id), *v, "{id}"));
    assert_eq!(q.save().unwrap(), state, "saved again");
    let notes = [on(1, 60), on(2, 67)];
    assert_eq!(play(&mut p, 0, &[]).0, play(&mut q, 0, &[]).0);
    assert!(peak(&play(&mut q, 24000, &notes).0) > 0.005);
}

#[test]
fn a_state_finds_its_organ_by_the_hosts_rule() {
    let other = item("rule", &sha('a'), &other_organ());
    let p = plugin();
    choose(&p, Some(&other)).unwrap();
    let state = p.save().unwrap();
    let load = |items| {
        ITEMS.set(items);
        let mut q = plugin();
        assert!(q.load(&state));
        q
    };
    // the same contents under another id
    let renamed = item("renamed", &sha('a'), &other_organ().replace("test.other", "test.renamed"));
    let changed =
        other_organ().replace(r#""slot": 100, "id": "gt-principal-8""#, r#""slot": 0, "id": "gt-principal-8""#);
    let changed = item("changed", &sha('b'), &changed);
    let q = load(vec![changed, renamed]);
    assert_eq!(chosen(&q), Some(("test.renamed".into(), sha('a'))));
    // the same id with other contents: its stops may have moved, and stay drawn
    let q = load(vec![changed]);
    assert_eq!(chosen(&q), Some(("test.other".into(), sha('b'))));
    assert_eq!([value(&q, STOP + 7), value(&q, STOP), value(&q, STOP + 3)], [0.0, 1.0, 1.0]);
    // none: the built-in organ plays, and nothing is lost when the state is saved again
    let mut q = load(vec![]);
    assert_eq!(name(&q, STOP).0, "Principal 8'");
    assert!(peak(&play(&mut q, 24000, &[on(1, 60)]).0) > 0.001);
    assert_eq!(chosen(&q), Some(("test.other".into(), sha('a'))));
    ITEMS.set(vec![other]);
    let mut again = plugin();
    assert!(again.load(&q.save().unwrap()));
    assert_eq!((name(&again, STOP + 7).0, value(&again, STOP + 7)), ("Montre 8'".into(), 1.0));
}

#[test]
fn a_malformed_state_is_refused_and_changes_nothing() {
    let mut p = plugin();
    let state = p.save().unwrap();
    let write = |body: &[u8]| oscairn_plugin::write_state(1, [(params::VOLUME, -20.0)], body);
    let no_generals = br#"{"model":null,"drawn":[],"generals":3}"#;
    let bodies = [&b""[..], b"{}", b"[1]", br#"{"model":3,"drawn":[]}"#, br#"{"model":{"type":"x"},"drawn":[]}"#];
    for body in bodies.into_iter().chain([&no_generals[..]]) {
        assert!(!p.load(&write(body)), "{}", String::from_utf8_lossy(body));
        assert_eq!(p.save().unwrap(), state);
    }
    assert!(!p.load(b"not a state"));
    assert!(p.load(&write(br#"{"model":null,"drawn":[]}"#)));
    assert_eq!(value(&p, params::VOLUME), -20.0);
}

/// One stop, middle C on a sample with two loops.
fn sampled_organ(sample: &str) -> String {
    let info = r#"{"id": "test.sampled", "name": "Sampled"}"#;
    format!(
        r#"{{"format":"{FORMAT}","version":1,"info":{info},
        "chests":[{{"id":"c","capacity":400,"supply":2000}}],
        "divisions":[{{"id":"d","name":"Great","channel":1}}],
        "ranks":[{{"id":"r","source":"sampled","footage":8,"low":60,"high":60,"chest":"c","pipes":[{{"key":60,
          "attacks":[{{"sample":"{sample}","loops":[[2000,9000],[4000,20000]]}}],
          "releases":[{{"sample":"{sample}","start":29000}}]}}]}}],
        "stops":[{{"slot":0,"id":"s","name":"Flauto 8'","division":"d","ranks":[{{"rank":"r"}}]}}],"initial":["s"]}}"#
    )
}

#[test]
fn a_model_of_samples_plays_from_a_pack() {
    let pack = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/sweep.osp");
    let id = oscairn_sample_io::Pack::open(&pack).unwrap().samples().next().unwrap().0;
    let id = oscairn_sample_io::loader::hex(&id);
    SAMPLE.set(Some((id.clone(), pack)));
    let organ = item("sampled", &sha('d'), &sampled_organ(&id));
    let mut p = plugin();
    assert_eq!(choose(&p, Some(&organ)), Ok(()));
    assert_eq!(assets(&p), [format!("{FORMAT}:test.sampled"), format!("sample:{id}")]);
    // far longer than the recording's 30,000 frames
    let (sound, ..) = play(&mut p, 192_000, &[on(1, 60)]);
    assert!(peak(&sound[180_000..]) > 0.01);
    let (sound, ended, status) = play(&mut p, 9600, &[off(1, 60)]);
    assert!(peak(&sound[..480]) > 0.0);
    assert_eq!((ended.len(), status), (1, CLAP_PROCESS_SLEEP));
}

#[test]
fn hybrid_organ_shares_chest_coupler_tremulant_and_switches_live() {
    let pack = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/sweep.osp");
    let id = oscairn_sample_io::Pack::open(&pack).unwrap().samples().next().unwrap().0;
    let id = oscairn_sample_io::loader::hex(&id);
    SAMPLE.set(Some((id.clone(), pack)));

    let hybrid = format!(
        r#"{{"format":"{FORMAT}","version":1,"info":{{"id": "test.hybrid", "name": "Hybrid Organ"}},
        "enclosures":[{{"id":"box","name":"Swell Box","closed":{{"level":-18,"shelf_hz":900,"shelf":-12}}}}],
        "chests":[{{"id":"shared","capacity":300,"supply":1500,"enclosure":"box"}}],
        "divisions":[{{"id":"great","name":"Great","channel":1}},{{"id":"swell","name":"Swell","channel":2}}],
        "ranks":[
          {{"id":"sampled-8","source":"sampled","footage":8,"low":60,"high":60,"chest":"shared","pipes":[{{"key":60,
            "attacks":[{{"sample":"{id}","loops":[[2000,9000],[4000,20000]]}}],
            "releases":[{{"sample":"{id}","start":29000}}]}}]}},
          {{"id":"modeled-4","source":"modeled","footage":4,"low":36,"high":96,"chest":"shared","pipe":{{"kind":"flue",
            "harmonics":[[60,[0,-12,-24]]],"speaking":{{"ms":[[60,25]],"tilt":-6}},"release":[[60,80]]}}}}],
        "stops":[
          {{"slot":0,"id":"gt-sampled","name":"Flauto 8'","division":"great","ranks":[{{"rank":"sampled-8"}}]}},
          {{"slot":1,"id":"sw-modeled","name":"Octave 4'","division":"swell","ranks":[{{"rank":"modeled-4"}}]}}],
        "couplers":[{{"slot":0,"id":"sw-to-gt","name":"Swell to Great","from":"great","to":"swell"}}],
        "tremulants":[{{"slot":0,"id":"trem","name":"Main Tremulant","chests":["shared"],"rate":5.5,"depth":0.12}}],
        "initial":["gt-sampled","sw-modeled","sw-to-gt","trem"]}}"#
    );
    let organ = item("hybrid", &sha('e'), &hybrid);
    let mut p = plugin();
    // Hold middle C on built-in Oscairn, then switch live to the hybrid organ
    play(&mut p, 12000, &[on(1, 60)]);
    assert_eq!(choose(&p, Some(&organ)), Ok(()));
    assert_eq!(p.main_thread(), RESCAN);
    let (open_sound, ended, _) = play(&mut p, 36000, &[]);
    assert!(ended.is_empty());
    let open = peak(&open_sound[24000..]);
    assert!(open > 0.01, "expected hybrid sound under held key, got {open}");

    // Closing the swell shoe attenuates both the sampled and modeled ranks on the shared chest
    let set = |id, value| Send::Param { time: 0, id, value };
    let (closed_sound, ..) = play(&mut p, 36000, &[set(params::SHOE, 0.0)]);
    let closed = peak(&closed_sound[24000..]);
    assert!(closed < open * 0.35, "open={open}, closed={closed}");

    // Switch back to built-in Oscairn under held keys and release cleanly
    assert_eq!(choose(&p, None), Ok(()));
    p.main_thread();
    let (back, ..) = play(&mut p, 12000, &[]);
    assert!(peak(&back[6000..]) > 0.003);
    let (_, ended, status) = play(&mut p, 96000, &[off(1, 60)]);
    assert_eq!((ended.len(), status), (1, CLAP_PROCESS_SLEEP));
}

/// Every saved test state under `tests/states/<version>/*.state` opens cleanly, round-trips through
/// `state.save`, and renders finite, non-silent audio. The packages repository's `state-check` uses
/// these same files against published builds.
#[test]
fn saved_test_states_open_and_sound() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/states");
    let mut count = 0usize;
    for entry in std::fs::read_dir(&dir).expect("tests/states directory") {
        let vdir = entry.unwrap().path();
        if !vdir.is_dir() {
            continue;
        }
        let mut files: Vec<std::path::PathBuf> = std::fs::read_dir(&vdir)
            .unwrap()
            .map(|e| e.unwrap().path())
            .filter(|p| p.extension().and_then(|s| s.to_str()) == Some("state"))
            .collect();
        files.sort();
        for file in files {
            let bytes = std::fs::read(&file).unwrap();
            let mut p = plugin();
            assert!(p.load(&bytes), "failed to load {}", file.display());
            let again = p.save().unwrap();
            let mut p2 = plugin();
            assert!(p2.load(&again), "failed to reload saved state for {}", file.display());
            assert_eq!(p2.save().unwrap(), again, "re-saved round-trip mismatch for {}", file.display());
            let (audio, _, _) = play(&mut p, 12000, &[on(1, 60)]);
            let (audio2, _, _) = play(&mut p2, 12000, &[on(1, 60)]);
            assert!(audio.iter().all(|x| x.is_finite()), "non-finite audio for {}", file.display());
            assert!(peak(&audio) > 0.001, "silent audio for {} (peak={})", file.display(), peak(&audio));
            assert_eq!(audio, audio2, "audio diverged after re-save for {}", file.display());
            count += 1;
        }
    }
    assert!(count >= 3, "expected at least 3 saved test states, found {count}");
}

#[test]
fn instances_of_one_organ_report_its_shared_pipes_once() {
    use oscairn_plugin::sys::{oscairn_memory, oscairn_plugin_memory, OSCAIRN_EXT_MEMORY};
    // a rate of this test's own: the tests of a process share the pipes too
    let shared = |p: &oscairn_plugin::testing::Harness| {
        // SAFETY: the extension's own table type.
        let table = unsafe { p.extension::<oscairn_plugin_memory>(OSCAIRN_EXT_MEMORY) }.unwrap();
        let mut out = oscairn_memory::default();
        // SAFETY: the plugin's function and our structure, on this (the main) thread.
        assert!(unsafe { table.estimate.unwrap()(p.plugin(), 31_000.0, 256, &mut out) });
        assert!(out.context_bytes > 0);
        out.shared_bytes as usize
    };
    let (a, b) = (plugin(), plugin());
    let most = shared(&a);
    let made = classical_organ_core::Prepared::of(&Organ::built_in().into(), 31_000.0);
    assert!(made.bytes() <= most, "{} made, {most} estimated", made.bytes());
    assert_eq!([shared(&a), shared(&b), shared(&a)], [made.bytes(), 0, made.bytes()]);
    // with the first gone, or on another organ, the second reports them
    choose(&a, Some(&item("memory", &sha('a'), &other_organ().replace("\"footage\": 8,", "\"footage\": 7,")))).unwrap();
    assert_eq!(shared(&b), made.bytes());
    drop(a);
    assert_eq!(shared(&b), made.bytes());
}

fn press(i: u32) -> Send {
    Send::Param { time: 0, id: params::GENERAL + i, value: 1.0 }
}
/// The stops, couplers and tremulants that are on.
fn drawn(p: &oscairn_plugin::testing::Harness) -> Vec<u32> {
    let on = TABLE.iter().filter(|t| params::slot(t.id).is_some_and(|s| !matches!(s, params::Slot::Shoe(_))));
    on.map(|t| t.id).filter(|id| value(p, *id) == 1.0).collect()
}
/// [`other_organ`] with two General pistons.
fn organ_with_generals() -> String {
    let generals = r#""generals": [["gt-flute-8", "sw-gt-8"], ["gt-trumpet-8", "sw-tremulant"]], "initial""#;
    other_organ().replacen("\"initial\"", generals, 1)
}

/// Draws the switches `on` alone, with Set on, and presses General `i`.
fn set_piston(p: &mut oscairn_plugin::testing::Harness, i: u32, on: &[u32]) {
    let put = |id: u32, value| Send::Param { time: 0, id, value };
    let mut events: Vec<Send> = drawn(p).into_iter().map(|id| put(id, 0.0)).collect();
    events.extend(on.iter().map(|id| put(*id, 1.0)));
    events.extend([put(params::SET, 1.0), press(i)]);
    play(p, BLOCK, &events);
}

#[test]
fn set_and_a_general_keep_what_is_drawn_in_the_sound() {
    let organ = item("set", &sha('a'), &organ_with_generals());
    let mut p = plugin();
    choose(&p, Some(&organ)).unwrap();
    p.main_thread();
    let mine = [params::TREMULANT, params::COUPLER + 1, STOP + 5, STOP + 7];
    DIRTY.set(0);
    set_piston(&mut p, 0, &mine);
    assert_eq!(drawn(&p), mine, "what is drawn stays");
    assert_eq!([params::SET, params::GENERAL].map(|id| value(&p, id)), [0.0, 0.0], "Set goes off by itself");
    assert_eq!((p.main_thread(), DIRTY.get()), (CLAP_PARAM_RESCAN_VALUES, 1), "the host is told");
    // one the organ leaves blank, and one with nothing drawn
    set_piston(&mut p, 9, &[STOP + 3]);
    set_piston(&mut p, 8, &[]);
    let check = |p: &mut oscairn_plugin::testing::Harness, what: &str| {
        // the second is the organ's own, and General 5 is blank
        let own = vec![params::TREMULANT, STOP + 6];
        for (i, wanted) in [(0, mine.to_vec()), (1, own.clone()), (4, own), (9, vec![STOP + 3]), (8, vec![])] {
            play(p, BLOCK, &[press(i)]);
            assert_eq!(drawn(p), wanted, "{what}: General {}", i + 1);
        }
    };
    check(&mut p, "set");
    // a state never opens with Set on
    play(&mut p, BLOCK, &[Send::Param { time: 0, id: params::SET, value: 1.0 }]);
    let state = p.save().unwrap();
    ITEMS.set(vec![organ]);
    let mut q = plugin();
    assert!(q.load(&state));
    assert_eq!(value(&q, params::SET), 0.0);
    check(&mut q, "loaded");
    // the pistons are the sound's: another state leaves none behind
    assert!(q.load(&plugin().save().unwrap()));
    set_piston(&mut q, 1, &[STOP + 1]);
    play(&mut q, BLOCK, &[press(0)]);
    assert_eq!(drawn(&q), [STOP + 1], "the built-in organ has no General 1");
    // set again
    set_piston(&mut p, 0, &[STOP + 1]);
    play(&mut p, BLOCK, &[press(1), press(0)]);
    assert_eq!(drawn(&p), [STOP + 1]);
}

#[test]
fn pistons_set_by_hand_are_saved_by_name_and_only_when_there_are_any() {
    let body = |p: &oscairn_plugin::testing::Harness| -> serde_json::Value {
        let state = p.save().unwrap();
        serde_json::from_slice(oscairn_plugin::read_state(&state).unwrap().unwrap().body).unwrap()
    };
    let organ = item("names", &sha('a'), &organ_with_generals());
    let mut p = plugin();
    choose(&p, Some(&organ)).unwrap();
    assert_eq!(body(&p).get("generals"), None);
    set_piston(&mut p, 2, &[params::COUPLER, STOP + 7]);
    let saved =
        serde_json::json!([null, null, ["gt-principal-8", "sw-gt-8"], null, null, null, null, null, null, null]);
    assert_eq!(body(&p)["generals"], saved);
    let state = p.save().unwrap();
    // the organ's stop has moved to another slot since
    let moved = organ_with_generals().replace(r#""slot": 100"#, r#""slot": 0"#);
    ITEMS.set(vec![item("names-moved", &sha('b'), &moved)]);
    let mut q = plugin();
    assert!(q.load(&state));
    play(&mut q, BLOCK, &[press(0), press(2)]);
    assert_eq!(drawn(&q), [params::COUPLER, STOP]);
    // the organ is not installed: its pistons are kept for when it is
    ITEMS.set(vec![]);
    let mut q = plugin();
    assert!(q.load(&state));
    assert_eq!(body(&q)["generals"], saved);
    ITEMS.set(vec![organ]);
    let mut again = plugin();
    assert!(again.load(&q.save().unwrap()));
    play(&mut again, BLOCK, &[press(0), press(2)]);
    assert_eq!(drawn(&again), [params::COUPLER, STOP + 7]);
    // choosing an organ is a fresh start, before the next block and after it
    choose(&p, Some(&item("names-other", &sha('c'), &organ_with_generals()))).unwrap();
    assert_eq!(body(&p).get("generals"), None);
    let initial = drawn(&p);
    play(&mut p, BLOCK, &[press(2)]);
    assert_eq!((drawn(&p), body(&p).get("generals")), (initial, None));
    play(&mut p, BLOCK, &[press(0)]);
    assert_eq!(drawn(&p), [params::COUPLER, STOP], "the organ's own");
}

#[test]
fn a_general_piston_draws_its_registration_and_puts_the_rest_in() {
    let organ = item("generals", &sha('a'), &organ_with_generals());
    let mut p = plugin();
    choose(&p, Some(&organ)).unwrap();
    p.main_thread();
    let (flute, _, _) = play(&mut p, 24000, &[press(0), on(1, 60)]);
    assert!(peak(&flute[12000..]) > 0.003, "{}", peak(&flute[12000..]));
    assert_eq!(drawn(&p), [params::COUPLER, STOP]);
    DIRTY.set(0);
    assert_eq!((p.main_thread(), DIRTY.get()), (CLAP_PARAM_RESCAN_VALUES, 1), "the host is told");
    // under a held key, by hand on top, and pressed again
    play(&mut p, 4800, &[press(1), Send::Param { time: 9, id: STOP + 5, value: 1.0 }]);
    assert_eq!(drawn(&p), [params::TREMULANT, STOP + 5, STOP + 6]);
    play(&mut p, 4800, &[press(1)]);
    assert_eq!(drawn(&p), [params::TREMULANT, STOP + 6]);
    assert_eq!(value(&p, params::GENERAL + 1), 0.0, "a piston springs back");
    // one the organ leaves blank
    play(&mut p, 4800, &[press(9)]);
    assert_eq!(drawn(&p), [params::TREMULANT, STOP + 6]);
    // what it drew is what is saved
    ITEMS.set(vec![organ]);
    let mut q = plugin();
    assert!(q.load(&p.save().unwrap()));
    assert_eq!(drawn(&q), [params::TREMULANT, STOP + 6]);
}

#[test]
#[ignore = "regenerates tests/states/0.1.0/*.state"]
fn generate_0_1_0_states() {
    let out = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/states/0.1.0");
    std::fs::create_dir_all(&out).unwrap();
    let set = |id, value| Send::Param { time: 0, id, value };
    let cases: &[(&str, &[Send])] = &[
        ("default-oscairn.state", &[]),
        (
            "full-great-coupled.state",
            &[set(STOP, 1.0), set(STOP + 1, 1.0), set(STOP + 2, 1.0), set(params::COUPLER, 1.0)],
        ),
        (
            "swell-tremulant.state",
            &[set(STOP + 32, 1.0), set(params::COUPLER, 1.0), set(params::TREMULANT, 1.0), set(params::SHOE, 0.7)],
        ),
    ];
    for (name, events) in cases {
        let mut p = plugin();
        if !events.is_empty() {
            play(&mut p, BLOCK, events);
        }
        let bytes = p.save().unwrap();
        std::fs::write(out.join(name), bytes).unwrap();
    }
}

#[test]
fn the_voice_budget_reports_each_notes_pipes_and_keeps_them_within_its_limit() {
    use oscairn_plugin::sys::{oscairn_plugin_voice_budget, oscairn_voice_budget_note, OSCAIRN_EXT_VOICE_BUDGET};
    let mut p = plugin();
    // SAFETY: the extension's own table type.
    let budget = *unsafe { p.extension::<oscairn_plugin_voice_budget>(OSCAIRN_EXT_VOICE_BUDGET) }.unwrap();
    let report = |p: &oscairn_plugin::testing::Harness| {
        let (mut cost, mut notes) = (0.0, [oscairn_voice_budget_note::default(); 8]);
        // SAFETY: the plugin's calls, between blocks on this thread.
        let (n, m) = unsafe {
            (
                budget.active_voices.unwrap()(p.plugin(), &mut cost),
                budget.notes.unwrap()(p.plugin(), notes.as_mut_ptr(), 8),
            )
        };
        (n, notes[..m as usize].to_vec())
    };
    play(&mut p, 4800, &[on(1, 60), on(2, 64), on(3, 67)]);
    let (pipes, notes) = report(&p);
    assert_eq!(notes.iter().map(|n| (n.note_id, n.key)).collect::<Vec<_>>(), [(1, 60), (2, 64), (3, 67)]);
    assert!(notes.iter().all(|n| n.voices > 0 && n.loudness > 0.5), "{notes:?}");
    assert_eq!(pipes, notes.iter().map(|n| n.voices).sum::<u32>());
    // SAFETY: as above.
    unsafe { budget.set_limits.unwrap()(p.plugin(), 2, std::ptr::null(), 0) };
    play(&mut p, 4800, &[]);
    let (pipes, notes) = report(&p);
    assert!(pipes <= 2 && notes.iter().map(|n| n.voices).sum::<u32>() <= 2, "{pipes}: {notes:?}");
}

/// The pipes a plugin says sound.
fn pipes(p: &oscairn_plugin::testing::Harness) -> u32 {
    use oscairn_plugin::sys::{oscairn_plugin_voice_budget, OSCAIRN_EXT_VOICE_BUDGET};
    // SAFETY: the extension's own table type and call, between blocks on this thread.
    unsafe {
        let budget = p.extension::<oscairn_plugin_voice_budget>(OSCAIRN_EXT_VOICE_BUDGET).unwrap();
        budget.active_voices.unwrap()(p.plugin(), &mut 0.0)
    }
}
/// As a host does: before a block.
fn limit(p: &oscairn_plugin::testing::Harness, pipes: u32) {
    use oscairn_plugin::sys::{oscairn_plugin_voice_budget, OSCAIRN_EXT_VOICE_BUDGET};
    // SAFETY: as in `pipes`.
    unsafe {
        let budget = p.extension::<oscairn_plugin_voice_budget>(OSCAIRN_EXT_VOICE_BUDGET).unwrap();
        budget.set_limits.unwrap()(p.plugin(), pipes, std::ptr::null(), 0);
    }
}

#[test]
fn a_general_pressed_on_the_rodgers_790c_plays_whole_from_the_first_note() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../Models/chapel/Rodgers 790C.oorgan-model/model.json");
    let model = item("rodgers", &sha('a'), &std::fs::read_to_string(path).unwrap());
    let organ = || {
        let mut p = plugin();
        choose(&p, Some(&model)).unwrap();
        play(&mut p, BLOCK, &[Send::Param { time: 0, id: params::BASS_COUPLER, value: 1.0 }]);
        p.main_thread();
        p
    };
    let chord = |id: i32| [on(id, 43), on(id + 1, 55), on(id + 2, 62), on(id + 3, 67)];
    let lift = |id: i32| [off(id, 43), off(id + 1, 55), off(id + 2, 62), off(id + 3, 67)];
    let general = |i: u32, notes: &[Send]| [&[press(i)], notes].concat();
    let mut p = organ();
    play(&mut p, BLOCK, &general(9, &chord(1)));
    let whole = pipes(&p);
    assert!(whole > 60, "{whole}");
    // the General pressed under the chord
    let mut p = organ();
    play(&mut p, 24000, &general(3, &chord(1)));
    assert!(pipes(&p) < whole / 2);
    play(&mut p, BLOCK, &[press(9)]);
    assert!(pipes(&p) >= whole);
    play(&mut p, 192_000, &[]);
    assert_eq!(pipes(&p), whole);
    // in the block that lets the old chord go, the new one struck in the next
    play(&mut p, BLOCK, &general(3, &lift(1)));
    play(&mut p, BLOCK, &general(9, &chord(5)));
    assert!(pipes(&p) >= whole);
    play(&mut p, 192_000, &[]);
    assert_eq!(pipes(&p), whole);
    // while the plugin sleeps
    let (_, _, status) = play(&mut p, 192_000, &lift(5));
    assert_eq!((status, pipes(&p)), (CLAP_PROCESS_SLEEP, 0));
    play(&mut p, BLOCK, &[press(3)]);
    p.main_thread();
    play(&mut p, BLOCK, &general(9, &chord(9)));
    assert_eq!(pipes(&p), whole);
    // a limit set too low as the chord comes, which the host then raises
    play(&mut p, 192_000, &lift(9));
    limit(&p, 6);
    play(&mut p, BLOCK, &chord(13));
    assert_eq!(pipes(&p), 6);
    limit(&p, 200);
    play(&mut p, BLOCK, &[]);
    assert_eq!(pipes(&p), whole);
}

#[test]
fn activate_rejects_invalid_sample_rates() {
    for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, 0.0, -48_000.0, 7999.0, 768_001.0] {
        assert!(plugin_at_rate(bad).is_err(), "activate must reject rate {bad}");
    }
    for ok in [8000.0, 48_000.0, 768_000.0] {
        assert!(plugin_at_rate(ok).is_ok(), "activate must accept rate {ok}");
    }
}

#[test]
fn fast_setlist_chokes_and_midi_all_off_under_couplers_leave_zero_stuck_pipes() {
    let set = |id, value| Send::Param { time: 0, id, value };
    let couplers = [
        set(params::COUPLER, 1.0),
        set(params::BASS_COUPLER, 1.0),
        set(params::MELODY_COUPLER, 1.0),
        set(params::TUTTI, 1.0),
    ];

    // 1. Wildcard CLAP_EVENT_NOTE_CHOKE (id: -1, key: -1) under held chord + couplers + Tutti
    {
        let mut p = plugin();
        play(&mut p, 12000, &couplers);
        play(&mut p, 12000, &[on(1, 48), on(2, 60), on(3, 64), on(4, 72)]);
        assert!(pipes(&p) > 20, "expected coupled pipes sounding, got {}", pipes(&p));
        let (sound, ended, status) = play(&mut p, 960, &[Send::Choke { time: 0, id: -1, key: -1 }]);
        assert!(peak(&sound[480..]) < 1e-4, "wildcard choke tail {}", peak(&sound[480..]));
        assert_eq!((ended.len(), status, pipes(&p)), (4, CLAP_PROCESS_SLEEP, 0));
    }

    // 2. Per-key choke (both held and already releasing) while another key stays held
    {
        let mut p = plugin();
        play(&mut p, 12000, &couplers);
        play(&mut p, 12000, &[on(1, 48), on(2, 60), on(3, 72)]);
        let before = pipes(&p);
        assert!(before > 15);
        // Release key 48 normally (enters long tail), then choke both key 48 (releasing) and key 72 (held)
        play(&mut p, BLOCK, &[off(1, 48)]);
        let (_, ended, status) =
            play(&mut p, 960, &[Send::Choke { time: 0, id: 1, key: 48 }, Send::Choke { time: 0, id: 3, key: 72 }]);
        let mut ids: Vec<i32> = ended.iter().map(|e| e.0).collect();
        ids.sort();
        assert_eq!(ids, vec![1, 3], "both choked notes must end within 20ms");
        assert_eq!(status, CLAP_PROCESS_CONTINUE, "held key 60 keeps playing");
        assert!(pipes(&p) > 0 && pipes(&p) < before);
        // Now choke the last held key
        let (sound, ended, status) = play(&mut p, 960, &[Send::Choke { time: 0, id: 2, key: 60 }]);
        assert!(peak(&sound[480..]) < 1e-4);
        assert_eq!((ended.len(), status, pipes(&p)), (1, CLAP_PROCESS_SLEEP, 0));
    }

    // 3. MIDI CC 120 (All Sound Off) and CC 123 (All Notes Off) under held chord + couplers
    for (cc, wait_frames) in [(120u8, 960usize), (123u8, 192_000usize)] {
        let mut p = plugin();
        play(&mut p, 12000, &couplers);
        play(&mut p, 12000, &[on(1, 48), on(2, 60), on(3, 67)]);
        assert!(pipes(&p) > 15);
        let (sound, ended, status) = play(&mut p, wait_frames, &[Send::Midi { time: 0, data: [0xb0, cc, 0] }]);
        if cc == 120 {
            assert!(peak(&sound[480..]) < 1e-4, "CC 120 tail {}", peak(&sound[480..]));
        }
        assert_eq!((ended.len(), status, pipes(&p)), (3, CLAP_PROCESS_SLEEP, 0), "CC {cc} left stuck pipes");
    }
}

#[test]
fn nan_inf_params_and_malformed_state_rollback_stay_clean() {
    let mut p = plugin();
    let set = |id, value| Send::Param { time: 0, id, value };
    play(&mut p, 4800, &[on(1, 60)]);
    // Non-finite parameter values must be ignored cleanly and never poison output.
    let bad_events = [
        set(params::VOLUME, f64::NAN),
        set(params::TUNING, f64::INFINITY),
        set(params::CRESCENDO, f64::NEG_INFINITY),
        set(params::SHOE, f64::NAN),
        set(params::FLEXIBILITY, f64::INFINITY),
    ];
    let (sound, _, _) = play(&mut p, 1024, &bad_events);
    assert!(sound.iter().all(|x| x.is_finite()));

    // Malformed state must fail load and leave the existing state untouched.
    let before = p.save().unwrap();
    for bad in [&b""[..], b"not-a-state", b"{\"model\":\"bad\"}"] {
        assert!(!p.load(bad));
    }
    assert_eq!(p.save().unwrap(), before);
}
