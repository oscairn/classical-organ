// SPDX-License-Identifier: AGPL-3.0-or-later
#![allow(dead_code)]
use std::sync::Arc;

use classical_organ_core::{Engine, Organ, Registration};

pub const RATE: f32 = 48000.0;
pub const GREAT: usize = 0;
pub const SWELL: usize = 1;
pub const PEDAL: usize = 2;

pub fn built_in() -> Engine {
    Engine::new(Arc::new(Organ::built_in()), vec![], RATE).unwrap()
}

/// Draws exactly these stops, couplers and tremulants, by id.
pub fn draw(e: &mut Engine, ids: &[&str]) {
    let organ = e.organ().clone();
    let mut r = Registration::default();
    for id in ids {
        if let Some(s) = organ.stops.iter().find(|s| s.id == *id) {
            r.stops.set(s.slot.into(), true);
        } else if let Some(c) = organ.couplers.iter().find(|c| c.id == *id) {
            r.set_coupler(c.slot.into(), true);
        } else {
            let t = organ.tremulants.iter().find(|t| t.id == *id).unwrap_or_else(|| panic!("no {id}"));
            r.set_tremulant(t.slot.into(), true);
        }
    }
    e.controls.drawn = r;
}

pub fn press(e: &mut Engine, channel: usize, keys: &[u8]) {
    keys.iter().for_each(|k| e.held[channel] |= 1 << k);
}
pub fn lift(e: &mut Engine, channel: usize, keys: &[u8]) {
    keys.iter().for_each(|k| e.held[channel] &= !(1 << k));
}

pub fn render(e: &mut Engine, frames: usize) -> (Vec<f32>, Vec<f32>) {
    let (mut l, mut r) = (vec![0.0; frames], vec![0.0; frames]);
    e.render(&mut l, &mut r);
    assert!(l.iter().chain(&r).all(|x| x.is_finite()));
    (l, r)
}

pub fn rms(x: &[f32]) -> f32 {
    (x.iter().map(|x| x * x).sum::<f32>() / x.len() as f32).sqrt()
}
pub fn peak(x: &[f32]) -> f32 {
    x.iter().fold(0.0, |m, x| m.max(x.abs()))
}
pub fn db(x: f32) -> f32 {
    20.0 * x.max(1e-9).log10()
}

/// The level of `hz` in `x` (a Hann-windowed Fourier sum), as a sine's amplitude.
pub fn level(x: &[f32], hz: f64, rate: f32) -> f32 {
    let n = x.len() as f64;
    let (mut re, mut im) = (0.0, 0.0);
    for (i, x) in x.iter().enumerate() {
        let w = 0.5 - 0.5 * (std::f64::consts::TAU * i as f64 / n).cos();
        let a = std::f64::consts::TAU * hz * i as f64 / f64::from(rate);
        re += w * f64::from(*x) * a.cos();
        im += w * f64::from(*x) * a.sin();
    }
    (4.0 * re.hypot(im) / n) as f32
}

/// The frequency near `hz` (within `cents`) where `x` is loudest.
pub fn pitch(x: &[f32], hz: f64, cents: f64, rate: f32) -> f64 {
    let at = |c: f64| hz * (c / 1200.0).exp2();
    let steps = 200;
    let c = (0..=steps).map(|i| cents * (2.0 * f64::from(i) / f64::from(steps) - 1.0));
    at(c.max_by(|a, b| level(x, at(*a), rate).total_cmp(&level(x, at(*b), rate))).unwrap())
}
