// SPDX-License-Identifier: AGPL-3.0-or-later
//! Times the General pistons of the model it is given at 48 kHz, with the Bass Coupler on: a chord held on each General,
//! then the one block in which a General changes under a held chord, against the blocks before and after it.
//! `cargo run --release --example generals "Models/chapel/Rodgers 790C.oorgan-model/model.json"`
use std::sync::Arc;
use std::time::Instant;

use classical_organ_core::{Engine, Organ};

const RATE: f64 = 48000.0;
const KEYS: [u8; 10] = [36, 48, 52, 55, 60, 64, 67, 72, 76, 79];

fn main() {
    let path = std::env::args().nth(1).expect("a model.json");
    let organ = Arc::new(Organ::read(&std::fs::read_to_string(path).unwrap()).unwrap());
    let mut e = Engine::new(organ.clone(), vec![], RATE as f32).unwrap();
    e.controls.bass_coupler = true;
    let time = |e: &mut Engine, block: usize| {
        let (mut l, mut r) = ([0.0; 256], [0.0; 256]);
        let start = Instant::now();
        e.render(&mut l[..block], &mut r[..block]);
        start.elapsed().as_secs_f64() * 1e3
    };
    let median = |mut v: Vec<f64>| {
        v.sort_unstable_by(f64::total_cmp);
        (v[v.len() / 2], v[v.len() - 1])
    };
    let percent = |ms: f64, block: usize| 100.0 * ms / (block as f64 / RATE * 1e3);
    println!(
        "| General | keys | pipes | ms a block of 128 | % | ms a block of 256 | % |\n|---|---|---|---|---|---|---|"
    );
    for (i, general) in organ.generals.iter().enumerate() {
        for keys in [4, 8, 10] {
            e.silence();
            e.controls.drawn = *general;
            e.held[0] = KEYS[..keys].iter().fold(0, |all, key| all | 1 << key);
            (0..800).for_each(|_| _ = time(&mut e, 128));
            let [a, b] = [128, 256].map(|block| median((0..1000).map(|_| time(&mut e, block)).collect()).0);
            let (x, y) = (percent(a, 128), percent(b, 256));
            println!("| {} | {keys} | {} | {a:.4} | {x:.2} | {b:.4} | {y:.2} |", i + 1, e.active());
        }
    }
    println!("\n| switch, 10 keys | block | before | the switch, median | worst of 200 | % | the 20 blocks after |");
    println!("|---|---|---|---|---|---|---|");
    for (from, to) in [(1, 10), (4, 10), (8, 10), (9, 10), (10, 4), (10, 8)] {
        let (Some(a), Some(b)) = (organ.generals.get(from - 1), organ.generals.get(to - 1)) else { continue };
        for block in [128, 256] {
            let (mut before, mut at, mut after) = (vec![], vec![], vec![]);
            for _ in 0..200 {
                e.silence();
                e.controls.drawn = *a;
                e.held[0] = KEYS.iter().fold(0, |all, key| all | 1 << key);
                before.extend((0..200).map(|_| time(&mut e, block)).skip(150));
                e.controls.drawn = *b;
                at.push(time(&mut e, block));
                after.extend((0..20).map(|_| time(&mut e, block)));
            }
            let ((before, _), (at, worst), (after, _)) = (median(before), median(at), median(after));
            let share = percent(worst, block);
            println!("| {from} to {to} | {block} | {before:.4} | {at:.4} | {worst:.4} | {share:.1} | {after:.4} |");
        }
    }
}
