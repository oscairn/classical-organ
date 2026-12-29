// SPDX-License-Identifier: AGPL-3.0-or-later
//! The model an instance plays: which one a choice or a saved state names, its document read and its samples loaded.
use std::collections::{BTreeMap, BTreeSet};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use classical_organ_core::document::{BUILT_IN_ID, FORMAT, MAX_BYTES, VERSION};
use classical_organ_core::pipe::{Pipe, PAST, WAVE};
use classical_organ_core::{Engine, Organ, Prepared};
use oscairn_plugin::sys::oscairn_item;
use oscairn_sample_io::loader::{HEAD_FRAMES, MAX_LOOP_BODY};
use oscairn_sample_io::pack::{Decoder, Record};
use oscairn_sample_io::streamer::Frames;
use oscairn_sample_io::{default_ring_budget, Streamer};
use oscairn_sample_playback::view::{Loop, GUARD_POST, GUARD_PRE, OVERREAD};
use oscairn_sample_playback::SampleView;

use crate::host::{self, Host};

/// An item's folder suffix and its document (Types/org.oscairn.classical-organ/model.json).
const SUFFIX: &str = "oorgan-model";
const DOCUMENT: &str = "model.json";
/// Preload window (~250 ms) kept in RAM for streamed pipe attacks and release tails.
const PRELOAD_SECONDS: f64 = 0.25;
/// Default stream ring pool capacities (embedded Linux ARM/AArch64 vs desktop), capped by `OSCAIRN_MAX_STREAM_RINGS`.
pub const EMBEDDED_STREAM_RINGS: usize = 256;
pub const DESKTOP_STREAM_RINGS: usize = 2048;

/// Active stream ring pool capacity for this platform and environment.
pub fn stream_rings() -> usize {
    default_ring_budget(EMBEDDED_STREAM_RINGS, DESKTOP_STREAM_RINGS)
}

/// An engine paired with the optional disk streamer serving its rings.
/// Dropped on the main thread so `Streamer::drop` never runs on the audio thread.
pub struct Playing {
    pub engine: Engine,
    pub streamer: Option<Streamer>,
}

/// An item as a state names it. The hash is the host's, empty from a host that gives none.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    pub id: String,
    pub sha256: String,
}

/// An installed model.
#[derive(Clone, Debug)]
pub struct Listed {
    pub item: Item,
    pub path: PathBuf,
}

impl Listed {
    pub fn from_item(item: &oscairn_item) -> Result<Self, String> {
        if host::get(&item.type_).is_none_or(|t| !t.is_empty() && t != FORMAT) {
            return Err(format!("the item's type is not {FORMAT}"));
        }
        if item.version > VERSION {
            return Err(format!("version {}: this organ reads version {VERSION}", item.version));
        }
        let id = host::get(&item.id).filter(|id| !id.is_empty() && id != BUILT_IN_ID).ok_or("a bad item id")?;
        let sha256 = host::get(&item.sha256).ok_or("a bad item hash")?;
        let path = host::get_path(&item.path).ok_or("a bad item path")?;
        Ok(Self { item: Item { id, sha256 }, path })
    }
}

/// The items in `folder`, by folder name.
pub fn in_folder(folder: &Path, mut refused: impl FnMut(String)) -> Vec<Listed> {
    let entries = std::fs::read_dir(folder).into_iter().flatten().filter_map(|e| Some(e.ok()?.path()));
    let mut paths: Vec<PathBuf> = entries.filter(|p| p.extension().is_some_and(|x| x == SUFFIX)).collect();
    paths.sort();
    let mut out: Vec<Listed> = Vec::new();
    for path in paths.into_iter().map(|p| p.join(DOCUMENT)) {
        match read(&path) {
            Ok(organ) if organ.id == BUILT_IN_ID || out.iter().any(|l| l.item.id == organ.id) => {
                refused(format!("{}: another model has the id {}", path.display(), organ.id));
            }
            Ok(organ) => out.push(Listed { item: Item { id: organ.id, sha256: String::new() }, path }),
            Err(e) => refused(e),
        }
    }
    out
}

/// What a saved model is among the installed ones.
#[derive(Debug)]
pub enum Resolved<'a> {
    /// The one named, or the same contents.
    Same(&'a Listed),
    /// The one named, with other contents.
    Changed(&'a Listed),
    Missing,
}

/// Which installed model a state's gets (RFC 0052, "Which item a state gets"). Without a hash on either side the id
/// alone names it.
pub fn resolve<'a>(models: &'a [Listed], saved: &Item) -> Resolved<'a> {
    let id = |m: &&Listed| m.item.id == saved.id;
    let hash = |m: &&Listed| m.item.sha256 == saved.sha256 && !saved.sha256.is_empty();
    let unknown = |m: &&Listed| m.item.sha256.is_empty() || saved.sha256.is_empty();
    let first = |f: &dyn Fn(&&Listed) -> bool| models.iter().find(f);
    if let Some(m) = first(&|m| id(m) && (hash(m) || unknown(m))).or_else(|| first(&hash)) {
        return Resolved::Same(m);
    }
    first(&id).map_or(Resolved::Missing, Resolved::Changed)
}

fn read(path: &Path) -> Result<Organ, String> {
    let fail = |e: String| format!("{}: {e}", path.display());
    let mut text = String::new();
    let file = std::fs::File::open(path);
    file.and_then(|f| f.take(MAX_BYTES as u64 + 1).read_to_string(&mut text)).map_err(|e| fail(e.to_string()))?;
    Organ::read(&text).map_err(fail)
}

/// The General pistons set by hand as a state has them: the ids each draws, None for one left as the model has it.
pub type Pistons = Vec<Option<Vec<String>>>;

/// Loaded samples for a model: per-region views that keep short samples and short loops in RAM and stream longer
/// pipe loops and release tails via `oscairn-sample-io`.
#[derive(Clone)]
pub struct ModelSamples {
    pub(crate) views: Vec<SampleView>,
    records: Vec<Record>,
}

impl ModelSamples {
    fn empty() -> Self {
        Self { views: Vec::new(), records: Vec::new() }
    }

    pub fn streams(&self) -> bool {
        self.views.iter().any(SampleView::streams)
    }

    fn bytes(&self) -> u64 {
        let mut seen = BTreeSet::new();
        let pcm: u64 = self
            .views
            .iter()
            .flat_map(SampleView::buffers)
            .filter(|b| seen.insert(Arc::as_ptr(b) as usize))
            .map(|b| b.len() as u64 * 2)
            .sum();
        let meta: u64 = self.records.iter().map(|r| (u64::from(r.info().blocks) + 1) * 4).sum();
        pcm + meta
    }
}

/// The model an instance has: its organ, its samples and what its state names it by.
#[derive(Clone)]
pub struct Model {
    pub organ: Arc<Organ>,
    pub samples: ModelSamples,
    /// None: the built-in organ. With `missing`, the item a state named that could not be had: the built-in organ plays,
    /// and the state goes on naming the item, so that saving again loses nothing.
    pub item: Option<Item>,
    pub missing: bool,
    /// With `missing`, the General pistons the state set, by the ids of the model that could not be had: kept to be saved
    /// again.
    pub pistons: Pistons,
    /// What the state of a missing model had drawn, by name, when its values are of slots from before the blocks.
    pub unplaced: Option<Vec<String>>,
    /// Lives as long as the instance has the model: whose memory the shared pipes count as.
    holder: Arc<()>,
}

