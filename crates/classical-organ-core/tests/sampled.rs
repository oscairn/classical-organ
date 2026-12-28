// SPDX-License-Identifier: AGPL-3.0-or-later
//! Sampled ranks, on made-up recordings: several loops, attacks by silence, releases by hold time, and modeled ranks
//! beside them.
mod common;
use std::sync::Arc;

use classical_organ_core::{Engine, Organ};
use common::*;
use oscairn_sample_playback::SampleView;

const HZ: f64 = 480.0; // 100 frames a cycle

/// `frames` of a tone at `level`; every loop of whole cycles joins without a step.
fn tone(frames: usize, level: f64) -> Vec<i16> {
    let x = |i: usize| level * (std::f64::consts::TAU * HZ * i as f64 / 48000.0).sin();
    (0..frames).map(|i| x(i) as i16).collect()
}

/// Sample ids that sort as they are numbered.
fn id(n: usize) -> String {
    format!("{n:064x}")
}

/// One key (69) on one stop, and a modeled stop beside it.
fn engine(pipe: &str, audio: &[Vec<i16>], rate: f32) -> Result<Engine, String> {
    let text = format!(
        r#"{{"format":"org.oscairn.classical-organ.model","version":1,"info":{{"id":"sampled","name":"Sampled"}},
        "chests":[{{"id":"c","capacity":100000,"supply":1000000}}],
        "divisions":[{{"id":"d","name":"Great","channel":1}}],
        "ranks":[
          {{"id":"s","source":"sampled","footage":8,"low":69,"high":69,"chest":"c","pipes":[{{"key":69,{pipe}}}]}},
          {{"id":"m","source":"modeled","footage":4,"low":36,"high":96,"chest":"c","pipe":{{"kind":"flue",
            "harmonics":[[60,[0]]],"speaking":{{"ms":[[60,20]],"tilt":0}},"release":[[60,30]]}}}}],
        "stops":[{{"slot":0,"id":"s","name":"Sampled 8'","division":"d","ranks":[{{"rank":"s"}}]}},
          {{"slot":1,"id":"m","name":"Modeled 4'","division":"d","ranks":[{{"rank":"m"}}]}}],"initial":["s"]}}"#
    )
    .replace("ID0", &id(0))
    .replace("ID1", &id(1))
    .replace("ID2", &id(2))
    .replace("ID3", &id(3));
    let organ = Arc::new(Organ::read(&text)?);
    let views = audio.iter().map(|a| SampleView::whole(a, 1, 48000.0).unwrap()).collect();
    Engine::new(organ, views, rate)
}

#[test]
fn a_held_pipe_plays_round_all_its_loops_without_a_step() {
    let loops = r#""attacks":[{"sample":"ID0","loops":[[1000,2000],[3000,3700],[5000,9000]]}]"#;
    let mut e = engine(loops, &[tone(9000, 16000.0)], RATE).unwrap();
    press(&mut e, 0, &[69]);
    let (l, _) = render(&mut e, 480_000);
    assert_eq!(e.active(), 1);
    // a sine's largest step, and no larger one at any jump
    let step = l.windows(2).fold(0.0f32, |m, w| m.max((w[1] - w[0]).abs()));
    let most = 16000.0 / 32768.0 * std::f32::consts::TAU / 100.0;
    assert!(step < 1.02 * most, "{step} over {most}");
    assert!((pitch(&l[400_000..], HZ, 20.0, RATE) / HZ - 1.0).abs() < 1e-3);
}

/// Parts at levels of their own tell which loops play: the last part only the longest, the second the two longer.
#[test]
fn every_loop_is_drawn() {
    let mut pcm = tone(1000, 4000.0);
    pcm.extend(tone(1000, 8000.0));
    pcm.extend(tone(1000, 16000.0));
    let loops = r#""attacks":[{"sample":"ID0","loops":[[0,1000],[0,2000],[0,3000]]}]"#;
    let mut e = engine(loops, &[pcm], RATE).unwrap();
    press(&mut e, 0, &[69]);
    let (l, _) = render(&mut e, 200_000);
    let mut heard = [0; 3];
    for part in l.chunks_exact(1000) {
        let p = peak(part) * 32768.0;
        heard[if p < 5000.0 {
            0
        } else if p < 10000.0 {
            1
        } else {
            2
        }] += 1;
    }
    // 100 passes of the first part or so, two thirds of them on into the second, one third into the last
    let share = |i: usize| f64::from(heard[i]) / f64::from(heard[0]);
    assert!((share(1) - 0.67).abs() < 0.15 && (share(2) - 0.33).abs() < 0.15, "{heard:?}");
}

