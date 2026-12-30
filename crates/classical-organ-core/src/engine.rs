// SPDX-License-Identifier: AGPL-3.0-or-later
//! Keys to pipes, and pipes to sound.
//!
//! The pipes that should sound are worked out whole from the keys held and what is drawn, 128 keys a word, and compared
//! with the ones that do. So a pipe asked for twice (two stops, a coupler) sounds once, a change of stop or coupler under
//! held keys starts and stops only the pipes that differ, and no order of events leaves a pipe stuck.
//!
//! The ranks of a compound stop (a mixture, a cornet) sound as one pipe a key: past the organ's own ranks, each compound
//! ([`crate::compound`]) is a rank more here.
//!
//! Wind, tremulants and enclosures move every [`TICK`] samples, counted from the engine's start and not from the block's,
//! so the block size does not change the sound.
use alloc::{boxed::Box, collections::BTreeSet, format, string::String, sync::Arc, vec, vec::Vec};

use oscairn_sample_playback::math::Real;
use oscairn_sample_playback::stream::{pool_bytes_for, OfflineSwitch, STREAMS};
use oscairn_sample_playback::{Heads, SampleView, Streams, Window};

use crate::document::{BassCouplerMode, Coupler, Organ, Rank, Source, Stop, Wind, BASS_COUPLER_TOP};
use crate::lanes::{columns, fetch, turn, Floats, Words, LANES};
use crate::pipe::{self, PAST};
use crate::prepared::Prepared;
use crate::sampled::{self, Play};
use crate::{approach, bend, compound, gain, Random, Registration};
use crate::{CHESTS, COUPLERS, DIVISIONS, ENCLOSURES, TREMULANTS};

/// Pipes sounding at once, releases included.
pub const VOICES: usize = 2048;
/// Samples between two steps of the wind, the tremulants and the enclosures.
pub const TICK: usize = 16;
/// A pipe of level 0 dB is this loud (RMS), so that a full organ stays below full scale.
const PIPE_LEVEL: f32 = 0.015;
/// Below this a releasing pipe has ended (-80 dB).
const SILENCE: f32 = 1e-4;
/// The pipes a chest feeds at its nominal pressure: a chord on one stop.
const NOMINAL_PIPES: f32 = 4.0;
/// A note cut short fades with this time constant, ms: below -60 dB in 5 ms.
const CUT_MS: f32 = 0.7;
/// A sampled pipe's loop goes and its release comes with this time constant, ms.
const JOIN_MS: f32 = 6.0;

/// What the player and the host set. Plain values: write them between two renders.
#[derive(Clone, Debug, PartialEq)]
pub struct Controls {
    pub drawn: Registration,
    /// Each enclosure's shoe, 0 closed to 1 open.
    pub shoes: [f32; ENCLOSURES],
    /// 0 to 1 over the organ's steps.
    pub crescendo: f32,
    pub tutti: bool,
    /// The lowest key held on the division `great` plays `pedal` too, unless it is above `bass_split`.
    pub bass_coupler: bool,
    /// The highest key the bass coupler takes, a MIDI key.
    pub bass_split: u8,
    /// How the bass coupler chooses a pedal key; `None` uses the organ's own (`bassCouplerMode`).
    pub bass_mode: Option<BassCouplerMode>,
    /// The highest key held on the division `great` plays `swell` too.
    pub melody_coupler: bool,
    pub volume_db: f32,
    /// The A above middle C, Hz.
    pub tuning: f32,
    /// How far the wind gives under load, 0 (a rigid supply) to 2; 1 is the organ's own.
    pub flexibility: f32,
    /// How far each pipe wanders, 0 to 2; 1 is the rank's own.
    pub instability: f32,
    /// The chiff's level, 0 to 2.
    pub chiff: f32,
    pub tremulant_rate: f32,
    pub tremulant_depth: f32,
}

impl Default for Controls {
    fn default() -> Self {
        Self {
            drawn: Registration::default(),
            shoes: [1.0; ENCLOSURES],
            crescendo: 0.0,
            tutti: false,
            bass_coupler: false,
            bass_split: BASS_COUPLER_TOP,
            bass_mode: None,
            melody_coupler: false,
            volume_db: 0.0,
            tuning: 440.0,
            flexibility: 1.0,
            instability: 1.0,
            chiff: 1.0,
            tremulant_rate: 1.0,
            tremulant_depth: 1.0,
        }
    }
}

struct Modeled {
    /// Its place in the engine's modeled pipes.
    pipe: u32,
    phase: u32,
    band: [f32; 2],
    /// Speaking 0 to steady 1.
    spoken: f32,
    chiff: f32,
    drift: f32,
}

struct Sampled {
    /// Its place in the engine's sampled pipes, and which of the pipe's attacks it began with.
    pipe: u32,
    attack: u8,
    main: Play,
    tail: Option<Play>,
    /// What a cut leaves of both.
    left: f32,
}

enum Sound {
    Modeled(Modeled),
    Sampled(Sampled),
}

struct Voice {
    on: bool,
    held: bool,
    /// Ends at once, faded.
    cut: bool,
    rank: u16,
    key: u8,
    chest: u8,
    bus: u8,
    airflow: f32,
    wind: Wind,
    /// Left and right.
    level: [f32; 2],
    envelope: f32,
    /// The wind's part of pitch and level now.
    pitch: f32,
    blow: f32,
    started: u64,
    released_at: u64,
    random: Random,
    sound: Sound,
}

/// Octaves from the lowest pipe's to past the hearing, in which [`Engine::rate_ranks`] weighs ranks against each other.
const OCTAVES: usize = 16;
/// The octaves a rank's harmonics reach, from two below its key's: 32' to the 64th harmonic of the highest mixture's.
const REACH: usize = 12;

/// Where a rank's pipes are, and what is the same for all of them.
struct RankAt {
    /// None if it only sounds in a compound.
    keys: u128,
    /// The first of its keys' places in `Engine::pipes` and `Engine::ended`.
    first: u32,
    low: u8,
    chest: u8,
    wind: Wind,
    level: f32,
    /// The power of one pipe by octave, from two octaves below its key's own.
    power: [f32; REACH],
    /// How well a pipe carries in a full organ: see [`carries`].
    carries: f32,
}

/// Keys that play a division: the ones held on it, or what a coupler makes of another's.
#[derive(Clone, Copy, Default)]
struct Route {
    from: u8,
    to: u8,
    shift: i8,
    /// The keys of `from` it takes.
    keys: u128,
}

/// The keys' own division, every coupler, and the Bass and Melody Couplers.
const ROUTES: usize = DIVISIONS + COUPLERS + 2;

struct ChestNow {
    pressure: f32,
    /// What its pipes feel: the pressure, scaled by the flexibility, and its tremulants. 1 is nominal.
    wind: f32,
}

#[derive(Clone, Copy, Default)]
struct TremulantNow {
    phase: f32,
    depth: f32,
}

#[derive(Clone, Copy)]
struct EnclosureNow {
    position: f32,
    /// Its level and its treble's, and what each moves by a sample.
    level: f32,
    shelf: f32,
    level_step: f32,
    shelf_step: f32,
    /// The filter's step and its state.
    low: f32,
    state: [f32; 2],
}

const BUSES: usize = ENCLOSURES + 1;
/// By bus, then left and right.
type Buses = [[[f32; TICK]; 2]; BUSES];
/// The bus of pipes in no enclosure.
const OPEN: u8 = ENCLOSURES as u8;

const NO_PIPE: u32 = u32::MAX;
/// The clock's start, long after any pipe last sounded.
const START: u64 = 1 << 40;

