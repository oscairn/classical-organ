// SPDX-License-Identifier: AGPL-3.0-or-later
//! Sampled pipes: an attack chosen by how long the pipe was silent, any number of loops, and a release chosen by how
//! long the key was held.
//!
//! A pipe with several loops plays on to the end of one of them, jumps to that loop's start, and draws the next one, so
//! every jump is one its maker cut and a long chord does not repeat audibly. A loop is drawn from the ones that end past
//! where the pipe is: loops that overlap keep them all in play, one that starts past the others' ends keeps the pipe.
//!
//! Small banks stay 100% RAM-resident with zero streaming overhead; large banks preload only the attack/release heads
//! and stream loops and release tails through `oscairn-sample-playback`'s [`Reader`] and [`Streams`].
use alloc::{format, string::String, vec::Vec};

use oscairn_sample_playback::simd::Vf;
use oscairn_sample_playback::view::GUARD_PRE;
use oscairn_sample_playback::{Heads, Hermite, Reader, SampleView, Streams, Window, PIECE};

use crate::document::{SampleRegion, SampledPipe};
use crate::pipe::cubic;
use crate::{gain, ratio, Random};

/// The longest step the zero frames after a sample allow, in source frames an output frame.
const MAX_STEP: f32 = 32.0;

#[derive(Clone, Debug)]
pub struct Attack {
    /// View index in `Engine::samples` when RAM-resident (`loop_views` empty), or for one-shot attacks.
    pub sample: u32,
    pub loops: Vec<(u32, u32)>,
    /// In region/streaming mode, one view index per entry in `loops`. Empty in whole-sample RAM mode.
    pub loop_views: Vec<u32>,
    pub max_silence: u64,
}

#[derive(Clone, Debug)]
pub struct Release {
    pub sample: u32,
    /// Frame offset within `views[sample]`. In region/streaming mode the region starts at the release frame (`0`).
    pub start: u32,
    pub max_hold: u64,
}

/// One pipe, its times in the engine's samples.
#[derive(Clone, Debug)]
pub struct Pipe {
    pub tune: f32,
    pub level: f32,
    pub attacks: Vec<Attack>,
    pub releases: Vec<Release>,
}

/// The first of a list whose limit is at least `time`, else the last.
fn choose<T>(list: &[T], time: u64, limit: impl Fn(&T) -> u64) -> Option<&T> {
    list.iter().find(|x| limit(x) >= time).or(list.last())
}

impl Pipe {
    /// Whole-sample RAM mode: `names` is [`crate::Organ::samples`], and `views` their whole audio in memory.
    pub fn new(p: &SampledPipe, names: &[&str], views: &[SampleView], rate: f32) -> Result<Self, String> {
        let find = |id: &str| -> Result<(u32, &SampleView), String> {
            let i = names.iter().position(|n| *n == id).filter(|&i| i < views.len());
            let i = i.ok_or_else(|| format!("sample {id} is not loaded"))?;
            if views[i].head() != views[i].frames() {
                return Err(format!("sample {id} is not in memory whole"));
            }
            Ok((i as u32, &views[i]))
        };
        let time = |ms: Option<f32>| ms.map_or(u64::MAX, |ms| (ms * 0.001 * rate) as u64);
        let mut attacks = Vec::with_capacity(p.attacks.len());
        for a in &p.attacks {
            let (sample, view) = find(&a.sample)?;
            if let Some(l) = a.loops.iter().find(|l| l.1 > view.frames()) {
                return Err(format!("a loop to frame {} of sample {}, which has {}", l.1, a.sample, view.frames()));
            }
            attacks.push(Attack {
                sample,
                loops: a.loops.clone(),
                loop_views: Vec::new(),
                max_silence: time(a.max_silence_ms),
            });
        }
        let mut releases = Vec::with_capacity(p.releases.len());
        for r in &p.releases {
            let (sample, view) = find(&r.sample)?;
            if r.start >= view.frames() {
                return Err(format!(
                    "a release from frame {} of sample {}, which has {}",
                    r.start,
                    r.sample,
                    view.frames()
                ));
            }
            releases.push(Release { sample, start: r.start, max_hold: time(r.max_hold_ms) });
        }
        Ok(Self { tune: ratio(p.tune), level: gain(p.level), attacks, releases })
    }

