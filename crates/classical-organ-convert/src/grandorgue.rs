// SPDX-License-Identifier: AGPL-3.0-or-later
//! GrandOrgue `.organ` (ODF) INI parser and converter.
//!
//! Reads an INI-style GrandOrgue Organ Definition File and its WAV recordings, producing an
//! Oscairn `model.json` and a verified `.osp` sample pack.
use std::collections::HashMap;
use std::path::Path;

use classical_organ_core::{CHESTS, COUPLERS, DIVISIONS, ENCLOSURES, STOPS, TREMULANTS};

use crate::model_out::*;
use crate::pack::PackBuilder;

const MAX_ODF_BYTES: usize = 8 << 20;
const MAX_SECTIONS: usize = 16_384;

/// Parsed INI sections (lowercase section name -> lowercase key -> raw value).
struct Ini {
    sections: HashMap<String, HashMap<String, String>>,
    order: Vec<String>,
}

impl Ini {
    fn parse(text: &str) -> Result<Self, String> {
        let mut sections: HashMap<String, HashMap<String, String>> = HashMap::new();
        let mut order: Vec<String> = Vec::new();
        let mut current: Option<String> = None;
        for raw_line in text.lines() {
            let line = raw_line.trim();
            if line.is_empty() || line.starts_with(';') || line.starts_with('#') {
                continue;
            }
            if line.starts_with('[') && line.ends_with(']') {
                let name = line[1..line.len() - 1].trim().to_ascii_lowercase();
                if name.is_empty() {
                    continue;
                }
                if !sections.contains_key(&name) {
                    if sections.len() >= MAX_SECTIONS {
                        return Err(format!("ODF exceeds {MAX_SECTIONS} sections"));
                    }
                    order.push(name.clone());
                    sections.insert(name.clone(), HashMap::new());
                }
                current = Some(name);
            } else if let Some((k, v)) = line.split_once('=') {
                if let Some(sec) = &current {
                    let key = k.trim().to_ascii_lowercase();
                    let val = v.trim().to_owned();
                    if let Some(map) = sections.get_mut(sec) {
                        map.insert(key, val);
                    }
                }
            }
        }
        Ok(Self { sections, order })
    }

    fn section(&self, name: &str) -> Option<&HashMap<String, String>> {
        self.sections.get(&name.to_ascii_lowercase())
    }

    fn get(&self, sec: &str, key: &str) -> Option<&str> {
        self.section(sec)?.get(&key.to_ascii_lowercase()).map(String::as_str)
    }

    fn get_usize(&self, sec: &str, key: &str) -> Option<usize> {
        self.get(sec, key)?.parse().ok()
    }

    fn get_i32(&self, sec: &str, key: &str) -> Option<i32> {
        self.get(sec, key)?.parse().ok()
    }

    fn get_f32(&self, sec: &str, key: &str) -> Option<f32> {
        self.get(sec, key)?.parse().ok()
    }

    fn get_bool(&self, sec: &str, key: &str) -> bool {
        self.get(sec, key).is_some_and(|v| v.eq_ignore_ascii_case("y") || v == "1" || v.eq_ignore_ascii_case("true"))
    }
}