pub struct Engine {
    organ: Arc<Organ>,
    pub controls: Controls,
    /// The keys held on each MIDI channel, a bit a key.
    pub held: [u128; 16],
    /// The pipes the next [`Engine::follow`] ends fade in a few milliseconds (a choke).
    pub cut: bool,
    rate: f32,
    now: u64,
    until_tick: usize,
    modeled: Arc<Prepared>,
    sampled: Vec<sampled::Pipe>,
    /// The organ's ranks, then its compounds.
    ranks: Vec<RankAt>,
    /// By stop: the places in `ranks` it plays and the semitones each is above the key.
    plays: Vec<Vec<(u16, i8)>>,
    /// By rank and key: a place in `modeled` or `sampled`, or NO_PIPE.
    pipes: Vec<u32>,
    /// By rank and key: when the pipe last ended its note.
    ended: Vec<u64>,
    /// By rank and key: the voice it last started in, so that a full organ's keys let go do not each look through
    /// every voice.
    voice_of: Vec<u16>,
    /// By rank: the level its wind gives its pipes, and the tick it is for. A rank's pipes are on one chest and blown
    /// alike, so a tick works it out once and not once a pipe.
    blows: Vec<(u64, f32)>,
    /// The pipes asked for that `limit` lets sound, by rank, and what that followed from.
    sounding: Vec<u128>,
    wanted: Vec<u128>,
    /// Those asked for that `limit` leaves out.
    spared: Vec<u128>,
    /// How much of what is asked for each rank is heard as, and the ranks by it, the most heard first.
    heard: Vec<f32>,
    order: Vec<u16>,
    /// Pre-allocated scratch for [`Engine::fade_released`] so `resolve` never puts `VOICES` entries on the stack.
    released: Vec<(f32, u16)>,
    resolved: (Registration, [u128; 16], [bool; 2], u8, Option<BassCouplerMode>),
    /// The key currently latched by the Bass Coupler in [`BassCouplerMode::NoRetrigger`].
    bass_latched: Option<u8>,
    /// The Great's held keys on the previous [`Engine::resolve`], to detect fresh key-downs.
    prev_great: u128,
    /// IMPORTANT: `voices` (which may hold `Reader`s pointing into `samples`) MUST be declared before `samples`
    /// and `streams` so Rust drops `voices` before `samples` and `streams`.
    voices: Vec<Voice>,
    /// Pinned heap slice so `&SampleView` pointers held by `Reader`s stay valid for the lifetime of `Engine`.
    samples: Box<[SampleView]>,
    streams: Option<Streams>,
    /// One `Heads<4>` per voice main (`2 * v`) and tail (`2 * v + 1`), allocated only when streaming.
    stream_heads: Option<Box<[Heads<4>]>>,
    /// Scratch window for streamed reads, allocated only when streaming.
    stream_window: Option<Box<Window>>,
    active: usize,
    /// Every voice below this one is on.
    free: usize,
    /// Every voice from this one on is off: the loops over the voices stop here.
    top: usize,
    /// The pipes it may keep, those it gave up and that fade not counted (`oscairn.voice-budget`).
    limit: usize,
    /// More pipes sound than a new `limit`, or it has room again for pipes given up.
    over: bool,
    /// The limit that brings back the pipes given up; past every limit if there are none.
    back: usize,
    chests: [ChestNow; CHESTS],
    tremulants: [TremulantNow; TREMULANTS],
    enclosures: [EnclosureNow; ENCLOSURES],
    volume: f32,
    volume_step: f32,
    tail: u32,
    shoe_step: f32,
    trem_step: f32,
    cut_step: f32,
    join_step: f32,
}

impl Engine {
    /// Fixed per-instance memory for the engine struct and its pre-allocated voice pool.
    pub const CONTEXT_BYTES: usize =
        core::mem::size_of::<Self>() + VOICES * (core::mem::size_of::<Voice>() + core::mem::size_of::<(f32, u16)>());
    /// Additional per-instance memory when streaming from disk with `rings` stream rings
    /// (ring pool + voice heads + scratch window).
    pub const fn stream_context_bytes(rings: usize) -> usize {
        pool_bytes_for(rings) + VOICES * 2 * core::mem::size_of::<Heads<4>>() + core::mem::size_of::<Window>()
    }
    /// Additional per-instance memory for the default [`STREAMS`] ring pool.
    pub const STREAM_CONTEXT_BYTES: usize = Self::stream_context_bytes(STREAMS);

    /// Prepares every pipe for a sample rate. `samples` is the audio of [`Organ::samples`], in that order, in memory whole.
    pub fn new(organ: Arc<Organ>, samples: Vec<SampleView>, rate: f32) -> Result<Self, String> {
        Self::build(organ, samples, None, false, rate)
    }

    /// Prepares every pipe for a sample rate with region-based views matching [`Organ::sample_regions`], optionally
    /// backed by a [`Streams`] pool for disk streaming.
    pub fn with_streams(
        organ: Arc<Organ>,
        regions: Vec<SampleView>,
        streams: Option<Streams>,
        rate: f32,
    ) -> Result<Self, String> {
        Self::build(organ, regions, streams, true, rate)
    }

    fn build(
        organ: Arc<Organ>,
        samples: Vec<SampleView>,
        streams: Option<Streams>,
        by_regions: bool,
        rate: f32,
    ) -> Result<Self, String> {
        if !(8000.0..=768_000.0).contains(&rate) {
            return Err(format!("a sample rate of {rate} Hz"));
        }
        let regions = if by_regions { organ.sample_regions() } else { Vec::new() };
        if by_regions {
            if samples.len() != regions.len() {
                return Err(format!("expected {} sample regions, got {}", regions.len(), samples.len()));
            }
            for (i, view) in samples.iter().enumerate() {
                view.check().map_err(|e| format!("sample region {i}: {e}"))?;
                if view.streams() && streams.is_none() {
                    return Err("streamed samples require a stream pool".into());
                }
            }
        }
        let names = organ.samples();
        let modeled = Prepared::of(&organ, rate);
        let (mut next, mut sampled) = (0u32, Vec::new());
        let (mut ranks, mut pipes) = (Vec::with_capacity(organ.ranks.len()), Vec::new());
        let mut tail = 0.0f32;
        for rank in &organ.ranks {
            let first = pipes.len();
            pipes.resize(first + usize::from(rank.high - rank.low) + 1, NO_PIPE);
            let mut keys = 0u128;
            let whole = compound::has(&modeled.compounds, ranks.len());
            match &rank.source {
                Source::Modeled(voicing) => {
                    for key in rank.low..=rank.high {
                        tail = tail.max(voicing.release.at(f32::from(key)) * 0.002 * rate);
                        if whole {
                            continue;
                        }
                        pipes[first + usize::from(key - rank.low)] = next;
                        next += 1;
                        keys |= 1 << key;
                    }
                }
                Source::Sampled(list) => {
                    for p in list {
                        let pipe = if by_regions {
                            sampled::Pipe::new_regions(p, &names, &regions, &samples, rate)
                        } else {
                            sampled::Pipe::new(p, &names, &samples, rate)
                        }
                        .map_err(|e| format!("rank '{}' key {}: {e}", rank.id, p.key))?;
                        for release in &pipe.releases {
                            let view = &samples[release.sample as usize];
                            let frames = (view.frames() - release.start) as f32;
                            tail = tail.max(frames * rate / (view.rate() * pipe.tune));
                        }
                        pipes[first + usize::from(p.key - rank.low)] = sampled.len() as u32;
                        sampled.push(pipe);
                        keys |= 1 << p.key;
                    }
                }
            }
            let power = octaves(rank, 0, rate);
            ranks.push(RankAt {
                keys,
                first: first as u32,
                low: rank.low,
                chest: rank.chest,
                wind: rank.wind,
                level: gain(rank.level),
                power,
                carries: carries(&power),
            });
        }
        let mut plays: Vec<_> = organ.stops.iter().map(|s| s.ranks.clone()).collect();
        for c in &modeled.compounds {
            plays.iter_mut().filter(|p| **p == c.ranks).for_each(|p| *p = vec![(ranks.len() as u16, 0)]);
            let (first, low, high) = (pipes.len(), c.keys.trailing_zeros(), c.keys.ilog2());
            pipes.resize(first + (high - low) as usize + 1, NO_PIPE);
            each(c.keys, |key| {
                pipes[first + usize::from(key) - low as usize] = next;
                next += 1;
            });
            let rank = &organ.ranks[usize::from(c.ranks[0].0)];
            let mut power = [0.0; REACH];
            for &(r, up) in &c.ranks {
                let part = octaves(&organ.ranks[usize::from(r)], up, rate);
                power.iter_mut().zip(part).for_each(|(sum, p)| *sum += p);
            }
            ranks.push(RankAt {
                keys: c.keys,
                first: first as u32,
                low: low as u8,
                chest: rank.chest,
                wind: rank.wind,
                level: 1.0, // its pipes' levels hold its ranks'
                carries: carries(&power),
                power,
            });
        }
        let ticks = rate / TICK as f32;
        let idle = |i| Voice {
            on: false,
            held: false,
            cut: false,
            rank: 0,
            key: 0,
            chest: 0,
            bus: 0,
            airflow: 0.0,
            wind: Wind::default(),
            level: [0.0; 2],
            envelope: 0.0,
            pitch: 1.0,
            blow: 1.0,
            started: 0,
            released_at: 0,
            random: Random::new(i),
            sound: Sound::Modeled(Modeled { pipe: 0, phase: 0, spoken: 0.0, chiff: 0.0, band: [0.0; 2], drift: 0.0 }),
        };
        let needs_heads = streams.is_some();
        let stream_heads =
            needs_heads.then(|| (0..VOICES * 2).map(|_| Heads::default()).collect::<Vec<_>>().into_boxed_slice());
        let stream_window = needs_heads.then(|| Box::new(Window::default()));
        let mut engine = Self {
            controls: Controls::default(),
            held: [0; 16],
            cut: false,
            rate,
            now: START,
            until_tick: 0,
            modeled,
            sampled,
            samples: samples.into_boxed_slice(),
            streams,
            stream_heads,
            stream_window,
            ended: vec![0; pipes.len()],
            voice_of: vec![0; pipes.len()],
            blows: vec![(0, 1.0); ranks.len()],
            sounding: vec![0; ranks.len()],
            wanted: vec![0; ranks.len()],
            spared: vec![0; ranks.len()],
            heard: vec![0.0; ranks.len()],
            order: (0..ranks.len() as u16).collect(),
            released: vec![(0.0, 0); VOICES],
            resolved: Default::default(),
            bass_latched: None,
            prev_great: 0,
            ranks,
            plays,
            pipes,
            voices: (0..VOICES as u32).map(idle).collect(),
            active: 0,
            free: 0,
            top: 0,
            limit: VOICES,
            over: false,
            back: usize::MAX,
            chests: core::array::from_fn(|_| ChestNow { pressure: 1.0, wind: 1.0 }),
            tremulants: Default::default(),
            enclosures: core::array::from_fn(|i| {
                let hz = organ.enclosures.get(i).map_or(1000.0, |e| e.shelf_hz);
                EnclosureNow {
                    position: 1.0,
                    level: 1.0,
                    shelf: 1.0,
                    level_step: 0.0,
                    shelf_step: 0.0,
                    low: 1.0 - Real::exp(-core::f32::consts::TAU * hz / rate),
                    state: [0.0; 2],
                }
            }),
            volume: 1.0,
            volume_step: 0.0,
            tail: tail as u32 + (0.05 * rate) as u32,
            shoe_step: approach(25.0, ticks),
            trem_step: approach(150.0, ticks),
            cut_step: approach(CUT_MS, rate),
            join_step: approach(JOIN_MS, rate),
            organ,
        };
        engine.controls.drawn = engine.organ.initial;
        engine.controls.bass_split = engine.organ.bass_coupler_top;
        engine.silence();
        Ok(engine)
    }