    /// Region/streaming mode: `regions` is [`crate::Organ::sample_regions`], and `views` are 1:1 with `regions`.
    pub fn new_regions(
        p: &SampledPipe,
        names: &[&str],
        regions: &[SampleRegion],
        views: &[SampleView],
        rate: f32,
    ) -> Result<Self, String> {
        let find_name = |id: &str| -> Result<usize, String> {
            names.iter().position(|n| *n == id).ok_or_else(|| format!("sample {id} is not loaded"))
        };
        let find_region = |reg: SampleRegion, id: &str| -> Result<(u32, &SampleView), String> {
            let i = regions
                .binary_search(&reg)
                .ok()
                .filter(|&i| i < views.len())
                .ok_or_else(|| format!("sample {id} region is not loaded"))?;
            Ok((i as u32, &views[i]))
        };
        let time = |ms: Option<f32>| ms.map_or(u64::MAX, |ms| (ms * 0.001 * rate) as u64);
        let mut attacks = Vec::with_capacity(p.attacks.len());
        for a in &p.attacks {
            let sample_idx = find_name(&a.sample)?;
            if a.loops.is_empty() {
                let (view_idx, _) =
                    find_region(SampleRegion { sample: sample_idx, start: 0, looped: None }, &a.sample)?;
                attacks.push(Attack {
                    sample: view_idx,
                    loops: Vec::new(),
                    loop_views: Vec::new(),
                    max_silence: time(a.max_silence_ms),
                });
            } else {
                let mut loop_views = Vec::with_capacity(a.loops.len());
                for &l in &a.loops {
                    let (view_idx, view) =
                        find_region(SampleRegion { sample: sample_idx, start: 0, looped: Some(l) }, &a.sample)?;
                    if l.1 > view.frames() {
                        return Err(format!(
                            "a loop to frame {} of sample {}, which has {}",
                            l.1,
                            a.sample,
                            view.frames()
                        ));
                    }
                    loop_views.push(view_idx);
                }
                attacks.push(Attack {
                    sample: loop_views[0],
                    loops: a.loops.clone(),
                    loop_views,
                    max_silence: time(a.max_silence_ms),
                });
            }
        }
        let mut releases = Vec::with_capacity(p.releases.len());
        for r in &p.releases {
            let sample_idx = find_name(&r.sample)?;
            let (view_idx, _) =
                find_region(SampleRegion { sample: sample_idx, start: r.start, looped: None }, &r.sample)?;
            releases.push(Release { sample: view_idx, start: 0, max_hold: time(r.max_hold_ms) });
        }
        Ok(Self { tune: ratio(p.tune), level: gain(p.level), attacks, releases })
    }

    /// The attack for a pipe silent for `silence` samples.
    pub fn attack(&self, silence: u64) -> Option<&Attack> {
        choose(&self.attacks, silence, |a| a.max_silence)
    }
    /// The release for a key held for `hold` samples.
    pub fn release(&self, hold: u64) -> Option<&Release> {
        choose(&self.releases, hold, |r| r.max_hold)
    }
}

/// A place in a sample, either RAM-resident (direct buffer read) or streamed via [`Reader`].
pub struct Play {
    sample: u32,
    frame: u32,
    fraction: f32,
    /// The loop it plays round in RAM mode, `start == end` for none.
    looped: (u32, u32),
    /// Present when reading through `oscairn-sample-playback`'s [`Reader`] (streamed or partial-head view).
    reader: Option<Reader>,
    /// True when this view streams from disk but no ring was free at start time; plays from the preloaded RAM head
    /// while retrying [`Reader::start`] on subsequent blocks once a stolen ring is freed by the I/O thread.
    pending_stream: bool,
    /// Set if the stream fell behind; the engine fades the voice cleanly.
    underrun: bool,
}

