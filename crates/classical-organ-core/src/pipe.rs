// SPDX-License-Identifier: AGPL-3.0-or-later
//! Modeled pipes. A pipe on steady wind is a sum of harmonics, so each gets two waves of one cycle, summed when the
//! organ is prepared: *speaking*, with its upper harmonics weak, and *steady*. What answers the player is computed live
//! ([`crate::engine`]): the move from one wave to the other, the chiff, the wind and the drift. A sounding pipe costs the
//! same for one harmonic or 64.
use alloc::vec::Vec;

use oscairn_sample_playback::math::Real;

use crate::document::{between, Kind, Rank, Voicing};
use crate::{approach, gain, ratio, Random};

/// Frames of a wave, a power of two.
pub const WAVE: usize = 1024;
/// A wave and the three frames past its end that interpolation reads.
pub const STRIDE: usize = WAVE + 3;
/// The most harmonics of a pipe.
pub const HARMONICS: usize = 64;
/// Harmonics stop at this share of the sample rate: below half of it by more than any tuning, wind and drift add.
const TOP: f32 = 0.44;

/// One pipe, ready to play: its rates are for one sample of the engine's rate.
#[derive(Clone, Debug)]
pub struct Pipe {
    /// Where its two waves start in the engine's waves: speaking, then steady.
    pub wave: u32,
    /// Cycles a sample, as a 32-bit fraction.
    pub step: f32,
    pub level: f32,
    pub reed: bool,
    pub attack: f32,
    /// How fast it moves from speaking to steady.
    pub speak: f32,
    pub release: f32,
    pub chiff: f32,
    pub chiff_decay: f32,
    pub breath: f32,
    /// The noise's band: its filter's frequency coefficient.
    pub band: f32,
    pub drift: f32,
}

/// The pitch of `key` on a rank, with A at 440 Hz.
pub fn frequency(key: u8, footage: f32) -> f32 {
    440.0 * Real::exp2((f32::from(key) - 69.0) / 12.0) * 8.0 / footage
}

/// A pipe's time constants: it is near its end after this many of them.
const SPOKEN: f32 = 3.0;
const RELEASED: f32 = 5.0;

/// Adds one pipe's waves to `waves`.
pub fn prepare(
    rank: &Rank,
    voicing: &Voicing,
    key: u8,
    seed: u32,
    sine: &[f32],
    rate: f32,
    waves: &mut Vec<f32>,
) -> Pipe {
    let mut random = Random::new(seed);
    let k = f32::from(key);
    let varied = voicing.variation;
    let hz = frequency(key, rank.footage) * ratio(voicing.detune + 2.0 * varied * random.next());
    let (i, j, t) = between(&voicing.harmonics, k, |p| p.0);
    let (low, high) = (&voicing.harmonics[i].1, &voicing.harmonics[j].1);
    const NONE: f32 = -120.0;
    let mut amps = [(0.0f32, 0.0f32); HARMONICS];
    let mut power = 0.0;
    for (h, amp) in amps.iter_mut().enumerate().take(low.len().max(high.len())) {
        if hz * (h + 1) as f32 > TOP * rate {
            break;
        }
        let (a, b) = (low.get(h).copied().unwrap_or(NONE), high.get(h).copied().unwrap_or(NONE));
        let mut db = a + (b - a) * t;
        if h > 0 {
            db += 1.5 * varied * random.next();
        }
        if db > NONE + 20.0 {
            let steady = gain(db);
            *amp = (steady * gain(voicing.speaking.tilt * h as f32), steady);
            power += steady * steady;
        }
    }
    // every pipe as loud as its rank's level says, whatever its harmonics
    let scale = if power > 0.0 { Real::sqrt(2.0 / power) } else { 0.0 };
    let wave = waves.len();
    waves.resize(wave + 2 * STRIDE, 0.0);
    let (speaking, steady) = waves[wave..].split_at_mut(STRIDE);
    for (h, amp) in amps.iter().enumerate().filter(|(_, a)| a.1 > 0.0) {
        // phases that spread the harmonics' peaks over the cycle (Schroeder's), the same in both waves
        let mut at = WAVE * (h * (h + 1)) / (2 * HARMONICS);
        for (a, b) in speaking[..WAVE].iter_mut().zip(&mut steady[..WAVE]) {
            let s = sine[at % WAVE] * scale;
            *a += amp.0 * s;
            *b += amp.1 * s;
            at += h + 1;
        }
    }
    for w in [speaking, steady] {
        w.copy_within(0..3, WAVE);
    }
    let speak_ms = voicing.speaking.ms.at(k);
    let chiff = voicing.chiff.as_ref();
    Pipe {
        wave: wave as u32,
        step: hz / rate * 4_294_967_296.0,
        level: gain(0.5 * varied * random.next()),
        reed: voicing.kind == Kind::Reed,
        attack: approach(speak_ms / SPOKEN, rate),
        speak: approach(speak_ms / SPOKEN * 1.5, rate),
        release: approach(voicing.release.at(k) / RELEASED, rate),
        chiff: chiff.map_or(0.0, |c| gain(c.level)),
        chiff_decay: 1.0 - chiff.map_or(1.0, |c| approach(c.ms.at(k) / SPOKEN, rate)),
        breath: voicing.breath.map_or(0.0, gain),
        // around the second harmonic, where a flue pipe's edge tone is
        band: 2.0 * Real::sin(core::f32::consts::PI * (2.0 * hz / rate).min(0.15)),
        drift: voicing.drift,
    }
}

/// One cycle of a sine, [`WAVE`] frames.
pub fn sine() -> Vec<f32> {
    (0..WAVE).map(|i| Real::sin(core::f64::consts::TAU * i as f64 / WAVE as f64) as f32).collect()
}

/// The wave at `phase`, by a cubic through four frames.
#[inline(always)]
pub fn read(wave: &[f32; STRIDE], phase: u32) -> f32 {
    let (i, f) = at(phase);
    cubic([wave[i], wave[i + 1], wave[i + 2], wave[i + 3]], f)
}

/// Where [`read`] reads a wave at `phase`: the first of its four frames, and how far past the second it is.
#[inline(always)]
pub fn at(phase: u32) -> (usize, f32) {
    const BITS: u32 = 32 - WAVE.trailing_zeros();
    let f = (phase & ((1 << BITS) - 1)) as f32 * (1.0 / (1u32 << BITS) as f32);
    // the first of the four is the frame at the phase: a constant shift of one frame, the same for every pipe
    ((phase >> BITS) as usize, f)
}

/// Between the second and third of four values.
#[inline(always)]
pub fn cubic([a, b, c, d]: [f32; 4], f: f32) -> f32 {
    let c1 = 0.5 * (c - a);
    let c2 = a - 2.5 * b + 2.0 * c - 0.5 * d;
    let c3 = 0.5 * (d - a) + 1.5 * (b - c);
    ((c3 * f + c2) * f + c1) * f + b
}
