// SPDX-License-Identifier: AGPL-3.0-or-later
//! Modeled pipes. A pipe on steady wind is a sum of harmonics, so each gets two waves of one cycle, summed when the
//! organ is prepared: *speaking*, a flue pipe's with its octave and twelfth ahead of its fundamental, and *steady*. What answers the player is computed live
//! ([`crate::engine`]): the move from one wave to the other, the chiff, the wind and the drift. A sounding pipe costs the
//! same for one harmonic or 64.
//!
//! The waves are 16-bit, and a pipe's are as short as its harmonics allow: a pipe reads a new frame of memory nearly
//! every sample, so the fewer bytes a Tutti's pipes span, the more of them stay in the processor's cache.
//!
//! The pipes a mixture sounds on one key ([`crate::compound`]) are one [`Pipe`] here: their pitches are whole multiples of
//! one frequency, so one cycle of that holds the harmonics of all of them.
use alloc::{vec, vec::Vec};
use core::ops::{Add, Mul, Sub};

use oscairn_sample_playback::math::Real;

use crate::document::{between, Kind, Rank, Voicing};
use crate::{approach, gain, ratio, Random};

/// Frames of a rank's longest wave, a power of two.
pub const WAVE: usize = 1024;
/// Frames of a compound's longest wave, a power of two: its harmonics go further up than one rank's.
pub const COMPOUND_WAVE: usize = 2 * WAVE;
/// The frames past a wave's end that interpolation reads.
pub const PAST: usize = 3;
/// Frames of the shortest wave.
const SHORTEST: usize = 16;
/// How far a wave's cubic may stray from its pipe's harmonics, as a share of their power: -100 dB.
const STRAY: f32 = 1e-10;
/// The most harmonics of a pipe.
pub const HARMONICS: usize = 64;
/// Harmonics stop at this share of the sample rate: below half of it by more than any tuning, wind and drift add.
const TOP: f32 = 0.44;

/// One pipe, ready to play: its rates are for one sample of the engine's rate.
#[derive(Clone, Debug)]
pub struct Pipe {
    /// Where its two waves start in the engine's waves: speaking, then steady, each `1 << bits` frames and [`PAST`].
    pub wave: u32,
    pub bits: u32,
    /// What a wave's frame of 1 is.
    pub scale: f32,
    /// Cycles a sample, as a 32-bit fraction.
    pub step: f32,
    pub level: f32,
    /// What of the level goes left and right.
    pub sides: [f32; 2],
    pub airflow: f32,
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
    /// It dies away once it has spoken.
    pub struck: bool,
}

/// The pitch of `key` on a rank, with A at 440 Hz.
pub fn frequency(key: u8, footage: f32) -> f32 {
    440.0 * Real::exp2((f32::from(key) - 69.0) / 12.0) * 8.0 / footage
}

/// A pipe's time constants: it is near its end after this many of them.
const SPOKEN: f32 = 3.0;
const RELEASED: f32 = 5.0;

/// How loud harmonic `h` (from 0) is while the pipe comes to speech, dB from its steady level.
///
/// A flue pipe's octave and twelfth sound before its fundamental. Of four recorded Principal pipes between keys 42 and 55,
/// three had the octave 10 to 30 dB ahead 20 ms into their speech, and in the treble it leads by less; how much is ours.
/// Reeds, and what is struck, only darken by the tilt.
fn speech(voicing: &Voicing, h: usize) -> f32 {
    let tilt = voicing.speaking.tilt;
    match h {
        _ if voicing.kind == Kind::Reed || voicing.struck => tilt * h as f32,
        0 => -6.0,
        1 => 6.0,
        _ => 4.0 + tilt * (h - 2) as f32,
    }
}

/// The air a rank's pipe takes, and what of its level goes left and right.
pub fn place(rank: &Rank, key: u8) -> (f32, [f32; 2]) {
    let pitch = f32::from(key) + 12.0 * Real::log2(8.0 / rank.footage);
    let airflow = rank.wind.airflow * Real::exp2((60.0 - pitch) / 24.0).clamp(0.25, 4.0);
    // odd and even keys stand on either side, the lowest pipes the furthest out
    let side = if key.is_multiple_of(2) { -rank.spread } else { rank.spread };
    let pan = side * (1.0 - f32::from(key) / 160.0);
    (airflow, [Real::sqrt(1.0 - pan), Real::sqrt(1.0 + pan)])
}