    pub fn organ(&self) -> &Arc<Organ> {
        &self.organ
    }
    /// Pipes sounding, releases included.
    pub fn active(&self) -> usize {
        self.active
    }
    /// Keep at most `limit` pipes (0: as many as there are voices). Past it, the next [`Engine::follow`] fades the quietest
    /// released pipes, then the ranks least heard among what is held, on every key alike; each key keeps a pipe while there
    /// are as many. A key played or lifted later brings those back, and so does a limit half as high again or an eighth
    /// past all that is asked for: a host that has heard only a last few pipes die away takes each for dear, and gives the
    /// next chord far too low a limit for some blocks. One that rises by less leaves the pipes as they are, so that they do
    /// not come and go with the host's measurements.
    pub fn set_limit(&mut self, limit: usize) {
        let before = self.limit;
        self.limit = if limit == 0 { VOICES } else { limit.min(VOICES) };
        self.over |= self.limit > before && self.limit >= self.back || self.pipes().count() > self.limit;
    }
    /// Each pipe's key and loudness (its envelope), but those cut short.
    pub fn pipes(&self) -> impl Iterator<Item = (u8, f32)> + '_ {
        self.voices[..self.top].iter().filter(|v| v.on && !v.cut).map(|v| (v.key, v.envelope))
    }
    /// The longest a pipe sounds past its key, in samples.
    pub fn tail(&self) -> u32 {
        self.tail
    }
    /// Its modeled pipes, which other engines may play too.
    pub fn prepared(&self) -> &Arc<Prepared> {
        &self.modeled
    }
    /// Bytes of its modeled pipes and of its samples (shared sample buffers counted once).
    pub fn bytes(&self) -> (usize, usize) {
        let mut seen = BTreeSet::new();
        let samples = self
            .samples
            .iter()
            .flat_map(SampleView::buffers)
            .filter(|b| seen.insert(Arc::as_ptr(b) as usize))
            .map(|b| b.len() * 2)
            .sum();
        (self.modeled.bytes(), samples)
    }
    /// Whether any stream ring changed since the last call; the caller wakes its I/O thread once a block.
    #[inline]
    pub fn take_wake(&mut self) -> bool {
        self.streams.as_mut().is_some_and(Streams::take_wake)
    }
    /// Returns the streaming pool's offline render switch, if this engine streams from disk.
    pub fn offline_switch(&self) -> Option<OfflineSwitch> {
        self.streams.as_ref().map(Streams::offline_switch)
    }
    /// Number of rings in the disk-streaming pool, or 0 when running wholly in RAM.
    pub fn stream_rings(&self) -> usize {
        self.streams.as_ref().map_or(0, Streams::capacity)
    }
    /// What sounds for the crescendo and Tutti beside what is drawn, joined with it.
    pub fn registration(&self) -> Registration {
        let steps = &self.organ.crescendo;
        let step = if self.controls.tutti {
            steps.len()
        } else {
            let c = finite_clamp(self.controls.crescendo, 0.0, 1.0, 0.0);
            Real::round(c * steps.len() as f32) as usize
        };
        match step.checked_sub(1).and_then(|i| steps.get(i)) {
            Some(added) => self.controls.drawn.union(added),
            None => self.controls.drawn,
        }
    }
    /// The pipes asked for on rank `rank`, a bit a key, those a compound sounds for it too.
    pub fn sounding(&self, rank: usize) -> u128 {
        let Some(spec) = self.organ.ranks.get(rank) else { return 0 };
        let compass = u128::MAX >> (127 - spec.high) & u128::MAX << spec.low;
        let compounds = self.modeled.compounds.iter().zip(&self.sounding[self.organ.ranks.len()..]);
        let parts = compounds.flat_map(|(c, keys)| c.ranks.iter().map(move |&(r, up)| (r, shift(*keys, up))));
        let parts = parts.filter(|(r, _)| usize::from(*r) == rank).fold(0, |all, (_, keys)| all | keys);
        self.sounding[rank] | parts & compass
    }

    /// Every pipe and tail ends now, the keys are up, and the wind is at rest. The controls stay.
    pub fn silence(&mut self) {
        self.held = [0; 16];
        for (v, i) in self.voices.iter_mut().zip(0..) {
            if let Sound::Sampled(s) = &mut v.sound {
                s.main.stop(self.streams.as_mut());
                if let Some(tail) = &mut s.tail {
                    tail.stop(self.streams.as_mut());
                }
            }
            (v.on, v.random) = (false, Random::new(i));
        }
        self.active = 0;
        self.free = 0;
        self.top = 0;
        self.now = START;
        self.ended.fill(0);
        self.blows.fill((0, 1.0));
        self.sounding.fill(0);
        self.resolved = Default::default();
        self.bass_latched = None;
        self.prev_great = 0;
        (self.over, self.back) = (false, usize::MAX);
        self.cut = false;
        self.rest();
    }

    /// Everything that moves jumps to where the controls put it.
    fn rest(&mut self) {
        self.until_tick = 0;
        let supply = |c: usize| self.organ.chests.get(c).map_or(1.0, |c| 1.0 + NOMINAL_PIPES / c.supply);
        for (i, c) in self.chests.iter_mut().enumerate() {
            *c = ChestNow { pressure: supply(i), wind: 1.0 };
        }
        self.tremulants = Default::default();
        for (i, e) in self.enclosures.iter_mut().enumerate() {
            e.position = finite_clamp(self.controls.shoes[i], 0.0, 1.0, 1.0);
            if let Some(spec) = self.organ.enclosures.get(i) {
                (e.level, e.shelf) = shutters(spec.level, spec.shelf, e.position);
            }
            (e.level_step, e.shelf_step, e.state) = (0.0, 0.0, [0.0; 2]);
        }
        (self.volume, self.volume_step) = (gain(finite_clamp(self.controls.volume_db, -60.0, 12.0, 0.0)), 0.0);
    }

    /// Starts and ends the pipes a change of keys, stops or `cut` asks for. [`Engine::render`] does it too: call it
    /// between a key's end and its next start at one sample, or the pipe sounds on.
    pub fn follow(&mut self) -> Registration {
        let registration = self.registration();
        let c = &self.controls;
        let asked = (registration, self.held, [c.bass_coupler, c.melody_coupler], c.bass_split, c.bass_mode);
        if self.cut || self.over || asked != self.resolved {
            let switched = registration != self.resolved.0;
            self.resolved = asked;
            self.resolve(registration, switched);
        }
        registration
    }

    /// Adds the next `left.len().min(right.len())` samples to `left` and `right`.
    pub fn render(&mut self, left: &mut [f32], right: &mut [f32]) {
        let frames = left.len().min(right.len());
        if frames == 0 {
            return;
        }
        let registration = self.follow();
        if self.active == 0 {
            self.now += frames as u64;
            self.rest();
            return;
        }
        let mut at = 0;
        while at < frames {
            if self.until_tick == 0 {
                self.tick(&registration);
                self.until_tick = TICK;
                if self.active == 0 {
                    // the rest is silence, however the host cuts it into blocks
                    self.now += (frames - at) as u64;
                    self.rest();
                    return;
                }
            }
            let n = self.until_tick.min(frames - at);
            self.piece(&mut left[at..at + n], &mut right[at..at + n]);
            self.until_tick -= n;
            self.now += n as u64;
            at += n;
        }
    }

    /// The pipes for what is held and drawn; starts and ends the ones that differ. `switched`: other stops are drawn than
    /// the last time.
    fn resolve(&mut self, registration: Registration, switched: bool) {
        let organ = self.organ.clone();
        let mut held = [0u128; DIVISIONS];
        for (channel, keys) in self.held.iter().enumerate() {
            // a channel no division has plays the first
            let d = organ.divisions.iter().position(|d| usize::from(d.channel) == channel).unwrap_or(0);
            held[d] |= keys;
        }
        // couplers read the keys the player holds, not the ones other couplers add
        let mut routes = [Route::default(); ROUTES];
        let mut count = 0;
        let mut route = |from: usize, to: usize, shift, keys| {
            routes[count] = Route { from: from as u8, to: to as u8, shift, keys };
            count += 1;
        };
        let drawn = |slot: u8| registration.couplers >> slot & 1 != 0;
        for d in 0..organ.divisions.len() {
            let off = |c: &Coupler| c.to.is_none() && usize::from(c.from) == d && drawn(c.slot);
            if !organ.couplers.iter().any(off) {
                route(d, d, 0, u128::MAX);
            }
        }
        for c in organ.couplers.iter().filter(|c| drawn(c.slot)) {
            if let Some(to) = c.to {
                route(c.from.into(), to.into(), c.shift, u128::MAX);
            }
        }
        let division = |id: &str| organ.divisions.iter().position(|d| d.id == id);
        let bass_mode = self.controls.bass_mode.unwrap_or(organ.bass_coupler_mode);
        if let Some(from) = division("great") {
            let great = held[from];
            let newly_pressed = great & !self.prev_great;
            self.prev_great = great;
            let bass_key = if !self.controls.bass_coupler {
                self.bass_latched = None;
                None
            } else {
                match bass_mode {
                    BassCouplerMode::Lowest => {
                        self.bass_latched = None;
                        (great != 0).then(|| great.trailing_zeros() as u8).filter(|&k| k <= self.controls.bass_split)
                    }
                    BassCouplerMode::NoRetrigger => {
                        if let Some(latched) = self.bass_latched {
                            if great >> latched & 1 == 0 || latched > self.controls.bass_split {
                                self.bass_latched = None;
                            } else if newly_pressed != 0 {
                                let new_low = newly_pressed.trailing_zeros() as u8;
                                if new_low < latched && new_low <= self.controls.bass_split {
                                    self.bass_latched = Some(new_low);
                                }
                            }
                        }
                        if self.bass_latched.is_none() && newly_pressed != 0 {
                            let new_low = newly_pressed.trailing_zeros() as u8;
                            if new_low <= self.controls.bass_split && u32::from(new_low) <= great.trailing_zeros() {
                                self.bass_latched = Some(new_low);
                            }
                        }
                        self.bass_latched
                    }
                }
            };
            if let Some(key) = bass_key {
                if let Some(to) = division("pedal") {
                    route(from, to, 0, 1u128 << key);
                }
            }
            if self.controls.melody_coupler && great != 0 {
                if let Some(to) = division("swell") {
                    route(from, to, 0, 1u128 << great.ilog2());
                }
            }
        }
        let routes = &routes[..count];
        let mut keys = [0u128; DIVISIONS];
        for r in routes {
            keys[usize::from(r.to)] |= shift(held[usize::from(r.from)] & r.keys, r.shift);
        }
        self.wanted.fill(0);
        for (stop, plays) in organ.stops.iter().zip(&self.plays) {
            if registration.stops.has(usize::from(stop.slot)) {
                for &(rank, up) in plays {
                    let rank = usize::from(rank);
                    self.wanted[rank] |= shift(keys[usize::from(stop.division)], up) & self.ranks[rank].keys;
                }
            }
        }
        self.over = false;
        let asked = self.trim(&registration, routes, held, switched);
        // ends first: they free voices
        for rank in 0..self.wanted.len() {
            let spared = self.spared[rank];
            each(self.sounding[rank] & !self.wanted[rank], |key| self.release(rank, key, spared >> key & 1 != 0));
        }
        self.fade_released(self.limit - asked);
        for rank in 0..self.wanted.len() {
            each(self.wanted[rank] & !self.sounding[rank], |key| self.start(&organ, rank, key));
            self.sounding[rank] = self.wanted[rank];
        }
        if self.cut && self.held == [0; 16] {
            // with no key left, the pipes already dying away end too
            self.voices[..self.top].iter_mut().for_each(|v| v.cut = true);
        }
        self.cut = false;
    }

    /// Moves the pipes wanted past `limit` to `spared`, and gives how many stay: first the most heard pipe of every key of
    /// every division, by whatever way it sounds; then the one the Bass and the Melody Coupler add; then rank after rank,
    /// the most heard first, each on every played key. What sounds beside the played keys (an octave coupler's pipes)
    /// comes last. A rank with room for some of its keys alone keeps the lowest and the highest, the bass and the melody.
    fn trim(
        &mut self,
        registration: &Registration,
        routes: &[Route],
        held: [u128; DIVISIONS],
        switched: bool,
    ) -> usize {
        self.spared.fill(0);
        self.back = usize::MAX;
        let asked = self.wanted.iter().map(|keys| keys.count_ones() as usize).sum::<usize>();
        if asked <= self.limit {
            return asked;
        }
        self.back = (self.limit + self.limit.div_ceil(2)).min(asked + asked.div_ceil(8)).min(VOICES);
        self.rate_ranks(switched);
        core::mem::swap(&mut self.wanted, &mut self.spared);
        let organ = &self.organ;
        let (wanted, spared, heard) = (&mut self.wanted, &mut self.spared, &self.heard);
        let mut room = self.limit;
        // as many of rank `rank`'s `keys` as there is room for
        let mut keep = |rank: usize, keys: u128| {
            if room == 0 {
                return false;
            }
            let mut next = spared[rank] & keys;
            while next.count_ones() as usize > room {
                let above = next & (next - 1);
                // the lowest key between the outer two; of those two, the upper
                next &= !(if above.count_ones() > 1 { above & above.wrapping_neg() } else { above });
            }
            room -= next.count_ones() as usize;
            (wanted[rank], spared[rank]) = (wanted[rank] | next, spared[rank] & !next);
            room > 0
        };
        // a coupled bass or melody key has a pipe of its own division's beside the Great's
        for coupled in [false, true] {
            let mut silent = held;
            for r in routes.iter().filter(|r| (r.keys != u128::MAX) == coupled) {
                loop {
                    let keys = shift(silent[usize::from(r.from)] & r.keys, r.shift);
                    if keys == 0 {
                        break;
                    }
                    let drawn = |s: &Stop| s.division == r.to && registration.stops.has(usize::from(s.slot));
                    let plays =
                        organ.stops.iter().zip(&self.plays).filter(|(s, _)| drawn(s)).flat_map(|(_, plays)| plays);
                    let sounds = plays.map(|&(rank, up)| (usize::from(rank), up));
                    let sounds = sounds.filter(|&(rank, up)| shift(keys, up) & self.ranks[rank].keys != 0);
                    let Some((rank, up)) = sounds.max_by(|a, b| heard[a.0].total_cmp(&heard[b.0])) else { break };
                    let pipes = shift(keys, up) & self.ranks[rank].keys;
                    keep(rank, pipes);
                    silent[usize::from(r.from)] &= !shift(shift(pipes, up.saturating_neg()), r.shift.saturating_neg());
                }
            }
        }
        let played = held.iter().fold(0, |all, keys| all | keys);
        for keys in [played, !played] {
            if !self.order.iter().all(|&rank| keep(rank.into(), keys)) {
                break;
            }
        }
        self.limit
    }

    /// How much each rank asked for is heard in all of it, and the ranks in that order.
    ///
    /// An octave's loudness goes with the 0.3rd power of the sound in it (Stevens), and each pipe has the share of it that
    /// it has of the power. So a soft string in the octaves of the Principals and reeds counts for little, a mixture or a
    /// pedal's 16', with an octave almost to itself, for much. A pure tone counts for less again ([`carries`]).
    /// shortcut: a sampled rank counts by its level, as if every recording were as loud as a modeled pipe; measure the
    /// recordings if hybrid organs shed the wrong ranks
    fn rate_ranks(&mut self, switched: bool) {
        let mut all = [1e-9f32; OCTAVES];
        // its lowest octave's place in `all`, and what its swell box leaves of its power
        let at = |keys: u128, rank: &RankAt, organ: &Organ, enclosures: &[EnclosureNow]| {
            let middle = (keys.trailing_zeros() + keys.ilog2()) / 2;
            let level =
                organ.chests[usize::from(rank.chest)].enclosure.map_or(1.0, |e| enclosures[usize::from(e)].level);
            (middle as usize / 12, level * level)
        };
        let ranks = || self.ranks.iter().zip(&self.wanted).enumerate().filter(|(_, (_, keys))| **keys != 0);
        for (_, (rank, &keys)) in ranks() {
            let (octave, box_) = at(keys, rank, &self.organ, &self.enclosures);
            all[octave..].iter_mut().zip(rank.power).for_each(|(sum, p)| *sum += p * box_);
        }
        let loudness = all.map(|power| Real::exp2(-0.7 * Real::log2(power)));
        self.heard.fill(0.0);
        for (i, (rank, &keys)) in ranks() {
            let (octave, box_) = at(keys, rank, &self.organ, &self.enclosures);
            let own: f32 = loudness[octave..].iter().zip(rank.power).map(|(l, p)| l * p * box_).sum();
            let own = own * rank.carries;
            // what sounds already stays rather than give its place to a rank heard as much, but not over newly drawn stops
            self.heard[i] = own * if self.sounding[i] != 0 && !switched { 1.25 } else { 1.0 };
        }
        let heard = &self.heard;
        self.order.sort_unstable_by(|&a, &b| heard[usize::from(b)].total_cmp(&heard[usize::from(a)]).then(a.cmp(&b)));
    }

    /// Fades the quietest released pipes until at most `most` of them sound on.
    fn fade_released(&mut self, most: usize) {
        let mut count = 0;
        for (i, v) in self.voices[..self.top].iter().enumerate().filter(|(_, v)| v.on && !v.held && !v.cut) {
            self.released[count] = (v.envelope * (v.level[0] + v.level[1]), i as u16);
            count += 1;
        }
        if count > most {
            let fade = count - most;
            self.released[..count].select_nth_unstable_by(fade - 1, |a, b| a.0.total_cmp(&b.0));
            for &(_, i) in &self.released[..fade] {
                self.voices[usize::from(i)].cut = true;
            }
        }
    }

    fn place(&self, rank: usize, key: u8) -> usize {
        self.ranks[rank].first as usize + usize::from(key - self.ranks[rank].low)
    }

    /// Number of stream rings currently held by non-cut voices (`v.on && !v.cut`).
    fn non_cut_rings(&self) -> usize {
        self.voices[..self.top].iter().filter(|v| v.on && !v.cut).map(Voice::ring_count).sum()
    }

    /// Number of non-cut voices waiting for a stream ring (`main` only, or `main` + `tail`).
    fn pending_rings(&self, include_tails: bool) -> usize {
        self.voices[..self.top]
            .iter()
            .filter(|v| v.on && !v.cut)
            .map(|v| match &v.sound {
                Sound::Modeled(_) => 0,
                Sound::Sampled(s) => {
                    usize::from(s.main.needs_ring())
                        + usize::from(include_tails && s.tail.as_ref().is_some_and(Play::needs_ring))
                }
            })
            .sum()
    }

    /// Steals non-cut ring-holders until enough rings are free, in-flight (`RELEASED`), or fading out (`cut`)
    /// to cover all pending streams.
    fn ensure_ring_headroom(&mut self, exclude: Option<usize>, allow_held: bool) {
        let Some(cap) = self.streams.as_ref().map(Streams::capacity) else { return };
        let pending = self.pending_rings(!allow_held);
        let mut active = self.non_cut_rings();
        while active + pending > cap {
            let freed = self.steal_ring(exclude, allow_held);
            if freed == 0 {
                break;
            }
            active = active.saturating_sub(freed);
        }
    }

    /// Steals one stream ring holder for a newly starting pipe (or release tail when `allow_held` is false).
    /// Returns the number of rings held by the stolen voice (0 if no eligible victim exists).
    ///
    /// Priority:
    /// 1. Oldest (tie-break: quietest) releasing tail whose attack has finished crossfading.
    /// 2. When `allow_held` is true: oldest/quietest releasing voice still crossfading.
    /// 3. When `allow_held` is true: oldest/quietest held voice holding a ring.
    ///
    /// Marks the chosen victim `cut = true` (and `held = false`), fading it cleanly to silence in ~6 ms so its
    /// ring is released to the I/O thread without clicks while the newcomer plays from its preloaded RAM head.
    fn steal_ring(&mut self, exclude: Option<usize>, allow_held: bool) -> usize {
        let mut best: Option<(u8, u64, f32, usize)> = None;
        for (i, v) in self.voices[..self.top].iter().enumerate() {
            if Some(i) == exclude || !v.on || v.cut || !v.holds_ring() {
                continue;
            }
            let (tier, age, loud) = if !v.held {
                if v.envelope == 0.0 {
                    (0u8, v.released_at, v.level[0] + v.level[1])
                } else if allow_held {
                    (1u8, v.released_at, v.envelope * (v.level[0] + v.level[1]))
                } else {
                    continue;
                }
            } else if allow_held {
                (2u8, v.started, v.level[0] + v.level[1])
            } else {
                continue;
            };
            let better = match best {
                None => true,
                Some((bt, ba, bl, _)) => (tier, age) < (bt, ba) || (tier == bt && age == ba && loud < bl),
            };
            if better {
                best = Some((tier, age, loud, i));
            }
        }
        if let Some((_, _, _, idx)) = best {
            let victim = &mut self.voices[idx];
            let rings = victim.ring_count();
            victim.held = false;
            victim.cut = true;
            rings
        } else {
            0
        }
    }

    fn start(&mut self, organ: &Organ, rank: usize, key: u8) {
        // a free voice, else the quietest of the releasing ones; with every pipe held, the new one stays silent
        let free = self.voices[self.free..].iter().position(|v| !v.on).map(|v| v + self.free);
        let quietest = || {
            let ending = self.voices.iter().enumerate().filter(|(_, v)| !v.held);
            ending.min_by(|a, b| a.1.envelope.total_cmp(&b.1.envelope)).map(|(i, _)| i)
        };
        let Some(v) = free.or_else(quietest) else { return };
        let place = self.place(rank, key);
        let pipe = self.pipes[place];
        let silence = self.now - self.ended[place];
        let at = &self.ranks[rank];
        let voice = &mut self.voices[v];
        // a compound has no rank of its own in the organ, and is modeled
        let sampled = organ.ranks.get(rank).filter(|r| matches!(r.source, Source::Sampled(_)));
        let mut needs_ring = false;
        let sound = match sampled {
            None => {
                let p = &self.modeled.pipes[pipe as usize];
                // pipes of one key start nearly together: started anywhere, two stops could cancel for seconds
                let phase = (voice.random.next() * 0.17 * 4_294_967_296.0) as i32 as u32;
                // a reed's tongue sounds almost whole at once; a flue pipe builds its sound up
                let spoken = if p.reed { 0.6 } else { 0.0 };
                Sound::Modeled(Modeled { pipe, phase, spoken, chiff: p.chiff, band: [0.0; 2], drift: 0.0 })
            }
            Some(_) => {
                let p = &self.sampled[pipe as usize];
                let Some(attack) = p.attack(silence) else { return };
                let which = p.attacks.iter().position(|a| core::ptr::eq(a, attack)).unwrap_or(0);
                // Release any rings held by a stolen voice before taking a new one.
                if voice.on {
                    if let Sound::Sampled(old) = &mut voice.sound {
                        old.main.stop(self.streams.as_mut());
                        if let Some(tail) = &mut old.tail {
                            tail.stop(self.streams.as_mut());
                        }
                    }
                }
                let head = self.stream_heads.as_deref_mut().map(|h| &mut h[2 * v]);
                // SAFETY: `self.samples` is a pinned `Box<[SampleView]>` dropped after `self.voices`.
                let Some(main) =
                    (unsafe { Play::attack(attack, &self.samples, self.streams.as_mut(), head, &mut voice.random) })
                else {
                    return;
                };
                needs_ring = main.needs_ring();
                Sound::Sampled(Sampled { pipe, attack: which as u8, main, tail: None, left: 1.0 })
            }
        };
        if sampled.is_none() && voice.on {
            if let Sound::Sampled(old) = &mut voice.sound {
                old.main.stop(self.streams.as_mut());
                if let Some(tail) = &mut old.tail {
                    tail.stop(self.streams.as_mut());
                }
            }
        }
        let (own, (airflow, sides)) = match sampled {
            None => {
                let p = &self.modeled.pipes[pipe as usize];
                (p.level * PIPE_LEVEL, (p.airflow, p.sides))
            }
            Some(rank) => (self.sampled[pipe as usize].level, pipe::place(rank, key)),
        };
        let level = at.level * own;
        self.active += usize::from(!voice.on);
        voice.on = true;
        voice.held = true;
        voice.cut = false;
        voice.rank = rank as u16;
        voice.key = key;
        voice.chest = at.chest;
        voice.bus = organ.chests[usize::from(at.chest)].enclosure.unwrap_or(OPEN);
        voice.airflow = airflow;
        voice.wind = at.wind;
        voice.level = sides.map(|side| level * side);
        voice.envelope = if matches!(sound, Sound::Sampled(_)) { 1.0 } else { 0.0 };
        voice.started = self.now;
        voice.released_at = 0;
        voice.sound = sound;
        // a pipe that starts between two ticks starts on the wind there is
        let wind = self.chests[usize::from(voice.chest)].wind;
        let blow = gain((wind - 1.0) * voice.wind.level);
        let tuning = finite_clamp(self.controls.tuning, 390.0, 470.0, 440.0);
        let instability = finite_clamp(self.controls.instability, 0.0, 2.0, 1.0);
        voice.blown(wind, tuning, instability, &self.modeled.pipes, blow);
        if free.is_some() {
            self.free = v + 1;
        }
        self.top = self.top.max(v + 1);
        self.voice_of[place] = v as u16;
        if needs_ring {
            self.ensure_ring_headroom(Some(v), true);
        }
    }

    /// The key's end of a pipe, or its fade if the limit `spared` it.
    fn release(&mut self, rank: usize, key: u8, spared: bool) {
        let place = self.place(rank, key);
        self.ended[place] = self.now;
        let v = usize::from(self.voice_of[place]);
        let ours = |v: &&mut Voice| v.on && v.held && usize::from(v.rank) == rank && v.key == key;
        let last = &mut self.voices[v];
        // at most one voice holds a pipe: the one it last started in, or none if it found none free
        let Some(voice) = Some(last).filter(ours) else { return };
        voice.held = false;
        voice.released_at = self.now;
        voice.cut = self.cut || spared;
        let mut needs_ring = false;
        if let (Sound::Sampled(s), false) = (&mut voice.sound, voice.cut) {
            let head = self.stream_heads.as_deref_mut().map(|h| &mut h[2 * v + 1]);
            s.tail = self.sampled[s.pipe as usize].release(self.now - voice.started).and_then(|r| {
                // SAFETY: `self.samples` is a pinned `Box<[SampleView]>` dropped after `self.voices`.
                unsafe { Play::release(r, &self.samples, self.streams.as_mut(), head) }
            });
            needs_ring = s.tail.as_ref().is_some_and(Play::needs_ring);
        }
        if needs_ring {
            self.ensure_ring_headroom(Some(v), false);
        }
    }

    /// One step of all that moves slowly.
    fn tick(&mut self, registration: &Registration) {
        let c = &self.controls;
        let trem_rate = finite_clamp(c.tremulant_rate, 0.0, 2.0, 1.0);
        let trem_depth = finite_clamp(c.tremulant_depth, 0.0, 2.0, 1.0);
        let flexibility = finite_clamp(c.flexibility, 0.0, 2.0, 1.0);
        let tuning = finite_clamp(c.tuning, 390.0, 470.0, 440.0);
        let instability = finite_clamp(c.instability, 0.0, 2.0, 1.0);
        let volume_db = finite_clamp(c.volume_db, -60.0, 12.0, 0.0);
        let dt = TICK as f32 / self.rate;
        let mut demand = [0.0f32; CHESTS];
        for v in self.voices[..self.top].iter().filter(|v| v.on && v.held) {
            demand[usize::from(v.chest)] += v.airflow;
        }
        let mut shake = [0.0f32; CHESTS];
        for t in &self.organ.tremulants {
            let now = &mut self.tremulants[usize::from(t.slot)];
            let to = if registration.tremulants >> t.slot & 1 != 0 { t.depth * trem_depth } else { 0.0 };
            now.depth += (to - now.depth) * self.trem_step;
            now.phase += t.rate * trem_rate * dt;
            now.phase -= Real::floor(now.phase);
            if now.depth > 1e-5 {
                let wave = now.depth * Real::sin(core::f32::consts::TAU * now.phase);
                each(u128::from(t.chests), |chest| shake[usize::from(chest)] += wave);
            }
        }
        for (i, spec) in self.organ.chests.iter().enumerate() {
            let now = &mut self.chests[i];
            // air comes in with the pressure lost and goes out through the pipes; at rest a chord finds pressure 1
            let rest = 1.0 + NOMINAL_PIPES / spec.supply;
            let flow = spec.supply * (rest - now.pressure) - demand[i] * Real::sqrt(now.pressure);
            now.pressure = (now.pressure + dt * flow / spec.capacity).clamp(0.5, 1.2);
            now.wind = 1.0 + (now.pressure - 1.0) * flexibility + shake[i];
        }
        for (now, (spec, shoe)) in self.enclosures.iter_mut().zip(self.organ.enclosures.iter().zip(c.shoes)) {
            let shoe = finite_clamp(shoe, 0.0, 1.0, 1.0);
            now.position += (shoe - now.position) * self.shoe_step;
            let (level, shelf) = shutters(spec.level, spec.shelf, now.position);
            now.level_step = (level - now.level) / TICK as f32;
            now.shelf_step = (shelf - now.shelf) / TICK as f32;
        }
        self.volume_step = (gain(volume_db) - self.volume) * self.shoe_step / TICK as f32;
        for (i, v) in self.voices[..self.top].iter_mut().enumerate().filter(|(_, v)| v.on) {
            if v.envelope < SILENCE && !v.held {
                v.envelope = 0.0;
            }
            // what has ended goes here and not between two ticks, so that no block size moves it
            let going = match &mut v.sound {
                Sound::Modeled(m) => {
                    if v.held && m.spoken > 0.9995 && v.envelope > 0.9995 {
                        (m.spoken, v.envelope) = (1.0, 1.0);
                        v.held = !self.modeled.pipes[m.pipe as usize].struck;
                    }
                    if m.chiff < SILENCE {
                        m.chiff = 0.0;
                    }
                    // a slow random walk that stays within a rank's `drift` cents or so
                    let drift = self.modeled.pipes[m.pipe as usize].drift;
                    m.drift += 0.05 * drift * v.random.next() - 0.001 * m.drift;
                    v.held || v.envelope > 0.0
                }
                Sound::Sampled(s) => {
                    if !v.held && v.envelope == 0.0 {
                        // Attack finished crossfading into release: free its stream ring immediately.
                        s.main.stop(self.streams.as_mut());
                    }
                    let main = v.envelope > 0.0 && !s.main.ended(&self.samples);
                    s.left > SILENCE && (main || s.tail.as_ref().is_some_and(|t| !t.ended(&self.samples)))
                }
            };
            if !going {
                if let Sound::Sampled(s) = &mut v.sound {
                    s.main.stop(self.streams.as_mut());
                    if let Some(tail) = &mut s.tail {
                        tail.stop(self.streams.as_mut());
                    }
                }
                v.on = false;
                self.active -= 1;
                self.free = self.free.min(i);
                continue;
            }
            let wind = self.chests[usize::from(v.chest)].wind;
            let blow = match &mut self.blows[usize::from(v.rank)] {
                (at, blow) if *at == self.now => *blow,
                (at, blow) => {
                    (*at, *blow) = (self.now, gain((wind - 1.0) * v.wind.level));
                    *blow
                }
            };
            v.blown(wind, tuning, instability, &self.modeled.pipes, blow);
        }
        while self.top > 0 && !self.voices[self.top - 1].on {
            self.top -= 1;
        }
        if self.streams.is_some() {
            // Keep enough rings free, in-flight (`RELEASED`), or fading (`cut`) to cover every newly started pipe
            // waiting for a ring, without stealing held voices when already-released rings suffice.
            self.ensure_ring_headroom(None, true);
        }
    }

    /// Up to [`TICK`] samples with the wind as it is.
    fn piece(&mut self, left: &mut [f32], right: &mut [f32]) {
        let n = left.len();
        let mut buses: Buses = [[[0.0; TICK]; 2]; BUSES];
        let mut used = [false; BUSES];
        // modeled pipes of each kind (steady, noisy), waiting to go through `modeled` together
        let mut waiting = [([0usize; LANES], 0); 4];
        for i in 0..self.top {
            let v = &mut self.voices[i];
            if !v.on {
                continue;
            }
            let bus = usize::from(v.bus);
            used[bus] = true;
            match &mut v.sound {
                Sound::Modeled(m) => {
                    let p = &self.modeled.pipes[m.pipe as usize];
                    let steady = v.held && m.spoken == 1.0 && v.envelope == 1.0 && m.chiff == 0.0;
                    let kind = usize::from(steady) * 2 + usize::from(p.breath > 0.0 || m.chiff > 0.0);
                    let (group, count) = &mut waiting[kind];
                    group[*count] = i;
                    *count += 1;
                    if *count == LANES {
                        *count = 0;
                        let group = *group;
                        self.lanes(&group, kind, &mut buses, n);
                    }
                }
                Sound::Sampled(s) => {
                    let [left, right] = &mut buses[bus];
                    let p = &self.sampled[s.pipe as usize];
                    let ratio = v.pitch * p.tune / self.rate;
                    let mut both = [[0.0f32; 2]; TICK];
                    // the loop goes as the release comes: one envelope, which moves whether either has ended or not
                    let mut fade = [0.0f32; TICK];
                    for f in &mut fade[..n] {
                        v.envelope -= if v.held { 0.0 } else { v.envelope * self.join_step };
                        *f = v.envelope;
                    }
                    let acquire = !v.cut;
                    if v.held || v.envelope > 0.0 {
                        let loops = &p.attacks[usize::from(s.attack)].loops;
                        let head = self.stream_heads.as_deref_mut().map(|h| &mut h[2 * i]);
                        // SAFETY: `self.samples` is a pinned `Box<[SampleView]>` dropped after `self.voices`.
                        unsafe {
                            s.main.add(
                                &self.samples,
                                loops,
                                self.streams.as_mut(),
                                head,
                                self.stream_window.as_deref_mut(),
                                &mut v.random,
                                ratio,
                                acquire,
                                &mut both[..n],
                                |k| fade[k],
                            );
                        }
                    }
                    if let Some(tail) = &mut s.tail {
                        let head = self.stream_heads.as_deref_mut().map(|h| &mut h[2 * i + 1]);
                        // SAFETY: `self.samples` is a pinned `Box<[SampleView]>` dropped after `self.voices`.
                        unsafe {
                            tail.add(
                                &self.samples,
                                &[],
                                self.streams.as_mut(),
                                head,
                                self.stream_window.as_deref_mut(),
                                &mut v.random,
                                ratio,
                                acquire,
                                &mut both[..n],
                                |k| 1.0 - fade[k],
                            );
                        }
                    }
                    if s.main.underrun() || s.tail.as_ref().is_some_and(Play::underrun) {
                        v.cut = true;
                    }
                    for ((l, r), x) in left.iter_mut().zip(right).zip(&both[..n]) {
                        s.left -= if v.cut { s.left * self.cut_step } else { 0.0 };
                        *l += x[0] * v.level[0] * v.blow * s.left;
                        *r += x[1] * v.level[1] * v.blow * s.left;
                    }
                }
            }
        }
        for (kind, (group, count)) in waiting.iter().enumerate().filter(|(_, (_, count))| *count > 0) {
            self.lanes(&group[..*count], kind, &mut buses, n);
        }
        let mut sum = [[0.0f32; 2]; TICK];
        for (bus, out) in buses.iter().enumerate() {
            let Some(e) = self.enclosures.get_mut(bus).filter(|_| bus < self.organ.enclosures.len()) else {
                if used[bus] {
                    sum.iter_mut().enumerate().for_each(|(i, s)| *s = [s[0] + out[0][i], s[1] + out[1][i]]);
                }
                continue;
            };
            for (i, s) in sum[..n].iter_mut().enumerate() {
                e.level += e.level_step;
                e.shelf += e.shelf_step;
                for c in 0..2 {
                    let x = out[c][i];
                    e.state[c] += e.low * (x - e.state[c]);
                    s[c] += e.level * (e.state[c] + e.shelf * (x - e.state[c]));
                }
            }
        }
        for ((l, r), s) in left.iter_mut().zip(right).zip(&sum) {
            self.volume += self.volume_step;
            *l += s[0] * self.volume;
            *r += s[1] * self.volume;
        }
    }

    /// The modeled pipes `group` (of one `kind`: 2 if steady, and 1 if noisy) through `n` samples together, added to
    /// their buses one after the other.
    fn lanes(&mut self, group: &[usize], kind: usize, buses: &mut Buses, n: usize) {
        // a lane with no pipe of its own repeats the first's, and its sound and state are thrown away
        let voices: [&Voice; LANES] = lanes(|k| &self.voices[group[if k < group.len() { k } else { 0 }]]);
        let sounds = voices.map(|v| match &v.sound {
            Sound::Modeled(m) => m,
            Sound::Sampled(_) => unreachable!(),
        });
        let pipes = sounds.map(|m| &self.modeled.pipes[m.pipe as usize]);
        // four values of each pipe at a time: read as a row, turned to a lane each
        #[inline(always)]
        fn rows(f: impl Fn(usize) -> [f32; 4]) -> [Floats; 4] {
            turn(lanes(|k| Floats::new(f(k))))
        }
        let [low, high, spoken, chiff] = rows(|k| {
            let m = sounds[k];
            [m.band[0], m.band[1], m.spoken, m.chiff]
        });
        // on release the upper harmonics die first
        let [envelope, to, by, bright] = rows(|k| match (voices[k], pipes[k]) {
            (v, p) if v.held => [v.envelope, 1.0, p.attack, p.speak],
            (v, p) => {
                let dying = if v.cut { self.cut_step } else { p.release };
                [v.envelope, 0.0, dying, dying * 1.5]
            }
        });
        let [band, breath, decay, scale] = rows(|k| {
            let p = pipes[k];
            [p.band, p.breath, p.chiff_decay, p.scale]
        });
        let mut l = Lanes {
            waves: &self.modeled.waves,
            wave: lanes(|k| pipes[k].wave as usize),
            bits: lanes(|k| pipes[k].bits),
            scale,
            phase: Words::new(lanes(|k| sounds[k].phase)),
            step: Words::new(lanes(|k| (pipes[k].step * voices[k].pitch) as u32)),
            envelope,
            spoken,
            chiff,
            low,
            high,
            random: Words::new(lanes(|k| voices[k].random.0)),
            to,
            by,
            bright,
            band,
            breath,
            decay,
        };
        let chiff = finite_clamp(self.controls.chiff, 0.0, 2.0, 1.0);
        let mut x = [Floats::all(0.0); TICK];
        match kind {
            3 => modeled::<true, true>(&mut l, chiff, &mut x[..n]),
            2 => modeled::<true, false>(&mut l, chiff, &mut x[..n]),
            1 => modeled::<false, true>(&mut l, chiff, &mut x[..n]),
            _ => modeled::<false, false>(&mut l, chiff, &mut x[..n]),
        }
        let (phase, envelope, random) = (l.phase.array(), l.envelope.array(), l.random.array());
        let after = turn([l.low, l.high, l.spoken, l.chiff]);
        let mut to = [(0usize, [Floats::all(0.0); 2]); LANES];
        for (k, &i) in group.iter().enumerate() {
            let v = &mut self.voices[i];
            (v.envelope, v.random) = (envelope[k], Random(random[k]));
            let Sound::Modeled(m) = &mut v.sound else { unreachable!() };
            let [low, high, spoken, chiff] = after[k].array();
            (m.phase, m.band, m.spoken, m.chiff) = (phase[k], [low, high], spoken, chiff);
            to[k] = (usize::from(v.bus), v.level.map(|level| Floats::all(level * v.blow)));
        }
        // four samples of each pipe at a time; those from `n` on are silent, and no one hears them
        for at in (0..TICK).step_by(4) {
            let pipes = turn([x[at], x[at + 1], x[at + 2], x[at + 3]]);
            for (x, (bus, level)) in pipes.into_iter().zip(to).take(group.len()) {
                for (out, level) in buses[bus].iter_mut().zip(level) {
                    let out: &mut [f32; 4] = (&mut out[at..at + 4]).try_into().expect("four");
                    *out = (Floats::new(*out) + x * level).array();
                }
            }
        }
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        if let Some(streams) = self.streams.as_mut() {
            for v in &mut self.voices[..self.top] {
                if let Sound::Sampled(s) = &mut v.sound {
                    s.main.stop(Some(streams));
                    if let Some(tail) = &mut s.tail {
                        tail.stop(Some(streams));
                    }
                }
            }
        }
    }
}

