// SPDX-License-Identifier: AGPL-3.0-or-later
//! Times the built-in organ, or the model it is given, on full Tutti at 48 kHz: one key, four keys, a 10-note chord and
//! pedal, then more keys until 512 and 1024 pipes sound, for blocks of 64 and 128 samples. Each case starts from silence
//! and times every block of the first 100 ms (the attack), the next second (held) and the 100 ms after the keys are let
//! go (the release), the worst block of all beside. `cargo run --release --example tutti [model.json]`
use std::sync::Arc;
use std::time::Instant;

use classical_organ_core::document::BUILT_IN;
use classical_organ_core::{Engine, Organ};

const RATE: f32 = 48000.0;
const CHORD: [u8; 10] = [36, 48, 52, 55, 60, 64, 67, 72, 76, 79];

fn main() {
    let text = std::env::args().nth(1).map_or(BUILT_IN.to_owned(), |path| std::fs::read_to_string(path).unwrap());
    let organ = Arc::new(Organ::read(&text).unwrap());
    let mut e = Engine::new(organ, vec![], RATE).unwrap();
    println!("| case | block | pipes | attack us | held us | release us | worst block us | worst, % of block |");
    println!("|---|---|---|---|---|---|---|---|");
    for block in [64usize, 128] {
        for (name, keys) in [("1 key", 1), ("4 keys", 4), ("chord + pedal", 10), ("512 pipes", 29), ("1024 pipes", 61)]
        {
            e.silence();
            e.controls.tutti = true;
            // fewer keys than the chord are from its middle, without pedal; else the chord, then every key up from the
            // bottom until there are `keys`
            let chord = if keys < CHORD.len() as u32 { &CHORD[4..4 + keys as usize] } else { &CHORD[..] };
            let mut manual: u128 = chord.iter().fold(0, |k, &key| k | 1 << key);
            for key in 36..97 {
                if manual.count_ones() < keys {
                    manual |= 1 << key;
                }
            }
            let pedal = match keys {
                0..10 => 0,
                10..=29 => 1 << 36 | 1 << 43,
                _ => (1u128 << 68) - (1 << 36),
            };
            let (mut l, mut r) = (vec![0.0; block], vec![0.0; block]);
            let second = (RATE as usize).div_ceil(block);
            let mut time = |e: &mut Engine| {
                let start = Instant::now();
                e.render(&mut l, &mut r);
                start.elapsed().as_secs_f64() * 1e6
            };
            (e.held[0], e.held[2]) = (manual, pedal);
            let attack: Vec<f64> = (0..second / 10).map(|_| time(&mut e)).collect();
            let pipes = e.active();
            let held: Vec<f64> = (0..second).map(|_| time(&mut e)).collect();
            e.held = [0; 16];
            let release: Vec<f64> = (0..second / 10).map(|_| time(&mut e)).collect();
            let mean = |v: &[f64]| v.iter().sum::<f64>() / v.len() as f64;
            let worst = [&attack, &held, &release].iter().flat_map(|v| v.iter()).copied().fold(0.0, f64::max);
            let budget = block as f64 / f64::from(RATE) * 1e6;
            println!(
                "| {name} | {block} | {pipes} | {:.0} | {:.0} | {:.0} | {worst:.0} | {:.1} |",
                mean(&attack),
                mean(&held),
                mean(&release),
                100.0 * worst / budget
            );
        }
    }
}