/// Three releases told apart by level: below, at and above each limit.
#[test]
fn the_release_follows_how_long_the_key_was_held() {
    let pipe = r#""attacks":[{"sample":"ID0","loops":[[1000,2000]]}],
        "releases":[{"sample":"ID1","max_hold_ms":100},{"sample":"ID2","max_hold_ms":500},{"sample":"ID3"}]"#;
    let audio = [tone(2000, 8000.0), tone(9600, 1000.0), tone(9600, 2000.0), tone(9600, 4000.0)];
    let mut e = engine(pipe, &audio, RATE).unwrap();
    for (hold, level) in
        [(10, 1000.0), (4799, 1000.0), (4800, 1000.0), (4801, 2000.0), (24000, 2000.0), (24001, 4000.0)]
    {
        press(&mut e, 0, &[69]);
        render(&mut e, hold);
        lift(&mut e, 0, &[69]);
        render(&mut e, 4800); // past the join
        let (l, _) = render(&mut e, 480);
        assert!((peak(&l) * 32768.0 / level - 1.0).abs() < 0.03, "held {hold}: {}", peak(&l) * 32768.0);
        assert_eq!(e.active(), 1);
        render(&mut e, 9600);
        assert_eq!(e.active(), 0, "the tail ends");
    }
}

#[test]
fn a_release_inside_the_attacks_recording_starts_at_its_frame() {
    let mut pcm = tone(2000, 8000.0);
    pcm.extend(tone(4800, 3000.0));
    let pipe = r#""attacks":[{"sample":"ID0","loops":[[1000,2000]]}],"releases":[{"sample":"ID0","start":2000}]"#;
    let mut e = engine(pipe, &[pcm], RATE).unwrap();
    press(&mut e, 0, &[69]);
    render(&mut e, 10_000);
    lift(&mut e, 0, &[69]);
    render(&mut e, 3000);
    let (l, _) = render(&mut e, 480);
    assert!((peak(&l) * 32768.0 / 3000.0 - 1.0).abs() < 0.03);
    render(&mut e, 4800);
    assert_eq!(e.active(), 0);
}

#[test]
fn the_attack_follows_how_long_the_pipe_was_silent() {
    let pipe = r#""attacks":[{"sample":"ID0","max_silence_ms":100},{"sample":"ID1"}]"#;
    let mut e = engine(pipe, &[tone(48000, 2000.0), tone(48000, 8000.0)], RATE).unwrap();
    // never sounded is long silent
    for (silence, level) in [(0, 8000.0), (2400, 2000.0), (9600, 8000.0)] {
        render(&mut e, silence);
        press(&mut e, 0, &[69]);
        let (l, _) = render(&mut e, 4800);
        assert!((peak(&l[2400..]) * 32768.0 / level - 1.0).abs() < 0.03, "after {silence}: {}", peak(&l) * 32768.0);
        lift(&mut e, 0, &[69]);
        render(&mut e, 1);
    }
}

#[test]
fn a_recording_keeps_its_pitch_at_another_rate_and_mixes_with_modeled_pipes() {
    let loops = r#""attacks":[{"sample":"ID0","loops":[[1000,2000]]}]"#;
    let mut e = engine(loops, &[tone(2000, 8000.0)], 96000.0).unwrap();
    draw(&mut e, &["s", "m"]);
    press(&mut e, 0, &[69]);
    let (l, _) = render(&mut e, 96000);
    assert_eq!(e.active(), 2);
    assert!((pitch(&l[48000..], HZ, 20.0, 96000.0) / HZ - 1.0).abs() < 1e-3);
    assert!(level(&l[48000..], 880.0, 96000.0) > 0.01, "the modeled 4'");
}