impl Voice {
    fn ring_count(&self) -> usize {
        match &self.sound {
            Sound::Modeled(_) => 0,
            Sound::Sampled(s) => {
                usize::from(s.main.holds_ring()) + usize::from(s.tail.as_ref().is_some_and(Play::holds_ring))
            }
        }
    }

    fn holds_ring(&self) -> bool {
        self.ring_count() > 0
    }

    /// What the wind does to it; `blow` is the level the wind gives its rank's pipes.
    fn blown(&mut self, wind: f32, tuning: f32, instability: f32, modeled: &[pipe::Pipe], blow: f32) {
        let off = wind - 1.0;
        let mut cents = off * self.wind.pitch;
        if let Sound::Modeled(m) = &self.sound {
            cents += m.drift * instability;
            // a reed starts flat and settles as it comes to speech
            if modeled[m.pipe as usize].reed {
                cents -= 40.0 * (1.0 - m.spoken);
            }
        }
        self.pitch = tuning * (1.0 / 440.0) * bend(cents);
        self.blow = blow;
    }
}

/// [`LANES`] modeled pipes as [`modeled`] moves them, each lane one pipe. Each pipe's phase, noise and envelopes are a
/// chain of steps that wait on each other; side by side, one instruction does a step of all four.
struct Lanes<'a> {
    waves: &'a [i16],
    /// Where each pipe's waves start, and their frames' power of two.
    wave: [usize; LANES],
    bits: [u32; LANES],
    scale: Floats,
    phase: Words,
    step: Words,
    envelope: Floats,
    spoken: Floats,
    chiff: Floats,
    /// The noise filter's state.
    low: Floats,
    high: Floats,
    random: Words,
    /// Where the envelope and the speaking go, and the share of the way each goes in a sample.
    to: Floats,
    by: Floats,
    bright: Floats,
    band: Floats,
    breath: Floats,
    decay: Floats,
}

