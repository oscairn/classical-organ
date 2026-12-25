// SPDX-License-Identifier: AGPL-3.0-or-later
//! Compound stops (a mixture, a cornet, a sesquialtera): the ranks one stop always plays together, sounded as one pipe a
//! key. Their waves are summed when the organ is prepared ([`crate::pipe::combine`]), so that a Mixture IV costs what a
//! Principal does.
use alloc::vec::Vec;

use crate::document::{Organ, Rank, Source, Stop, Voicing, MAX_MODELED_PIPES};
use crate::pipe;

/// How far from a whole multiple of the pitch they share a pipe may be, cents: a fifth of seven semitones is (2.0), a
/// celeste is not.
const OFF: f32 = 2.5;
/// The lowest pipe is at most this harmonic of the pitch they share.
const LOWEST: usize = 8;

/// Ranks that sound as one, played by the stops with this list of them.
#[derive(Clone, Debug, PartialEq)]
pub struct Compound {
    /// As in [`Stop::ranks`].
    pub ranks: Vec<(u16, i8)>,
    /// The keys on which any of them has a pipe.
    pub keys: u128,
}

/// A rank's pipe in a compound: the rank's place, its voicing and the pipe's own key.
type Part<'a> = (usize, &'a Rank, &'a Voicing, u8);

/// The pipes on `key`, and which harmonic each is of the pitch they share. None if there is no such pitch, or two of them
/// sound the same one: those are drawn together to beat.
pub fn parts<'a>(organ: &'a Organ, ranks: &[(u16, i8)], key: u8) -> Option<Vec<(Part<'a>, usize)>> {
    let mut found: Vec<(Part, f32)> = Vec::with_capacity(ranks.len());
    for &(r, up) in ranks {
        let rank = &organ.ranks[usize::from(r)];
        let Source::Modeled(voicing) = &rank.source else { return None };
        let own = i16::from(key) + i16::from(up);
        if (i16::from(rank.low)..=i16::from(rank.high)).contains(&own) {
            let hz = pipe::frequency(own as u8, rank.footage) * crate::ratio(voicing.detune);
            found.push(((usize::from(r), rank, voicing, own as u8), hz));
        }
    }
    let lowest = found.iter().map(|p| p.1).fold(f32::INFINITY, f32::min);
    let (near, far) = (1.0 / crate::ratio(OFF), crate::ratio(OFF));
    (1..=LOWEST).find_map(|n| {
        let mut all: Vec<(Part, usize)> = Vec::with_capacity(found.len());
        for &(part, hz) in &found {
            let of = hz * n as f32 / lowest;
            let number = oscairn_sample_playback::math::Real::round(of);
            if !(near..=far).contains(&(of / number)) || all.iter().any(|p| p.1 == number as usize) {
                return None;
            }
            all.push((part, number as usize));
        }
        Some(all)
    })
}

/// The organ's compounds, in the order of its stops. Ranks another stop plays in another way stay pipes of their own:
/// there a pipe both stops ask for sounds once.
pub fn compounds(organ: &Organ) -> Vec<Compound> {
    let mut all: Vec<Compound> = Vec::new();
    let mut pipes = organ.modeled_pipes();
    for stop in &organ.stops {
        if stop.ranks.len() < 2 || all.iter().any(|c| c.ranks == stop.ranks) {
            continue;
        }
        let Some(keys) = alike(organ, stop) else { continue };
        // a small document must not ask for more memory than the largest organ
        pipes += keys.count_ones() as usize;
        if pipes > MAX_MODELED_PIPES {
            break;
        }
        all.push(Compound { ranks: stop.ranks.clone(), keys });
    }
    all
}

/// Whether rank `rank` sounds in one of them.
pub fn has(compounds: &[Compound], rank: usize) -> bool {
    compounds.iter().any(|c| c.ranks.iter().any(|r| usize::from(r.0) == rank))
}

/// The keys of `stop` if all its pipes can sound as one: modeled, blown and boxed alike, and on every key in one pitch's
/// harmonics.
fn alike(organ: &Organ, stop: &Stop) -> Option<u128> {
    let plays = |s: &Stop, rank: u16| s.ranks.iter().any(|r| r.0 == rank);
    if organ.stops.iter().any(|s| s.ranks != stop.ranks && stop.ranks.iter().any(|r| plays(s, r.0))) {
        return None;
    }
    let first = &organ.ranks[usize::from(stop.ranks[0].0)];
    let Source::Modeled(voicing) = &first.source else { return None };
    let mut keys = 0u128;
    for key in 0..128u8 {
        let parts = parts(organ, &stop.ranks, key)?;
        let same = |((_, rank, v, _), _): &(Part, usize)| {
            (rank.chest, rank.wind, v.kind, v.struck) == (first.chest, first.wind, voicing.kind, voicing.struck)
        };
        if !parts.iter().all(same) {
            return None;
        }
        keys |= u128::from(!parts.is_empty()) << key;
    }
    Some(keys)
}
