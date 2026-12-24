// SPDX-License-Identifier: AGPL-3.0-or-later
//! Serializable `model.json` output types, safe path resolution, and conversion reporting.
use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};

use classical_organ_core::document::{FORMAT, VERSION};
use serde::Serialize;

use crate::pack::PackBuilder;
use crate::wav::Wav;

/// Cached sample metadata for a WAV file already loaded and packed.
#[derive(Clone, Debug)]
pub struct CachedWav {
    pub sample_id: String,
    pub loops: Vec<(u32, u32)>,
    pub cues: Vec<u32>,
}

pub type WavCache = HashMap<String, CachedWav>;

/// Resolves, decodes, packs, and caches a WAV file relative to `root`.
pub fn load_wav_cached(
    root: &Path,
    rel: &str,
    mono: bool,
    pack: &mut PackBuilder,
    cache: &mut WavCache,
) -> Result<CachedWav, String> {
    let key = rel.trim().replace('\\', "/").to_ascii_lowercase();
    if let Some(hit) = cache.get(&key) {
        return Ok(hit.clone());
    }
    let path = resolve_safe_path(root, rel)?;
    let wav = Wav::read_file(&path, mono)?;
    let sample_id = pack.add(&wav.pcm, wav.channels, wav.rate)?;
    let entry = CachedWav { sample_id, loops: wav.loops, cues: wav.cues };
    cache.insert(key, entry.clone());
    Ok(entry)
}

/// Memory budget of the current in-memory sampled engine (128 MiB).
pub const ENGINE_SAMPLE_BUDGET: u64 = 128 << 20;

/// Options controlling conversion.
#[derive(Clone, Debug)]
pub struct Options {
    /// Override the generated `info.id`.
    pub id: Option<String>,
    /// Override the generated `info.name`.
    pub name: Option<String>,
    /// Fold stereo WAVs to mono to halve sample memory.
    pub mono: bool,
    /// Cap release tails per pipe (`0..=4`, default 4).
    pub max_releases: usize,
}

impl Default for Options {
    fn default() -> Self {
        Self { id: None, name: None, mono: false, max_releases: 4 }
    }
}

/// Summary of a conversion, including every approximated or omitted feature.
#[derive(Clone, Debug, Default)]
pub struct Report {
    pub organ_id: String,
    pub organ_name: String,
    pub divisions: usize,
    pub chests: usize,
    pub enclosures: usize,
    pub ranks: usize,
    pub pipes: usize,
    pub stops: usize,
    pub couplers: usize,
    pub tremulants: usize,
    pub unique_samples: usize,
    pub pcm_bytes: u64,
    pub warnings: Vec<String>,
}

impl Report {
    pub fn warn(&mut self, msg: impl Into<String>) {
        self.warnings.push(msg.into());
    }