/// [`LANES`] modeled pipes, steady (held and spoken, its chiff gone) or not, noisy (breath or chiff) or not: each lane's
/// sound in `out`.
#[inline(always)]
fn modeled<const STEADY: bool, const NOISY: bool>(l: &mut Lanes, chiff: f32, out: &mut [Floats]) {
    // in locals and not behind `l`, so that it stays in registers and not in memory between two samples
    let Lanes { waves, scale, step, to, by, bright, band, breath, decay, .. } = *l;
    let (phase, mut envelope, mut spoken, mut chiffs) = (l.phase, l.envelope, l.spoken, l.chiff);
    let (mut low, mut high, mut random) = (l.low, l.high, l.random);
    // of a phase's 32 bits, the top `bits` are the frame; 24 of the rest, exact in a float, are how far past it
    let (bits, down) = (Words::new(l.bits), Words::new(l.bits.map(|bits| 32 - bits)));
    let frames = l.bits.map(|bits| (1usize << bits) + PAST);
    let within = |k: usize| (1..=16).contains(&l.bits[k]) && l.wave[k] + 2 * frames[k] <= waves.len();
    assert!((0..LANES).all(within));
    // SAFETY: both of a pipe's waves lie in `waves`, by the assertion
    let (first, second) =
        unsafe { (lanes(|k| waves.as_ptr().add(l.wave[k])), lanes(|k| waves.as_ptr().add(l.wave[k] + frames[k]))) };
    let eight = Words::new([8; LANES]);
    let one = Floats::all(1.0);
    // the waves first, two samples side by side: the processor works on one's while the other's steps wait on each other
    let (mut steady, mut speaking) = ([Floats::all(0.0); TICK], [Floats::all(0.0); TICK]);
    let mut then = phase;
    let four = step.left(Words::new([2; LANES]));
    for t in (0..out.len()).step_by(2) {
        let at = [then, then + step];
        then = at[1] + step;
        let frame = at.map(|p| p.right(down).array());
        // a Tutti's waves are more than the cache next to the processor holds: ask for the frames four samples on
        for frame in [then + four, then + four + step].map(|p| p.right(down).array()) {
            for k in 0..LANES {
                fetch(second[k].wrapping_add(frame[k] as usize));
                if !STEADY {
                    fetch(first[k].wrapping_add(frame[k] as usize));
                }
            }
        }
        let past = at.map(|p| p.left(bits).right(eight).floats() * (1.0 / (1u32 << 24) as f32));
        let read = |wave: &[*const i16; LANES]| {
            // SAFETY: a frame is a phase's top `bits` bits, below `1 << bits`, and each wave has PAST frames past those
            let rows = [0, 1].map(|s| lanes(|k| unsafe { &*wave[k].add(frame[s][k] as usize).cast() }));
            [pipe::cubic(columns(rows[0]), past[0]) * scale, pipe::cubic(columns(rows[1]), past[1]) * scale]
        };
        [steady[t], steady[t + 1]] = read(&second);
        if !STEADY {
            [speaking[t], speaking[t + 1]] = read(&first);
        }
    }
    let n = out.len() as u32;
    for (out, (steady, speaking)) in out.iter_mut().zip(steady.into_iter().zip(speaking)) {
        let mut x = steady;
        if !STEADY {
            envelope = envelope + (to - envelope) * by;
            spoken = spoken + (to - spoken) * bright;
            x = (speaking + (x - speaking) * spoken) * envelope;
        }
        if NOISY {
            // white noise through a band-pass (a state-variable filter)
            random = random.xorshift();
            let white = random.signed() * (1.0 / 2_147_483_648.0);
            low = low + band * high;
            high = high + band * (white - low - high * 0.7);
            if STEADY {
                x = x + high * breath;
            } else {
                // the chiff goes as the pipe comes to speech
                x = x + high * (chiffs * chiff * (one - spoken) * 4.0 + breath * envelope);
                chiffs = chiffs * decay;
            }
        }
        *out = x;
    }
    l.phase = phase + Words::new(step.array().map(|step| step.wrapping_mul(n)));
    (l.envelope, l.spoken, l.chiff) = (envelope, spoken, chiffs);
    (l.low, l.high, l.random) = (low, high, random);
}