#[test]
fn bad_recordings_are_refused_before_anything_plays() {
    let one = [tone(2000, 8000.0)];
    let refused = |pipe: &str, why: &str| {
        let e = engine(pipe, &one, RATE).err().unwrap_or_else(|| panic!("accepted: {pipe}"));
        assert!(e.contains(why), "{pipe}: {e}");
    };
    refused(r#""attacks":[{"sample":"ID0","loops":[[1000,2001]]}]"#, "a loop to frame 2001");
    refused(r#""attacks":[{"sample":"ID0","loops":[[1000,1000]]}]"#, "a loop from 1000 to 1000");
    refused(r#""attacks":[{"sample":"ID0"},{"sample":"ID0"}]"#, "only the last max_silence_ms");
    refused(r#""attacks":[{"sample":"ID0"}],"releases":[{"sample":"ID0","start":2000}]"#, "a release from frame 2000");
    refused(r#""attacks":[{"sample":"ID0"}],"releases":[{"sample":"ID1"}]"#, "is not loaded");
    refused(r#""attacks":[{"sample":"../x"}]"#, "is not a sample id");
}

#[test]
fn a_cut_with_no_key_left_ends_the_tails_that_ring() {
    let pipe = r#""attacks":[{"sample":"ID0","loops":[[1000,2000]]}],"releases":[{"sample":"ID1"}]"#;
    let mut e = engine(pipe, &[tone(9000, 16000.0), tone(96000, 16000.0)], RATE).unwrap();
    press(&mut e, 0, &[69]);
    render(&mut e, 9600);
    lift(&mut e, 0, &[69]);
    assert!(peak(&render(&mut e, 9600).0[4800..]) > 0.1);
    e.cut = true;
    let (l, _) = render(&mut e, 960);
    assert!(peak(&l[480..]) < 1e-3, "{}", peak(&l[480..]));
    assert_eq!(e.active(), 0);
}

#[test]
fn a_loop_goes_though_its_release_is_shorter_than_its_fade() {
    let pipe = r#""attacks":[{"sample":"ID0","loops":[[1000,2000]]}],"releases":[{"sample":"ID1"}]"#;
    let mut e = engine(pipe, &[tone(9000, 16000.0), tone(200, 16000.0)], RATE).unwrap();
    press(&mut e, 0, &[69]);
    render(&mut e, 9600);
    lift(&mut e, 0, &[69]);
    let (l, _) = render(&mut e, 4800);
    assert!(peak(&l[3600..]) < 1e-3, "{}", peak(&l[3600..]));
    assert_eq!(e.active(), 0);
}

/// A synchronous in-memory stream source for deterministic core unit tests.
struct MockStream {
    pcm: Vec<i16>,
    channels: usize,
    start: u32,
    head: u32,
    stop: u32,
    looped: Option<(u32, u32)>,
    tail: bool,
}

fn pump_streams(io: &mut oscairn_sample_playback::StreamsIo, feeds: &mut [(u32, u32, bool)]) {
    use oscairn_sample_playback::stream::{IoState, STREAMS};
    use oscairn_sample_playback::view::GUARD_POST;

    for (k, feed) in feeds.iter_mut().enumerate().take(STREAMS) {
        match io.poll(k) {
            IoState::Free => continue,
            IoState::Started => {
                if let Some(src) = io.source::<MockStream>(k) {
                    *feed = (src.head, if src.tail { GUARD_POST } else { 0 }, false);
                } else {
                    *feed = (0, 0, true);
                    io.finish(k);
                }
            }
            IoState::Active => {}
        }
        while !feed.2 {
            let (room, _) = io.room(k);
            if room == 0 {
                break;
            }
            let Some(src) = io.source::<MockStream>(k) else { break };
            let (at, zeros, _) = *feed;
            if at < src.stop {
                let n = room.min((src.stop - at) as usize);
                let start = (src.start + at) as usize;
                let ch = src.channels;
                let mut next_at = at + n as u32;
                let mut done = false;
                match src.looped {
                    Some((ls, le)) if next_at == le => next_at = ls,
                    None if next_at == src.stop => done = !src.tail,
                    _ => {}
                }
                // Copy out values before borrowing `io` mutably.
                let slice: Vec<i16> = src.pcm[start * ch..(start + n) * ch].to_vec();
                io.write(k, n, |f, c| slice[f * ch + c]);
                *feed = (next_at, zeros, done);
                if done {
                    io.finish(k);
                }
            } else {
                let n = room.min(zeros as usize);
                let rem = zeros - n as u32;
                let done = rem == 0;
                io.write(k, n, |_, _| 0);
                *feed = (at, rem, done);
                if done {
                    io.finish(k);
                }
            }
        }
    }
}

fn stereo_tone(frames: usize, left_hz: f64, right_hz: f64, level: f64) -> Vec<i16> {
    let mut out = Vec::with_capacity(frames * 2);
    for i in 0..frames {
        let t = i as f64 / 48000.0;
        out.push((level * (std::f64::consts::TAU * left_hz * t).sin()) as i16);
        out.push((level * (std::f64::consts::TAU * right_hz * t).sin()) as i16);
    }
    out
}

#[test]
fn streamed_pipe_is_bit_exact_with_ram_across_attack_loop_and_release_tail() {
    use oscairn_sample_playback::stream::{streams, STREAMS};
    use oscairn_sample_playback::view::{Loop, GUARD_PRE, OVERREAD};

    // Stereo attack with loop [4000, 12000] (whole cycles of 480/600 Hz) + in-file release at 14000
    // + separate stereo release sample for longer holds.
    let attack_pcm = stereo_tone(26_000, 480.0, 600.0, 14000.0);
    let rel_pcm = stereo_tone(18_000, 240.0, 320.0, 10000.0);

    let pipe = r#""attacks":[{"sample":"ID0","loops":[[4000,12000]]}],
        "releases":[{"sample":"ID0","start":14000,"max_hold_ms":200},{"sample":"ID1"}]"#;
    let text = format!(
        r#"{{"format":"org.oscairn.classical-organ.model","version":1,"info":{{"id":"stream","name":"Stream"}},
        "chests":[{{"id":"c","capacity":100000,"supply":1000000}}],
        "divisions":[{{"id":"d","name":"Great","channel":1}}],
        "ranks":[{{"id":"s","source":"sampled","footage":8,"low":69,"high":69,"chest":"c","pipes":[{{"key":69,{pipe}}}]}}],
        "stops":[{{"slot":0,"id":"s","name":"Sampled 8'","division":"d","ranks":[{{"rank":"s"}}]}}],"initial":["s"]}}"#
    )
    .replace("ID0", &id(0))
    .replace("ID1", &id(1));
    let organ = Arc::new(Organ::read(&text).unwrap());

    // 1. RAM-resident reference engine
    let ram_views =
        vec![SampleView::whole(&attack_pcm, 2, 48000.0).unwrap(), SampleView::whole(&rel_pcm, 2, 48000.0).unwrap()];
    let mut ram = Engine::new(organ.clone(), ram_views, RATE).unwrap();

    // 2. Streamed engine with 4096-frame preloaded heads
    let head = 4096u32;
    let make_streamed = |pcm: &[i16], start: u32, looped: Option<(u32, u32)>| {
        let frames = (pcm.len() / 2) as u32 - start;
        let mut data = vec![0i16; (GUARD_PRE as usize + head as usize + OVERREAD as usize) * 2];
        data[GUARD_PRE as usize * 2..][..head as usize * 2]
            .copy_from_slice(&pcm[start as usize * 2..(start as usize + head as usize) * 2]);
        let view = SampleView::new(Arc::new(data), frames, head, 2, 48000.0).unwrap();
        let (stop, tail, view) = match looped {
            Some((ls, le)) => (le, false, view.with_loop(Loop { start: ls, end: le }, None).unwrap()),
            None => (frames, true, view),
        };
        let src = MockStream { pcm: pcm.to_vec(), channels: 2, start, head, stop, looped, tail };
        view.with_stream(Arc::new(src))
    };

    let regions = organ.sample_regions();
    let stream_views: Vec<SampleView> = regions
        .iter()
        .map(|r| {
            let pcm = if r.sample == 0 { &attack_pcm } else { &rel_pcm };
            make_streamed(pcm, r.start, r.looped)
        })
        .collect();
    let (s_pool, mut io) = streams(None);
    let mut feeds = vec![(0u32, 0u32, false); STREAMS];
    let mut streamed = Engine::with_streams(organ, stream_views, Some(s_pool), RATE).unwrap();

    let mut render_both = |ram: &mut Engine, streamed: &mut Engine, frames: usize| {
        let (mut rl, mut rr, mut sl, mut sr) =
            (vec![0.0; frames], vec![0.0; frames], vec![0.0; frames], vec![0.0; frames]);
        for at in (0..frames).step_by(128) {
            let n = 128.min(frames - at);
            pump_streams(&mut io, &mut feeds);
            ram.render(&mut rl[at..at + n], &mut rr[at..at + n]);
            streamed.render(&mut sl[at..at + n], &mut sr[at..at + n]);
            if streamed.take_wake() {
                pump_streams(&mut io, &mut feeds);
            }
        }
        assert_eq!(rl, sl, "left channel mismatch between RAM and streamed");
        assert_eq!(rr, sr, "right channel mismatch between RAM and streamed");
        (sl, sr)
    };

    // Short hold -> in-file release tail at start=14000 (streamed past head=4096)
    press(&mut ram, 0, &[69]);
    press(&mut streamed, 0, &[69]);
    let (l, _) = render_both(&mut ram, &mut streamed, 8000);
    assert!(peak(&l[5000..]) > 0.1);
    lift(&mut ram, 0, &[69]);
    lift(&mut streamed, 0, &[69]);
    let (l, _) = render_both(&mut ram, &mut streamed, 16_000);
    assert!(peak(&l[6000..10000]) > 0.1);
    assert_eq!((ram.active(), streamed.active()), (0, 0));

    // Long hold -> sustains across multiple streamed loop wraps, then separate streamed release tail
    press(&mut ram, 0, &[69]);
    press(&mut streamed, 0, &[69]);
    let (l, _) = render_both(&mut ram, &mut streamed, 30_000);
    assert!(peak(&l[20_000..]) > 0.1);
    lift(&mut ram, 0, &[69]);
    lift(&mut streamed, 0, &[69]);
    let (l, _) = render_both(&mut ram, &mut streamed, 22_000);
    assert!(peak(&l[8000..14000]) > 0.05);
    assert_eq!((ram.active(), streamed.active()), (0, 0));
}

#[test]
fn stream_underrun_fades_cleanly_to_silence_without_clicks_or_stuck_voices() {
    use oscairn_sample_playback::stream::{streams, IoState, STREAMS};
    use oscairn_sample_playback::view::{Loop, GUARD_PRE, OVERREAD};

    let pcm = tone(24_000, 16000.0);
    let head = 4096u32;
    let pipe = r#""attacks":[{"sample":"ID0","loops":[[4000,12000]]}]"#;
    let text = format!(
        r#"{{"format":"org.oscairn.classical-organ.model","version":1,"info":{{"id":"underrun","name":"Underrun"}},
        "chests":[{{"id":"c","capacity":100000,"supply":1000000}}],
        "divisions":[{{"id":"d","name":"Great","channel":1}}],
        "ranks":[{{"id":"s","source":"sampled","footage":8,"low":69,"high":69,"chest":"c","pipes":[{{"key":69,{pipe}}}]}}],
        "stops":[{{"slot":0,"id":"s","name":"Sampled 8'","division":"d","ranks":[{{"rank":"s"}}]}}],"initial":["s"]}}"#
    )
    .replace("ID0", &id(0));
    let organ = Arc::new(Organ::read(&text).unwrap());

    let mut data = vec![0i16; GUARD_PRE as usize + head as usize + OVERREAD as usize];
    data[GUARD_PRE as usize..][..head as usize].copy_from_slice(&pcm[..head as usize]);
    let view = SampleView::new(Arc::new(data), 24_000, head, 1, 48000.0)
        .unwrap()
        .with_loop(Loop { start: 4000, end: 12000 }, None)
        .unwrap()
        .with_stream(Arc::new(()));

    // Never feed `io`: guaranteed deterministic underrun once playback reaches `head`.
    let (s_pool, mut io) = streams(None);
    let mut e = Engine::with_streams(organ, vec![view], Some(s_pool), RATE).unwrap();

    press(&mut e, 0, &[69]);
    let (l, _) = render(&mut e, 8192);
    assert!(l.iter().all(|x| x.is_finite()), "underrun produced non-finite output");
    assert!(peak(&l[1000..3000]) > 0.1, "head should play normally before underrun");
    assert!(peak(&l[6000..]) < 1e-4, "voice should fade cleanly to silence after underrun: {}", peak(&l[6000..]));
    assert_eq!(e.active(), 0, "underrun voice must not remain stuck");

    // Polling `io` reclaims the released ring cleanly.
    for k in 0..STREAMS {
        assert!(matches!(io.poll(k), IoState::Free), "ring {k} leaked after underrun");
    }
}