impl Play {
    /// Starts an attack.
    ///
    /// # Safety
    /// `views` must remain alive and pinned in place until `self` is dropped or replaced.
    pub(crate) unsafe fn attack(
        a: &Attack,
        views: &[SampleView],
        streams: Option<&mut Streams>,
        head: Option<&mut Heads<4>>,
        random: &mut Random,
    ) -> Option<Self> {
        let (sample, looped) = if a.loop_views.is_empty() {
            (a.sample, draw(&a.loops, 0, random))
        } else {
            let k = draw_index(&a.loops, 0, random).unwrap_or(0);
            (a.loop_views[k], a.loops[k])
        };
        let view = &views[sample as usize];
        if !view.streams() && view.head() == view.frames() {
            return Some(Self {
                sample,
                frame: 0,
                fraction: 0.0,
                looped,
                reader: None,
                pending_stream: false,
                underrun: false,
            });
        }
        let streams = streams?;
        if let Some(head) = head {
            head.start(0);
        }
        // SAFETY: caller guarantees `views` stays alive and in place until `self` is dropped/replaced.
        let reader = unsafe { Reader::start(view, streams) };
        let pending_stream = reader.is_none();
        Some(Self { sample, frame: 0, fraction: 0.0, looped: (0, 0), reader, pending_stream, underrun: false })
    }

    /// Starts a release.
    ///
    /// # Safety
    /// `views` must remain alive and pinned in place until `self` is dropped or replaced.
    pub(crate) unsafe fn release(
        r: &Release,
        views: &[SampleView],
        streams: Option<&mut Streams>,
        head: Option<&mut Heads<4>>,
    ) -> Option<Self> {
        let view = &views[r.sample as usize];
        if !view.streams() && view.head() == view.frames() {
            return Some(Self {
                sample: r.sample,
                frame: r.start,
                fraction: 0.0,
                looped: (0, 0),
                reader: None,
                pending_stream: false,
                underrun: false,
            });
        }
        let streams = streams?;
        if let Some(head) = head {
            head.start(0);
        }
        // SAFETY: caller guarantees `views` stays alive and in place until `self` is dropped/replaced.
        let reader = unsafe { Reader::start(view, streams) };
        let pending_stream = reader.is_none();
        Some(Self {
            sample: r.sample,
            frame: 0,
            fraction: 0.0,
            looped: (0, 0),
            reader,
            pending_stream,
            underrun: false,
        })
    }

    /// Releases any held stream ring back to the I/O thread.
    pub fn stop(&mut self, streams: Option<&mut Streams>) {
        if let (Some(reader), Some(streams)) = (&mut self.reader, streams) {
            reader.stop(streams);
        }
        self.reader = None;
        self.pending_stream = false;
    }

    /// Whether this play currently holds an active disk-stream ring.
    pub fn holds_ring(&self) -> bool {
        self.reader.is_some()
    }

    /// Whether this play is waiting for a freed stream ring while playing from its preloaded RAM head.
    pub fn needs_ring(&self) -> bool {
        self.pending_stream
    }

    /// Past a one-shot's last frame.
    pub fn ended(&self, views: &[SampleView]) -> bool {
        match &self.reader {
            Some(reader) => reader.ended(),
            None if self.pending_stream => self.underrun,
            None => self.looped.0 == self.looped.1 && self.frame >= views[self.sample as usize].frames(),
        }
    }

    /// Whether the underlying stream fell behind and the voice should fade out.
    pub fn underrun(&self) -> bool {
        self.underrun
    }