impl Model {
    pub fn built_in() -> Self {
        Self {
            organ: Arc::new(Organ::built_in()),
            samples: ModelSamples::empty(),
            item: None,
            missing: false,
            pistons: Pistons::new(),
            unplaced: None,
            holder: Arc::default(),
        }
    }
    pub fn missing(item: Item, pistons: Pistons, unplaced: Option<Vec<String>>) -> Self {
        Self { item: Some(item), missing: true, pistons, unplaced, ..Self::built_in() }
    }
    /// Reads and checks an item and loads its samples per-region (RAM-resident for short samples/loops, streamed above).
    pub fn load(listed: &Listed, host: &Host) -> Result<Self, String> {
        let organ = read(&listed.path)?;
        if organ.id != listed.item.id {
            return Err(format!("{}: its id is {}, not {}", listed.path.display(), organ.id, listed.item.id));
        }
        let samples = load_samples(&organ, |id| host.sample(id))?;
        Ok(Self {
            organ: Arc::new(organ),
            samples,
            item: Some(listed.item.clone()),
            missing: false,
            pistons: Pistons::new(),
            unplaced: None,
            holder: Arc::default(),
        })
    }
    pub fn engine(&self, rate: f32) -> Result<Playing, String> {
        if self.samples.streams() {
            let rings = stream_rings();
            let (streamer, streams) =
                Streamer::with_capacity(rings).map_err(|e| format!("cannot start sample streamer: {e}"))?;
            let engine = Engine::with_streams(self.organ.clone(), self.samples.views.clone(), Some(streams), rate)?;
            Ok(Playing { engine, streamer: Some(streamer) })
        } else {
            let engine = Engine::with_streams(self.organ.clone(), self.samples.views.clone(), None, rate)?;
            Ok(Playing { engine, streamer: None })
        }
    }
    /// Bytes of its modeled pipes at `rate` and of its resident/preloaded samples. Instances that play the same organ
    /// share its pipes, and one of them reports them.
    pub fn bytes(&self, rate: f32) -> (u64, u64) {
        let samples = self.samples.bytes();
        let pipes = Prepared::existing(&self.organ, rate).map(|shared| shared.charge(&self.holder));
        // not made yet, at most: a pipe's waves are as short as its harmonics allow
        let most = || self.organ.modeled_pipes() * (2 * (WAVE + PAST) * 2 + size_of::<Pipe>());
        (pipes.unwrap_or_else(most) as u64, samples)
    }
    /// Per-instance context bytes (voice pool, plus streaming ring pool & heads when streaming).
    pub fn context_bytes(&self) -> u64 {
        Engine::CONTEXT_BYTES as u64
            + if self.samples.streams() { Engine::stream_context_bytes(stream_rings()) as u64 } else { 0 }
    }
}

/// Loads the organ's samples via `resolve` using pure per-sample streaming (matching `oscairn/sampler`):
/// - Short samples (`<= preload`, ~250 ms), loops inside `preload`, and short loops (`<= MAX_LOOP_BODY`) starting
///   within `preload` stay 100% RAM-resident with zero streaming overhead.
/// - Short loops (`<= MAX_LOOP_BODY`) starting past `preload` keep their loop body in RAM and stream only the attack.
/// - Longer pipe loops and release tails (`> preload`) preload ~250 ms heads and stream via `oscairn-sample-io`.
pub(crate) fn load_samples(
    organ: &Organ,
    resolve: impl Fn(&str) -> Result<oscairn_sample_io::Found, String>,
) -> Result<ModelSamples, String> {
    let ids = organ.samples();
    if ids.is_empty() {
        return Ok(ModelSamples::empty());
    }
    let mut records = Vec::with_capacity(ids.len());
    for &id in &ids {
        let record = resolve(id).and_then(|f| f.check()).map_err(|e| format!("sample {id}: {e}"))?;
        records.push(record);
    }

    let mut decoder = Decoder::new();
    let regions = organ.sample_regions();
    let mut views = Vec::with_capacity(regions.len());
    // Deduplicate decoded spans so multi-loop attacks share one head allocation in RAM.
    type SpanKey = (usize, u32, u32, u32, u32);
    let mut cache: BTreeMap<SpanKey, Arc<Vec<i16>>> = BTreeMap::new();
    let mut decode_span =
        |sample: usize, from: u32, count: u32, pre: u32, post: u32| -> Result<Arc<Vec<i16>>, String> {
            let key = (sample, from, count, pre, post);
            if let Some(buf) = cache.get(&key) {
                return Ok(buf.clone());
            }
            let record = &records[sample];
            let c = record.info().channels as usize;
            let total = (pre as usize + count as usize + post as usize) * c;
            let mut buf = vec![0i16; total];
            record
                .read(from, &mut buf[pre as usize * c..][..count as usize * c], &mut decoder)
                .map_err(|e| format!("sample {}: {e}", ids[sample]))?;
            let buf = Arc::new(buf);
            cache.insert(key, buf.clone());
            Ok(buf)
        };

    for reg in &regions {
        let record = &records[reg.sample];
        let info = record.info();
        let id = ids[reg.sample];
        if reg.start >= info.frames {
            return Err(format!("a release from frame {} of sample {id}, which has {}", reg.start, info.frames));
        }
        let frames = info.frames - reg.start;
        if let Some((ls, le)) = reg.looped {
            if le > frames || ls >= le {
                return Err(format!("a loop from {ls} to {le} of sample {id}, which has {frames}"));
            }
        }
        let mut preload = ((f64::from(info.rate) * PRELOAD_SECONDS).round() as u32).max(HEAD_FRAMES);
        if reg.start == 0 {
            preload = preload.max(info.window_frames);
        }
        let can_stream = matches!(info.block_size, 256 | 512 | 1024) && frames > preload;

        let view = if !can_stream {
            // Short sample or release tail (<= ~250 ms), or non-streamable block size: 100% RAM-resident.
            let buf = decode_span(reg.sample, reg.start, frames, GUARD_PRE, GUARD_POST)?;
            let mut v = SampleView::new(buf, frames, frames, info.channels as u8, info.rate as f32)
                .map_err(|e| format!("sample {id}: {e}"))?;
            if let Some((start, end)) = reg.looped {
                v = v.with_loop(Loop { start, end }, None).map_err(|e| format!("sample {id}: {e}"))?;
            }
            v
        } else {
            match reg.looped {
                Some((start, end)) if end <= preload => {
                    // Loop lies completely inside the preloaded head: keep whole prefix in RAM, zero streaming.
                    let buf = decode_span(reg.sample, reg.start, preload, GUARD_PRE, GUARD_POST)?;
                    SampleView::new(buf, preload, preload, info.channels as u8, info.rate as f32)
                        .and_then(|v| v.with_loop(Loop { start, end }, None))
                        .map_err(|e| format!("sample {id}: {e}"))?
                }
                Some((start, end)) if end - start <= MAX_LOOP_BODY && start <= preload => {
                    // Short loop starting inside preload: keep attack + loop body in RAM, zero streaming.
                    let buf = decode_span(reg.sample, reg.start, end, GUARD_PRE, GUARD_POST)?;
                    SampleView::new(buf, end, end, info.channels as u8, info.rate as f32)
                        .and_then(|v| v.with_loop(Loop { start, end }, None))
                        .map_err(|e| format!("sample {id}: {e}"))?
                }
                Some((start, end)) if end - start <= MAX_LOOP_BODY => {
                    // Short loop starting past preload: keep loop body in RAM and stream only the attack once.
                    let l = Loop { start, end };
                    let head_buf = decode_span(reg.sample, reg.start, preload, GUARD_PRE, OVERREAD)?;
                    let body_buf = decode_span(reg.sample, reg.start + start, end - start, 0, OVERREAD)?;
                    let stream = Frames {
                        record: record.clone(),
                        start: reg.start,
                        head: preload,
                        stop: start,
                        looped: None,
                        tail: false,
                    };
                    SampleView::new(head_buf, frames, preload, info.channels as u8, info.rate as f32)
                        .and_then(|v| v.with_loop(l, Some(body_buf)))
                        .map_err(|e| format!("sample {id}: {e}"))?
                        .with_stream(Arc::new(stream))
                }
                Some((start, end)) => {
                    // Long loop (> MAX_LOOP_BODY): preload ~250 ms head and stream attack + loop from disk.
                    let l = Loop { start, end };
                    let buf = decode_span(reg.sample, reg.start, preload, GUARD_PRE, OVERREAD)?;
                    let stream = Frames {
                        record: record.clone(),
                        start: reg.start,
                        head: preload,
                        stop: end,
                        looped: Some(l),
                        tail: false,
                    };
                    SampleView::new(buf, frames, preload, info.channels as u8, info.rate as f32)
                        .and_then(|v| v.with_loop(l, None))
                        .map_err(|e| format!("sample {id}: {e}"))?
                        .with_stream(Arc::new(stream))
                }
                None => {
                    // Long one-shot or release tail (> preload): preload ~250 ms head and stream the rest.
                    let buf = decode_span(reg.sample, reg.start, preload, GUARD_PRE, OVERREAD)?;
                    let stream = Frames {
                        record: record.clone(),
                        start: reg.start,
                        head: preload,
                        stop: frames,
                        looped: None,
                        tail: true,
                    };
                    SampleView::new(buf, frames, preload, info.channels as u8, info.rate as f32)
                        .map_err(|e| format!("sample {id}: {e}"))?
                        .with_stream(Arc::new(stream))
                }
            }
        };
        views.push(view);
    }

    if !views.iter().any(SampleView::streams) {
        records.clear();
    }
    Ok(ModelSamples { views, records })
}

