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
use oscairn_sample_io::loader::HEAD_FRAMES;
use oscairn_sample_io::pack::{Decoder, Record};
use oscairn_sample_io::streamer::Frames;
use oscairn_sample_io::Streamer;
use oscairn_sample_playback::view::{Loop, GUARD_POST, GUARD_PRE, OVERREAD};
use oscairn_sample_playback::SampleView;

use crate::host::{self, Host};

/// An item's folder suffix and its document (Types/org.oscairn.classical-organ/model.json).
const SUFFIX: &str = "oorgan-model";
const DOCUMENT: &str = "model.json";
/// Banks whose total decoded PCM fits within this stay 100% RAM-resident with zero streaming overhead.
pub const SMALL_BANK_BYTES: u64 = 64 << 20;
/// Preload window (~250 ms) kept in RAM for streamed pipe attacks and release tails.
const PRELOAD_SECONDS: f64 = 0.25;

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

/// Loaded samples for a model: either 100% RAM-resident whole samples (small/modeled banks) or per-region views
/// preloading ~250 ms heads and streaming pipe loops & release tails via `oscairn-sample-io`.
#[derive(Clone)]
pub enum ModelSamples {
    Resident(Vec<SampleView>),
    Streamed { views: Vec<SampleView>, records: Vec<Record> },
}

impl ModelSamples {
    fn views(&self) -> &[SampleView] {
        match self {
            Self::Resident(views) | Self::Streamed { views, .. } => views,
        }
    }

    pub fn streams(&self) -> bool {
        matches!(self, Self::Streamed { views, .. } if views.iter().any(SampleView::streams))
    }