    /// Adds `gain(i)` times the sample to `out`, left and right, moving on by `ratio` times its own rate for each frame.
    /// `loops` is its attack's. When `acquire` is true and `self.pending_stream` is set, retries taking a free ring.
    ///
    /// # Safety
    /// `views` must remain alive and pinned in place until `self` is dropped or replaced.
    #[allow(clippy::too_many_arguments)]
    pub(crate) unsafe fn add(
        &mut self,
        views: &[SampleView],
        loops: &[(u32, u32)],
        mut streams: Option<&mut Streams>,
        mut head: Option<&mut Heads<4>>,
        mut window: Option<&mut Window>,
        random: &mut Random,
        ratio: f32,
        acquire: bool,
        out: &mut [[f32; 2]],
        mut gain: impl FnMut(usize) -> f32,
    ) {
        let view = &views[self.sample as usize];
        let c = usize::from(view.channels());
        let step = (ratio * view.rate()).clamp(0.0, MAX_STEP);
        if self.pending_stream && acquire && self.frame < view.head() {
            if let (Some(s), Some(h), Some(w)) = (streams.as_deref_mut(), head.as_deref_mut(), window.as_deref_mut()) {
                // SAFETY: caller guarantees `views` stays alive and in place until `self` is dropped/replaced.
                if let Some(mut reader) = unsafe { Reader::start(view, s) } {
                    h.start(0);
                    advance_head(&mut reader, s, h, w, c, self.frame, self.fraction);
                    self.reader = Some(reader);
                    self.pending_stream = false;
                }
            }
        }
        if let Some(reader) = &mut self.reader {
            if reader.ended() || out.is_empty() {
                return;
            }
            let (Some(streams), Some(head), Some(window)) = (streams, head, window) else {
                self.underrun = true;
                return;
            };
            let late = if c == 2 {
                add_streamed::<2>(reader, streams, head, window, step, out, gain)
            } else {
                add_streamed::<1>(reader, streams, head, window, step, out, gain)
            };
            if late {
                self.underrun = true;
            }
            return;
        }
        let Some(data) = view.buffers().next() else { return };
        if self.pending_stream {
            let head_frames = view.head();
            for (i, out) in out.iter_mut().enumerate() {
                if self.frame >= head_frames {
                    self.underrun = true;
                    return;
                }
                let at = |k: u32, ch: usize| {
                    let x = self.frame + k;
                    f32::from(data[(GUARD_PRE as usize - 1 + x as usize) * c + ch]) * (1.0 / 32768.0)
                };
                let g = gain(i);
                let left = g * cubic([at(0, 0), at(1, 0), at(2, 0), at(3, 0)], self.fraction);
                out[0] += left;
                out[1] +=
                    if c == 2 { g * cubic([at(0, 1), at(1, 1), at(2, 1), at(3, 1)], self.fraction) } else { left };
                self.fraction += step;
                let whole = self.fraction as u32;
                self.fraction -= whole as f32;
                self.frame += whole;
            }
            return;
        }
        let (looped, frames) = (self.looped.0 != self.looped.1, view.frames());
        for (i, out) in out.iter_mut().enumerate() {
            if !looped && self.frame >= frames {
                return;
            }
            let (start, end) = self.looped;
            // frame `self.frame + k - 1`, round the loop
            let at = |k: u32, ch: usize| {
                let mut x = self.frame + k;
                if looped && x > end {
                    x = start + 1 + (x - end - 1) % (end - start);
                }
                f32::from(data[(GUARD_PRE as usize - 1 + x as usize) * c + ch]) * (1.0 / 32768.0)
            };
            let g = gain(i);
            let left = g * cubic([at(0, 0), at(1, 0), at(2, 0), at(3, 0)], self.fraction);
            out[0] += left;
            out[1] += if c == 2 { g * cubic([at(0, 1), at(1, 1), at(2, 1), at(3, 1)], self.fraction) } else { left };
            self.fraction += step;
            let whole = self.fraction as u32;
            self.fraction -= whole as f32;
            self.frame += whole;
            if looped && self.frame >= end {
                self.frame = start + (self.frame - end) % (end - start);
                if view.looped().is_none() {
                    self.looped = draw(loops, self.frame, random);
                }
            }
        }
    }
}