/// A pipe before its waves are summed.
pub struct Voiced {
    pub hz: f32,
    /// Each harmonic from the first, speaking and steady.
    pub amps: [(f32, f32); HARMONICS],
    /// The steady harmonics' power.
    power: f32,
    pipe: Pipe,
    /// Draws its harmonics' phases.
    random: Random,
}

pub fn voice(rank: &Rank, voicing: &Voicing, key: u8, seed: u32, rate: f32) -> Voiced {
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
            *amp = (steady * gain(speech(voicing, h)), steady);
            power += steady * steady;
        }
    }
    let speak_ms = voicing.speaking.ms.at(k);
    let chiff = voicing.chiff.as_ref();
    let (airflow, sides) = place(rank, key);
    let pipe = Pipe {
        wave: 0,
        bits: 0,
        scale: 0.0,
        step: hz / rate * 4_294_967_296.0,
        level: gain(0.5 * varied * random.next()),
        sides,
        airflow,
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
        struck: voicing.struck,
    };
    Voiced { hz, amps, power, pipe, random }
}

/// One pipe, its waves added to `waves`.
pub fn prepare(voiced: Voiced, sine: &[f32], waves: &mut Vec<i16>) -> Pipe {
    let Voiced { amps, power, mut pipe, random, .. } = voiced;
    (pipe.wave, pipe.bits, pipe.scale) = store(&amps, power, WAVE, sine, random, waves);
    pipe
}

/// The pipes that sound together on a compound's key as one, its waves added to `waves`. Each part is a pipe, its rank's
/// level as a factor, and the number of its first harmonic in the cycle they share.
///
/// Every harmonic is as loud as its pipe has it. Those of two pipes that fall together add as powers, which is what two
/// pipes a hair apart in pitch come to on average. What is one number a pipe (its time to speak, its noise's band) is the
/// parts' mean by their power, and its level left and right and its air are their sums.
pub fn combine(parts: &[(Voiced, f32, usize)], rate: f32, sine: &[f32], waves: &mut Vec<i16>) -> Pipe {
    let power = |(v, level, _): &(Voiced, f32, usize)| {
        let level = if v.power > 0.0 { level * v.pipe.level } else { 0.0 };
        level * level
    };
    let total: f32 = parts.iter().map(power).sum();
    // with every part above the hearing they are silent, and any mean does
    let share = |p| if total > 0.0 { power(p) / total } else { 1.0 / parts.len() as f32 };
    let mean = |of: &dyn Fn(&(Voiced, f32, usize)) -> f32| parts.iter().map(|p| share(p) * of(p)).sum::<f32>();
    let powers = |of: &dyn Fn(&Pipe) -> f32| Real::sqrt(mean(&|p| of(&p.0.pipe) * of(&p.0.pipe)));

    let last = parts.iter().map(|p| p.2).max().unwrap_or(1) * HARMONICS;
    let mut amps = vec![(0.0f32, 0.0f32); last];
    for p in parts.iter().filter(|p| p.0.power > 0.0) {
        let scale = share(p) / p.0.power;
        for (h, amp) in p.0.amps.iter().enumerate() {
            let sum = &mut amps[p.2 * (h + 1) - 1];
            *sum = (sum.0 + scale * amp.0 * amp.0, sum.1 + scale * amp.1 * amp.1);
        }
    }
    let steady = amps.iter().map(|a| a.1).sum();
    amps.iter_mut().for_each(|a| *a = (Real::sqrt(a.0), Real::sqrt(a.1)));
    let longest = if parts.len() > 1 { COMPOUND_WAVE } else { WAVE };
    let (wave, bits, scale) = store(&amps, steady, longest, sine, parts[0].0.random, waves);
    Pipe {
        wave,
        bits,
        scale,
        step: mean(&|p| p.0.hz / p.2 as f32) / rate * 4_294_967_296.0,
        level: Real::sqrt(total),
        sides: [0, 1].map(|side| powers(&|p| p.sides[side])),
        airflow: parts.iter().map(|p| p.0.pipe.airflow).sum(),
        reed: parts[0].0.pipe.reed,
        attack: mean(&|p| p.0.pipe.attack),
        speak: mean(&|p| p.0.pipe.speak),
        release: mean(&|p| p.0.pipe.release),
        chiff: powers(&|p| p.chiff),
        chiff_decay: mean(&|p| p.0.pipe.chiff_decay),
        breath: powers(&|p| p.breath),
        band: mean(&|p| p.0.pipe.band),
        drift: mean(&|p| p.0.pipe.drift),
        struck: parts[0].0.pipe.struck,
    }
}

