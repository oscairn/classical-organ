// SPDX-License-Identifier: AGPL-3.0-or-later
//! `process` allocates and frees nothing: not for notes and stops, and not when the organ changes under them.
mod common;
use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;

use common::*;
use oscairn_classical_organ::params;
use oscairn_plugin::testing::Send;

struct Counting;
thread_local!(static CALLS: Cell<usize> = const { Cell::new(0) });

// SAFETY: the system's allocator, counted.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        CALLS.with(|c| c.set(c.get() + 1));
        // SAFETY: the caller's.
        unsafe { System.alloc(l) }
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        CALLS.with(|c| c.set(c.get() + 1));
        // SAFETY: the caller's.
        unsafe { System.dealloc(p, l) }
    }
}
#[global_allocator]
static COUNTING: Counting = Counting;

#[test]
fn process_allocates_nothing() {
    let other = item("no-alloc", &sha('a'), &other_organ());
    let mut p = plugin();
    let mut out = [vec![0.0; BLOCK], vec![0.0; BLOCK]];
    let mut calls = 0;
    for i in 0..4000i32 {
        if i % 500 == 250 {
            choose(&p, (i % 1000 == 250).then_some(&other)).unwrap();
            p.main_thread();
        }
        let key = 36 + (i * 7 % 61) as i16;
        let stop = Send::Param { time: 9, id: 1000 + (i * 5 % 110) as u32, value: f64::from(i % 2) };
        let set = Send::Param { time: 20, id: params::SET, value: f64::from(i % 3 == 0) };
        let general = Send::Param { time: 20, id: params::GENERAL + (i % 10) as u32, value: f64::from(i % 7 == 0) };
        let events = [
            on(i, key),
            stop,
            set,
            general,
            Send::NoteOff { time: 64, id: i - 20, key: 36 + ((i - 20) * 7 % 61) as i16 },
        ];
        let before = CALLS.with(Cell::get);
        p.process(&mut [], &mut out, &events);
        calls += CALLS.with(Cell::get) - before;
        if i % 50 == 0 {
            p.main_thread(); // frees the organ that went
        }
    }
    assert_eq!(calls, 0);
}