/// Advances `head` from frame 0 to `(frame, fraction)` within the resident preloaded head so a newly acquired
/// [`Reader`] picks up seamlessly from the exact sample position played during `pending_stream`.
fn advance_head(
    reader: &mut Reader,
    streams: &mut Streams,
    head: &mut Heads<4>,
    window: &mut Window,
    channels: usize,
    frame: u32,
    fraction: f32,
) {
    let target = (i64::from(frame) << 32) + (f64::from(fraction) * 4_294_967_296.0 + 0.5) as i64;
    if target <= 0 {
        return;
    }
    let mut buf2 = [[Vf::zero(); PIECE]; 2];
    let mut buf1 = [[Vf::zero(); PIECE]; 1];
    while head.position(0) < target {
        let before = head.position(0);
        let rem = target - before;
        let (n, step_f64) = if rem >= (PIECE as i64) * (32i64 << 32) {
            (PIECE, 32.0)
        } else if rem > (32i64 << 32) {
            let n = ((rem >> 32) / 32).clamp(1, PIECE as i64) as usize;
            (n, 32.0)
        } else {
            (1, (rem as f64) / 4_294_967_296.0)
        };
        head.set_step(0, step_f64, 0, true);
        if channels == 2 {
            let b0 = head.feed::<Hermite, 2>(0, reader, streams, n, window);
            let bases = [b0, head.idle::<2>(1), head.idle::<2>(2), head.idle::<2>(3)];
            // SAFETY: `bases` came from `feed`/`idle` for `Hermite`, `C = 2`, `n <= PIECE`.
            unsafe {
                head.fetch::<Hermite, 2>(0, n, &bases, Vf::zero, &mut buf2);
            }
        } else {
            let b0 = head.feed::<Hermite, 1>(0, reader, streams, n, window);
            let bases = [b0, head.idle::<1>(1), head.idle::<1>(2), head.idle::<1>(3)];
            // SAFETY: `bases` came from `feed`/`idle` for `Hermite`, `C = 1`, `n <= PIECE`.
            unsafe {
                head.fetch::<Hermite, 1>(0, n, &bases, Vf::zero, &mut buf1);
            }
        }
        if head.position(0) <= before || reader.ended() {
            break;
        }
    }
}

fn add_streamed<const C: usize>(
    reader: &mut Reader,
    streams: &mut Streams,
    head: &mut Heads<4>,
    window: &mut Window,
    step: f32,
    out: &mut [[f32; 2]],
    mut gain: impl FnMut(usize) -> f32,
) -> bool {
    let mut offset = 0;
    let mut late = false;
    let scale = Vf::splat(1.0 / 32768.0);
    while offset < out.len() {
        let n = (out.len() - offset).min(PIECE);
        head.set_step(0, f64::from(step), 0, true);
        let b0 = head.feed::<Hermite, C>(0, reader, streams, n, window);
        let bases = [b0, head.idle::<C>(1), head.idle::<C>(2), head.idle::<C>(3)];
        let mut buf = [[Vf::zero(); PIECE]; C];
        // SAFETY: `bases` came from `feed`/`idle` for `Hermite`, `C`, and `n <= PIECE`; `o = 0`, `W = 4`.
        unsafe {
            head.fetch::<Hermite, C>(0, n, &bases, || scale, &mut buf);
        }
        for i in 0..n {
            let g = gain(offset + i);
            let l = g * buf[0][i].to_array()[0];
            let r = if C == 2 { g * buf[1][i].to_array()[0] } else { l };
            out[offset + i][0] += l;
            out[offset + i][1] += r;
        }
        if reader.late() {
            reader.give_up();
            late = true;
        }
        offset += n;
    }
    late
}

/// One of the loops that end after `frame`, at random; none: no loop.
fn draw(loops: &[(u32, u32)], frame: u32, random: &mut Random) -> (u32, u32) {
    draw_index(loops, frame, random).map_or((0, 0), |i| loops[i])
}

/// Index of one of the loops that end after `frame`, at random.
fn draw_index(loops: &[(u32, u32)], frame: u32, random: &mut Random) -> Option<usize> {
    let ahead = || loops.iter().enumerate().filter(|(_, l)| l.1 > frame).map(|(i, _)| i);
    match ahead().count() {
        0 => None,
        1 => ahead().next(),
        n => ahead().nth(random.bits() as usize % n),
    }
}