/// Converts a GrandOrgue `.organ` file into a `ModelDoc`, `PackBuilder`, and `Report`.
pub fn convert(odf_path: &Path, opts: &Options) -> Result<(ModelDoc, PackBuilder, Report), String> {
    let meta = std::fs::metadata(odf_path).map_err(|e| format!("{}: {e}", odf_path.display()))?;
    if meta.len() > MAX_ODF_BYTES as u64 {
        return Err(format!("{}: ODF exceeds {} MiB", odf_path.display(), MAX_ODF_BYTES >> 20));
    }
    let bytes = std::fs::read(odf_path).map_err(|e| format!("{}: {e}", odf_path.display()))?;
    // GrandOrgue ODFs are UTF-8 or ISO-8859-1.
    let text = match String::from_utf8(bytes) {
        Ok(s) => s,
        Err(e) => e.into_bytes().into_iter().map(char::from).collect(),
    };
    let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
    let ini = Ini::parse(text)?;
    let root = odf_path.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));

    if ini.section("organ").is_none() {
        return Err("missing [Organ] section in GrandOrgue ODF".into());
    }

    let raw_name = opts
        .name
        .as_deref()
        .or_else(|| ini.get("organ", "churchname"))
        .or_else(|| odf_path.file_stem().and_then(|s| s.to_str()))
        .unwrap_or("Converted Organ");
    let organ_name = clean_text(raw_name, "Converted Organ");
    let organ_id = match &opts.id {
        Some(id) => clean_text(id, "org.oscairn.converted.organ"),
        None => format!("org.oscairn.converted.{}", slugify(&organ_name, "organ", 40)),
    };

    let credit = build_credit(&ini, &organ_name);
    let mut pack = PackBuilder::new(&credit);
    let mut report = Report { organ_id: organ_id.clone(), organ_name: organ_name.clone(), ..Default::default() };
    let mut doc = ModelDoc::new(organ_id, organ_name);

    // 1. Enclosures
    let num_enclosures = ini.get_usize("organ", "numberofenclosures").unwrap_or(0);
    let mut enclosure_ids: HashMap<usize, String> = HashMap::new();
    let mut used_enclosure_ids = Vec::new();
    for i in 1..=num_enclosures {
        let sec = format!("enclosure{i:03}");
        if ini.section(&sec).is_none() {
            continue;
        }
        if doc.enclosures.len() >= ENCLOSURES {
            report.warn(format!("enclosure {i:03} skipped: exceeds {ENCLOSURES} enclosures limit"));
            continue;
        }
        let name = clean_text(ini.get(&sec, "name").unwrap_or(&format!("Enclosure {i}")), &format!("Enclosure {i}"));
        let id = unique_id(&slugify(&name, &format!("enc-{i}"), 32), &mut used_enclosure_ids);
        // GrandOrgue AmpMinimumLevel is 0..100 (% linear amplitude). Convert to dB (-80..0).
        let min_pct = ini.get_f32(&sec, "ampminimumlevel").unwrap_or(15.0).clamp(0.01, 100.0);
        let level_db = (20.0 * (min_pct / 100.0).log10()).clamp(-80.0, 0.0);
        enclosure_ids.insert(i, id.clone());
        doc.enclosures.push(EnclosureDoc {
            id,
            name,
            closed: ClosedDoc { level: level_db, shelf_hz: 900.0, shelf: -12.0 },
        });
    }

    // 2. WindchestGroups -> chests
    let num_chests = ini.get_usize("organ", "numberofwindchestgroups").unwrap_or(0);
    let mut chest_ids: HashMap<usize, String> = HashMap::new();
    let mut used_chest_ids = Vec::new();
    for i in 1..=num_chests {
        let sec = format!("windchestgroup{i:03}");
        if ini.section(&sec).is_none() {
            continue;
        }
        if doc.chests.len() >= CHESTS {
            report.warn(format!("windchest {i:03} skipped: exceeds {CHESTS} chests limit"));
            continue;
        }
        let name = ini.get(&sec, "name").unwrap_or("");
        let id = unique_id(&slugify(name, &format!("chest-{i}"), 32), &mut used_chest_ids);
        let enc_idx = ini.get_usize(&sec, "enclosure001");
        let enclosure = enc_idx.and_then(|e| enclosure_ids.get(&e).cloned());
        if ini.get_usize(&sec, "numberofenclosures").unwrap_or(0) > 1 {
            report.warn(format!("windchest {i:03}: multiple enclosures approximated by Enclosure001"));
        }
        chest_ids.insert(i, id.clone());
        doc.chests.push(ChestDoc { id, capacity: 400.0, supply: 2000.0, enclosure });
    }
    if doc.chests.is_empty() {
        let id = "main".to_owned();
        chest_ids.insert(1, id.clone());
        doc.chests.push(ChestDoc { id, capacity: 400.0, supply: 2000.0, enclosure: None });
    }
    let default_chest = doc.chests[0].id.clone();

    // 3. Manuals -> divisions (GrandOrgue numbers Pedal as Manual000 if HasPedals=Y, then Manual001..N)
    let has_pedals = ini.get_bool("organ", "haspedals");
    let num_manuals = ini.get_usize("organ", "numberofmanuals").unwrap_or(1);
    let first_manual = if has_pedals { 0usize } else { 1usize };
    let mut manual_div_id: HashMap<usize, String> = HashMap::new();
    let mut used_div_ids = Vec::new();
    for m in first_manual..=num_manuals {
        let sec = format!("manual{m:03}");
        if ini.section(&sec).is_none() {
            continue;
        }
        if doc.divisions.len() >= DIVISIONS {
            report.warn(format!("Manual{m:03} skipped: exceeds {DIVISIONS} divisions limit"));
            continue;
        }
        let fallback_name = if m == 0 { "Pedal".to_owned() } else { format!("Manual {m}") };
        let name = clean_text(ini.get(&sec, "name").unwrap_or(&fallback_name), &fallback_name);
        let id = unique_id(&slugify(&name, &format!("manual-{m}"), 32), &mut used_div_ids);
        let channel = (doc.divisions.len() + 1) as u8;
        manual_div_id.insert(m, id.clone());
        doc.divisions.push(DivisionDoc { id, name, channel });
    }
    if doc.divisions.is_empty() {
        manual_div_id.insert(1, "manual-1".to_owned());
        doc.divisions.push(DivisionDoc { id: "manual-1".to_owned(), name: "Manual 1".to_owned(), channel: 1 });
    }

    // 4. Standalone [RankNNN] sections
    let num_ranks = ini.get_usize("organ", "numberofranks").unwrap_or(0);
    let mut rank_by_num: HashMap<usize, String> = HashMap::new();
    let mut used_rank_ids = Vec::new();
    let mut wav_cache = WavCache::new();
    // Map (manual_num, stop_num, pipe_num) -> SampledPipeDoc for REF:MMM:SSS:PPP resolution
    let mut pipe_registry: HashMap<(usize, usize, usize), SampledPipeDoc> = HashMap::new();

    for r in 1..=num_ranks {
        let sec = format!("rank{r:03}");
        if ini.section(&sec).is_none() {
            continue;
        }
        if let Some(rank_doc) = build_rank(
            &ini,
            &sec,
            &format!("rank-{r}"),
            root,
            &chest_ids,
            &default_chest,
            opts,
            &mut pack,
            &mut wav_cache,
            &pipe_registry,
            &mut used_rank_ids,
            &mut report,
        )? {
            rank_by_num.insert(r, rank_doc.id.clone());
            report.pipes += rank_doc.pipes.len();
            doc.ranks.push(rank_doc);
        }
    }

    // 5. Stops (two-pass so REF:MMM:SSS:PPP can borrow from any manual, e.g. Pedal from Great)
    for m in first_manual..=num_manuals {
        let msec = format!("manual{m:03}");
        if !manual_div_id.contains_key(&m) {
            continue;
        }
        let count = ini.get_usize(&msec, "numberofstops").unwrap_or(0);
        for s_idx in 1..=count {
            let Some(stop_num) = ini.get_usize(&msec, &format!("stop{s_idx:03}")) else { continue };
            let ssec = format!("stop{stop_num:03}");
            if ini.section(&ssec).is_none() || ini.get_usize(&ssec, "numberofranks").unwrap_or(0) > 0 {
                continue;
            }
            let n_pipes = ini.get_usize(&ssec, "numberoflogicalpipes").unwrap_or(0);
            let first_midi = ini.get_i32(&ssec, "firstmidinotenumber").unwrap_or(36).clamp(0, 127) as u8;
            for p in 1..=n_pipes {
                let key_u32 = u32::from(first_midi) + (p - 1) as u32;
                if key_u32 > 127 {
                    break;
                }
                let pkey = format!("pipe{p:03}");
                let Some(val) = ini.get(&ssec, &pkey).map(str::trim) else { continue };
                if val.is_empty()
                    || val.eq_ignore_ascii_case("dummy")
                    || val.starts_with("REF:")
                    || val.starts_with("ref:")
                {
                    continue;
                }
                let pipe_doc =
                    build_pipe(&ini, &ssec, &pkey, key_u32 as u8, val, root, opts, &mut pack, &mut wav_cache)?;
                pipe_registry.insert((m, stop_num, p), pipe_doc);
            }
        }
    }

    let mut used_control_ids = Vec::new();
    let mut stop_slot = 0usize;
    for m in first_manual..=num_manuals {
        let msec = format!("manual{m:03}");
        let Some(div_id) = manual_div_id.get(&m).cloned() else { continue };
        let count = ini.get_usize(&msec, "numberofstops").unwrap_or(0);
        for s_idx in 1..=count {
            let Some(stop_num) = ini.get_usize(&msec, &format!("stop{s_idx:03}")) else { continue };
            let ssec = format!("stop{stop_num:03}");
            if ini.section(&ssec).is_none() {
                continue;
            }
            if stop_slot >= STOPS {
                report.warn(format!("Stop{stop_num:03} skipped: exceeds {STOPS} stops limit"));
                continue;
            }
            let stop_name =
                clean_text(ini.get(&ssec, "name").unwrap_or(&format!("Stop {stop_num}")), &format!("Stop {stop_num}"));
            let stop_id = unique_id(&slugify(&stop_name, &format!("stop-{stop_num}"), 48), &mut used_control_ids);

            let mut stop_ranks = Vec::new();
            let n_ranks = ini.get_usize(&ssec, "numberofranks").unwrap_or(0);
            if n_ranks > 0 {
                for r_idx in 1..=n_ranks {
                    if let Some(rank_num) = ini.get_usize(&ssec, &format!("rank{r_idx:03}")) {
                        if let Some(rank_id) = rank_by_num.get(&rank_num) {
                            let shift = ini
                                .get_i32(&ssec, &format!("rank{r_idx:03}firstaccessiblepipekeynumber"))
                                .map(|_| 0i8)
                                .unwrap_or(0);
                            stop_ranks.push(StopRankDoc { rank: rank_id.clone(), shift });
                        }
                    }
                }
            } else if ini.get_usize(&ssec, "numberoflogicalpipes").unwrap_or(0) > 0 {
                // Inline pipes directly inside [StopNNN]
                if let Some(rank_doc) = build_rank(
                    &ini,
                    &ssec,
                    &format!("stop-{stop_num}-rank"),
                    root,
                    &chest_ids,
                    &default_chest,
                    opts,
                    &mut pack,
                    &mut wav_cache,
                    &pipe_registry,
                    &mut used_rank_ids,
                    &mut report,
                )? {
                    stop_ranks.push(StopRankDoc { rank: rank_doc.id.clone(), shift: 0 });
                    report.pipes += rank_doc.pipes.len();
                    doc.ranks.push(rank_doc);
                }
            }

            if stop_ranks.is_empty() {
                report.warn(format!("Stop{stop_num:03} ('{stop_name}') has no sounding pipes; skipped"));
                continue;
            }
            if ini.get_bool(&ssec, "defaulttoengaged") {
                doc.initial.push(stop_id.clone());
            }
            doc.stops.push(StopDoc {
                slot: stop_slot,
                id: stop_id,
                name: stop_name,
                division: div_id.clone(),
                ranks: stop_ranks,
            });
            stop_slot += 1;
        }
    }

    // 6. Couplers (referenced by manuals via Coupler001..CouplerNNN)
    let mut coupler_slot = 0usize;
    for m in first_manual..=num_manuals {
        let msec = format!("manual{m:03}");
        let Some(from_div) = manual_div_id.get(&m).cloned() else { continue };
        let count = ini.get_usize(&msec, "numberofcouplers").unwrap_or(0);
        for c_idx in 1..=count {
            let Some(c_num) = ini.get_usize(&msec, &format!("coupler{c_idx:03}")) else { continue };
            let csec = format!("coupler{c_num:03}");
            if ini.section(&csec).is_none() {
                continue;
            }
            if coupler_slot >= COUPLERS {
                report.warn(format!("Coupler{c_num:03} skipped: exceeds {COUPLERS} couplers limit"));
                continue;
            }
            let name =
                clean_text(ini.get(&csec, "name").unwrap_or(&format!("Coupler {c_num}")), &format!("Coupler {c_num}"));
            let id = unique_id(&slugify(&name, &format!("coupler-{c_num}"), 48), &mut used_control_ids);
            let unison_off = ini.get_bool(&csec, "unisonoff");
            let shift = ini.get_i32(&csec, "destinationkeyshift").unwrap_or(0).clamp(-24, 24) as i8;
            let to = if unison_off {
                None
            } else {
                let dest = ini.get_usize(&csec, "destinationmanual");
                match dest.and_then(|d| manual_div_id.get(&d).cloned()) {
                    Some(d) => Some(d),
                    None => {
                        report.warn(format!("Coupler{c_num:03} ('{name}') targets unmapped manual; skipped"));
                        continue;
                    }
                }
            };
            if ini.get_bool(&csec, "defaulttoengaged") {
                doc.initial.push(id.clone());
            }
            doc.couplers.push(CouplerDoc {
                slot: coupler_slot,
                id,
                name,
                from: from_div.clone(),
                to,
                shift,
                unison_off,
            });
            coupler_slot += 1;
        }
    }

    // 7. Tremulants
    let num_trems = ini.get_usize("organ", "numberoftremulants").unwrap_or(0);
    let mut trem_slot = 0usize;
    for t in 1..=num_trems {
        let tsec = format!("tremulant{t:03}");
        if ini.section(&tsec).is_none() {
            continue;
        }
        if trem_slot >= TREMULANTS {
            report.warn(format!("Tremulant{t:03} skipped: exceeds {TREMULANTS} tremulants limit"));
            continue;
        }
        let name = clean_text(ini.get(&tsec, "name").unwrap_or(&format!("Tremulant {t}")), &format!("Tremulant {t}"));
        let id = unique_id(&slugify(&name, &format!("trem-{t}"), 48), &mut used_control_ids);
        // Find chests that reference this tremulant (WindchestGroupNNN: Tremulant001=t)
        let mut chests = Vec::new();
        for c in 1..=num_chests {
            let csec = format!("windchestgroup{c:03}");
            let nt = ini.get_usize(&csec, "numberoftremulants").unwrap_or(0);
            for k in 1..=nt {
                if ini.get_usize(&csec, &format!("tremulant{k:03}")) == Some(t) {
                    if let Some(cid) = chest_ids.get(&c) {
                        chests.push(cid.clone());
                    }
                }
            }
        }
        if chests.is_empty() {
            chests.push(default_chest.clone());
        }
        let period_ms = ini.get_f32(&tsec, "period").unwrap_or(180.0).clamp(50.0, 10_000.0);
        let rate = (1000.0 / period_ms).clamp(0.1, 20.0);
        let depth_pct = ini.get_f32(&tsec, "ampmoddepth").unwrap_or(10.0).clamp(0.0, 50.0);
        let depth = (depth_pct / 100.0).clamp(0.0, 0.5);
        if ini.get_bool(&tsec, "defaulttoengaged") {
            doc.initial.push(id.clone());
        }
        doc.tremulants.push(TremulantDoc { slot: trem_slot, id, name, chests, rate, depth });
        trem_slot += 1;
    }

    // 8. Non-silent reporting of unconverted ODF sections
    report_unconverted_sections(&ini, &mut report);

    if doc.ranks.is_empty() || doc.stops.is_empty() {
        return Err("GrandOrgue ODF produced no playable ranks or stops".into());
    }

    report.divisions = doc.divisions.len();
    report.chests = doc.chests.len();
    report.enclosures = doc.enclosures.len();
    report.ranks = doc.ranks.len();
    report.stops = doc.stops.len();
    report.couplers = doc.couplers.len();
    report.tremulants = doc.tremulants.len();
    report.unique_samples = pack.unique_samples();
    report.pcm_bytes = pack.pcm_bytes();
    if report.exceeds_memory_budget() {
        report.warn(format!(
            "uncompressed samples ({:.1} MiB) exceed current {} MiB in-memory limit; try --mono or --max-releases",
            report.pcm_bytes as f64 / (1024.0 * 1024.0),
            ENGINE_SAMPLE_BUDGET >> 20
        ));
    }

    Ok((doc, pack, report))
}

