// SPDX-License-Identifier: AGPL-3.0-or-later
//! Hauptwerk `.Organ_Hauptwerk_xml` parser and converter.
//!
//! Reads unencrypted Hauptwerk XML organ definitions (both `<ObjectList>` tables and flat element
//! layouts) and their WAV recordings, producing an Oscairn `model.json` and `.osp` sample pack.
//! Encrypted sample sets are refused immediately.
use std::collections::HashMap;
use std::path::Path;

use classical_organ_core::{CHESTS, COUPLERS, DIVISIONS, ENCLOSURES, STOPS, TREMULANTS};

use crate::model_out::*;
use crate::pack::PackBuilder;
use crate::xml::{self, Element};

/// Converts a Hauptwerk `.Organ_Hauptwerk_xml` file into a `ModelDoc`, `PackBuilder`, and `Report`.
pub fn convert(xml_path: &Path, opts: &Options) -> Result<(ModelDoc, PackBuilder, Report), String> {
    let meta = std::fs::metadata(xml_path).map_err(|e| format!("{}: {e}", xml_path.display()))?;
    if meta.len() > xml::MAX_XML_BYTES as u64 {
        return Err(format!("{}: XML exceeds {} MiB", xml_path.display(), xml::MAX_XML_BYTES >> 20));
    }
    let text = std::fs::read_to_string(xml_path).map_err(|e| format!("{}: {e}", xml_path.display()))?;
    let root_el = xml::parse(&text).map_err(|e| format!("{}: {e}", xml_path.display()))?;
    let base_dir = xml_path.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));

    // Refuse encrypted Hauptwerk sets immediately (never decrypt or bypass protection).
    if let Some(reason) = detect_encryption(&root_el) {
        return Err(format!("{}: encrypted Hauptwerk sample sets are refused ({reason})", xml_path.display()));
    }

    // Collect objects by Hauptwerk ObjectType (supports both <ObjectList ObjectType="..."> and direct children).
    let mut tables: HashMap<String, Vec<&Element>> = HashMap::new();
    collect_objects(&root_el, &mut tables);

    let general = tables.get("_General").and_then(|v| v.first()).copied();
    let raw_name = opts
        .name
        .as_deref()
        .or_else(|| general.and_then(|g| field(g, "Name")))
        .or_else(|| xml_path.file_stem().and_then(|s| s.to_str()))
        .unwrap_or("Converted Organ");
    let organ_name = clean_text(raw_name, "Converted Organ");
    let organ_id = match &opts.id {
        Some(id) => clean_text(id, "org.oscairn.converted.organ"),
        None => format!("org.oscairn.converted.{}", slugify(&organ_name, "organ", 40)),
    };

    let credit =
        general.and_then(|g| field(g, "IdentificationName").or_else(|| field(g, "Name"))).unwrap_or(&organ_name);
    let mut pack = PackBuilder::new(credit);
    let mut report = Report { organ_id: organ_id.clone(), organ_name: organ_name.clone(), ..Default::default() };
    let mut doc = ModelDoc::new(organ_id, organ_name);

    // 1. Enclosures
    let mut enclosure_ids: HashMap<String, String> = HashMap::new();
    let mut used_enclosure_ids = Vec::new();
    for (idx, el) in objects(&tables, "_Enclosure").into_iter().enumerate() {
        let Some(hw_id) = field(el, "EnclosureID").or_else(|| field(el, "ID")) else { continue };
        if doc.enclosures.len() >= ENCLOSURES {
            report.warn(format!("Enclosure {hw_id} skipped: exceeds {ENCLOSURES} enclosures limit"));
            continue;
        }
        let name = clean_text(field(el, "Name").unwrap_or(&format!("Enclosure {}", idx + 1)), "Enclosure");
        let id = unique_id(&slugify(&name, &format!("enc-{hw_id}"), 32), &mut used_enclosure_ids);
        let level_db = field_f32(el, "MinimumAmplitudeLevelDecibels")
            .or_else(|| field_f32(el, "MinimumAmplitudeLevel").map(|p| 20.0 * (p.clamp(0.01, 100.0) / 100.0).log10()))
            .unwrap_or(-16.0)
            .clamp(-80.0, 0.0);
        enclosure_ids.insert(hw_id.to_owned(), id.clone());
        doc.enclosures.push(EnclosureDoc {
            id,
            name,
            closed: ClosedDoc { level: level_db, shelf_hz: 900.0, shelf: -12.0 },
        });
    }

    // 2. WindchestGroups -> chests
    let mut chest_ids: HashMap<String, String> = HashMap::new();
    let mut used_chest_ids = Vec::new();
    for (idx, el) in objects(&tables, "_WindchestGroup").into_iter().enumerate() {
        let Some(hw_id) = field(el, "WindchestGroupID").or_else(|| field(el, "ID")) else { continue };
        if doc.chests.len() >= CHESTS {
            report.warn(format!("WindchestGroup {hw_id} skipped: exceeds {CHESTS} chests limit"));
            continue;
        }
        let name = field(el, "Name").unwrap_or("");
        let id = unique_id(&slugify(name, &format!("chest-{}", idx + 1), 32), &mut used_chest_ids);
        let enclosure = field(el, "EnclosureID").and_then(|e| enclosure_ids.get(e).cloned());
        chest_ids.insert(hw_id.to_owned(), id.clone());
        doc.chests.push(ChestDoc { id, capacity: 400.0, supply: 2000.0, enclosure });
    }
    if doc.chests.is_empty() {
        chest_ids.insert("1".to_owned(), "main".to_owned());
        doc.chests.push(ChestDoc { id: "main".to_owned(), capacity: 400.0, supply: 2000.0, enclosure: None });
    }
    let default_chest = doc.chests[0].id.clone();

    // 3. Divisions
    let mut div_ids: HashMap<String, String> = HashMap::new();
    let mut used_div_ids = Vec::new();
    for (idx, el) in objects(&tables, "_Division").into_iter().enumerate() {
        let Some(hw_id) = field(el, "DivisionID").or_else(|| field(el, "ID")) else { continue };
        if doc.divisions.len() >= DIVISIONS {
            report.warn(format!("Division {hw_id} skipped: exceeds {DIVISIONS} divisions limit"));
            continue;
        }
        let name = clean_text(field(el, "Name").unwrap_or(&format!("Division {}", idx + 1)), "Division");
        let id = unique_id(&slugify(&name, &format!("div-{hw_id}"), 32), &mut used_div_ids);
        let channel = (doc.divisions.len() + 1) as u8;
        div_ids.insert(hw_id.to_owned(), id.clone());
        doc.divisions.push(DivisionDoc { id, name, channel });
    }
    if doc.divisions.is_empty() {
        div_ids.insert("1".to_owned(), "main-div".to_owned());
        doc.divisions.push(DivisionDoc { id: "main-div".to_owned(), name: "Main".to_owned(), channel: 1 });
    }
    let default_div = doc.divisions[0].id.clone();

    // 4. Index pipes, layers, attacks, releases by their Hauptwerk IDs
    let mut attacks_by_pipe: HashMap<String, Vec<&Element>> = HashMap::new();
    let mut attacks_by_layer: HashMap<String, Vec<&Element>> = HashMap::new();
    for el in objects(&tables, "_Pipe_SoundEngine01_AttackSample") {
        if let Some(pid) = field(el, "PipeID") {
            attacks_by_pipe.entry(pid.to_owned()).or_default().push(el);
        }
        if let Some(lid) = field(el, "LayerID") {
            attacks_by_layer.entry(lid.to_owned()).or_default().push(el);
        }
    }
    let mut releases_by_pipe: HashMap<String, Vec<&Element>> = HashMap::new();
    let mut releases_by_layer: HashMap<String, Vec<&Element>> = HashMap::new();
    for el in objects(&tables, "_Pipe_SoundEngine01_ReleaseSample") {
        if let Some(pid) = field(el, "PipeID") {
            releases_by_pipe.entry(pid.to_owned()).or_default().push(el);
        }
        if let Some(lid) = field(el, "LayerID") {
            releases_by_layer.entry(lid.to_owned()).or_default().push(el);
        }
    }
    let mut layers_by_pipe: HashMap<String, Vec<String>> = HashMap::new();
    for el in objects(&tables, "_Pipe_SoundEngine01_Layer") {
        if let (Some(pid), Some(lid)) = (field(el, "PipeID"), field(el, "LayerID")) {
            layers_by_pipe.entry(pid.to_owned()).or_default().push(lid.to_owned());
        }
    }
    let mut pipes_by_rank: HashMap<String, Vec<&Element>> = HashMap::new();
    for el in objects(&tables, "_Pipe_SoundEngine01") {
        if let Some(rid) = field(el, "RankID") {
            pipes_by_rank.entry(rid.to_owned()).or_default().push(el);
        }
    }

    // 5. Ranks
    let mut rank_ids: HashMap<String, String> = HashMap::new();
    let mut used_rank_ids = Vec::new();
    let mut wav_cache = WavCache::new();
    for (idx, el) in objects(&tables, "_Rank").into_iter().enumerate() {
        let Some(hw_id) = field(el, "RankID").or_else(|| field(el, "ID")) else { continue };
        let Some(hw_pipes) = pipes_by_rank.get(hw_id) else { continue };
        let name = field(el, "Name").unwrap_or("");
        let id = unique_id(&slugify(name, &format!("rank-{}", idx + 1), 48), &mut used_rank_ids);
        let chest = field(el, "WindchestGroupID")
            .and_then(|c| chest_ids.get(c))
            .cloned()
            .unwrap_or_else(|| default_chest.clone());
        let footage = field_f32(el, "NominalPitchPipeLengthFeet")
            .or_else(|| field_f32(el, "Pitch8ftHarmonicNumber").map(|h| if h > 0.0 { 64.0 / h } else { 8.0 }))
            .unwrap_or(8.0)
            .clamp(0.25, 64.0);
        let rank_level = field_f32(el, "GainDecibels").unwrap_or(0.0).clamp(-60.0, 24.0);

        let mut pipes = Vec::new();
        for pel in hw_pipes {
            let Some(pid) = field(pel, "PipeID").or_else(|| field(pel, "ID")) else { continue };
            let key = field_i32(pel, "NormalMIDINoteNumber")
                .or_else(|| field_i32(pel, "MIDINoteNumber"))
                .unwrap_or(60)
                .clamp(0, 127) as u8;
            let tune = field_f32(pel, "PitchTuningCents").unwrap_or(0.0).clamp(-2400.0, 2400.0);
            let level = field_f32(pel, "GainDecibels").unwrap_or(0.0).clamp(-60.0, 24.0);

            // Gather attack elements directly on PipeID or via Pipe's LayerIDs.
            let mut atk_els: Vec<&Element> = attacks_by_pipe.get(pid).cloned().unwrap_or_default();
            let mut rel_els: Vec<&Element> = releases_by_pipe.get(pid).cloned().unwrap_or_default();
            if let Some(lids) = layers_by_pipe.get(pid) {
                for lid in lids {
                    if let Some(a) = attacks_by_layer.get(lid) {
                        atk_els.extend(a.iter().copied());
                    }
                    if let Some(r) = releases_by_layer.get(lid) {
                        rel_els.extend(r.iter().copied());
                    }
                }
            }

            let mut attacks = Vec::new();
            let mut embedded_cues = Vec::new();
            for ael in atk_els.into_iter().take(4) {
                let Some(path_str) = field(ael, "Path").or_else(|| field(ael, "SamplePath")) else { continue };
                let cached = load_wav_cached(base_dir, path_str, opts.mono, &mut pack, &mut wav_cache)?;
                let (sid, loops, cues) = (cached.sample_id, cached.loops, cached.cues);
                if embedded_cues.is_empty() {
                    if let Some(&cue) = cues.last() {
                        embedded_cues.push((sid.clone(), cue));
                    }
                }
                attacks.push(AttackDoc { sample: sid, loops, max_silence_ms: None });
            }
            if attacks.is_empty() {
                continue;
            }
            // If multiple attacks were present without silence limits, keep the first (default).
            if attacks.len() > 1 {
                attacks.truncate(1);
            }

            let mut raw_releases = Vec::new();
            for rel in rel_els {
                let Some(path_str) = field(rel, "Path").or_else(|| field(rel, "SamplePath")) else { continue };
                let sid = load_wav_cached(base_dir, path_str, opts.mono, &mut pack, &mut wav_cache)?.sample_id;
                let max_hold = field_f32(rel, "MaxKeyPressTimeMillisecs").filter(|&ms| ms > 0.0);
                raw_releases.push((max_hold, ReleaseDoc { sample: sid, start: 0, max_hold_ms: None }));
            }
            if raw_releases.is_empty() {
                if let Some((sid, cue)) = embedded_cues.into_iter().next() {
                    raw_releases.push((None, ReleaseDoc { sample: sid, start: cue, max_hold_ms: None }));
                }
            }
            let releases = finalize_releases(raw_releases, opts.max_releases);
            pipes.push(SampledPipeDoc { key, tune, level, attacks, releases });
        }

        if pipes.is_empty() {
            continue;
        }
        pipes.sort_by_key(|p| p.key);
        pipes.dedup_by_key(|p| p.key);
        let low = pipes.first().map_or(36, |p| p.key);
        let high = pipes.last().map_or(96, |p| p.key);
        rank_ids.insert(hw_id.to_owned(), id.clone());
        report.pipes += pipes.len();
        doc.ranks.push(RankDoc {
            id,
            source: "sampled",
            footage,
            low,
            high,
            chest,
            level: rank_level,
            spread: 0.35,
            pipes,
        });
    }

    // 6. Stops + StopRanks
    let mut stop_ranks_map: HashMap<String, Vec<StopRankDoc>> = HashMap::new();
    for el in objects(&tables, "_StopRank") {
        let (Some(sid), Some(rid)) = (field(el, "StopID"), field(el, "RankID")) else { continue };
        if let Some(our_rank) = rank_ids.get(rid) {
            let shift = field_i32(el, "KeyShiftSemitones").unwrap_or(0).clamp(-60, 60) as i8;
            stop_ranks_map.entry(sid.to_owned()).or_default().push(StopRankDoc { rank: our_rank.clone(), shift });
        }
    }

    let mut used_control_ids = Vec::new();
    let mut stop_slot = 0usize;
    for (idx, el) in objects(&tables, "_Stop").into_iter().enumerate() {
        let Some(hw_id) = field(el, "StopID").or_else(|| field(el, "ID")) else { continue };
        if stop_slot >= STOPS {
            report.warn(format!("Stop {hw_id} skipped: exceeds {STOPS} stops limit"));
            continue;
        }
        let name = clean_text(field(el, "Name").unwrap_or(&format!("Stop {}", idx + 1)), "Stop");
        let id = unique_id(&slugify(&name, &format!("stop-{hw_id}"), 48), &mut used_control_ids);
        let division =
            field(el, "DivisionID").and_then(|d| div_ids.get(d)).cloned().unwrap_or_else(|| default_div.clone());
        let ranks = stop_ranks_map.remove(hw_id).unwrap_or_default();
        if ranks.is_empty() {
            report.warn(format!("Stop '{name}' (ID {hw_id}) has no mapped ranks; skipped"));
            continue;
        }
        if field_bool(el, "DefaultToEngaged") {
            doc.initial.push(id.clone());
        }
        doc.stops.push(StopDoc { slot: stop_slot, id, name, division, ranks });
        stop_slot += 1;
    }

    // 7. Couplers
    let mut coupler_slot = 0usize;
    for (idx, el) in objects(&tables, "_Coupler").into_iter().enumerate() {
        if coupler_slot >= COUPLERS {
            report.warn(format!("Coupler skipped: exceeds {COUPLERS} couplers limit"));
            break;
        }
        let name = clean_text(field(el, "Name").unwrap_or(&format!("Coupler {}", idx + 1)), "Coupler");
        let id = unique_id(&slugify(&name, &format!("coupler-{}", idx + 1), 48), &mut used_control_ids);
        let Some(from) = field(el, "SourceDivisionID").and_then(|d| div_ids.get(d)).cloned() else {
            report.warn(format!("Coupler '{name}' has unmapped SourceDivisionID; skipped"));
            continue;
        };
        let unison_off = field_bool(el, "IsUnisonOff");
        let shift = field_i32(el, "DestKeyShiftSemitones").unwrap_or(0).clamp(-24, 24) as i8;
        let to = if unison_off {
            None
        } else {
            match field(el, "DestDivisionID").and_then(|d| div_ids.get(d)).cloned() {
                Some(d) => Some(d),
                None => {
                    report.warn(format!("Coupler '{name}' has unmapped DestDivisionID; skipped"));
                    continue;
                }
            }
        };
        if field_bool(el, "DefaultToEngaged") {
            doc.initial.push(id.clone());
        }
        doc.couplers.push(CouplerDoc { slot: coupler_slot, id, name, from, to, shift, unison_off });
        coupler_slot += 1;
    }

    // 8. Tremulants
    for (trem_slot, el) in objects(&tables, "_Tremulant").into_iter().enumerate() {
        if trem_slot >= TREMULANTS {
            report.warn(format!("Tremulant skipped: exceeds {TREMULANTS} tremulants limit"));
            break;
        }
        let name = clean_text(field(el, "Name").unwrap_or(&format!("Tremulant {}", trem_slot + 1)), "Tremulant");
        let id = unique_id(&slugify(&name, &format!("trem-{}", trem_slot + 1), 48), &mut used_control_ids);
        let chest = field(el, "WindchestGroupID")
            .and_then(|c| chest_ids.get(c))
            .cloned()
            .unwrap_or_else(|| default_chest.clone());
        let period_ms = field_f32(el, "PeriodMillisecs").unwrap_or(180.0).clamp(50.0, 10_000.0);
        let rate = (1000.0 / period_ms).clamp(0.1, 20.0);
        let depth = (field_f32(el, "AmplitudeModDepth").unwrap_or(10.0).clamp(0.0, 50.0) / 100.0).clamp(0.0, 0.5);
        if field_bool(el, "DefaultToEngaged") {
            doc.initial.push(id.clone());
        }
        doc.tremulants.push(TremulantDoc { slot: trem_slot, id, name, chests: vec![chest], rate, depth });
    }

    // 9. Report unconverted Hauptwerk object tables
    for (obj_type, items) in &tables {
        let known = matches!(
            obj_type.as_str(),
            "_General"
                | "_Enclosure"
                | "_WindchestGroup"
                | "_Division"
                | "_Rank"
                | "_Pipe_SoundEngine01"
                | "_Pipe_SoundEngine01_Layer"
                | "_Pipe_SoundEngine01_AttackSample"
                | "_Pipe_SoundEngine01_ReleaseSample"
                | "_Stop"
                | "_StopRank"
                | "_Coupler"
                | "_Tremulant"
        );
        if !known && !items.is_empty() {
            report.warn(format!("{} Hauptwerk {obj_type} object(s) not converted", items.len()));
        }
    }

    if doc.ranks.is_empty() || doc.stops.is_empty() {
        return Err("Hauptwerk XML produced no playable ranks or stops".into());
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

/// Detects encrypted Hauptwerk sample sets via encryption flags or `.hbw` sample references.
fn detect_encryption(el: &Element) -> Option<String> {
    for (k, v) in &el.attrs {
        if (k.eq_ignore_ascii_case("Encrypted") || k.eq_ignore_ascii_case("IsEncrypted"))
            && (v.eq_ignore_ascii_case("y") || v == "1" || v.eq_ignore_ascii_case("true"))
        {
            return Some(format!("{k}={v}"));
        }
    }
    if (el.name.eq_ignore_ascii_case("Encrypted") || el.name.eq_ignore_ascii_case("IsEncrypted"))
        && matches!(el.text.trim(), "Y" | "y" | "1" | "true" | "TRUE")
    {
        return Some(format!("<{}>{}", el.name, el.text.trim()));
    }
    if el.name.eq_ignore_ascii_case("Path") || el.name.eq_ignore_ascii_case("SamplePath") {
        let lower = el.text.trim().to_ascii_lowercase();
        if lower.ends_with(".hbw") || lower.ends_with(".hauptwerk") {
            return Some(format!("encrypted sample '{}'", el.text.trim()));
        }
    }
    for child in &el.children {
        if let Some(reason) = detect_encryption(child) {
            return Some(reason);
        }
    }
    None
}

fn collect_objects<'a>(el: &'a Element, out: &mut HashMap<String, Vec<&'a Element>>) {
    if el.name == "ObjectList" {
        if let Some(obj_type) = el.attr("ObjectType") {
            for child in &el.children {
                out.entry(obj_type.to_owned()).or_default().push(child);
            }
            return;
        }
    }
    if el.name.starts_with('_') {
        out.entry(el.name.clone()).or_default().push(el);
    }
    for child in &el.children {
        collect_objects(child, out);
    }
}

fn objects<'a>(tables: &HashMap<String, Vec<&'a Element>>, name: &str) -> Vec<&'a Element> {
    tables.get(name).cloned().unwrap_or_default()
}

fn field<'a>(el: &'a Element, name: &str) -> Option<&'a str> {
    el.child_text(name).or_else(|| el.attr(name))
}

fn field_f32(el: &Element, name: &str) -> Option<f32> {
    field(el, name)?.parse().ok()
}

fn field_i32(el: &Element, name: &str) -> Option<i32> {
    field(el, name)?.parse().ok()
}

fn field_bool(el: &Element, name: &str) -> bool {
    field(el, name).is_some_and(|v| v.eq_ignore_ascii_case("y") || v == "1" || v.eq_ignore_ascii_case("true"))
}
