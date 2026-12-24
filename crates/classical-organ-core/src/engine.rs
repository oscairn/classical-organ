// SPDX-License-Identifier: AGPL-3.0-or-later
//! Keys to pipes, and pipes to sound.
//!
//! The pipes that should sound are worked out whole from the keys held and what is drawn, 128 keys a word, and compared
//! with the ones that do. So a pipe asked for twice (two stops, a coupler) sounds once, a change of stop or coupler under
//! held keys starts and stops only the pipes that differ, and no order of events leaves a pipe stuck.
//!
//! Wind, tremulants and enclosures move every [`TICK`] samples, counted from the engine's start and not from the block's,
//! so the block size does not change the sound.
use alloc::{format, string::String, sync::Arc, vec, vec::Vec};

use oscairn_sample_playback::math::Real;
use oscairn_sample_playback::SampleView;

use crate::document::{Organ, Source, Wind};
use crate::lanes::{columns, fetch, turn, Floats, Words, LANES};
use crate::pipe::{self, PAST};
use crate::sampled::{self, Play};
use crate::{approach, bend, gain, Random, Registration, CHESTS, DIVISIONS, ENCLOSURES, TREMULANTS};

/// Pipes sounding at once, releases included.
pub const VOICES: usize = 1024;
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
    /// The lowest key held on the division `great` plays `pedal` too.
    pub bass_coupler: bool,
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
    random: Random,
    sound: Sound,
}