#[test]
fn process_allocates_nothing_while_streaming() {
    use classical_organ_convert::pack::PackBuilder;
    use classical_organ_core::document::FORMAT;
    use std::path::Path;

    // Build a > 64 MiB PCM pack (17 distinct 4 MiB stereo samples) to engage the disk streamer.
    let mut builder = PackBuilder::new("no-alloc-stream");
    let mut attack_pcm = Vec::with_capacity(48_000 * 2);
    for i in 0..48_000 {
        let s = (12000.0 * (std::f64::consts::TAU * 480.0 * i as f64 / 48000.0).sin()) as i16;
        attack_pcm.push(s);
        attack_pcm.push(s);
    }
    let attack_id = builder.add(&attack_pcm, 2, 48000).unwrap();
    let mut filler = vec![0i16; 1_000_000 * 2];
    let mut filler_ids = Vec::new();
    for k in 1..=17i16 {
        filler.fill(k);
        filler_ids.push(builder.add(&filler, 2, 48000).unwrap());
    }
    let pack_path = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("no-alloc-stream-{}.osp", std::process::id()));
    builder.write_to(&pack_path).unwrap();

    // Only key 60 needs to resolve at offset 4096? Use a pack where key 60 is first, or register all via model.
    // `common::SAMPLE` resolves one sample; instead test core `Engine::with_streams` + `Streamer` directly on the
    // audio thread with `COUNTING` active!
    let mut pipes_json = format!(
        r#"{{"key":60,"attacks":[{{"sample":"{attack_id}","loops":[[12000,24000]]}}],"releases":[{{"sample":"{attack_id}","start":28000}}]}}"#
    );
    for (idx, fid) in filler_ids.iter().enumerate() {
        pipes_json
            .push_str(&format!(r#",{{"key":{},"attacks":[{{"sample":"{fid}","loops":[[12000,24000]]}}]}}"#, 61 + idx));
    }
    let doc = format!(
        r#"{{"format":"{FORMAT}","version":1,"info":{{"id":"test.no-alloc-stream","name":"NoAllocStream"}},
        "chests":[{{"id":"c","capacity":100000,"supply":1000000}}],
        "divisions":[{{"id":"d","name":"Great","channel":1}}],
        "ranks":[{{"id":"r","source":"sampled","footage":8,"low":60,"high":{},"chest":"c","pipes":[{pipes_json}]}}],
        "stops":[{{"slot":0,"id":"s","name":"Principal 8'","division":"d","ranks":[{{"rank":"r"}}]}}],"initial":["s"]}}"#,
        60 + filler_ids.len()
    );
    let organ = std::sync::Arc::new(classical_organ_core::Organ::read(&doc).unwrap());
    let pack = oscairn_sample_io::Pack::open(&pack_path).unwrap();
    let names = organ.samples();
    let records: Vec<_> = names
        .iter()
        .map(|id| {
            let want = oscairn_sample_io::loader::parse_id(id.as_bytes()).unwrap();
            pack.samples().find(|(sid, _)| *sid == want).unwrap().1.check().unwrap()
        })
        .collect();
    let mut decoder = oscairn_sample_io::pack::Decoder::new();
    let head = 12_000u32;
    let views: Vec<_> = organ
        .sample_regions()
        .into_iter()
        .map(|reg| {
            let rec = &records[reg.sample];
            let info = rec.info();
            let frames = info.frames - reg.start;
            let c = info.channels as usize;
            let mut buf = vec![
                0i16;
                (oscairn_sample_playback::view::GUARD_PRE as usize
                    + head as usize
                    + oscairn_sample_playback::view::OVERREAD as usize)
                    * c
            ];
            rec.read(
                reg.start,
                &mut buf[oscairn_sample_playback::view::GUARD_PRE as usize * c..][..head as usize * c],
                &mut decoder,
            )
            .unwrap();
            let v = oscairn_sample_playback::SampleView::new(
                std::sync::Arc::new(buf),
                frames,
                head,
                info.channels as u8,
                info.rate as f32,
            )
            .unwrap();
            match reg.looped {
                Some((start, end)) => {
                    let l = oscairn_sample_playback::view::Loop { start, end };
                    v.with_loop(l, None).unwrap().with_stream(std::sync::Arc::new(
                        oscairn_sample_io::streamer::Frames {
                            record: rec.clone(),
                            start: reg.start,
                            head,
                            stop: end,
                            looped: Some(l),
                            tail: false,
                        },
                    ))
                }
                None => v.with_stream(std::sync::Arc::new(oscairn_sample_io::streamer::Frames {
                    record: rec.clone(),
                    start: reg.start,
                    head,
                    stop: frames,
                    looped: None,
                    tail: true,
                })),
            }
        })
        .collect();
    let (streamer, streams) = oscairn_sample_io::Streamer::new().unwrap();
    let mut engine = classical_organ_core::Engine::with_streams(organ, views, Some(streams), 48000.0).unwrap();
    let (mut l, mut r) = ([0.0f32; BLOCK], [0.0f32; BLOCK]);

    let before = CALLS.with(Cell::get);
    engine.held[0] = 1 << 60;
    for i in 0..500 {
        if i == 300 {
            engine.held[0] = 0;
        }
        if i == 450 {
            engine.held[0] = 1 << 60;
            engine.cut = true;
        }
        engine.render(&mut l, &mut r);
        if engine.take_wake() {
            streamer.wake();
        }
    }
    let after = CALLS.with(Cell::get);
    assert_eq!(after - before, 0, "streaming audio thread must allocate nothing");
}