#[allow(clippy::too_many_arguments)]
fn build_rank(
    ini: &Ini,
    sec: &str,
    fallback_id: &str,
    root: &Path,
    chest_ids: &HashMap<usize, String>,
    default_chest: &str,
    opts: &Options,
    pack: &mut PackBuilder,
    wav_cache: &mut WavCache,
    pipe_registry: &HashMap<(usize, usize, usize), SampledPipeDoc>,
    used_rank_ids: &mut Vec<String>,
    report: &mut Report,
) -> Result<Option<RankDoc>, String> {
    let n_pipes = ini.get_usize(sec, "numberoflogicalpipes").unwrap_or(0);
    if n_pipes == 0 {
        return Ok(None);
    }
    let first_midi = ini.get_i32(sec, "firstmidinotenumber").unwrap_or(36).clamp(0, 127) as u8;
    let harmonic = ini.get_f32(sec, "harmonicnumber").unwrap_or(8.0);
    let footage = if harmonic > 0.0 { (64.0 / harmonic).clamp(0.25, 64.0) } else { 8.0 };
    let chest = ini
        .get_usize(sec, "windchestgroup")
        .and_then(|c| chest_ids.get(&c))
        .cloned()
        .unwrap_or_else(|| default_chest.to_owned());
    let level = ini.get_f32(sec, "gain").unwrap_or(0.0).clamp(-60.0, 24.0);
    let rank_name = ini.get(sec, "name").unwrap_or(fallback_id);
    let id = unique_id(&slugify(rank_name, fallback_id, 48), used_rank_ids);

    let mut pipes: Vec<SampledPipeDoc> = Vec::new();
    for p in 1..=n_pipes {
        let key_u32 = u32::from(first_midi) + (p - 1) as u32;
        if key_u32 > 127 {
            break;
        }
        let key = key_u32 as u8;
        let pkey = format!("pipe{p:03}");
        let Some(val) = ini.get(sec, &pkey) else { continue };
        let val = val.trim();
        if val.is_empty() || val.eq_ignore_ascii_case("dummy") {
            continue;
        }

        // Borrowed pipe: REF:MMM:SSS:PPP
        if let Some(rest) = val.strip_prefix("REF:").or_else(|| val.strip_prefix("ref:")) {
            let parts: Vec<&str> = rest.split(':').collect();
            if parts.len() == 3 {
                if let (Ok(rm), Ok(rs), Ok(rp)) =
                    (parts[0].parse::<usize>(), parts[1].parse::<usize>(), parts[2].parse::<usize>())
                {
                    if let Some(mut borrowed) = pipe_registry.get(&(rm, rs, rp)).cloned() {
                        borrowed.key = key;
                        pipes.push(borrowed);
                        continue;
                    }
                }
            }
            report.warn(format!("[{sec}] {pkey}: unresolved borrowed reference '{val}'"));
            continue;
        }

        pipes.push(build_pipe(ini, sec, &pkey, key, val, root, opts, pack, wav_cache)?);
    }

    if pipes.is_empty() {
        return Ok(None);
    }
    pipes.sort_by_key(|p| p.key);
    pipes.dedup_by_key(|p| p.key);
    let low = pipes.first().map_or(36, |p| p.key);
    let high = pipes.last().map_or(96, |p| p.key);
    Ok(Some(RankDoc { id, source: "sampled", footage, low, high, chest, level, spread: 0.35, pipes }))
}

