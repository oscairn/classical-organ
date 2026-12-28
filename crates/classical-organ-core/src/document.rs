// SPDX-License-Identifier: AGPL-3.0-or-later
//! A model document: the `model.json` of an `org.oscairn.classical-organ.model` item, one whole organ (docs/models.md).
//! A document is untrusted input: unknown fields, unknown references and values out of range are refused, never clamped.
use alloc::{borrow::ToOwned, format, string::String, vec::Vec};
use core::ops::RangeInclusive;

use serde::de::IgnoredAny;
use serde::Deserialize;

use crate::{Registration, BLOCK, CHESTS, COUPLERS, DIVISIONS, ENCLOSURES, GENERALS, STOPS, TREMULANTS};

/// The document's format, which is the item type's id.
pub const FORMAT: &str = "org.oscairn.classical-organ.model";
/// The version this reader reads.
pub const VERSION: u32 = 1;
pub const MAX_BYTES: usize = 4 << 20;
/// The built-in organ's id and document: the one organ there is without any file.
pub const BUILT_IN_ID: &str = "org.oscairn.classical-organ.oscairn";
pub const BUILT_IN: &str = include_str!("oscairn.json");

pub const MAX_RANKS: usize = 512;
pub const MAX_STOP_RANKS: usize = 16;
pub const MAX_CRESCENDO: usize = 128;
/// The keys a Bass Coupler may stop at: a pedalboard's, C2 to G4.
pub const BASS_COUPLER_TOPS: RangeInclusive<u8> = 36..=67;
/// Where it stops in a document that does not say: B3, the top of the Great's lowest two octaves.
pub const BASS_COUPLER_TOP: u8 = 59;
/// Modeled pipes in one organ: 128 MiB of waves.
pub const MAX_MODELED_PIPES: usize = 16384;
pub const MAX_LOOPS: usize = 16;

/// `[key, value]` points, straight lines between them.
#[derive(Clone, Debug, PartialEq, Default, Deserialize)]
#[serde(transparent)]
pub struct Curve(pub Vec<(u8, f32)>);

impl Curve {
    pub fn at(&self, key: f32) -> f32 {
        let (i, j, t) = between(&self.0, key, |p| p.0);
        self.0.get(i).map_or(0.0, |a| a.1 + (self.0[j].1 - a.1) * t)
    }
}

/// The two points around `key` and how far it is from the first to the second.
pub(crate) fn between<T>(points: &[T], key: f32, at: impl Fn(&T) -> u8) -> (usize, usize, f32) {
    let j = points.iter().position(|p| f32::from(at(p)) >= key).unwrap_or(points.len().saturating_sub(1));
    let i = j.saturating_sub(1);
    let (Some(a), Some(b)) = (points.get(i), points.get(j)) else { return (i, i, 0.0) };
    let (a, b) = (f32::from(at(a)), f32::from(at(b)));
    (i, j, if b > a { ((key - a) / (b - a)).clamp(0.0, 1.0) } else { 0.0 })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Flue,
    Reed,
}