/// One value a lane.
#[inline(always)]
fn lanes<T>(mut f: impl FnMut(usize) -> T) -> [T; LANES] {
    [f(0), f(1), f(2), f(3)]
}

/// An enclosure's level and its treble's with the shoe at `position`.
fn shutters(level: f32, shelf: f32, position: f32) -> (f32, f32) {
    let closed = 1.0 - position;
    (gain(level * closed), gain(shelf * closed))
}

/// The power of a pipe a quarter up `rank`, played `up` semitones above its key, by octave from two below its key's. From
/// the middle up, a small Principal's pipes are nearly as pure as a flute's, and would pass for one.
fn octaves(rank: &Rank, up: i8, rate: f32) -> [f32; REACH] {
    let key = rank.low + (rank.high - rank.low) / 4;
    let mut power = [0.0; REACH];
    let mut add = |harmonic: usize, p: f32| {
        // a hair up, so that an octave's first harmonic never falls to the one below
        let octave = Real::log2(harmonic as f32 * 8.0 / rank.footage) + f32::from(up) / 12.0 + 2.01;
        power[(octave.max(0.0) as usize).min(REACH - 1)] += p;
    };
    match &rank.source {
        Source::Modeled(voicing) => {
            let amps = pipe::voice(rank, voicing, key, 0, rate).amps;
            let whole: f32 = amps.iter().map(|a| a.1 * a.1).sum::<f32>().max(1e-9);
            let level = gain(2.0 * rank.level) / whole;
            amps.iter().zip(1..).for_each(|(a, h)| add(h, level * a.1 * a.1));
        }
        Source::Sampled(pipes) => {
            let level = rank.level + pipes.iter().map(|p| p.level).sum::<f32>() / pipes.len() as f32;
            // a Principal's harmonics, near enough
            (1..=8usize).for_each(|h| add(h, gain(2.0 * level) / (h * h) as f32));
        }
    }
    power
}