#[allow(clippy::too_many_arguments)]
fn build_pipe(
    ini: &Ini,
    sec: &str,
    pkey: &str,
    key: u8,
    val: &str,
    root: &Path,
    opts: &Options,
    pack: &mut PackBuilder,
    wav_cache: &mut WavCache,
) -> Result<SampledPipeDoc, String> {
    let cached = load_wav_cached(root, val, opts.mono, pack, wav_cache)?;
    let (sample_id, wav_loops, wav_cues) = (cached.sample_id, cached.loops, cached.cues);
    // Explicit ODF loop overrides take precedence over WAV smpl loops.
    let mut loops = Vec::new();
    let loop_count = ini.get_usize(sec, &format!("{pkey}loopcount")).unwrap_or(0);
    if loop_count > 0 {
        for l in 1..=loop_count.min(classical_organ_core::document::MAX_LOOPS) {
            if let (Some(s), Some(e)) = (
                ini.get_usize(sec, &format!("{pkey}loop{l:03}start")),
                ini.get_usize(sec, &format!("{pkey}loop{l:03}end")),
            ) {
                if s <= e {
                    loops.push((s as u32, (e + 1) as u32));
                }
            }
        }
    } else {
        loops = wav_loops;
    }

    let attacks = vec![AttackDoc { sample: sample_id.clone(), loops, max_silence_ms: None }];

    // Releases: explicit PipeNNNRelease001.. or embedded cue marker in attack WAV.
    let mut raw_releases: Vec<(Option<f32>, ReleaseDoc)> = Vec::new();
    let rel_count = ini.get_usize(sec, &format!("{pkey}releasecount")).unwrap_or(0);
    for r_idx in 1..=rel_count {
        let rkey = format!("{pkey}release{r_idx:03}");
        let Some(rpath) = ini.get(sec, &rkey) else { continue };
        let rel_id = load_wav_cached(root, rpath, opts.mono, pack, wav_cache)?.sample_id;
        let max_hold = ini.get_f32(sec, &format!("{rkey}maxkeypresstime")).filter(|&ms| ms > 0.0);
        raw_releases.push((max_hold, ReleaseDoc { sample: rel_id, start: 0, max_hold_ms: None }));
    }
    let load_release = ini.get(sec, &format!("{pkey}loadrelease")).is_none_or(|v| !v.eq_ignore_ascii_case("n"));
    if raw_releases.is_empty() && load_release {
        if let Some(&cue_frame) = wav_cues.last() {
            raw_releases.push((None, ReleaseDoc { sample: sample_id, start: cue_frame, max_hold_ms: None }));
        }
    }
    let releases = finalize_releases(raw_releases, opts.max_releases);

    let tune = ini.get_f32(sec, &format!("{pkey}pitchtuning")).unwrap_or(0.0).clamp(-2400.0, 2400.0);
    let pipe_level = ini.get_f32(sec, &format!("{pkey}gain")).unwrap_or(0.0).clamp(-60.0, 24.0);
    Ok(SampledPipeDoc { key, tune, level: pipe_level, attacks, releases })
}

