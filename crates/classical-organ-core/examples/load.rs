// SPDX-License-Identifier: AGPL-3.0-or-later
//! How long an organ takes to load, the first time and again: `cargo run --release --example load [model.json]`.
use std::sync::Arc;
use std::time::Instant;

use classical_organ_core::document::BUILT_IN;
use classical_organ_core::{Engine, Organ};

fn main() {
    let text = std::env::args().nth(1).map_or(BUILT_IN.to_owned(), |path| std::fs::read_to_string(path).unwrap());
    let load = || {
        let start = Instant::now();
        let engine = Engine::new(Arc::new(Organ::read(&text).unwrap()), vec![], 48000.0).unwrap();
        (start.elapsed().as_secs_f64() * 1000.0, engine.prepared().bytes())
    };
    let (first, bytes) = load();
    let mut again: Vec<f64> = (0..101).map(|_| load().0).collect();
    again.sort_by(f64::total_cmp);
    println!(
        "first {first:.3} ms, again {:.3} ms (slowest of 101: {:.3}), {bytes} bytes shared",
        again[50], again[100]
    );
}