/// Adds the waves (speaking, then steady) of harmonics of `power` to `waves`, `longest` frames each at most, and gives
/// where they start, their frames' power of two and what a frame of 1 is.
fn store(
    amps: &[(f32, f32)],
    power: f32,
    longest: usize,
    sine: &[f32],
    mut random: Random,
    waves: &mut Vec<i16>,
) -> (u32, u32, f32) {
    // every pipe as loud as its rank's level says, whatever its harmonics
    let scale = if power > 0.0 { Real::sqrt(2.0 / power) } else { 0.0 };
    let (mut speaking, mut steady) = (vec![0.0f32; longest], vec![0.0f32; longest]);
    for (h, amp) in amps.iter().enumerate().filter(|(_, a)| a.1 > 0.0) {
        // each pipe's harmonics at phases of its own, the same in both waves, so that ranks drawn together do not add up to
        // one peaky wave. Not its fundamental's: two stops of one pitch could cancel for seconds
        let mut at = if h == 0 { 0 } else { random.bits() as usize % longest };
        for (a, b) in speaking.iter_mut().zip(&mut steady) {
            let s = sine[at % longest * (sine.len() / longest)] * scale;
            *a += amp.0 * s;
            *b += amp.1 * s;
            at += h + 1;
        }
    }
    // a shorter wave is every so many frames of the whole one, the same values, from a frame earlier: the reads are a
    // frame behind the phase, and a frame of a shorter wave is more of the cycle
    let frames = frames(amps, longest);
    let every = longest / frames;
    let peak = speaking.iter().chain(&steady).fold(0.0f32, |m, x| m.max(x.abs()));
    let one = if peak > 0.0 { 32767.0 / peak } else { 0.0 };
    let wave = waves.len();
    for w in [&speaking, &steady] {
        let start = waves.len();
        waves.extend((0..frames).map(|j| Real::round(w[(j * every + longest + 1 - every) % longest] * one) as i16));
        waves.extend_from_within(start..start + PAST);
    }
    (wave as u32, frames.trailing_zeros(), if peak > 0.0 { peak / 32767.0 } else { 0.0 })
}

/// The fewest frames, a power of two up to `longest`, whose cubic strays from these harmonics (speaking, steady) by at
/// most [`STRAY`]: at a frame and a half between two, the worst, a harmonic of `w` radians a frame strays by about
/// 0.0234 w^4 of its own.
fn frames(amps: &[(f32, f32)], longest: usize) -> usize {
    let power: f32 = amps.iter().map(|a| a.0 * a.0 + a.1 * a.1).sum();
    let mut frames = SHORTEST;
    while frames < longest {
        let stray = |(h, a): (usize, &(f32, f32))| {
            let w = core::f32::consts::TAU * (h + 1) as f32 / frames as f32;
            let e = 0.0234 * (w * w) * (w * w);
            (a.0 * a.0 + a.1 * a.1) * e * e
        };
        if amps.iter().enumerate().map(stray).sum::<f32>() <= STRAY * power {
            break;
        }
        frames *= 2;
    }
    frames
}

/// One cycle of a sine, [`COMPOUND_WAVE`] frames.
pub fn sine() -> Vec<f32> {
    (0..COMPOUND_WAVE).map(|i| Real::sin(core::f64::consts::TAU * i as f64 / COMPOUND_WAVE as f64) as f32).collect()
}

/// Between the second and third of four values.
#[inline(always)]
pub fn cubic<T>([a, b, c, d]: [T; 4], f: T) -> T
where
    T: Copy + Add<Output = T> + Sub<Output = T> + Mul<Output = T> + Mul<f32, Output = T>,
{
    let c1 = (c - a) * 0.5f32;
    let c2 = a - b * 2.5f32 + c * 2.0f32 - d * 0.5f32;
    let c3 = (d - a) * 0.5f32 + (b - c) * 1.5f32;
    ((c3 * f + c2) * f + c1) * f + b
}