fn build_credit(ini: &Ini, fallback: &str) -> String {
    let mut parts = Vec::new();
    if let Some(c) = ini.get("organ", "churchname") {
        parts.push(c.to_owned());
    }
    if let Some(b) = ini.get("organ", "organbuilder") {
        parts.push(format!("Builder: {b}"));
    }
    if let Some(r) = ini.get("organ", "recordingdetails") {
        parts.push(r.to_owned());
    }
    if parts.is_empty() {
        fallback.to_owned()
    } else {
        parts.join(" | ")
    }
}

fn report_unconverted_sections(ini: &Ini, report: &mut Report) {
    let mut generals = 0usize;
    let mut divisionals = 0usize;
    let mut panels = 0usize;
    let mut switches = 0usize;
    for sec in &ini.order {
        if sec.starts_with("general") && sec != "generals" {
            generals += 1;
        } else if sec.starts_with("divisional") {
            divisionals += 1;
        } else if sec.starts_with("panel") {
            panels += 1;
        } else if sec.starts_with("switch") {
            switches += 1;
        }
    }
    if generals > 0 {
        report.warn(format!("{generals} GrandOrgue general piston(s) not converted"));
    }
    if divisionals > 0 {
        report.warn(format!("{divisionals} GrandOrgue divisional piston(s) not converted"));
    }
    if panels > 0 {
        report.warn(format!("{panels} GrandOrgue console panel(s) not converted"));
    }
    if switches > 0 {
        report.warn(format!("{switches} GrandOrgue logic switch(es) not converted"));
    }
}