    fn bytes(&self) -> u64 {
        let mut seen = BTreeSet::new();
        let pcm: u64 = self
            .views()
            .iter()
            .flat_map(SampleView::buffers)
            .filter(|b| seen.insert(Arc::as_ptr(b) as usize))
            .map(|b| b.len() as u64 * 2)
            .sum();
        let meta: u64 = match self {
            Self::Resident(_) => 0,
            Self::Streamed { records, .. } => records.iter().map(|r| (u64::from(r.info().blocks) + 1) * 4).sum(),
        };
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
            samples: ModelSamples::Resident(Vec::new()),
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
    /// Reads and checks an item and loads its samples (RAM-resident up to [`SMALL_BANK_BYTES`], streamed above).
    pub fn load(listed: &Listed, host: &Host) -> Result<Self, String> {
        Self::load_with_threshold(listed, host, SMALL_BANK_BYTES)
    }
    /// Reads and checks an item, staying 100% RAM-resident when total decoded PCM is at most `small_bank_bytes`.
    pub fn load_with_threshold(listed: &Listed, host: &Host, small_bank_bytes: u64) -> Result<Self, String> {
        let organ = read(&listed.path)?;
        if organ.id != listed.item.id {
            return Err(format!("{}: its id is {}, not {}", listed.path.display(), organ.id, listed.item.id));
        }
        let samples = load_samples(&organ, |id| host.sample(id), small_bank_bytes)?;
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
        match &self.samples {
            ModelSamples::Resident(views) => {
                Ok(Playing { engine: Engine::new(self.organ.clone(), views.clone(), rate)?, streamer: None })
            }
            ModelSamples::Streamed { views, .. } => {
                if views.iter().any(SampleView::streams) {
                    let (streamer, streams) =
                        Streamer::new().map_err(|e| format!("cannot start sample streamer: {e}"))?;
                    let engine = Engine::with_streams(self.organ.clone(), views.clone(), Some(streams), rate)?;
                    Ok(Playing { engine, streamer: Some(streamer) })
                } else {
                    let engine = Engine::with_streams(self.organ.clone(), views.clone(), None, rate)?;
                    Ok(Playing { engine, streamer: None })
                }
            }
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
        Engine::CONTEXT_BYTES as u64 + if self.samples.streams() { Engine::STREAM_CONTEXT_BYTES as u64 } else { 0 }
    }
}

/// Loads the organ's samples via `resolve`: 100% RAM-resident when total decoded PCM fits within `small_bank_bytes`,
/// otherwise preloading ~250 ms attack/release heads and streaming pipe loops & release tails via `oscairn-sample-io`.
pub(crate) fn load_samples(
    organ: &Organ,
    resolve: impl Fn(&str) -> Result<oscairn_sample_io::Found, String>,
    small_bank_bytes: u64,
) -> Result<ModelSamples, String> {
    let ids = organ.samples();
    if ids.is_empty() {
        return Ok(ModelSamples::Resident(Vec::new()));
    }
    let mut records = Vec::with_capacity(ids.len());
    let mut total_pcm_bytes: u64 = 0;
    for &id in &ids {
        let record = resolve(id).and_then(|f| f.check()).map_err(|e| format!("sample {id}: {e}"))?;
        let info = record.info();
        total_pcm_bytes = total_pcm_bytes.saturating_add(u64::from(info.frames) * u64::from(info.channels) * 2);
        records.push(record);
    }

    let mut decoder = Decoder::new();
    if total_pcm_bytes <= small_bank_bytes {
        let mut views = Vec::with_capacity(records.len());
        for (&id, record) in ids.iter().zip(&records) {
            let info = record.info();
            let mut pcm = vec![0; info.frames as usize * info.channels as usize];
            record.read(0, &mut pcm, &mut decoder).map_err(|e| format!("sample {id}: {e}"))?;
            let view = SampleView::whole(&pcm, info.channels as u8, info.rate as f32)
                .map_err(|e| format!("sample {id}: {e}"))?;
            views.push(view);
        }
        return Ok(ModelSamples::Resident(views));
    }

    let regions = organ.sample_regions();
    let mut views = Vec::with_capacity(regions.len());
    // Deduplicate decoded head buffers so multi-loop attacks share one head allocation in RAM.
    let mut cache: BTreeMap<(usize, u32, u32, u32), Arc<Vec<i16>>> = BTreeMap::new();
    let mut decode_span = |sample: usize, from: u32, count: u32, post: u32| -> Result<Arc<Vec<i16>>, String> {
        let key = (sample, from, count, post);
        if let Some(buf) = cache.get(&key) {
            return Ok(buf.clone());
        }
        let record = &records[sample];
        let c = record.info().channels as usize;
        let total = (GUARD_PRE as usize + count as usize + post as usize) * c;
        let mut buf = vec![0i16; total];
        record
            .read(from, &mut buf[GUARD_PRE as usize * c..][..count as usize * c], &mut decoder)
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

        let view = if frames <= preload {
            // Short sample or release tail (<= ~250 ms): keep 100% in RAM with zero streaming overhead.
            let buf = decode_span(reg.sample, reg.start, frames, GUARD_POST)?;
            let mut v = SampleView::new(buf, frames, frames, info.channels as u8, info.rate as f32)
                .map_err(|e| format!("sample {id}: {e}"))?;
            if let Some((start, end)) = reg.looped {
                v = v.with_loop(Loop { start, end }, None).map_err(|e| format!("sample {id}: {e}"))?;
            }
            v
        } else if let Some((start, end)) = reg.looped.filter(|&(_, le)| le <= preload) {
            // Loop lies completely inside the preloaded head: no disk streaming needed.
            let buf = decode_span(reg.sample, reg.start, preload, OVERREAD)?;
            SampleView::new(buf, frames, preload, info.channels as u8, info.rate as f32)
                .and_then(|v| v.with_loop(Loop { start, end }, None))
                .map_err(|e| format!("sample {id}: {e}"))?
        } else {
            // Preload ~250 ms head and stream pipe loop or release tail via `oscairn-sample-io`.
            let buf = decode_span(reg.sample, reg.start, preload, OVERREAD)?;
            let v = SampleView::new(buf, frames, preload, info.channels as u8, info.rate as f32)
                .map_err(|e| format!("sample {id}: {e}"))?;
            match reg.looped {
                Some((start, end)) => {
                    let l = Loop { start, end };
                    let stream = Frames {
                        record: record.clone(),
                        start: reg.start,
                        head: preload,
                        stop: end,
                        looped: Some(l),
                        tail: false,
                    };
                    v.with_loop(l, None).map_err(|e| format!("sample {id}: {e}"))?.with_stream(Arc::new(stream))
                }
                None => {
                    let stream = Frames {
                        record: record.clone(),
                        start: reg.start,
                        head: preload,
                        stop: frames,
                        looped: None,
                        tail: true,
                    };
                    v.with_stream(Arc::new(stream))
                }
            }
        };
        views.push(view);
    }

    Ok(ModelSamples::Streamed { views, records })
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
    fn small_bank_stays_ram_resident_and_streamed_bank_is_bit_exact() {
        let attack = stereo_tone(48_000, 480.0, 600.0, 14000.0);
        let release = stereo_tone(24_000, 240.0, 320.0, 10000.0);
        let short = stereo_tone(4_000, 960.0, 960.0, 8000.0);
        let (pack, ids) = write_pack("bitexact", &[(&attack, 2, 48000), (&release, 2, 48000), (&short, 2, 48000)]);

        let doc = format!(
            r#"{{"format":"{FORMAT}","version":1,"info":{{"id":"test.stream-eq","name":"Stream Eq"}},
            "chests":[{{"id":"c","capacity":100000,"supply":1000000}}],
            "divisions":[{{"id":"d","name":"Great","channel":1}}],
            "ranks":[{{"id":"r","source":"sampled","footage":8,"low":60,"high":61,"chest":"c","pipes":[
              {{"key":60,"attacks":[{{"sample":"{}","loops":[[12000,24000]]}}],"releases":[{{"sample":"{}"}}]}},
              {{"key":61,"attacks":[{{"sample":"{}"}}]}}
            ]}}],
            "stops":[{{"slot":0,"id":"s","name":"Principal 8'","division":"d","ranks":[{{"rank":"r"}}]}}],"initial":["s"]}}"#,
            ids[0], ids[1], ids[2]
        );
        let organ = Arc::new(Organ::read(&doc).unwrap());

        // Under 64 MiB: 100% RAM-resident, no streamer created.
        let ram_samples = load_samples(&organ, resolve_from(&pack), SMALL_BANK_BYTES).unwrap();
        assert!(!ram_samples.streams());
        let ram_model = Model {
            organ: organ.clone(),
            samples: ram_samples,
            item: None,
            missing: false,
            pistons: Pistons::new(),
            unplaced: None,
            holder: Arc::default(),
        };
        let mut ram = ram_model.engine(48000.0).unwrap();
        assert!(ram.streamer.is_none());

        // Threshold = 0: forces streaming for long samples while short sample (4000 frames <= 12000) stays RAM-resident.
        let streamed_samples = load_samples(&organ, resolve_from(&pack), 0).unwrap();
        assert!(streamed_samples.streams());
        let ModelSamples::Streamed { views, .. } = &streamed_samples else { panic!("expected Streamed") };
        // Short sample's view stays RAM-resident without streaming.
        assert!(views.iter().any(|v| v.frames() == 4_000 && !v.streams() && v.head() == 4_000));
        let streamed_model = Model {
            organ: organ.clone(),
            samples: streamed_samples,
            item: None,
            missing: false,
            pistons: Pistons::new(),
            unplaced: None,
            holder: Arc::default(),
        };
        assert!(streamed_model.bytes(48000.0).1 < ram_model.bytes(48000.0).1);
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

        // Play key 60 past the 250 ms preload head (12000 frames) across multiple loop wraps, then release tail.
        ram.engine.held[0] = 1 << 60;
        streamed.engine.held[0] = 1 << 60;
        let (rl, rr) = render(&mut ram, 48_000);
        let (sl, sr) = render(&mut streamed, 48_000);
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
    fn multi_loop_attack_deduplicates_preloaded_head_buffer() {
        let attack = stereo_tone(48_000, 480.0, 480.0, 14000.0);
        let (pack, ids) = write_pack("multiloop-dedup", &[(&attack, 2, 48000)]);
        let doc = format!(
            r#"{{"format":"{FORMAT}","version":1,"info":{{"id":"test.dedup","name":"Dedup"}},
            "chests":[{{"id":"c","capacity":100000,"supply":1000000}}],
            "divisions":[{{"id":"d","name":"Great","channel":1}}],
            "ranks":[{{"id":"r","source":"sampled","footage":8,"low":60,"high":60,"chest":"c","pipes":[
              {{"key":60,"attacks":[{{"sample":"{}","loops":[[12000,24000],[16000,32000],[20000,40000]]}}]}}
            ]}}],
            "stops":[{{"slot":0,"id":"s","name":"Principal 8'","division":"d","ranks":[{{"rank":"r"}}]}}],"initial":["s"]}}"#,
            ids[0]
        );
        let organ = Organ::read(&doc).unwrap();
        let samples = load_samples(&organ, resolve_from(&pack), 0).unwrap();
        let ModelSamples::Streamed { views, .. } = &samples else { panic!("expected Streamed") };
        assert_eq!(views.len(), 3);
        let ptrs: BTreeSet<usize> =
            views.iter().flat_map(SampleView::buffers).map(|b| Arc::as_ptr(b) as usize).collect();
        assert_eq!(ptrs.len(), 1, "all 3 loop views must share one preloaded head buffer");
    }
}
