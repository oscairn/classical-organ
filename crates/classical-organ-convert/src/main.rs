// SPDX-License-Identifier: AGPL-3.0-or-later
//! CLI for converting GrandOrgue (`.organ`) and Hauptwerk (`.Organ_Hauptwerk_xml`) sample sets
//! into Oscairn Classical Organ models and `.osp` sample packs.
use std::path::PathBuf;
use std::process::ExitCode;

use classical_organ_convert::{convert, convert_to_dir, Format, Options, ENGINE_SAMPLE_BUDGET};

fn usage() {
    eprintln!(
        "Usage: oscairn-organ-convert <input.organ | input.Organ_Hauptwerk_xml> [options]\n\
         \n\
         Options:\n\
         \x20 -o, --out <dir>         Output directory (default: ./out)\n\
         \x20 -f, --format <go|hw>    Force input format (auto-detected by extension)\n\
         \x20     --id <model-id>     Override model info.id\n\
         \x20     --name <name>       Override model info.name\n\
         \x20     --mono              Fold stereo samples to mono (halves memory)\n\
         \x20     --max-releases <n>  Cap release tails per pipe (0..=4, default: 4)\n\
         \x20     --dry-run           Validate and report without writing files\n\
         \x20 -h, --help              Show this help"
    );
}

fn run() -> Result<(), String> {
    let mut args = std::env::args().skip(1);
    let mut input: Option<PathBuf> = None;
    let mut out_dir = PathBuf::from("out");
    let mut format: Option<Format> = None;
    let mut opts = Options::default();
    let mut dry_run = false;

    while let Some(arg) = args.next() {
        match arg.as_str() {
            "-h" | "--help" => {
                usage();
                return Ok(());
            }
            "-o" | "--out" => {
                out_dir = PathBuf::from(args.next().ok_or("--out requires a directory")?);
            }
            "-f" | "--format" => {
                let v = args.next().ok_or("--format requires 'go' or 'hw'")?;
                format = Some(match v.as_str() {
                    "go" | "grandorgue" => Format::GrandOrgue,
                    "hw" | "hauptwerk" => Format::Hauptwerk,
                    _ => return Err(format!("unknown format '{v}' (expected 'go' or 'hw')")),
                });
            }
            "--id" => {
                opts.id = Some(args.next().ok_or("--id requires a value")?);
            }
            "--name" => {
                opts.name = Some(args.next().ok_or("--name requires a value")?);
            }
            "--mono" => {
                opts.mono = true;
            }
            "--max-releases" => {
                let v = args.next().ok_or("--max-releases requires 0..=4")?;
                let n: usize = v.parse().map_err(|_| format!("invalid --max-releases '{v}'"))?;
                if n > 4 {
                    return Err("--max-releases must be 0..=4".into());
                }
                opts.max_releases = n;
            }
            "--dry-run" => {
                dry_run = true;
            }
            _ if arg.starts_with('-') => {
                return Err(format!("unknown option '{arg}'"));
            }
            _ if input.is_none() => {
                input = Some(PathBuf::from(arg));
            }
            _ => {
                return Err(format!("unexpected argument '{arg}'"));
            }
        }
    }

    let Some(input) = input else {
        usage();
        return Err("missing input file".into());
    };

    let report = if dry_run {
        let (_, _, report) = convert(&input, format, &opts)?;
        report
    } else {
        let (written, report) = convert_to_dir(&input, &out_dir, format, &opts)?;
        println!("Model: {}", written.model_json.display());
        println!("Pack:  {} ({} bytes)", written.sample_pack.display(), written.pack_bytes);
        report
    };

    println!(
        "Organ: {} ({})\n  {} division(s), {} chest(s), {} enclosure(s)\n  {} rank(s), {} pipe(s), {} stop(s), {} coupler(s), {} tremulant(s)\n  {} unique sample(s), {:.2} MiB PCM (budget: {} MiB)",
        report.organ_name,
        report.organ_id,
        report.divisions,
        report.chests,
        report.enclosures,
        report.ranks,
        report.pipes,
        report.stops,
        report.couplers,
        report.tremulants,
        report.unique_samples,
        report.pcm_bytes as f64 / (1024.0 * 1024.0),
        ENGINE_SAMPLE_BUDGET >> 20,
    );
    for w in &report.warnings {
        eprintln!("warning: {w}");
    }
    Ok(())
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::FAILURE
        }
    }
}
