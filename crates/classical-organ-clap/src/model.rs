// SPDX-License-Identifier: AGPL-3.0-or-later
//! The model an instance plays: which one a choice or a saved state names, its document read and its samples loaded.
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use classical_organ_core::document::{BUILT_IN_ID, FORMAT, MAX_BYTES, VERSION};
use classical_organ_core::pipe::{Pipe, PAST, WAVE};
use classical_organ_core::{Engine, Organ, Prepared};
use oscairn_plugin::sys::oscairn_item;
use oscairn_sample_io::pack::Decoder;
use oscairn_sample_playback::SampleView;

use crate::host::{self, Host};

/// An item's folder suffix and its document (Types/org.oscairn.classical-organ/model.json).
const SUFFIX: &str = "oorgan-model";
const DOCUMENT: &str = "model.json";
/// The samples one model may hold in memory.
// shortcut: samples are loaded whole. Stream them (the sampler's streamer) once converted sample sets need more.
const MAX_SAMPLE_BYTES: u64 = 128 << 20;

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

/// The model an instance has: its organ, its samples and what its state names it by.
#[derive(Clone)]
pub struct Model {
    pub organ: Arc<Organ>,
    pub samples: Vec<SampleView>,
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
            samples: Vec::new(),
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
    /// Reads and checks an item and loads its samples.
    pub fn load(listed: &Listed, host: &Host) -> Result<Self, String> {
        let organ = read(&listed.path)?;
        if organ.id != listed.item.id {
            return Err(format!("{}: its id is {}, not {}", listed.path.display(), organ.id, listed.item.id));
        }
        let samples = samples(&organ, host)?;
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
    pub fn engine(&self, rate: f32) -> Result<Engine, String> {
        Engine::new(self.organ.clone(), self.samples.clone(), rate)
    }
    /// Bytes of its modeled pipes at `rate` and of its samples. Instances that play the same organ share its pipes, and
    /// one of them reports them.
    pub fn bytes(&self, rate: f32) -> (u64, u64) {
        let samples = self.samples.iter().flat_map(SampleView::buffers).map(|b| b.len() as u64 * 2).sum();
        let pipes = Prepared::existing(&self.organ, rate).map(|shared| shared.charge(&self.holder));
        // not made yet, at most: a pipe's waves are as short as its harmonics allow
        let most = || self.organ.modeled_pipes() * (2 * (WAVE + PAST) * 2 + size_of::<Pipe>());
        (pipes.unwrap_or_else(most) as u64, samples)
    }
}

/// The audio of the organ's samples, in its order.
fn samples(organ: &Organ, host: &Host) -> Result<Vec<SampleView>, String> {
    let mut decoder = Decoder::new();
    let mut bytes = 0;
    let load = |id: &&str| {
        let record = host.sample(id)?.check()?;
        let info = record.info();
        bytes += u64::from(info.frames) * u64::from(info.channels) * 2;
        if bytes > MAX_SAMPLE_BYTES {
            return Err(format!("the model's samples need more than {} MiB", MAX_SAMPLE_BYTES >> 20));
        }
        let mut pcm = vec![0; info.frames as usize * info.channels as usize];
        record.read(0, &mut pcm, &mut decoder).map_err(|e| e.to_string())?;
        SampleView::whole(&pcm, info.channels as u8, info.rate as f32).map_err(|e| e.to_string())
    };
    let mut load = load;
    organ.samples().iter().map(|id| load(id).map_err(|e| format!("sample {id}: {e}"))).collect()
}