/// Where a rank's pipes are.
struct RankAt {
    keys: u128,
    /// The first of its keys' places in `Engine::pipes` and `Engine::ended`.
    first: u32,
    low: u8,
}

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
    waves: Vec<i16>,
    modeled: Vec<pipe::Pipe>,
    sampled: Vec<sampled::Pipe>,
    samples: Vec<SampleView>,
    ranks: Vec<RankAt>,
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
    resolved: (Registration, [u128; 16], [bool; 2]),
    voices: Vec<Voice>,
    active: usize,
    /// Every voice below this one is on.
    free: usize,
    /// Every voice from this one on is off: the loops over the voices stop here.
    top: usize,
    /// The pipes it may keep, those it gave up and that fade not counted (`oscairn.voice-budget`).
    limit: usize,
    /// More pipes sound than a new `limit`.
    over: bool,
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
    pub const CONTEXT_BYTES: usize = core::mem::size_of::<Self>() + VOICES * core::mem::size_of::<Voice>();

    /// Prepares every pipe for a sample rate. `samples` is the audio of [`Organ::samples`], in that order.
    pub fn new(organ: Arc<Organ>, samples: Vec<SampleView>, rate: f32) -> Result<Self, String> {
        if !(8000.0..=768_000.0).contains(&rate) {
            return Err(format!("a sample rate of {rate} Hz"));
        }
        let names = organ.samples();
        let sine = pipe::sine();
        let mut waves = Vec::new();
        let (mut modeled, mut sampled) = (Vec::with_capacity(organ.modeled_pipes()), Vec::new());
        let (mut ranks, mut pipes) = (Vec::with_capacity(organ.ranks.len()), Vec::new());
        let mut tail = 0.0f32;
        for (r, rank) in organ.ranks.iter().enumerate() {
            let first = pipes.len();
            pipes.resize(first + usize::from(rank.high - rank.low) + 1, NO_PIPE);
            let mut keys = 0u128;
            match &rank.source {
                Source::Modeled(voicing) => {
                    for key in rank.low..=rank.high {
                        let seed = (r as u32) << 8 | u32::from(key);
                        pipes[first + usize::from(key - rank.low)] = modeled.len() as u32;
                        modeled.push(pipe::prepare(rank, voicing, key, seed, &sine, rate, &mut waves));
                        keys |= 1 << key;
                        tail = tail.max(voicing.release.at(f32::from(key)) * 0.002 * rate);
                    }
                }
                Source::Sampled(list) => {
                    for p in list {
                        let pipe = sampled::Pipe::new(p, &names, &samples, rate)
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
            ranks.push(RankAt { keys, first: first as u32, low: rank.low });
        }
        waves.shrink_to_fit();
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
            random: Random::new(i),
            sound: Sound::Modeled(Modeled { pipe: 0, phase: 0, spoken: 0.0, chiff: 0.0, band: [0.0; 2], drift: 0.0 }),
        };
        let mut engine = Self {
            controls: Controls::default(),
            held: [0; 16],
            cut: false,
            rate,
            now: START,
            until_tick: 0,
            waves,
            modeled,
            sampled,
            samples,
            ended: vec![0; pipes.len()],
            voice_of: vec![0; pipes.len()],
            blows: vec![(0, 1.0); ranks.len()],
            sounding: vec![0; ranks.len()],
            wanted: vec![0; ranks.len()],
            spared: vec![0; ranks.len()],
            resolved: Default::default(),
            ranks,
            pipes,
            voices: (0..VOICES as u32).map(idle).collect(),
            active: 0,
            free: 0,
            top: 0,
            limit: VOICES,
            over: false,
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
    /// released pipes, then held keys' last ranks, each key as many. A key played or lifted later, not a higher limit,
    /// brings those back.
    pub fn set_limit(&mut self, limit: usize) {
        self.limit = if limit == 0 { VOICES } else { limit.min(VOICES) };
        self.over = self.pipes().count() > self.limit;
    }
    /// Each pipe's key and loudness (its envelope), but those cut short.
    pub fn pipes(&self) -> impl Iterator<Item = (u8, f32)> + '_ {
        self.voices[..self.top].iter().filter(|v| v.on && !v.cut).map(|v| (v.key, v.envelope))
    }
    /// The longest a pipe sounds past its key, in samples.
    pub fn tail(&self) -> u32 {
        self.tail
    }
    /// Bytes of its modeled waves and of its samples.
    pub fn bytes(&self) -> (usize, usize) {
        let samples = self.samples.iter().flat_map(|s| s.buffers()).map(|b| b.len() * 2).sum();
        (self.waves.len() * 2, samples)
    }
    /// What sounds for the crescendo and Tutti beside what is drawn, joined with it.
    pub fn registration(&self) -> Registration {
        let steps = &self.organ.crescendo;
        let step = if self.controls.tutti {
            steps.len()
        } else {
            Real::round(self.controls.crescendo.clamp(0.0, 1.0) * steps.len() as f32) as usize
        };
        match step.checked_sub(1).and_then(|i| steps.get(i)) {
            Some(added) => self.controls.drawn.union(added),
            None => self.controls.drawn,
        }
    }
    /// The pipes asked for on rank `rank`, a bit a key.
    pub fn sounding(&self, rank: usize) -> u128 {
        self.sounding.get(rank).copied().unwrap_or(0)
    }

    /// Every pipe and tail ends now, the keys are up, and the wind is at rest. The controls stay.
    pub fn silence(&mut self) {
        self.held = [0; 16];
        for (v, i) in self.voices.iter_mut().zip(0..) {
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
            e.position = self.controls.shoes[i];
            if let Some(spec) = self.organ.enclosures.get(i) {
                (e.level, e.shelf) = shutters(spec.level, spec.shelf, e.position);
            }
            (e.level_step, e.shelf_step, e.state) = (0.0, 0.0, [0.0; 2]);
        }
        (self.volume, self.volume_step) = (gain(self.controls.volume_db), 0.0);
    }

    /// Starts and ends the pipes a change of keys, stops or `cut` asks for. [`Engine::render`] does it too: call it
    /// between a key's end and its next start at one sample, or the pipe sounds on.
    pub fn follow(&mut self) -> Registration {
        let registration = self.registration();
        let asked = (registration, self.held, [self.controls.bass_coupler, self.controls.melody_coupler]);
        if self.cut || self.over || asked != self.resolved {
            self.resolved = asked;
            self.resolve(registration);
        }
        registration
    }

    /// Adds the next `left.len()` samples to `left` and `right` (of one length).
    pub fn render(&mut self, left: &mut [f32], right: &mut [f32]) {
        if left.is_empty() {
            return;
        }
        let registration = self.follow();
        if self.active == 0 {
            self.now += left.len() as u64;
            self.rest();
            return;
        }
        let mut at = 0;
        while at < left.len() {
            if self.until_tick == 0 {
                self.tick(&registration);
                self.until_tick = TICK;
                if self.active == 0 {
                    // the rest is silence, however the host cuts it into blocks
                    self.now += (left.len() - at) as u64;
                    self.rest();
                    return;
                }
            }
            let n = self.until_tick.min(left.len() - at);
            self.piece(&mut left[at..at + n], &mut right[at..at + n]);
            self.until_tick -= n;
            self.now += n as u64;
            at += n;
        }
    }

    /// The pipes for what is held and drawn; starts and ends the ones that differ.
    fn resolve(&mut self, registration: Registration) {
        let organ = self.organ.clone();
        let mut held = [0u128; DIVISIONS];
        for (channel, keys) in self.held.iter().enumerate() {
            // a channel no division has plays the first
            let d = organ.divisions.iter().position(|d| usize::from(d.channel) == channel).unwrap_or(0);
            held[d] |= keys;
        }
        // couplers read the keys the player holds, not the ones other couplers add
        let mut keys = held;
        let drawn = |slot: u8| registration.couplers >> slot & 1 != 0;
        for c in organ.couplers.iter().filter(|c| c.to.is_none() && drawn(c.slot)) {
            keys[usize::from(c.from)] = 0;
        }
        for c in organ.couplers.iter().filter(|c| drawn(c.slot)) {
            if let Some(to) = c.to {
                keys[usize::from(to)] |= shift(held[usize::from(c.from)], c.shift);
            }
        }
        let division = |id: &str| organ.divisions.iter().position(|d| d.id == id);
        let great = division("great").map_or(0, |d| held[d]);
        if great != 0 {
            let bass = (self.controls.bass_coupler, "pedal", great.trailing_zeros());
            let melody = (self.controls.melody_coupler, "swell", great.ilog2());
            for (_, to, key) in [bass, melody].into_iter().filter(|c| c.0) {
                if let Some(to) = division(to) {
                    keys[to] |= 1 << key;
                }
            }
        }
        self.wanted.fill(0);
        for stop in organ.stops.iter().filter(|s| registration.stops.has(usize::from(s.slot))) {
            for &(rank, up) in &stop.ranks {
                let rank = usize::from(rank);
                self.wanted[rank] |= shift(keys[usize::from(stop.division)], up) & self.ranks[rank].keys;
            }
        }
        self.over = false;
        let asked = self.trim();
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

    /// Moves the pipes wanted past `limit` to `spared`, and gives how many stay: each played key keeps its first ranks, as
    /// many as any other, and what sounds beside the played keys (a mixture's upper pipes, an octave coupler's) goes first.
    /// shortcut: a stop that only sounds other keys than the played ones goes first too, though it may be a key's only
    /// one; follow each pipe's own key if organs built so meet low limits
    fn trim(&mut self) -> usize {
        self.spared.fill(0);
        let asked = self.wanted.iter().map(|keys| keys.count_ones() as usize).sum::<usize>();
        if asked <= self.limit {
            return asked;
        }
        core::mem::swap(&mut self.wanted, &mut self.spared);
        let mut room = self.limit;
        let played = self.held.iter().fold(0, |all, keys| all | keys);
        for of in [played, !played] {
            while room > 0 && self.spared.iter().any(|keys| keys & of != 0) {
                // one more rank of every key that has one
                let mut had = !of;
                for (wanted, spared) in self.wanted.iter_mut().zip(&mut self.spared) {
                    let mut next = *spared & !had;
                    while next.count_ones() as usize > room {
                        next &= next - 1;
                    }
                    had |= next;
                    room -= next.count_ones() as usize;
                    (*wanted, *spared) = (*wanted | next, *spared & !next);
                }
            }
        }
        self.limit
    }

    /// Fades the quietest released pipes until at most `most` of them sound on.
    fn fade_released(&mut self, most: usize) {
        let mut released = [(0.0f32, 0u16); VOICES];
        let mut count = 0;
        for (i, v) in self.voices[..self.top].iter().enumerate().filter(|(_, v)| v.on && !v.held && !v.cut) {
            released[count] = (v.envelope, i as u16);
            count += 1;
        }
        if count > most {
            let fade = count - most;
            released[..count].select_nth_unstable_by(fade - 1, |a, b| a.0.total_cmp(&b.0));
            released[..fade].iter().for_each(|&(_, i)| self.voices[usize::from(i)].cut = true);
        }
    }

    fn place(&self, rank: usize, key: u8) -> usize {
        self.ranks[rank].first as usize + usize::from(key - self.ranks[rank].low)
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
        let spec = &organ.ranks[rank];
        let voice = &mut self.voices[v];
        let sound = match spec.source {
            Source::Modeled(_) => {
                let p = &self.modeled[pipe as usize];
                // pipes of one key start nearly together: started anywhere, two stops could cancel for seconds
                let phase = (voice.random.next() * 0.17 * 4_294_967_296.0) as i32 as u32;
                // a reed's tongue sounds almost whole at once; a flue pipe builds its sound up
                let spoken = if p.reed { 0.6 } else { 0.0 };
                Sound::Modeled(Modeled { pipe, phase, spoken, chiff: p.chiff, band: [0.0; 2], drift: 0.0 })
            }
            Source::Sampled(_) => {
                let p = &self.sampled[pipe as usize];
                let Some(attack) = p.attack(silence) else { return };
                let which = p.attacks.iter().position(|a| core::ptr::eq(a, attack)).unwrap_or(0);
                let main = Play::attack(attack, &mut voice.random);
                Sound::Sampled(Sampled { pipe, attack: which as u8, main, tail: None, left: 1.0 })
            }
        };
        let own = match &sound {
            Sound::Modeled(m) => self.modeled[m.pipe as usize].level * PIPE_LEVEL,
            Sound::Sampled(s) => self.sampled[s.pipe as usize].level,
        };
        let level = gain(spec.level) * own;
        // odd and even keys stand on either side, the lowest pipes the furthest out
        let side = if key.is_multiple_of(2) { -spec.spread } else { spec.spread };
        let pan = side * (1.0 - f32::from(key) / 160.0);
        self.active += usize::from(!voice.on);
        voice.on = true;
        voice.held = true;
        voice.cut = false;
        voice.rank = rank as u16;
        voice.key = key;
        voice.chest = spec.chest;
        voice.bus = organ.chests[usize::from(spec.chest)].enclosure.unwrap_or(OPEN);
        let pitch = f32::from(key) + 12.0 * Real::log2(8.0 / spec.footage);
        voice.airflow = spec.wind.airflow * Real::exp2((60.0 - pitch) / 24.0).clamp(0.25, 4.0);
        voice.wind = spec.wind;
        voice.level = [level * Real::sqrt(1.0 - pan), level * Real::sqrt(1.0 + pan)];
        voice.envelope = if matches!(sound, Sound::Sampled(_)) { 1.0 } else { 0.0 };
        voice.started = self.now;
        voice.sound = sound;
        // a pipe that starts between two ticks starts on the wind there is
        let wind = self.chests[usize::from(voice.chest)].wind;
        let blow = gain((wind - 1.0) * voice.wind.level);
        voice.blown(wind, self.controls.tuning, self.controls.instability, &self.modeled, blow);
        if free.is_some() {
            self.free = v + 1;
        }
        self.top = self.top.max(v + 1);
        self.voice_of[place] = v as u16;
    }

    /// The key's end of a pipe, or its fade if the limit `spared` it.
    fn release(&mut self, rank: usize, key: u8, spared: bool) {
        let place = self.place(rank, key);
        self.ended[place] = self.now;
        let ours = |v: &&mut Voice| v.on && v.held && usize::from(v.rank) == rank && v.key == key;
        let last = &mut self.voices[usize::from(self.voice_of[place])];
        // at most one voice holds a pipe: the one it last started in, or none if it found none free
        let Some(voice) = Some(last).filter(ours) else { return };
        voice.held = false;
        voice.cut = self.cut || spared;
        if let (Sound::Sampled(s), false) = (&mut voice.sound, voice.cut) {
            s.tail = self.sampled[s.pipe as usize].release(self.now - voice.started).map(Play::release);
        }
    }

    /// One step of all that moves slowly.
    fn tick(&mut self, registration: &Registration) {
        let c = &self.controls;
        let dt = TICK as f32 / self.rate;
        let mut demand = [0.0f32; CHESTS];
        for v in self.voices[..self.top].iter().filter(|v| v.on && v.held) {
            demand[usize::from(v.chest)] += v.airflow;
        }
        let mut shake = [0.0f32; CHESTS];
        for t in &self.organ.tremulants {
            let now = &mut self.tremulants[usize::from(t.slot)];
            let to = if registration.tremulants >> t.slot & 1 != 0 { t.depth * c.tremulant_depth } else { 0.0 };
            now.depth += (to - now.depth) * self.trem_step;
            now.phase += t.rate * c.tremulant_rate * dt;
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
            now.wind = 1.0 + (now.pressure - 1.0) * c.flexibility + shake[i];
        }
        for (now, (spec, shoe)) in self.enclosures.iter_mut().zip(self.organ.enclosures.iter().zip(c.shoes)) {
            now.position += (shoe - now.position) * self.shoe_step;
            let (level, shelf) = shutters(spec.level, spec.shelf, now.position);
            now.level_step = (level - now.level) / TICK as f32;
            now.shelf_step = (shelf - now.shelf) / TICK as f32;
        }
        self.volume_step = (gain(c.volume_db) - self.volume) * self.shoe_step / TICK as f32;
        for (i, v) in self.voices[..self.top].iter_mut().enumerate().filter(|(_, v)| v.on) {
            if v.envelope < SILENCE && !v.held {
                v.envelope = 0.0;
            }
            // what has ended goes here and not between two ticks, so that no block size moves it
            let going = match &mut v.sound {
                Sound::Modeled(m) => {
                    if v.held && m.spoken > 0.9995 && v.envelope > 0.9995 {
                        (m.spoken, v.envelope) = (1.0, 1.0);
                    }
                    if m.chiff < SILENCE {
                        m.chiff = 0.0;
                    }
                    // a slow random walk that stays within a rank's `drift` cents or so
                    let drift = self.modeled[m.pipe as usize].drift;
                    m.drift += 0.05 * drift * v.random.next() - 0.001 * m.drift;
                    v.held || v.envelope > 0.0
                }
                Sound::Sampled(s) => {
                    let main = v.envelope > 0.0 && !s.main.ended(&self.samples);
                    s.left > SILENCE && (main || s.tail.as_ref().is_some_and(|t| !t.ended(&self.samples)))
                }
            };
            if !going {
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
            v.blown(wind, c.tuning, c.instability, &self.modeled, blow);
        }
        while self.top > 0 && !self.voices[self.top - 1].on {
            self.top -= 1;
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
                    let p = &self.modeled[m.pipe as usize];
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
                    if v.held || v.envelope > 0.0 {
                        let loops = &p.attacks[usize::from(s.attack)].loops;
                        s.main.add(&self.samples, loops, &mut v.random, ratio, &mut both[..n], |i| fade[i]);
                    }
                    if let Some(tail) = &mut s.tail {
                        tail.add(&self.samples, &[], &mut v.random, ratio, &mut both[..n], |i| 1.0 - fade[i]);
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
        let pipes = sounds.map(|m| &self.modeled[m.pipe as usize]);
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
            waves: &self.waves,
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
        let mut x = [Floats::all(0.0); TICK];
        match kind {
            3 => modeled::<true, true>(&mut l, self.controls.chiff, &mut x[..n]),
            2 => modeled::<true, false>(&mut l, self.controls.chiff, &mut x[..n]),
            1 => modeled::<false, true>(&mut l, self.controls.chiff, &mut x[..n]),
            _ => modeled::<false, false>(&mut l, self.controls.chiff, &mut x[..n]),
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

impl Voice {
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

/// Keys moved up by `by` semitones; what leaves the keyboard is gone.
fn shift(keys: u128, by: i8) -> u128 {
    let n = u32::from(by.unsigned_abs());
    if by >= 0 {
        keys.checked_shl(n).unwrap_or(0)
    } else {
        keys.checked_shr(n).unwrap_or(0)
    }
}

/// Calls `f` with each bit that is set.
fn each(mut bits: u128, mut f: impl FnMut(u8)) {
    while bits != 0 {
        f(bits.trailing_zeros() as u8);
        bits &= bits - 1;
    }
}
