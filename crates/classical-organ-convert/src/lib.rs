// SPDX-License-Identifier: AGPL-3.0-or-later
//! Convert GrandOrgue (`.organ` / ODF) and Hauptwerk (`.Organ_Hauptwerk_xml`) sample sets into
//! RFC 0052 Oscairn Classical Organ models (`Items/org.oscairn.classical-organ.model/`) and
//! `.osp` sample packs (`Samples/`).
pub mod grandorgue;
pub mod hauptwerk;
pub mod model_out;
pub mod pack;
pub mod wav;
pub mod xml;

use std::path::{Path, PathBuf};

use classical_organ_core::document::FORMAT;
use classical_organ_core::Organ;
pub use model_out::{ModelDoc, Options, Report, ENGINE_SAMPLE_BUDGET};
use pack::PackBuilder;

/// Supported input organ definition formats.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    GrandOrgue,
    Hauptwerk,
}

impl Format {
    /// Detects the input format from its filename extension.
    pub fn detect(path: &Path) -> Result<Self, String> {
        let name = path.file_name().and_then(|s| s.to_str()).unwrap_or("").to_ascii_lowercase();
        if name.ends_with(".organ") {
            Ok(Self::GrandOrgue)
        } else if name.ends_with(".organ_hauptwerk_xml") || name.ends_with(".xml") {
            Ok(Self::Hauptwerk)
        } else {
            Err(format!("cannot detect organ format from '{}' (use --format go|hw)", path.display()))
        }
    }
}

/// The paths written by [`write_package`].
#[derive(Clone, Debug)]
pub struct Written {
    pub model_json: PathBuf,
    pub sample_pack: PathBuf,
    pub pack_bytes: u64,
}

/// Converts an organ definition file in memory and validates the resulting `model.json` against
/// `classical_organ_core::Organ::read`.
pub fn convert(input: &Path, format: Option<Format>, opts: &Options) -> Result<(String, PackBuilder, Report), String> {
    let fmt = match format {
        Some(f) => f,
        None => Format::detect(input)?,
    };
    let (doc, pack, report) = match fmt {
        Format::GrandOrgue => grandorgue::convert(input, opts)?,
        Format::Hauptwerk => hauptwerk::convert(input, opts)?,
    };
    let json = serde_json::to_string_pretty(&doc).map_err(|e| format!("JSON serialize: {e}"))?;
    // Guarantee the emitted document passes the engine's own untrusted-input validator.
    Organ::read(&json).map_err(|e| format!("internal error: emitted model.json failed validation: {e}"))?;
    Ok((json, pack, report))
}

/// Converts an organ definition and writes the RFC 0052 model folder and `.osp` sample pack
/// under `out_dir`:
/// - `<out_dir>/Items/org.oscairn.classical-organ.model/<slug>.oorgan-model/model.json`
/// - `<out_dir>/Samples/<slug>.osp`
pub fn convert_to_dir(
    input: &Path,
    out_dir: &Path,
    format: Option<Format>,
    opts: &Options,
) -> Result<(Written, Report), String> {
    let (json, pack, report) = convert(input, format, opts)?;
    let slug = model_out::slugify(&report.organ_name, "organ", 48);
    let model_dir = out_dir.join("Items").join(FORMAT).join(format!("{slug}.oorgan-model"));
    std::fs::create_dir_all(&model_dir).map_err(|e| format!("{}: {e}", model_dir.display()))?;
    let model_json = model_dir.join("model.json");
    std::fs::write(&model_json, &json).map_err(|e| format!("{}: {e}", model_json.display()))?;

    let sample_pack = out_dir.join("Samples").join(format!("{slug}.osp"));
    let pack_bytes = pack.write_to(&sample_pack)?;
    // Verify the written pack opens cleanly with oscairn-sample-io.
    oscairn_sample_io::Pack::open(&sample_pack).map_err(|e| format!("written sample pack failed verification: {e}"))?;

    Ok((Written { model_json, sample_pack, pack_bytes }, report))
}
