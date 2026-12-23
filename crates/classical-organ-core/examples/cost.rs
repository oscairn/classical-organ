// SPDX-License-Identifier: AGPL-3.0-or-later
//! Times the built-in organ on this machine: preparing it, and a block of 128 samples at 48 kHz with a chord held on
//! more and more of it. `cargo run --release --example cost`
use std::sync::Arc;
use std::time::Instant;

use classical_organ_core::{Engine, Organ};

fn main() {
    let start = Instant::now();
    let organ = Arc::new(Organ::built_in());
    let mut e = Engine::new(organ, vec![], 48000.0).unwrap();
    println!("prepared in {:.1} ms, {} KiB of waves", start.elapsed().as_secs_f64() * 1e3, e.bytes().0 / 1024);
    for crescendo in [0.0, 0.1, 0.4, 0.7, 1.0] {
        e.controls.crescendo = crescendo;
        for key in [36, 48, 52, 55, 60, 64, 67, 72, 76, 79] {
            e.held[0] |= 1 << key;
        }
        e.held[2] = 1 << 36 | 1 << 43;
        let (mut l, mut r) = ([0.0; 128], [0.0; 128]);
        let mut time = |blocks: u32| {
            let start = Instant::now();
            (0..blocks).for_each(|_| e.render(&mut l, &mut r));
            start.elapsed().as_secs_f64() * 1e6 / f64::from(blocks)
        };
        let (starting, steady) = (time(40), time(2000));
        println!("crescendo {crescendo}: {} pipes, {starting:.1} us a block starting, {steady:.1} us held", e.active());
    }
}
