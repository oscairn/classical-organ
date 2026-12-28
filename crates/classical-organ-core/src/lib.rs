// SPDX-License-Identifier: AGPL-3.0-or-later
//! The pipe organ engine, below any plugin format.
//!
//! - [`document`]: a model document (`model.json`), read and checked into an [`Organ`].
//! - [`registration`]: which stops, couplers and tremulants are drawn, as bit sets.
//! - [`pipe`]: modeled pipes, their waves summed when an organ is prepared.
//! - `compound`: the mixtures and cornets whose ranks sound as one pipe a key.
//! - [`prepared`]: an organ's modeled pipes at one rate, shared by the engines that play them.
//! - [`sampled`]: sampled pipes: attacks, several loops, releases by hold time.
//! - [`engine`]: keys to pipes, pipes to sound: couplers, wind, tremulants, enclosures.
//!
//! [`Engine::new`] allocates everything; playing allocates nothing. The maths functions are the `libm` crate's on every
//! platform, so an organ is prepared the same everywhere. They are called as `Real::exp(x)` and never `x.exp()`: that is
//! std's own as soon as any crate of the build has std.
#![no_std]

extern crate alloc;
#[cfg(test)]
extern crate std;

mod compound;
pub mod document;
pub mod engine;
mod lanes;
pub mod pipe;
pub mod prepared;
pub mod registration;
pub mod sampled;

use oscairn_sample_playback::math::Real;

pub use document::{BassCouplerMode, Organ, SampleRegion};
pub use engine::{Controls, Engine};
pub use prepared::Prepared;
pub use registration::{Registration, StopSet};

/// Stop slots, an organ's most stops. A plugin's parameter ids follow the slots, so this never shrinks.
pub const STOPS: usize = 512;
/// The slots in one block of stops: every division has a block of its own, which is a page of the plugin's layout.
pub const BLOCK: usize = 32;
pub const COUPLERS: usize = 64;
pub const TREMULANTS: usize = 16;
pub const ENCLOSURES: usize = 8;
pub const DIVISIONS: usize = 8;
pub const CHESTS: usize = 32;
/// General pistons.
pub const GENERALS: usize = 10;

/// Decibels to a factor.
pub(crate) fn gain(db: f32) -> f32 {
    Real::exp2(db * (core::f32::consts::LOG2_10 / 20.0))
}

/// Cents to a factor.
pub(crate) fn ratio(cents: f32) -> f32 {
    Real::exp2(cents / 1200.0)
}

/// [`ratio`] to within 3e-7 of it, for the bends every pipe gets every tick: a cubic does for the few cents of wind, drift
/// and tremulant.
pub(crate) fn bend(cents: f32) -> f32 {
    if cents.abs() > 60.0 {
        return ratio(cents);
    }
    let x = cents * (core::f32::consts::LN_2 / 1200.0);
    1.0 + x * (1.0 + x * (0.5 + x * (1.0 / 6.0)))
}

/// The share of the way a one-pole goes in one of `rate` steps a second, for a time constant of `ms`.
pub(crate) fn approach(ms: f32, rate: f32) -> f32 {
    1.0 - Real::exp(-1000.0 / (ms.max(0.01) * rate))
}

/// A small random generator (xorshift32): seeded, so two renders of the same notes are the same.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Random(u32);

impl Random {
    pub fn new(seed: u32) -> Self {
        // splitmix's finalizer, so neighbouring seeds part at once
        let mut x = seed.wrapping_add(0x9e37_79b9);
        x = (x ^ (x >> 16)).wrapping_mul(0x85eb_ca6b);
        x = (x ^ (x >> 13)).wrapping_mul(0xc2b2_ae35);
        Self((x ^ (x >> 16)) | 1)
    }
    pub fn bits(&mut self) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        self.0
    }
    /// -1 to 1.
    pub fn next(&mut self) -> f32 {
        self.bits() as i32 as f32 * (1.0 / 2_147_483_648.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bend_is_its_ratio() {
        for i in -7000..=7000 {
            let cents = i as f32 * 0.01;
            let off = (f64::from(bend(cents)) / f64::from(cents / 1200.0).exp2() - 1.0).abs();
            assert!(off < 3e-7, "{cents} cents: {off}");
        }
    }
}