    pub fn exceeds_memory_budget(&self) -> bool {
        self.pcm_bytes > ENGINE_SAMPLE_BUDGET
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct ModelDoc {
    pub format: String,
    pub version: u32,
    pub info: InfoDoc,
    pub chests: Vec<ChestDoc>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub enclosures: Vec<EnclosureDoc>,
    pub divisions: Vec<DivisionDoc>,
    pub ranks: Vec<RankDoc>,
    pub stops: Vec<StopDoc>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub couplers: Vec<CouplerDoc>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub tremulants: Vec<TremulantDoc>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub initial: Vec<String>,
}

impl ModelDoc {
    pub fn new(id: String, name: String) -> Self {
        Self {
            format: FORMAT.to_owned(),
            version: VERSION,
            info: InfoDoc { id, name },
            chests: Vec::new(),
            enclosures: Vec::new(),
            divisions: Vec::new(),
            ranks: Vec::new(),
            stops: Vec::new(),
            couplers: Vec::new(),
            tremulants: Vec::new(),
            initial: Vec::new(),
        }
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct InfoDoc {
    pub id: String,
    pub name: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct ChestDoc {
    pub id: String,
    pub capacity: f32,
    pub supply: f32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub enclosure: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct ClosedDoc {
    pub level: f32,
    pub shelf_hz: f32,
    pub shelf: f32,
}

#[derive(Clone, Debug, Serialize)]
pub struct EnclosureDoc {
    pub id: String,
    pub name: String,
    pub closed: ClosedDoc,
}

#[derive(Clone, Debug, Serialize)]
pub struct DivisionDoc {
    pub id: String,
    pub name: String,
    pub channel: u8,
}

#[derive(Clone, Debug, Serialize)]
pub struct RankDoc {
    pub id: String,
    pub source: &'static str,
    pub footage: f32,
    pub low: u8,
    pub high: u8,
    pub chest: String,
    #[serde(skip_serializing_if = "is_zero")]
    pub level: f32,
    #[serde(skip_serializing_if = "is_zero")]
    pub spread: f32,
    pub pipes: Vec<SampledPipeDoc>,
}

#[derive(Clone, Debug, Serialize)]
pub struct SampledPipeDoc {
    pub key: u8,
    #[serde(skip_serializing_if = "is_zero")]
    pub tune: f32,
    #[serde(skip_serializing_if = "is_zero")]
    pub level: f32,
    pub attacks: Vec<AttackDoc>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub releases: Vec<ReleaseDoc>,
}

#[derive(Clone, Debug, Serialize)]
pub struct AttackDoc {
    pub sample: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub loops: Vec<(u32, u32)>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_silence_ms: Option<f32>,
}

#[derive(Clone, Debug, Serialize)]
pub struct ReleaseDoc {
    pub sample: String,
    #[serde(skip_serializing_if = "is_zero_u32")]
    pub start: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_hold_ms: Option<f32>,
}

#[derive(Clone, Debug, Serialize)]
pub struct StopRankDoc {
    pub rank: String,
    #[serde(skip_serializing_if = "is_zero_i8")]
    pub shift: i8,
}

#[derive(Clone, Debug, Serialize)]
pub struct StopDoc {
    pub slot: usize,
    pub id: String,
    pub name: String,
    pub division: String,
    pub ranks: Vec<StopRankDoc>,
}

#[derive(Clone, Debug, Serialize)]
pub struct CouplerDoc {
    pub slot: usize,
    pub id: String,
    pub name: String,
    pub from: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub to: Option<String>,
    #[serde(skip_serializing_if = "is_zero_i8")]
    pub shift: i8,
    #[serde(skip_serializing_if = "is_false")]
    pub unison_off: bool,
}

#[derive(Clone, Debug, Serialize)]
pub struct TremulantDoc {
    pub slot: usize,
    pub id: String,
    pub name: String,
    pub chests: Vec<String>,
    pub rate: f32,
    pub depth: f32,
}

fn is_zero(v: &f32) -> bool {
    *v == 0.0
}
fn is_zero_u32(v: &u32) -> bool {
    *v == 0
}
fn is_zero_i8(v: &i8) -> bool {
    *v == 0
}
fn is_false(v: &bool) -> bool {
    !*v
}

/// Sanitizes a human-readable name to `1..=64` non-control UTF-8 bytes.
pub fn clean_text(raw: &str, fallback: &str) -> String {
    let cleaned: String = raw.trim().chars().filter(|c| !c.is_control()).collect();
    let s = if cleaned.is_empty() { fallback } else { &cleaned };
    let mut end = s.len().min(64);
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    s[..end].to_owned()
}

/// Turns arbitrary text into a lowercase ASCII slug (`a-z`, `0-9`, `-`), at most `max_len` bytes.
pub fn slugify(raw: &str, fallback: &str, max_len: usize) -> String {
    let mut out = String::new();
    let mut last_dash = false;
    for ch in raw.chars() {
        let c = ch.to_ascii_lowercase();
        if c.is_ascii_alphanumeric() {
            out.push(c);
            last_dash = false;
        } else if !out.is_empty() && !last_dash {
            out.push('-');
            last_dash = true;
        }
        if out.len() >= max_len {
            break;
        }
    }
    while out.ends_with('-') {
        out.pop();
    }
    if out.is_empty() {
        fallback.to_owned()
    } else {
        out
    }
}

/// Ensures an ID is unique within `used`, appending `-2`, `-3`, ... as needed within 64 bytes.
pub fn unique_id(base: &str, used: &mut Vec<String>) -> String {
    let base = clean_text(base, "item");
    if !used.iter().any(|x| x == &base) {
        used.push(base.clone());
        return base;
    }
    for n in 2..=9999usize {
        let suffix = format!("-{n}");
        let mut cut = base.len().min(64 - suffix.len());
        while !base.is_char_boundary(cut) {
            cut -= 1;
        }
        let candidate = format!("{}{suffix}", &base[..cut]);
        if !used.iter().any(|x| x == &candidate) {
            used.push(candidate.clone());
            return candidate;
        }
    }
    let fallback = format!("id-{}", used.len());
    used.push(fallback.clone());
    fallback
}

/// Resolves a relative sample path inside `root`, refusing traversal (`..`), absolute paths,
/// Windows drive prefixes, or NUL bytes. Falls back to case-insensitive segment lookup so
/// Windows-authored sets work on case-sensitive filesystems.
pub fn resolve_safe_path(root: &Path, raw: &str) -> Result<PathBuf, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("empty sample path".into());
    }
    if trimmed.contains('\0') {
        return Err("sample path contains NUL byte".into());
    }
    let norm = trimmed.replace('\\', "/");
    if norm.starts_with('/') || norm.starts_with("//") {
        return Err(format!("absolute sample path '{trimmed}' is refused"));
    }
    // Reject Windows drive prefix like "C:/..."
    if norm.as_bytes().get(1) == Some(&b':') {
        return Err(format!("drive-prefixed sample path '{trimmed}' is refused"));
    }
    let rel = Path::new(&norm);
    let mut parts = Vec::new();
    for comp in rel.components() {
        match comp {
            Component::CurDir => {}
            Component::Normal(seg) => parts.push(seg.to_string_lossy().into_owned()),
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(format!("sample path '{trimmed}' escapes organ folder"));
            }
        }
    }
    if parts.is_empty() {
        return Err(format!("empty sample path '{trimmed}'"));
    }
    // Try direct path first, then case-insensitive segment matching inside root.
    let mut cur = root.to_path_buf();
    for seg in &parts {
        let direct = cur.join(seg);
        if direct.exists() {
            cur = direct;
            continue;
        }
        let found = std::fs::read_dir(&cur).ok().and_then(|rd| {
            rd.filter_map(Result::ok)
                .find(|e| e.file_name().to_string_lossy().eq_ignore_ascii_case(seg))
                .map(|e| e.path())
        });
        match found {
            Some(p) => cur = p,
            None => return Err(format!("sample file not found: '{trimmed}'")),
        }
    }
    // Verify canonical path stays within canonical root (prevents symlink escape).
    let canon_root = std::fs::canonicalize(root).map_err(|e| format!("{}: {e}", root.display()))?;
    let canon_file = std::fs::canonicalize(&cur).map_err(|e| format!("{}: {e}", cur.display()))?;
    if !canon_file.starts_with(&canon_root) {
        return Err(format!("sample path '{trimmed}' resolves outside organ folder"));
    }
    Ok(canon_file)
}

/// Normalizes a list of `(Option<max_hold_ms>, ReleaseDoc)` to satisfy Oscairn's rising-limit rule:
/// strictly rising `Some(ms)` limits, and only the last entry has `None`, capped at `max_releases`.
pub fn finalize_releases(mut list: Vec<(Option<f32>, ReleaseDoc)>, max_releases: usize) -> Vec<ReleaseDoc> {
    let cap = max_releases.min(4);
    if cap == 0 || list.is_empty() {
        return Vec::new();
    }
    // Sort finite limits ascending, with None (default / longest hold) last.
    list.sort_by(|a, b| match (a.0, b.0) {
        (Some(x), Some(y)) => x.total_cmp(&y),
        (Some(_), None) => std::cmp::Ordering::Less,
        (None, Some(_)) => std::cmp::Ordering::Greater,
        (None, None) => std::cmp::Ordering::Equal,
    });
    // Keep at most `cap` entries, always keeping the last (longest-hold) release.
    if list.len() > cap {
        let last = list.pop().unwrap();
        list.truncate(cap - 1);
        list.push(last);
    }
    // Enforce strictly rising finite limits and None on the last element.
    let mut out: Vec<ReleaseDoc> = Vec::with_capacity(list.len());
    let mut prev = 0.0f32;
    let total = list.len();
    for (idx, (limit, mut rel)) in list.into_iter().enumerate() {
        if idx + 1 == total {
            rel.max_hold_ms = None;
            out.push(rel);
        } else if let Some(ms) = limit {
            let clamped = ms.clamp(1.0, 599_000.0);
            if clamped > prev {
                rel.max_hold_ms = Some(clamped);
                prev = clamped;
                out.push(rel);
            }
        }
    }
    out
}