#[test]
fn ring_stealing_allocates_nothing() {
    use classical_organ_convert::pack::PackBuilder;
    use classical_organ_core::document::FORMAT;
    use std::path::Path;

    let mut builder = PackBuilder::new("no-alloc-steal");
    let mut attack_pcm = Vec::with_capacity(48_000 * 2);
    for i in 0..48_000 {
        let s = (12000.0 * (std::f64::consts::TAU * 440.0 * i as f64 / 48000.0).sin()) as i16;
        attack_pcm.push(s);
        attack_pcm.push(s);
    }
    let mut release_pcm = Vec::with_capacity(24_000 * 2);
    for i in 0..24_000 {
        let s = (9000.0 * (std::f64::consts::TAU * 220.0 * i as f64 / 48000.0).sin()) as i16;
        release_pcm.push(s);
        release_pcm.push(s);
    }
    let attack_id = builder.add(&attack_pcm, 2, 48000).unwrap();
    let release_id = builder.add(&release_pcm, 2, 48000).unwrap();
    let pack_path = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("no-alloc-steal-{}.osp", std::process::id()));
    builder.write_to(&pack_path).unwrap();

    let pipes_json: Vec<String> = (48..72)
        .map(|key| {
            format!(
                r#"{{"key":{key},"attacks":[{{"sample":"{attack_id}","loops":[[12000,36000]]}}],"releases":[{{"sample":"{release_id}"}}]}}"#
            )
        })
        .collect();
    let doc = format!(
        r#"{{"format":"{FORMAT}","version":1,"info":{{"id":"test.no-alloc-steal","name":"NoAllocSteal"}},
        "chests":[{{"id":"c","capacity":100000,"supply":1000000}}],
        "divisions":[{{"id":"d","name":"Great","channel":1}}],
        "ranks":[{{"id":"r","source":"sampled","footage":8,"low":48,"high":71,"chest":"c","pipes":[{}]}}],
        "stops":[{{"slot":0,"id":"s","name":"Principal 8'","division":"d","ranks":[{{"rank":"r"}}]}}],"initial":["s"]}}"#,
        pipes_json.join(",")
    );
    let organ = std::sync::Arc::new(classical_organ_core::Organ::read(&doc).unwrap());
    let pack = oscairn_sample_io::Pack::open(&pack_path).unwrap();
    let names = organ.samples();
    let records: Vec<_> = names
        .iter()
        .map(|id| {
            let want = oscairn_sample_io::loader::parse_id(id.as_bytes()).unwrap();
            pack.samples().find(|(sid, _)| *sid == want).unwrap().1.check().unwrap()
        })
        .collect();
    let mut decoder = oscairn_sample_io::pack::Decoder::new();
    let head = 12_000u32;
    let views: Vec<_> = organ
        .sample_regions()
        .into_iter()
        .map(|reg| {
            let rec = &records[reg.sample];
            let info = rec.info();
            let frames = info.frames - reg.start;
            let c = info.channels as usize;
            let mut buf = vec![
                0i16;
                (oscairn_sample_playback::view::GUARD_PRE as usize
                    + head as usize
                    + oscairn_sample_playback::view::OVERREAD as usize)
                    * c
            ];
            rec.read(
                reg.start,
                &mut buf[oscairn_sample_playback::view::GUARD_PRE as usize * c..][..head as usize * c],
                &mut decoder,
            )
            .unwrap();
            let v = oscairn_sample_playback::SampleView::new(
                std::sync::Arc::new(buf),
                frames,
                head,
                info.channels as u8,
                info.rate as f32,
            )
            .unwrap();
            match reg.looped {
                Some((start, end)) => {
                    let l = oscairn_sample_playback::view::Loop { start, end };
                    v.with_loop(l, None).unwrap().with_stream(std::sync::Arc::new(
                        oscairn_sample_io::streamer::Frames {
                            record: rec.clone(),
                            start: reg.start,
                            head,
                            stop: end,
                            looped: Some(l),
                            tail: false,
                        },
                    ))
                }
                None => v.with_stream(std::sync::Arc::new(oscairn_sample_io::streamer::Frames {
                    record: rec.clone(),
                    start: reg.start,
                    head,
                    stop: frames,
                    looped: None,
                    tail: true,
                })),
            }
        })
        .collect();

    // Small 16-ring pool with 24 pipes playing & releasing: forces ring stealing & pending-stream handoff.
    let (streamer, streams) = oscairn_sample_io::Streamer::with_capacity(16).unwrap();
    let mut engine = classical_organ_core::Engine::with_streams(organ, views, Some(streams), 48_000.0).unwrap();
    let (mut l, mut r) = ([0.0f32; BLOCK], [0.0f32; BLOCK]);

    let before = CALLS.with(Cell::get);
    let mut chord16 = 0u128;
    for k in 48..64 {
        chord16 |= 1u128 << k;
    }
    engine.held[0] = chord16;
    for i in 0..450 {
        if i == 120 {
            // Release 12 notes (keys 48..60) into streamed tails while keeping 4 held.
            engine.held[0] = 0b1111u128 << 60;
        }
        if i == 170 {
            // Press 8 new notes (keys 64..72) while 12 are releasing + 4 held (24 on 16 rings).
            engine.held[0] = 0b1111_1111_1111u128 << 60;
        }
        if i == 300 {
            // Hold all 24 notes simultaneously (forces held-voice stealing).
            engine.held[0] = ((1u128 << 24) - 1) << 48;
        }
        if i == 380 {
            engine.held[0] = 0;
        }
        engine.render(&mut l, &mut r);
        if engine.take_wake() {
            streamer.wake();
        }
    }
    let after = CALLS.with(Cell::get);
    assert_eq!(after - before, 0, "ring-stealing audio thread must allocate nothing");
}