/// How well a pipe carries in a full organ, 0.2 to 0.5, by the part of its power outside its strongest octave. A flute has
/// next to none and melts into the Principals' first harmonics; from a Principal's sixth up, a pipe is heard for itself.
/// By rule, set by the order in which the built-in organ and the chapel ones then give up their stops.
fn carries(power: &[f32; REACH]) -> f32 {
    let whole: f32 = power.iter().sum();
    let strongest = power.iter().fold(0.0f32, |m, p| m.max(*p));
    (0.1 + 2.5 * (1.0 - strongest / whole.max(1e-30))).clamp(0.2, 0.5)
}

/// Keys moved up by `by` semitones; what leaves the keyboard is gone.
fn shift(keys: u128, by: i8) -> u128 {
    let n = u32::from(by.unsigned_abs());
    if by >= 0 {
        keys.checked_shl(n).unwrap_or(0)
    } else {
        keys.checked_shr(n).unwrap_or(0)
    }
}

/// Clamps `x` to `lo..=hi`, falling back to `fallback` when `x` is non-finite.
#[inline(always)]
fn finite_clamp(x: f32, lo: f32, hi: f32, fallback: f32) -> f32 {
    if x.is_finite() {
        x.clamp(lo, hi)
    } else {
        fallback
    }
}

/// Calls `f` with each bit that is set.
fn each(mut bits: u128, mut f: impl FnMut(u8)) {
    while bits != 0 {
        f(bits.trailing_zeros() as u8);
        bits &= bits - 1;
    }
}