/// How the Bass Coupler chooses a pedal key from the Great's held keys.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum BassCouplerMode {
    /// Always plays the lowest key currently held on the Great (at or below the Bass Split).
    #[default]
    Lowest,
    /// Rodgers-style: latches only on a fresh lowest key-down at or below the Bass Split; releasing the latched bass
    /// key while higher keys remain held silences the pedal until a fresh lowest key-down occurs.
    NoRetrigger,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Speaking {
    pub ms: Curve,
    /// How much softer each next harmonic is while the pipe comes to speech, dB.
    pub tilt: f32,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Chiff {
    pub level: f32,
    pub ms: Curve,
}

/// A modeled pipe's voicing; its values over the rank are curves by key.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Voicing {
    pub kind: Kind,
    /// Each harmonic's level in dB, from the first, at some keys.
    pub harmonics: Vec<(u8, Vec<f32>)>,
    pub speaking: Speaking,
    #[serde(default)]
    pub chiff: Option<Chiff>,
    /// The wind noise of a sounding pipe, dB; absent: none.
    #[serde(default)]
    pub breath: Option<f32>,
    /// Off the rank's pitch, cents: a celeste's beating.
    #[serde(default)]
    pub detune: f32,
    /// How far a sounding pipe wanders, cents.
    #[serde(default)]
    pub drift: f32,
    /// How much each pipe differs from its neighbours, 0 to 1.
    #[serde(default)]
    pub variation: f32,
    pub release: Curve,
    /// A chime or a harp: once it has spoken it dies away by `release`, whether its key is held or not.
    #[serde(default)]
    pub struck: bool,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Attack {
    pub sample: String,
    /// Forward loops as `[start, end)` frames. One is drawn at random each time round.
    #[serde(default)]
    pub loops: Vec<(u32, u32)>,
    /// Played when the pipe was silent for at most this long; absent: any time.
    #[serde(default)]
    pub max_silence_ms: Option<f32>,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Release {
    pub sample: String,
    /// The tail's first frame, for one that lies in its attack's recording.
    #[serde(default)]
    pub start: u32,
    /// Played for a key held at most this long; absent: any time.
    #[serde(default)]
    pub max_hold_ms: Option<f32>,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SampledPipe {
    pub key: u8,
    /// What the recording needs to be in tune, cents.
    #[serde(default)]
    pub tune: f32,
    #[serde(default)]
    pub level: f32,
    pub attacks: Vec<Attack>,
    #[serde(default)]
    pub releases: Vec<Release>,
}

/// What the wind does to a rank's pipes.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Wind {
    /// The air a pipe at middle C takes; lower ones take more.
    pub airflow: f32,
    /// Cents and dB for a whole unit of wind pressure.
    pub pitch: f32,
    pub level: f32,
}

impl Default for Wind {
    fn default() -> Self {
        Self { airflow: 1.0, pitch: 40.0, level: 12.0 }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Source {
    Modeled(Voicing),
    /// The pipes of a rank in key order, each with its key. A key without one is silent.
    Sampled(Vec<SampledPipe>),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Rank {
    pub id: String,
    pub footage: f32,
    pub low: u8,
    pub high: u8,
    pub chest: u8,
    pub level: f32,
    /// How far left and right its pipes stand, 0 to 1: C side and C sharp side.
    pub spread: f32,
    pub wind: Wind,
    pub source: Source,
}

#[derive(Clone, Debug)]
pub struct Chest {
    /// Air stored and air supplied for a unit of pressure lost, in pipes.
    pub capacity: f32,
    pub supply: f32,
    pub enclosure: Option<u8>,
}

/// A swell box, closed: its level, and how much more the treble loses.
#[derive(Clone, Debug)]
pub struct Enclosure {
    pub name: String,
    pub level: f32,
    pub shelf_hz: f32,
    pub shelf: f32,
}

#[derive(Clone, Debug)]
pub struct Division {
    pub id: String,
    pub name: String,
    /// From 0.
    pub channel: u8,
}

#[derive(Clone, Debug)]
pub struct Stop {
    /// In its division's block ([`BLOCK`]), whatever slot the document gives it.
    pub slot: u16,
    pub id: String,
    pub name: String,
    pub division: u8,
    /// Ranks and the semitones each is played above the key.
    pub ranks: Vec<(u16, i8)>,
}

#[derive(Clone, Debug)]
pub struct Coupler {
    pub slot: u8,
    pub id: String,
    pub name: String,
    pub from: u8,
    /// None: unison off, which silences `from`'s own keys.
    pub to: Option<u8>,
    pub shift: i8,
}

#[derive(Clone, Debug)]
pub struct Tremulant {
    pub slot: u8,
    pub id: String,
    pub name: String,
    /// One bit a chest.
    pub chests: u32,
    pub rate: f32,
    pub depth: f32,
}

/// One organ, checked, its references turned into places in its lists.
#[derive(Clone, Debug)]
pub struct Organ {
    pub id: String,
    pub name: String,
    pub chests: Vec<Chest>,
    pub enclosures: Vec<Enclosure>,
    pub divisions: Vec<Division>,
    pub ranks: Vec<Rank>,
    pub stops: Vec<Stop>,
    pub couplers: Vec<Coupler>,
    pub tremulants: Vec<Tremulant>,
    /// What is drawn when the organ is chosen.
    pub initial: Registration,
    /// The crescendo's steps after "none", each holding all the ones before it.
    pub crescendo: Vec<Registration>,
    /// What each General piston draws, in place of all that was drawn.
    pub generals: Vec<Registration>,
    /// The highest key of the Great its Bass Coupler takes, a MIDI key.
    pub bass_coupler_top: u8,
    /// How its Bass Coupler chooses a pedal key.
    pub bass_coupler_mode: BassCouplerMode,
}

/// The document as written.
mod raw {
    use super::*;

    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    pub struct Document {
        pub format: String,
        pub version: u32,
        pub info: Info,
        pub chests: Vec<Chest>,
        #[serde(default)]
        pub enclosures: Vec<Enclosure>,
        pub divisions: Vec<Division>,
        pub ranks: Vec<Rank>,
        pub stops: Vec<Stop>,
        #[serde(default)]
        pub couplers: Vec<Coupler>,
        #[serde(default)]
        pub tremulants: Vec<Tremulant>,
        #[serde(default)]
        pub initial: Vec<String>,
        #[serde(default)]
        pub crescendo: Vec<Vec<String>>,
        #[serde(default)]
        pub generals: Vec<Vec<String>>,
        #[serde(default = "bass_coupler_top", rename = "bassCouplerTop")]
        pub bass_coupler_top: u8,
        #[serde(default, rename = "bassCouplerMode")]
        pub bass_coupler_mode: BassCouplerMode,
    }

    fn bass_coupler_top() -> u8 {
        BASS_COUPLER_TOP
    }

    /// The info block every library item has; the organ uses its id and name.
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    #[allow(dead_code)]
    pub struct Info {
        pub id: String,
        pub name: String,
        #[serde(default)]
        description: IgnoredAny,
        #[serde(default)]
        tags: IgnoredAny,
        #[serde(default)]
        color: IgnoredAny,
        #[serde(default)]
        revision: IgnoredAny,
        #[serde(default)]
        parent: IgnoredAny,
        #[serde(default)]
        hash: IgnoredAny,
        #[serde(default)]
        origin: IgnoredAny,
    }

    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    pub struct Chest {
        pub id: String,
        pub capacity: f32,
        pub supply: f32,
        #[serde(default)]
        pub enclosure: Option<String>,
    }

    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    pub struct Closed {
        pub level: f32,
        pub shelf_hz: f32,
        pub shelf: f32,
    }

    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    pub struct Enclosure {
        pub id: String,
        pub name: String,
        pub closed: Closed,
    }

    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    pub struct Division {
        pub id: String,
        pub name: String,
        pub channel: u8,
    }

    #[derive(Deserialize)]
    #[serde(rename_all = "lowercase")]
    pub enum SourceKind {
        Modeled,
        Sampled,
    }

    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    pub struct Rank {
        pub id: String,
        pub source: SourceKind,
        pub footage: f32,
        pub low: u8,
        pub high: u8,
        pub chest: String,
        #[serde(default)]
        pub level: f32,
        #[serde(default)]
        pub spread: f32,
        #[serde(default)]
        pub wind: Wind,
        #[serde(default)]
        pub pipe: Option<Voicing>,
        #[serde(default)]
        pub pipes: Option<Vec<SampledPipe>>,
    }

    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    pub struct StopRank {
        pub rank: String,
        #[serde(default)]
        pub shift: i8,
    }

    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    pub struct Stop {
        pub slot: usize,
        pub id: String,
        pub name: String,
        pub division: String,
        pub ranks: Vec<StopRank>,
    }

    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    pub struct Coupler {
        pub slot: usize,
        pub id: String,
        pub name: String,
        pub from: String,
        #[serde(default)]
        pub to: Option<String>,
        #[serde(default)]
        pub shift: i8,
        #[serde(default)]
        pub unison_off: bool,
    }

    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    pub struct Tremulant {
        pub slot: usize,
        pub id: String,
        pub name: String,
        pub chests: Vec<String>,
        pub rate: f32,
        pub depth: f32,
    }
}

type Check<T = ()> = Result<T, String>;

fn within(what: &str, value: f32, range: RangeInclusive<f32>) -> Check<f32> {
    if range.contains(&value) {
        Ok(value)
    } else {
        Err(format!("{what} is {value}: {} to {}", range.start(), range.end()))
    }
}

fn count<T>(what: &str, list: &[T], range: RangeInclusive<usize>) -> Check {
    if range.contains(&list.len()) {
        Ok(())
    } else {
        Err(format!("{} {what}: {} to {}", list.len(), range.start(), range.end()))
    }
}

fn curve(what: &str, c: &Curve, range: RangeInclusive<f32>) -> Check {
    points(what, &c.0, |p| p.0)?;
    c.0.iter().try_for_each(|p| within(what, p.1, range.clone()).map(drop))
}

fn points<T>(what: &str, list: &[T], key: impl Fn(&T) -> u8) -> Check {
    count(&format!("points of {what}"), list, 1..=16)?;
    if list.iter().any(|p| key(p) > 127) || list.windows(2).any(|w| key(&w[0]) >= key(&w[1])) {
        return Err(format!("the keys of {what} do not rise from 0 to 127"));
    }
    Ok(())
}

/// An id or a name as a host shows it.
fn text(what: &str, s: &str) -> Check<String> {
    if s.is_empty() || s.len() > 64 || s.chars().any(char::is_control) {
        return Err(format!("{what} is not 1 to 64 bytes of text"));
    }
    Ok(s.to_owned())
}

/// Every id is said once; where each is.
fn ids<'a>(what: &str, list: impl Iterator<Item = &'a String> + Clone) -> Check {
    for (i, id) in list.clone().enumerate() {
        text(&format!("a {what} id"), id)?;
        if list.clone().take(i).any(|other| other == id) {
            return Err(format!("two {what} ids are '{id}'"));
        }
    }
    Ok(())
}

fn find<'a>(what: &str, mut list: impl Iterator<Item = &'a String>, id: &str) -> Check<usize> {
    list.position(|other| other == id).ok_or_else(|| format!("no {what} '{id}'"))
}

fn slots(what: &str, slots: impl Iterator<Item = usize> + Clone, most: usize) -> Check {
    for (i, slot) in slots.clone().enumerate() {
        if slot >= most {
            return Err(format!("{what} slot {slot}: 0 to {}", most - 1));
        }
        if slots.clone().take(i).any(|s| s == slot) {
            return Err(format!("two {what}s take slot {slot}"));
        }
    }
    Ok(())
}

/// Moves the stops, in the order of the document's slots, to the slots the plugin has them in: each division's from its
/// own block's first on. A division of more than a block goes on in the blocks no division has; what those do not hold
/// takes any slot left.
fn place(stops: &mut [raw::Stop], divisions: &[raw::Division]) -> Check {
    let mut order: Vec<usize> = (0..stops.len()).collect();
    order.sort_by_key(|&i| stops[i].slot);
    let mut next: Vec<usize> = (0..divisions.len()).map(|d| d * BLOCK).collect();
    let mut free = divisions.len() * BLOCK;
    let (mut taken, mut left) = ([false; STOPS], Vec::new());
    for i in order {
        let d = find("division", divisions.iter().map(|x| &x.id), &stops[i].division)?;
        // at a block's first slot, and not its own block's: the block before is full
        if next[d].is_multiple_of(BLOCK) && next[d] != d * BLOCK {
            if free == STOPS {
                left.push(i);
                continue;
            }
            next[d] = free;
            free += BLOCK;
        }
        stops[i].slot = next[d];
        taken[next[d]] = true;
        next[d] += 1;
    }
    for (i, slot) in left.into_iter().zip((0..STOPS).filter(|&s| !taken[s])) {
        stops[i].slot = slot;
    }
    Ok(())
}

fn sample_id(id: &str) -> Check {
    if id.len() == 64 && id.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
        Ok(())
    } else {
        Err(format!("'{id}' is not a sample id (64 lowercase hex digits)"))
    }
}

/// Limits of a choice list by time: rising, and only the last without one.
fn limits(what: &str, list: impl Iterator<Item = Option<f32>>) -> Check {
    let mut last = Some(0.0);
    for limit in list {
        let Some(before) = last else { return Err(format!("only the last {what} may have no limit")) };
        if let Some(ms) = limit {
            within(what, ms, 0.0..=600_000.0)?;
            if ms <= before {
                return Err(format!("the {what} limits do not rise"));
            }
        }
        last = limit;
    }
    if last.is_some() {
        return Err(format!("the last {what} has a limit"));
    }
    Ok(())
}

impl Voicing {
    fn check(&self) -> Check {
        points("harmonics", &self.harmonics, |p| p.0)?;
        for (_, levels) in &self.harmonics {
            count("harmonics", levels, 1..=crate::pipe::HARMONICS)?;
            levels.iter().try_for_each(|&db| within("a harmonic", db, -120.0..=40.0).map(drop))?;
        }
        curve("speaking.ms", &self.speaking.ms, 1.0..=2000.0)?;
        within("speaking.tilt", self.speaking.tilt, -40.0..=0.0)?;
        if let Some(chiff) = &self.chiff {
            within("chiff.level", chiff.level, -90.0..=0.0)?;
            curve("chiff.ms", &chiff.ms, 1.0..=2000.0)?;
        }
        if let Some(breath) = self.breath {
            within("breath", breath, -120.0..=-20.0)?;
        }
        within("detune", self.detune, -100.0..=100.0)?;
        within("drift", self.drift, 0.0..=20.0)?;
        within("variation", self.variation, 0.0..=1.0)?;
        curve("release", &self.release, 5.0..=5000.0)
    }
}

impl SampledPipe {
    fn check(&self) -> Check {
        within("tune", self.tune, -2400.0..=2400.0)?;
        within("level", self.level, -60.0..=24.0)?;
        count("attacks", &self.attacks, 1..=4)?;
        count("releases", &self.releases, 0..=4)?;
        limits("max_silence_ms", self.attacks.iter().map(|a| a.max_silence_ms))?;
        if !self.releases.is_empty() {
            limits("max_hold_ms", self.releases.iter().map(|r| r.max_hold_ms))?;
        }
        for attack in &self.attacks {
            sample_id(&attack.sample)?;
            count("loops", &attack.loops, 0..=MAX_LOOPS)?;
            if let Some((a, b)) = attack.loops.iter().find(|l| l.0 >= l.1) {
                return Err(format!("a loop from {a} to {b}"));
            }
        }
        self.releases.iter().try_for_each(|r| sample_id(&r.sample))
    }
}

fn rank(r: raw::Rank, chests: &[raw::Chest]) -> Check<Rank> {
    within("footage", r.footage, 0.25..=64.0)?;
    within("level", r.level, -60.0..=24.0)?;
    within("spread", r.spread, 0.0..=1.0)?;
    within("wind.airflow", r.wind.airflow, 0.0..=10.0)?;
    within("wind.pitch", r.wind.pitch, 0.0..=200.0)?;
    within("wind.level", r.wind.level, 0.0..=40.0)?;
    if r.low > r.high || r.high > 127 {
        return Err(format!("keys {} to {}", r.low, r.high));
    }
    let source = match (r.source, r.pipe, r.pipes) {
        (raw::SourceKind::Modeled, Some(voicing), None) => {
            voicing.check()?;
            Source::Modeled(voicing)
        }
        (raw::SourceKind::Sampled, None, Some(pipes)) => {
            count("pipes", &pipes, 1..=128)?;
            if pipes.windows(2).any(|w| w[0].key >= w[1].key)
                || pipes.iter().any(|p| !(r.low..=r.high).contains(&p.key))
            {
                return Err("its pipes' keys do not rise within the rank's".into());
            }
            for pipe in &pipes {
                pipe.check().map_err(|e| format!("key {}: {e}", pipe.key))?;
            }
            Source::Sampled(pipes)
        }
        (raw::SourceKind::Modeled, ..) => return Err("a modeled rank has `pipe` and no `pipes`".into()),
        (raw::SourceKind::Sampled, ..) => return Err("a sampled rank has `pipes` and no `pipe`".into()),
    };
    Ok(Rank {
        chest: find("chest", chests.iter().map(|c| &c.id), &r.chest)? as u8,
        id: r.id,
        footage: r.footage,
        low: r.low,
        high: r.high,
        level: r.level,
        spread: r.spread,
        wind: r.wind,
        source,
    })
}

impl Organ {
    /// The organ compiled in.
    pub fn built_in() -> Self {
        Self::read(BUILT_IN).expect("the built-in organ is checked by its tests")
    }

    /// Reads and checks a document; the error says what is wrong with it.
    pub fn read(text_: &str) -> Check<Self> {
        if text_.len() > MAX_BYTES {
            return Err(format!("larger than {MAX_BYTES} bytes"));
        }
        let mut d: raw::Document = serde_json::from_str(text_).map_err(|e| format!("{e}"))?;
        if d.format != FORMAT {
            return Err(format!("format is '{}', not '{FORMAT}'", d.format));
        }
        if d.version != VERSION {
            return Err(format!("version {}: this organ reads version {VERSION}", d.version));
        }
        count("chests", &d.chests, 1..=CHESTS)?;
        count("enclosures", &d.enclosures, 0..=ENCLOSURES)?;
        count("divisions", &d.divisions, 1..=DIVISIONS)?;
        count("ranks", &d.ranks, 1..=MAX_RANKS)?;
        count("stops", &d.stops, 1..=STOPS)?;
        count("crescendo steps", &d.crescendo, 0..=MAX_CRESCENDO)?;
        count("generals", &d.generals, 0..=GENERALS)?;
        if !BASS_COUPLER_TOPS.contains(&d.bass_coupler_top) {
            let (low, high) = BASS_COUPLER_TOPS.into_inner();
            return Err(format!("bassCouplerTop is {}: {low} to {high}", d.bass_coupler_top));
        }
        ids("chest", d.chests.iter().map(|c| &c.id))?;
        ids("enclosure", d.enclosures.iter().map(|c| &c.id))?;
        ids("division", d.divisions.iter().map(|c| &c.id))?;
        ids("rank", d.ranks.iter().map(|c| &c.id))?;
        // one namespace: a crescendo step names any of the three
        let controls = d.stops.iter().map(|c| &c.id);
        let controls = controls.chain(d.couplers.iter().map(|c| &c.id)).chain(d.tremulants.iter().map(|c| &c.id));
        ids("stop, coupler or tremulant", controls)?;
        slots("stop", d.stops.iter().map(|c| c.slot), STOPS)?;
        slots("coupler", d.couplers.iter().map(|c| c.slot), COUPLERS)?;
        slots("tremulant", d.tremulants.iter().map(|c| c.slot), TREMULANTS)?;
        place(&mut d.stops, &d.divisions)?;

        let registration = |names: &[String], onto: Registration| -> Check<Registration> {
            let mut r = onto;
            for id in names {
                if let Some(s) = d.stops.iter().find(|s| s.id == *id) {
                    r.stops.set(s.slot, true);
                } else if let Some(c) = d.couplers.iter().find(|c| c.id == *id) {
                    r.set_coupler(c.slot, true);
                } else if let Some(t) = d.tremulants.iter().find(|t| t.id == *id) {
                    r.set_tremulant(t.slot, true);
                } else {
                    return Err(format!("no stop, coupler or tremulant '{id}'"));
                }
            }
            Ok(r)
        };
        let initial = registration(&d.initial, Registration::default())?;
        let mut crescendo = Vec::with_capacity(d.crescendo.len());
        for step in &d.crescendo {
            crescendo.push(registration(step, crescendo.last().copied().unwrap_or_default())?);
        }

        let generals = d.generals.iter().map(|ids| registration(ids, Registration::default())).collect::<Check<_>>()?;

        let division = |id: &str| find("division", d.divisions.iter().map(|x| &x.id), id).map(|i| i as u8);
        let mut stops = Vec::with_capacity(d.stops.len());
        for s in &d.stops {
            count(&format!("ranks of stop '{}'", s.id), &s.ranks, 1..=MAX_STOP_RANKS)?;
            let ranks = s.ranks.iter().map(|r| {
                within("a stop's shift", f32::from(r.shift), -60.0..=60.0)?;
                Ok((find("rank", d.ranks.iter().map(|x| &x.id), &r.rank)? as u16, r.shift))
            });
            stops.push(Stop {
                slot: s.slot as u16,
                id: s.id.clone(),
                name: text("a stop's name", &s.name)?,
                division: division(&s.division)?,
                ranks: ranks.collect::<Check<_>>()?,
            });
        }
        let mut couplers = Vec::with_capacity(d.couplers.len());
        for c in &d.couplers {
            if c.to.is_some() == c.unison_off {
                return Err(format!("coupler '{}' has either `to` or `unison_off`", c.id));
            }
            within("a coupler's shift", f32::from(c.shift), -24.0..=24.0)?;
            couplers.push(Coupler {
                slot: c.slot as u8,
                id: c.id.clone(),
                name: text("a coupler's name", &c.name)?,
                from: division(&c.from)?,
                to: c.to.as_deref().map(division).transpose()?,
                shift: c.shift,
            });
        }
        let mut tremulants = Vec::with_capacity(d.tremulants.len());
        for t in &d.tremulants {
            let mut chests = 0;
            for id in &t.chests {
                chests |= 1 << find("chest", d.chests.iter().map(|x| &x.id), id)?;
            }
            tremulants.push(Tremulant {
                slot: t.slot as u8,
                id: t.id.clone(),
                name: text("a tremulant's name", &t.name)?,
                chests,
                rate: within("a tremulant's rate", t.rate, 0.1..=20.0)?,
                depth: within("a tremulant's depth", t.depth, 0.0..=0.5)?,
            });
        }
        let mut chests = Vec::with_capacity(d.chests.len());
        for c in &d.chests {
            within("a chest's capacity", c.capacity, 1.0..=100_000.0)?;
            within("a chest's supply", c.supply, 50.0..=1_000_000.0)?;
            // the wind's step stays stable at any rate the engine runs at
            within("a chest's supply for its capacity", c.supply / c.capacity, 0.1..=100.0)?;
            let enclosure = c.enclosure.as_deref().map(|id| find("enclosure", d.enclosures.iter().map(|x| &x.id), id));
            chests.push(Chest {
                capacity: c.capacity,
                supply: c.supply,
                enclosure: enclosure.transpose()?.map(|i| i as u8),
            });
        }
        let mut enclosures = Vec::with_capacity(d.enclosures.len());
        for e in &d.enclosures {
            enclosures.push(Enclosure {
                name: text("an enclosure's name", &e.name)?,
                level: within("closed.level", e.closed.level, -80.0..=0.0)?,
                shelf_hz: within("closed.shelf_hz", e.closed.shelf_hz, 50.0..=10_000.0)?,
                shelf: within("closed.shelf", e.closed.shelf, -60.0..=0.0)?,
            });
        }
        let mut divisions = Vec::with_capacity(d.divisions.len());
        for x in &d.divisions {
            if !(1..=16).contains(&x.channel) || divisions.iter().any(|y: &Division| y.channel == x.channel - 1) {
                return Err(format!("division '{}': channel {} is not its own, 1 to 16", x.id, x.channel));
            }
            let name = text("a division's name", &x.name)?;
            divisions.push(Division { id: x.id.clone(), name, channel: x.channel - 1 });
        }
        let mut ranks = Vec::with_capacity(d.ranks.len());
        for r in d.ranks {
            let id = r.id.clone();
            ranks.push(rank(r, &d.chests).map_err(|e| format!("rank '{id}': {e}"))?);
        }
        let organ = Self {
            id: text("info.id", &d.info.id)?,
            name: text("info.name", &d.info.name)?,
            chests,
            enclosures,
            divisions,
            ranks,
            stops,
            couplers,
            tremulants,
            initial,
            crescendo,
            generals,
            bass_coupler_top: d.bass_coupler_top,
            bass_coupler_mode: d.bass_coupler_mode,
        };
        if organ.modeled_pipes() > MAX_MODELED_PIPES {
            return Err(format!("{} modeled pipes: at most {MAX_MODELED_PIPES}", organ.modeled_pipes()));
        }
        Ok(organ)
    }

    pub fn modeled_pipes(&self) -> usize {
        let modeled = self.ranks.iter().filter(|r| matches!(r.source, Source::Modeled(_)));
        modeled.map(|r| usize::from(r.high - r.low) + 1).sum()
    }

    /// The samples its sampled ranks play, each once, in the order [`crate::Engine::new`] takes them.
    pub fn samples(&self) -> Vec<&str> {
        let pipes = self.ranks.iter().filter_map(|r| match &r.source {
            Source::Sampled(pipes) => Some(pipes),
            Source::Modeled(_) => None,
        });
        let mut all: Vec<&str> = pipes
            .flatten()
            .flat_map(|p| p.attacks.iter().map(|a| &a.sample).chain(p.releases.iter().map(|r| &r.sample)))
            .map(String::as_str)
            .collect();
        all.sort_unstable();
        all.dedup();
        all
    }

    /// Every distinct `(sample, start, looped)` region its sampled ranks play, in deterministic order.
    /// When streaming large banks, each entry maps 1:1 to a [`oscairn_sample_playback::SampleView`] passed to
    /// [`crate::Engine::with_streams`].
    pub fn sample_regions(&self) -> Vec<SampleRegion> {
        let names = self.samples();
        let find = |id: &str| names.binary_search(&id).expect("sample in organ.samples()");
        let mut out = Vec::new();
        for rank in &self.ranks {
            let Source::Sampled(pipes) = &rank.source else { continue };
            for p in pipes {
                for a in &p.attacks {
                    let sample = find(&a.sample);
                    if a.loops.is_empty() {
                        out.push(SampleRegion { sample, start: 0, looped: None });
                    } else {
                        for &l in &a.loops {
                            out.push(SampleRegion { sample, start: 0, looped: Some(l) });
                        }
                    }
                }
                for r in &p.releases {
                    out.push(SampleRegion { sample: find(&r.sample), start: r.start, looped: None });
                }
            }
        }
        out.sort_unstable();
        out.dedup();
        out
    }
}

/// One region of a sample an organ's sampled pipes play: its index in [`Organ::samples`], its starting frame (`0` for
/// attacks, `release.start` for releases), and its optional forward loop (`Some((start, end))` for a looped attack,
/// `None` for a one-shot attack or release).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SampleRegion {
    pub sample: usize,
    pub start: u32,
    pub looped: Option<(u32, u32)>,
}