#[cfg(test)]
mod tests {
    use super::*;
    use classical_organ_convert::pack::PackBuilder;
    use oscairn_sample_io::Pack;

    fn stereo_tone(frames: usize, left_hz: f64, right_hz: f64, level: f64) -> Vec<i16> {
        let mut out = Vec::with_capacity(frames * 2);
        for i in 0..frames {
            let t = i as f64 / 48000.0;
            out.push((level * (std::f64::consts::TAU * left_hz * t).sin()) as i16);
            out.push((level * (std::f64::consts::TAU * right_hz * t).sin()) as i16);
        }
        out
    }

    fn write_pack(name: &str, samples: &[(&[i16], u8, u32)]) -> (PathBuf, Vec<String>) {
        let mut builder = PackBuilder::new("test");
        let mut ids = Vec::with_capacity(samples.len());
        for &(pcm, ch, rate) in samples {
            ids.push(builder.add(pcm, ch, rate).unwrap());
        }
        let path = std::env::temp_dir().join(format!("oscairn-organ-{name}-{}.osp", std::process::id()));
        builder.write_to(&path).unwrap();
        (path, ids)
    }

    fn resolve_from(pack_path: &Path) -> impl Fn(&str) -> Result<oscairn_sample_io::Found, String> + '_ {
        move |id: &str| {
            let pack = Pack::open(pack_path)?;
            let want = oscairn_sample_io::loader::parse_id(id.as_bytes()).ok_or("bad id")?;
            let found = pack.samples().find(|(sid, _)| *sid == want).map(|(_, f)| f);
            found.ok_or_else(|| format!("missing {id}"))
        }
    }

    #[test]
    fn per_sample_streaming_is_bit_exact_and_keeps_short_samples_and_loops_in_ram() {
        let attack = stereo_tone(64_000, 480.0, 600.0, 14000.0);
        let short_loop_late = stereo_tone(48_000, 360.0, 450.0, 12000.0);
        let release = stereo_tone(24_000, 240.0, 320.0, 10000.0);
        let short = stereo_tone(4_000, 960.0, 960.0, 8000.0);
        let (pack, ids) = write_pack(
            "bitexact",
            &[(&attack, 2, 48000), (&short_loop_late, 2, 48000), (&release, 2, 48000), (&short, 2, 48000)],
        );

        let doc = format!(
            r#"{{"format":"{FORMAT}","version":1,"info":{{"id":"test.stream-eq","name":"Stream Eq"}},
            "chests":[{{"id":"c","capacity":100000,"supply":1000000}}],
            "divisions":[{{"id":"d","name":"Great","channel":1}}],
            "ranks":[{{"id":"r","source":"sampled","footage":8,"low":60,"high":63,"chest":"c","pipes":[
              {{"key":60,"attacks":[{{"sample":"{}","loops":[[12000,36000]]}}],"releases":[{{"sample":"{}"}}]}},
              {{"key":61,"attacks":[{{"sample":"{}"}}]}},
              {{"key":62,"attacks":[{{"sample":"{}","loops":[[12000,24000]]}}]}},
              {{"key":63,"attacks":[{{"sample":"{}","loops":[[20000,30000]]}}]}}
            ]}}],
            "stops":[{{"slot":0,"id":"s","name":"Principal 8'","division":"d","ranks":[{{"rank":"r"}}]}}],"initial":["s"]}}"#,
            ids[0], ids[2], ids[3], ids[0], ids[1]
        );
        let organ = Arc::new(Organ::read(&doc).unwrap());

        // Reference whole-RAM engine via `Engine::new` (no streaming).
        let whole_views: Vec<SampleView> = organ
            .samples()
            .iter()
            .map(|id| {
                let rec = resolve_from(&pack)(id).unwrap().check().unwrap();
                let info = rec.info();
                let mut pcm = vec![0i16; info.frames as usize * info.channels as usize];
                rec.read(0, &mut pcm, &mut Decoder::new()).unwrap();
                SampleView::whole(&pcm, info.channels as u8, info.rate as f32).unwrap()
            })
            .collect();
        let whole_bytes: u64 = whole_views.iter().flat_map(SampleView::buffers).map(|b| b.len() as u64 * 2).sum();
        let mut ram = Playing { engine: Engine::new(organ.clone(), whole_views, 48000.0).unwrap(), streamer: None };

        // Pure per-sample loader: even though the total bank is < 1 MiB, long loop (24,000 > MAX_LOOP_BODY),
        // late short loop attack (start 20,000 > preload), and long release (24,000 > preload) stream automatically,
        // while short sample (4,000 <= preload) and early short loop (start 12,000, len 12,000 <= MAX_LOOP_BODY)
        // stay 100% RAM-resident.
        let streamed_samples = load_samples(&organ, resolve_from(&pack)).unwrap();
        assert!(streamed_samples.streams());
        let views = &streamed_samples.views;
        assert!(views.iter().any(|v| v.frames() == 4_000 && !v.streams() && v.head() == 4_000));
        assert!(views.iter().any(|v| v.frames() == 24_000 && !v.streams() && v.head() == 24_000));
        assert!(views.iter().any(|v| v.frames() == 64_000 && v.streams() && v.head() == 12_000));
        assert!(views.iter().any(|v| v.frames() == 48_000 && v.streams() && v.head() == 12_000));
        let streamed_model = Model {
            organ: organ.clone(),
            samples: streamed_samples,
            item: None,
            missing: false,
            pistons: Pistons::new(),
            unplaced: None,
            holder: Arc::default(),
        };
        assert!(streamed_model.bytes(48000.0).1 < whole_bytes);
        let mut streamed = streamed_model.engine(48000.0).unwrap();
        assert!(streamed.streamer.is_some());
        streamed.engine.offline_switch().unwrap().set(true);

        let render = |p: &mut Playing, frames: usize| {
            let (mut l, mut r) = (vec![0.0; frames], vec![0.0; frames]);
            for at in (0..frames).step_by(128) {
                let n = 128.min(frames - at);
                p.engine.render(&mut l[at..at + n], &mut r[at..at + n]);
                if let Some(s) = &p.streamer {
                    if p.engine.take_wake() {
                        s.wake();
                    }
                }
            }
            (l, r)
        };

        // Play key 60 (long streamed loop), key 62 (early short loop in RAM), and key 63 (late short loop:
        // streamed attack -> RAM loop body) past the preload head and across multiple loop wraps, then release.
        let chord = (1u128 << 60) | (1u128 << 62) | (1u128 << 63);
        ram.engine.held[0] = chord;
        streamed.engine.held[0] = chord;
        let (rl, rr) = render(&mut ram, 64_000);
        let (sl, sr) = render(&mut streamed, 64_000);
        assert_eq!(rl, sl, "left attack/loop audio must be bit-exact");
        assert_eq!(rr, sr, "right attack/loop audio must be bit-exact");

        ram.engine.held[0] = 0;
        streamed.engine.held[0] = 0;
        let (rl, rr) = render(&mut ram, 28_000);
        let (sl, sr) = render(&mut streamed, 28_000);
        assert_eq!(rl, sl, "left release tail audio must be bit-exact");
        assert_eq!(rr, sr, "right release tail audio must be bit-exact");
        assert_eq!((ram.engine.active(), streamed.engine.active()), (0, 0));
    }

    #[test]
    fn short_only_organ_creates_no_streamer() {
        let short = stereo_tone(4_000, 480.0, 480.0, 12000.0);
        let (pack, ids) = write_pack("short-only", &[(&short, 2, 48000)]);
        let doc = format!(
            r#"{{"format":"{FORMAT}","version":1,"info":{{"id":"test.short-only","name":"Short Only"}},
            "chests":[{{"id":"c","capacity":100000,"supply":1000000}}],
            "divisions":[{{"id":"d","name":"Great","channel":1}}],
            "ranks":[{{"id":"r","source":"sampled","footage":8,"low":60,"high":60,"chest":"c","pipes":[
              {{"key":60,"attacks":[{{"sample":"{}","loops":[[1000,3000]]}}]}}
            ]}}],
            "stops":[{{"slot":0,"id":"s","name":"Short 8'","division":"d","ranks":[{{"rank":"r"}}]}}],"initial":["s"]}}"#,
            ids[0]
        );
        let organ = Arc::new(Organ::read(&doc).unwrap());
        let samples = load_samples(&organ, resolve_from(&pack)).unwrap();
        assert!(!samples.streams());
        assert!(samples.records.is_empty(), "non-streaming model must not hold pack records");
        let model = Model {
            organ,
            samples,
            item: None,
            missing: false,
            pistons: Pistons::new(),
            unplaced: None,
            holder: Arc::default(),
        };
        let playing = model.engine(48000.0).unwrap();
        assert!(playing.streamer.is_none());
    }

    #[test]
    fn multi_loop_attack_deduplicates_preloaded_head_buffer() {
        let attack = stereo_tone(64_000, 480.0, 480.0, 14000.0);
        let (pack, ids) = write_pack("multiloop-dedup", &[(&attack, 2, 48000)]);
        let doc = format!(
            r#"{{"format":"{FORMAT}","version":1,"info":{{"id":"test.dedup","name":"Dedup"}},
            "chests":[{{"id":"c","capacity":100000,"supply":1000000}}],
            "divisions":[{{"id":"d","name":"Great","channel":1}}],
            "ranks":[{{"id":"r","source":"sampled","footage":8,"low":60,"high":60,"chest":"c","pipes":[
              {{"key":60,"attacks":[{{"sample":"{}","loops":[[12000,36000],[16000,44000],[20000,52000]]}}]}}
            ]}}],
            "stops":[{{"slot":0,"id":"s","name":"Principal 8'","division":"d","ranks":[{{"rank":"r"}}]}}],"initial":["s"]}}"#,
            ids[0]
        );
        let organ = Organ::read(&doc).unwrap();
        let samples = load_samples(&organ, resolve_from(&pack)).unwrap();
        assert_eq!(samples.views.len(), 3);
        let ptrs: BTreeSet<usize> =
            samples.views.iter().flat_map(SampleView::buffers).map(|b| Arc::as_ptr(b) as usize).collect();
        assert_eq!(ptrs.len(), 1, "all 3 loop views must share one preloaded head buffer");
    }

    #[test]
    fn ring_stealing_on_small_pool_steals_release_tails_without_drops_or_underruns() {
        let attack = stereo_tone(64_000, 440.0, 550.0, 12000.0);
        let release = stereo_tone(36_000, 220.0, 330.0, 9000.0);
        let (pack, ids) = write_pack("ring-steal-16", &[(&attack, 2, 48000), (&release, 2, 48000)]);

        let pipes_json: Vec<String> = (48..72)
            .map(|key| {
                format!(
                    r#"{{"key":{key},"attacks":[{{"sample":"{}","loops":[[12000,44000]]}}],"releases":[{{"sample":"{}"}}]}}"#,
                    ids[0], ids[1]
                )
            })
            .collect();
        let doc = format!(
            r#"{{"format":"{FORMAT}","version":1,"info":{{"id":"test.ring-steal","name":"Ring Steal"}},
            "chests":[{{"id":"c","capacity":100000,"supply":1000000}}],
            "divisions":[{{"id":"d","name":"Great","channel":1}}],
            "ranks":[{{"id":"r","source":"sampled","footage":8,"low":48,"high":71,"chest":"c","pipes":[{}]}}],
            "stops":[{{"slot":0,"id":"s","name":"Principal 8'","division":"d","ranks":[{{"rank":"r"}}]}}],"initial":["s"]}}"#,
            pipes_json.join(",")
        );
        let organ = Arc::new(Organ::read(&doc).unwrap());
        let samples = load_samples(&organ, resolve_from(&pack)).unwrap();
        assert!(samples.streams());

        let (streamer, streams) = Streamer::with_capacity(16).unwrap();
        let mut engine = Engine::with_streams(organ, samples.views, Some(streams), 48_000.0).unwrap();
        assert_eq!(engine.stream_rings(), 16);
        engine.offline_switch().unwrap().set(true);

        let render_blocks = |engine: &mut Engine, frames: usize| {
            let mut l = [0.0f32; 128];
            let mut r = [0.0f32; 128];
            let mut peak = 0.0f32;
            let mut done = 0;
            while done < frames {
                let n = 128.min(frames - done);
                l[..n].fill(0.0);
                r[..n].fill(0.0);
                engine.render(&mut l[..n], &mut r[..n]);
                if engine.take_wake() {
                    streamer.wake();
                }
                for &x in l[..n].iter().chain(&r[..n]) {
                    assert!(x.is_finite(), "non-finite sample during ring stealing");
                    peak = peak.max(x.abs());
                }
                done += n;
            }
            peak
        };

        // Phase 1: Play 16 notes (fills all 16 rings) past the 12,000-frame preload head into streamed loops.
        let mut chord16 = 0u128;
        for k in 48..64 {
            chord16 |= 1u128 << k;
        }
        engine.held[0] = chord16;
        let p1 = render_blocks(&mut engine, 20_000);
        assert!(p1 > 0.01);
        assert_eq!(engine.active(), 16);

        // Phase 2: Release 12 notes (keys 48..60) into streamed release tails while keeping 4 notes (60..64) held.
        // Render 6,000 frames (~125 ms) so the 12 attacks finish crossfading and all 16 rings are occupied
        // (12 release tails + 4 held attacks).
        let mut hold4 = 0u128;
        for k in 60..64 {
            hold4 |= 1u128 << k;
        }
        engine.held[0] = hold4;
        render_blocks(&mut engine, 6_000);
        assert_eq!(engine.active(), 16, "all 12 release tails + 4 held notes should be active");

        // Phase 3: Press 8 NEW notes (keys 64..72) while 4 remain held and 12 are releasing (24 pipes on 16 rings).
        // New notes must steal the oldest releasing tails cleanly: 0 dropped new notes, 0 underruns!
        let mut hold12 = hold4;
        for k in 64..72 {
            hold12 |= 1u128 << k;
        }
        engine.held[0] = hold12;
        let p3 = render_blocks(&mut engine, 24_000);
        assert!(p3 > 0.01);
        let active_keys: BTreeSet<u8> = engine.pipes().map(|(k, _)| k).collect();
        for k in 60..72u8 {
            assert!(
                active_keys.contains(&k),
                "held/new key {k} was dropped or underran during ring stealing (active_keys={active_keys:?})"
            );
        }

        // Phase 4: Release everything and drain to 0 active voices (no leaked rings).
        engine.held[0] = 0;
        render_blocks(&mut engine, 44_000);
        assert_eq!(engine.active(), 0, "all voices must finish cleanly after release");

        // Verify all 16 rings are reusable after stealing (zero leaked rings).
        engine.held[0] = chord16;
        render_blocks(&mut engine, 20_000);
        assert_eq!(engine.active(), 16, "all 16 rings must be free and reusable");
    }

    #[test]
    fn full_tutti_160_pipe_chord_starts_all_pipes_with_zero_drops_and_zero_underruns() {
        const RANKS: usize = 16;
        const KEYS: usize = 10;
        const BASE_KEY: u8 = 48;

        let attack = stereo_tone(48_000, 440.0, 443.0, 10000.0);
        let release = stereo_tone(20_000, 220.0, 221.0, 8000.0);
        let (pack, ids) = write_pack("tutti-160", &[(&attack, 2, 48000), (&release, 2, 48000)]);

        let mut ranks_json = Vec::with_capacity(RANKS);
        let mut stops_json = Vec::with_capacity(RANKS);
        let mut initial_json = Vec::with_capacity(RANKS);
        for r in 0..RANKS {
            let pipes_json: Vec<String> = (0..KEYS)
                .map(|k| {
                    let key = BASE_KEY as usize + k;
                    format!(
                        r#"{{"key":{key},"attacks":[{{"sample":"{}","loops":[[12000,36000]]}}],"releases":[{{"sample":"{}"}}]}}"#,
                        ids[0], ids[1]
                    )
                })
                .collect();
            ranks_json.push(format!(
                r#"{{"id":"r{r}","source":"sampled","footage":8,"low":{BASE_KEY},"high":{},"chest":"c","pipes":[{}]}}"#,
                BASE_KEY as usize + KEYS - 1,
                pipes_json.join(",")
            ));
            stops_json.push(format!(
                r#"{{"slot":{r},"id":"s{r}","name":"Stop {r}","division":"d","ranks":[{{"rank":"r{r}"}}]}}"#
            ));
            initial_json.push(format!(r#""s{r}""#));
        }
        let doc = format!(
            r#"{{"format":"{FORMAT}","version":1,"info":{{"id":"test.tutti-160","name":"Tutti 160"}},
            "chests":[{{"id":"c","capacity":100000,"supply":1000000}}],
            "divisions":[{{"id":"d","name":"Great","channel":1}}],
            "ranks":[{}],
            "stops":[{}],
            "initial":[{}]}}"#,
            ranks_json.join(","),
            stops_json.join(","),
            initial_json.join(",")
        );
        let organ = Arc::new(Organ::read(&doc).unwrap());
        let samples = load_samples(&organ, resolve_from(&pack)).unwrap();
        assert!(samples.streams());

        let model = Model {
            organ,
            samples,
            item: None,
            missing: false,
            pistons: Pistons::new(),
            unplaced: None,
            holder: Arc::default(),
        };
        let mut playing = model.engine(48_000.0).unwrap();
        assert_eq!(playing.engine.stream_rings(), stream_rings());
        assert!(playing.engine.stream_rings() >= 256, "default ring budget must be >= 256 for full tutti");
        playing.engine.offline_switch().unwrap().set(true);

        // Hold 10 keys across all 16 stops = 160 simultaneous streaming pipes!
        let mut chord = 0u128;
        for k in 0..KEYS {
            chord |= 1u128 << (BASE_KEY as usize + k);
        }
        playing.engine.held[0] = chord;

        let mut l = [0.0f32; 128];
        let mut r = [0.0f32; 128];
        let mut peak = 0.0f32;
        // Render 28,000 frames (~583 ms): well past the 12,000-frame preload head into streamed loops.
        for b in 0..(28_000 / 128) {
            l.fill(0.0);
            r.fill(0.0);
            playing.engine.render(&mut l, &mut r);
            if let Some(s) = &playing.streamer {
                if playing.engine.take_wake() {
                    s.wake();
                }
            }
            if b == 0 {
                assert_eq!(playing.engine.active(), 160, "all 160/160 tutti pipes must start with 0 drops");
            }
            for &x in l.iter().chain(&r) {
                assert!(x.is_finite());
                peak = peak.max(x.abs());
            }
        }
        assert_eq!(playing.engine.active(), 160, "all 160/160 tutti pipes must sustain past preload with 0 underruns");
        assert!(peak > 0.1);

        // Release all 10 keys and drain all 160 streamed release tails cleanly.
        playing.engine.held[0] = 0;
        for _ in 0..(30_000 / 128) {
            l.fill(0.0);
            r.fill(0.0);
            playing.engine.render(&mut l, &mut r);
            if let Some(s) = &playing.streamer {
                if playing.engine.take_wake() {
                    s.wake();
                }
            }
        }
        assert_eq!(playing.engine.active(), 0);
    }

    #[test]
    #[ignore = "release-mode streaming & high-polyphony benchmark"]
    fn bench_per_sample_streaming_and_high_polyphony() {
        use std::time::{Duration, Instant};

        // Build a realistic ~64 MiB multi-rank pipe organ pack:
        // 16 sampled ranks/stops × 10 keys (MIDI 48..=57) = 160 distinct stereo pipes.
        // Each pipe has:
        //   - 84,000-frame (1.75 s) stereo attack+loop (loop [12000, 60000], length 48,000 > MAX_LOOP_BODY)
        //   - 24,000-frame (0.50 s) stereo release tail (> 12,000 preload)
        // Total decoded PCM = 160 × 108,000 × 4 bytes = 69,120,000 bytes (~65.92 MiB).
        const RANKS: usize = 16;
        const KEYS: usize = 10;
        const BASE_KEY: u8 = 48;
        const ATTACK_FRAMES: usize = 84_000;
        const RELEASE_FRAMES: usize = 24_000;
        const RATE_HZ: f64 = 48_000.0;

        let synth_pipe = |frames: usize, f0: f64, seed: usize| -> Vec<i16> {
            let mut pcm = Vec::with_capacity(frames * 2);
            let detune = 1.0 + (seed as f64 + 1.0) * 0.000017;
            let phase = (seed as f64) * 0.13;
            for i in 0..frames {
                let t = i as f64 / RATE_HZ;
                let w = std::f64::consts::TAU * f0 * t + phase;
                let l = (0.55 * w.sin() + 0.25 * (2.0 * w).sin() + 0.12 * (3.0 * w).sin() + 0.08 * (4.0 * w).sin())
                    * 11000.0;
                let wr = w * detune;
                let r = (0.55 * wr.sin() + 0.25 * (2.0 * wr).sin() + 0.12 * (3.0 * wr).sin() + 0.08 * (4.0 * wr).sin())
                    * 11000.0;
                pcm.push(l as i16);
                pcm.push(r as i16);
            }
            pcm
        };

        let t_build = Instant::now();
        let mut builder = PackBuilder::new("bench-64mib-organ");
        let mut attack_ids = Vec::with_capacity(RANKS * KEYS);
        let mut release_ids = Vec::with_capacity(RANKS * KEYS);
        for r in 0..RANKS {
            // Vary footage harmonic per rank (16', 8', 4', 2 2/3', 2', etc.)
            let harmonic = [0.5, 1.0, 1.0, 2.0, 2.0, 3.0, 4.0, 1.0][r % 8];
            for k in 0..KEYS {
                let midi = BASE_KEY as f64 + k as f64;
                let f0 = 440.0 * 2.0f64.powf((midi - 69.0) / 12.0) * harmonic;
                let atk = synth_pipe(ATTACK_FRAMES, f0, r * KEYS + k);
                let rel = synth_pipe(RELEASE_FRAMES, f0 * 0.999, r * KEYS + k + 1000);
                attack_ids.push(builder.add(&atk, 2, 48_000).unwrap());
                release_ids.push(builder.add(&rel, 2, 48_000).unwrap());
            }
        }
        let pcm_bytes = builder.pcm_bytes();
        let pack_path = std::env::temp_dir().join(format!("oscairn-organ-bench-64mib-{}.osp", std::process::id()));
        builder.write_to(&pack_path).unwrap();
        let file_bytes = std::fs::metadata(&pack_path).unwrap().len();
        eprintln!(
            "\n=== 64 MiB Multi-Rank Organ Pack ===\n\
             Ranks: {RANKS}, Keys/rank: {KEYS} ({} pipes, {} regions)\n\
             Decoded PCM: {:.2} MiB ({pcm_bytes} B), .osp on disk: {:.2} MiB ({file_bytes} B), built in {:.1} ms",
            RANKS * KEYS,
            RANKS * KEYS * 2,
            pcm_bytes as f64 / (1024.0 * 1024.0),
            file_bytes as f64 / (1024.0 * 1024.0),
            t_build.elapsed().as_secs_f64() * 1000.0
        );

        // Build organ JSON with 16 stops on Great (ch 1), all drawn initially.
        let mut ranks_json = Vec::with_capacity(RANKS);
        let mut stops_json = Vec::with_capacity(RANKS);
        let mut initial_json = Vec::with_capacity(RANKS);
        for r in 0..RANKS {
            let mut pipes_json = Vec::with_capacity(KEYS);
            for k in 0..KEYS {
                let idx = r * KEYS + k;
                let key = BASE_KEY as usize + k;
                pipes_json.push(format!(
                    r#"{{"key":{key},"attacks":[{{"sample":"{}","loops":[[12000,60000]]}}],"releases":[{{"sample":"{}"}}]}}"#,
                    attack_ids[idx], release_ids[idx]
                ));
            }
            ranks_json.push(format!(
                r#"{{"id":"r{r}","source":"sampled","footage":8,"low":{BASE_KEY},"high":{},"chest":"c","pipes":[{}]}}"#,
                BASE_KEY as usize + KEYS - 1,
                pipes_json.join(",")
            ));
            stops_json.push(format!(
                r#"{{"slot":{r},"id":"s{r}","name":"Stop {r}","division":"d","ranks":[{{"rank":"r{r}"}}]}}"#
            ));
            initial_json.push(format!(r#""s{r}""#));
        }
        let doc = format!(
            r#"{{"format":"{FORMAT}","version":1,"info":{{"id":"bench.64mib","name":"Bench 64MiB"}},
            "chests":[{{"id":"c","capacity":100000,"supply":1000000}}],
            "divisions":[{{"id":"d","name":"Great","channel":1}}],
            "ranks":[{}],
            "stops":[{}],
            "initial":[{}]}}"#,
            ranks_json.join(","),
            stops_json.join(","),
            initial_json.join(",")
        );
        let organ = Arc::new(Organ::read(&doc).unwrap());

        // Pre-index pack offsets once (like the host's asset resolver does).
        let pack_bytes = std::fs::read(&pack_path).unwrap();
        let parsed = samplepack::pack::Pack::open(&pack_bytes).unwrap();
        let mut by_id = BTreeMap::new();
        for entry in parsed.entries() {
            by_id.insert(
                oscairn_sample_io::loader::hex(&entry.id),
                (entry.id, entry.offset, entry.length, entry.preload),
            );
        }
        let resolve = |id: &str| -> Result<oscairn_sample_io::Found, String> {
            let &(digest, offset, length, preload) = by_id.get(id).ok_or_else(|| format!("missing {id}"))?;
            oscairn_sample_io::Found::at(&pack_path, offset, &digest, length, preload)
        };

        // 1a. Benchmark Whole-RAM load (old <= 64 MiB path: decode every sample completely into SampleView::whole).
        let t_ram = Instant::now();
        let mut decoder = Decoder::new();
        let whole_views: Vec<SampleView> = organ
            .samples()
            .iter()
            .map(|id| {
                let rec = resolve(id).unwrap().check().unwrap();
                let info = rec.info();
                let mut pcm = vec![0i16; info.frames as usize * info.channels as usize];
                rec.read(0, &mut pcm, &mut decoder).unwrap();
                SampleView::whole(&pcm, info.channels as u8, info.rate as f32).unwrap()
            })
            .collect();
        let ram_engine = Engine::new(organ.clone(), whole_views, 48_000.0).unwrap();
        let ram_load_ms = t_ram.elapsed().as_secs_f64() * 1000.0;
        let ram_sample_bytes = ram_engine.bytes().1 as u64;
        let ram_ctx_bytes = Engine::CONTEXT_BYTES as u64;
        drop(ram_engine);

        // 1b. Benchmark Per-Sample Streaming load (new path: preload ~250 ms heads only).
        let t_stream = Instant::now();
        let streamed_samples = load_samples(&organ, resolve).unwrap();
        assert!(streamed_samples.streams());
        let streamed_model = Model {
            organ: organ.clone(),
            samples: streamed_samples,
            item: None,
            missing: false,
            pistons: Pistons::new(),
            unplaced: None,
            holder: Arc::default(),
        };
        let mut playing = streamed_model.engine(48_000.0).unwrap();
        let stream_load_ms = t_stream.elapsed().as_secs_f64() * 1000.0;
        let stream_sample_bytes = streamed_model.bytes(48_000.0).1;
        let stream_ctx_bytes = streamed_model.context_bytes();

        eprintln!(
            "\n=== 1. Load Time & RAM Footprint (65.9 MiB Multi-Rank Bank) ===\n\
             Whole-RAM (old):     load = {ram_load_ms:7.2} ms | sample RAM = {:6.2} MiB | context = {:5.2} MiB | total = {:6.2} MiB\n\
             Per-Sample Stream:   load = {stream_load_ms:7.2} ms | sample RAM = {:6.2} MiB | context = {:5.2} MiB | total = {:6.2} MiB\n\
             Speedup: {:.2}x faster load | {:.2}x less sample RAM | {:.2}x less total RAM",
            ram_sample_bytes as f64 / (1024.0 * 1024.0),
            ram_ctx_bytes as f64 / (1024.0 * 1024.0),
            (ram_sample_bytes + ram_ctx_bytes) as f64 / (1024.0 * 1024.0),
            stream_sample_bytes as f64 / (1024.0 * 1024.0),
            stream_ctx_bytes as f64 / (1024.0 * 1024.0),
            (stream_sample_bytes + stream_ctx_bytes) as f64 / (1024.0 * 1024.0),
            ram_load_ms / stream_load_ms,
            ram_sample_bytes as f64 / stream_sample_bytes as f64,
            (ram_sample_bytes + ram_ctx_bytes) as f64 / (stream_sample_bytes + stream_ctx_bytes) as f64,
        );

        // 2 & 3. Audio-thread CPU (128-frame blocks @ 48 kHz, realtime paced) & High-Polyphony Stress Test:
        // Test 64 (8 notes × 8 stops), 96 (8 notes × 12 stops), 128 (8 notes × 16 stops), and 160 (10 notes × 16 stops).
        const BLOCK: usize = 128;
        const SUSTAIN_BLOCKS: usize = 375; // 1.0 s @ 48 kHz (well past 250 ms head + across loop wrap!)
        let block_budget = Duration::from_secs_f64(BLOCK as f64 / RATE_HZ);

        let run_case = |playing: &mut Playing, label: &str, stops: usize, notes: usize| {
            playing.engine.silence();
            // Let I/O thread finish freeing any rings from previous case.
            if let Some(s) = &playing.streamer {
                if playing.engine.take_wake() {
                    s.wake();
                }
            }
            std::thread::sleep(Duration::from_millis(20));

            let mut drawn = classical_organ_core::Registration::default();
            for s in 0..stops {
                drawn.stops.set(s, true);
            }
            playing.engine.controls.drawn = drawn;
            let mut chord = 0u128;
            for k in 0..notes {
                chord |= 1u128 << (BASE_KEY as usize + k);
            }
            playing.engine.held[0] = chord;

            let mut l = [0.0f32; BLOCK];
            let mut r = [0.0f32; BLOCK];
            let mut times_us = Vec::with_capacity(SUSTAIN_BLOCKS);
            let mut active_after_first = 0usize;
            let mut min_active = usize::MAX;
            let mut max_active = 0usize;
            let mut peak_abs = 0.0f32;
            let wakes_before = oscairn_sample_io::hooks::wakes();

            let start_wall = Instant::now();
            for b in 0..SUSTAIN_BLOCKS {
                let target = start_wall + block_budget * b as u32;
                let now = Instant::now();
                if target > now {
                    std::thread::sleep(target - now);
                }
                let t0 = Instant::now();
                playing.engine.render(&mut l, &mut r);
                if let Some(s) = &playing.streamer {
                    if playing.engine.take_wake() {
                        s.wake();
                    }
                }
                let elapsed_us = t0.elapsed().as_secs_f64() * 1e6;
                times_us.push(elapsed_us);

                let act = playing.engine.active();
                if b == 0 {
                    active_after_first = act;
                }
                min_active = min_active.min(act);
                max_active = max_active.max(act);
                for &x in l.iter().chain(&r) {
                    assert!(x.is_finite());
                    peak_abs = peak_abs.max(x.abs());
                }
            }
            let active_at_end = playing.engine.active();
            let underruns = active_after_first.saturating_sub(active_at_end);
            let wakes = oscairn_sample_io::hooks::wakes() - wakes_before;

            times_us.sort_by(|a, b| a.total_cmp(b));
            let mean = times_us.iter().sum::<f64>() / times_us.len() as f64;
            let p50 = times_us[times_us.len() / 2];
            let p99 = times_us[(times_us.len() * 99) / 100];
            let max = *times_us.last().unwrap();
            let budget_pct = mean / (block_budget.as_secs_f64() * 1e6) * 100.0;
            let requested = stops * notes;
            eprintln!(
                "{label:<22} | req={requested:3} started={active_after_first:3} end={active_at_end:3} \
                 dropped_at_start={:2} underruns={underruns:2} | mean={mean:6.1} µs ({budget_pct:4.1}%) \
                 p50={p50:6.1} µs p99={p99:6.1} µs max={max:6.1} µs | wakes={wakes:4} peak={peak_abs:.3}",
                requested.saturating_sub(active_after_first),
            );
        };

        eprintln!(
            "\n=== 2 & 3. Audio-Thread CPU & High-Polyphony Streaming (128-frame @ 48 kHz, budget = 2666.7 µs) ==="
        );
        run_case(&mut playing, "64 voices (8n x 8s)", 8, 8);
        run_case(&mut playing, "96 voices (8n x 12s)", 12, 8);
        run_case(&mut playing, "128 voices (8n x 16s)", 16, 8);
        run_case(&mut playing, "160 voices (10n x 16s)", 16, 10);

        // 3b. Overlapping chord release stress test:
        // Hold 8 notes × 16 stops (128 streaming attacks), sustain 0.4s, then release ALL 128 (requesting 128 streamed
        // release tails while the 128 attacks crossfade out!) AND 100ms later strike a new 8-note chord on 16 stops.
        playing.engine.silence();
        if let Some(s) = &playing.streamer {
            if playing.engine.take_wake() {
                s.wake();
            }
        }
        std::thread::sleep(Duration::from_millis(20));
        let mut drawn = classical_organ_core::Registration::default();
        for s in 0..16 {
            drawn.stops.set(s, true);
        }
        playing.engine.controls.drawn = drawn;
        let chord_a: u128 = (0..8).fold(0, |m, k| m | (1u128 << (BASE_KEY as usize + k)));
        let chord_b: u128 = (2..10).fold(0, |m, k| m | (1u128 << (BASE_KEY as usize + k)));

        let mut l = [0.0f32; BLOCK];
        let mut r = [0.0f32; BLOCK];
        let mut rel_times = Vec::new();
        let t_wall = Instant::now();
        let mut block_idx = 0u32;
        let mut step = |p: &mut Playing, blocks: usize, times: &mut Vec<f64>| {
            for _ in 0..blocks {
                let target = t_wall + block_budget * block_idx;
                block_idx += 1;
                let now = Instant::now();
                if target > now {
                    std::thread::sleep(target - now);
                }
                let t0 = Instant::now();
                p.engine.render(&mut l, &mut r);
                if let Some(s) = &p.streamer {
                    if p.engine.take_wake() {
                        s.wake();
                    }
                }
                times.push(t0.elapsed().as_secs_f64() * 1e6);
                for &x in l.iter().chain(&r) {
                    assert!(x.is_finite());
                }
            }
        };

        // Hold chord A (128 pipes) for 0.4s (150 blocks)
        playing.engine.held[0] = chord_a;
        step(&mut playing, 150, &mut rel_times);
        let act_hold_a = playing.engine.active();

        // Release chord A (all 128 pipes enter release simultaneously) -> run 40 blocks (~107 ms)
        playing.engine.held[0] = 0;
        step(&mut playing, 1, &mut rel_times);
        let act_on_release = playing.engine.active();
        step(&mut playing, 39, &mut rel_times);
        let act_after_100ms_rel = playing.engine.active();

        // Now strike chord B (128 pipes) while any tails are still ringing -> run 150 blocks (0.4 s)
        playing.engine.held[0] = chord_b;
        step(&mut playing, 1, &mut rel_times);
        let act_on_chord_b = playing.engine.active();
        step(&mut playing, 149, &mut rel_times);
        let act_end_chord_b = playing.engine.active();

        // Release chord B and drain to silence (0.7s = 263 blocks)
        playing.engine.held[0] = 0;
        step(&mut playing, 263, &mut rel_times);
        let act_final = playing.engine.active();

        rel_times.sort_by(|a, b| a.total_cmp(b));
        let rel_mean = rel_times.iter().sum::<f64>() / rel_times.len() as f64;
        let rel_p99 = rel_times[(rel_times.len() * 99) / 100];
        let rel_max = *rel_times.last().unwrap();
        eprintln!(
            "\n=== 3b. 128-Voice Release + Re-Strike Overlap ===\n\
             Hold A (0.4s): active={act_hold_a} | On release: active={act_on_release} | +107ms post-release: active={act_after_100ms_rel}\n\
             Strike B: active={act_on_chord_b} | End B (0.4s): active={act_end_chord_b} | After drain: active={act_final}\n\
             Audio CPU: mean={rel_mean:.1} µs, p99={rel_p99:.1} µs, max={rel_max:.1} µs"
        );

        // Also test 64-voice release + immediate re-strike (64 attacks + 64 streamed release tails = 128 rings!)
        playing.engine.silence();
        if let Some(s) = &playing.streamer {
            if playing.engine.take_wake() {
                s.wake();
            }
        }
        std::thread::sleep(Duration::from_millis(20));
        let mut drawn8 = classical_organ_core::Registration::default();
        for s in 0..8 {
            drawn8.stops.set(s, true);
        }
        playing.engine.controls.drawn = drawn8;
        let mut rel64_times = Vec::new();
        let t_wall2 = Instant::now();
        let mut b2 = 0u32;
        let mut step2 = |p: &mut Playing, blocks: usize, times: &mut Vec<f64>| {
            for _ in 0..blocks {
                let target = t_wall2 + block_budget * b2;
                b2 += 1;
                let now = Instant::now();
                if target > now {
                    std::thread::sleep(target - now);
                }
                let t0 = Instant::now();
                p.engine.render(&mut l, &mut r);
                if let Some(s) = &p.streamer {
                    if p.engine.take_wake() {
                        s.wake();
                    }
                }
                times.push(t0.elapsed().as_secs_f64() * 1e6);
            }
        };
        playing.engine.held[0] = chord_a;
        step2(&mut playing, 150, &mut rel64_times);
        let a64_hold = playing.engine.active();
        playing.engine.held[0] = 0;
        step2(&mut playing, 1, &mut rel64_times);
        let a64_rel = playing.engine.active();
        step2(&mut playing, 39, &mut rel64_times);
        let a64_100ms = playing.engine.active();
        playing.engine.held[0] = chord_b;
        step2(&mut playing, 1, &mut rel64_times);
        let a64_b = playing.engine.active();
        step2(&mut playing, 149, &mut rel64_times);
        let a64_b_end = playing.engine.active();
        rel64_times.sort_by(|a, b| a.total_cmp(b));
        let r64_mean = rel64_times.iter().sum::<f64>() / rel64_times.len() as f64;
        let r64_p99 = rel64_times[(rel64_times.len() * 99) / 100];
        eprintln!(
            "\n=== 3c. 64-Voice Release + Re-Strike Overlap (64 attacks + 64 streamed tails = 128 rings) ===\n\
             Hold A (0.4s): active={a64_hold} | On release: active={a64_rel} | +107ms post-release: active={a64_100ms}\n\
             Strike B (+tails overlapping): active={a64_b} | End B (0.4s): active={a64_b_end}\n\
             Audio CPU: mean={r64_mean:.1} µs, p99={r64_p99:.1} µs"
        );

        let _ = std::fs::remove_file(&pack_path);
    }
}
