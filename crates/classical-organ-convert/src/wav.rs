// SPDX-License-Identifier: AGPL-3.0-or-later
//! RIFF/WAVE reader with `smpl` loop points and `cue ` release markers.
//!
//! Organ sample sets (GrandOrgue and Hauptwerk) store multi-loop sustain regions in the WAV `smpl`
//! chunk and embedded release-tail start frames in the `cue ` chunk. Audio is decoded to 16-bit
//! signed interleaved PCM with deterministic TPDF dithering when reducing bit depth > 16 bits.
use std::path::Path;

use classical_organ_core::document::MAX_LOOPS;

/// Largest WAV file read (64 MiB).
pub const MAX_WAV_BYTES: usize = 64 << 20;

const WAVE_FORMAT_PCM: u16 = 1;
const WAVE_FORMAT_IEEE_FLOAT: u16 = 3;
const WAVE_FORMAT_EXTENSIBLE: u16 = 0xfffe;

/// A decoded WAV recording with its metadata.
#[derive(Clone, Debug)]
pub struct Wav {
    pub rate: u32,
    pub channels: u8,
    /// Interleaved 16-bit signed PCM (`frames * channels` samples).
    pub pcm: Vec<i16>,
    /// Forward sustain loops as half-open `[start, end)` frame ranges (up to [`MAX_LOOPS`]).
    pub loops: Vec<(u32, u32)>,
    /// Cue-point frame offsets from the `cue ` chunk (used for embedded release tails).
    pub cues: Vec<u32>,
}

impl Wav {
    pub fn frames(&self) -> u32 {
        (self.pcm.len() / usize::from(self.channels)) as u32
    }

    /// Reads and decodes a WAV file from disk. If `mono` is true, stereo is folded to mono.
    pub fn read_file(path: &Path, mono: bool) -> Result<Self, String> {
        let meta = std::fs::metadata(path).map_err(|e| format!("{}: {e}", path.display()))?;
        if meta.len() > MAX_WAV_BYTES as u64 {
            return Err(format!("{}: larger than {} MiB", path.display(), MAX_WAV_BYTES >> 20));
        }
        let data = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
        Self::parse(&data, mono).map_err(|e| format!("{}: {e}", path.display()))
    }

    /// Parses a RIFF/WAVE byte slice into 16-bit PCM plus `smpl` loops and `cue ` markers.
    pub fn parse(data: &[u8], mono: bool) -> Result<Self, String> {
        if data.len() < 12 || &data[0..4] != b"RIFF" || &data[8..12] != b"WAVE" {
            return Err("not a RIFF/WAVE file".into());
        }
        let riff_end = (8usize.saturating_add(u32_le(data, 4) as usize)).min(data.len());
        let mut fmt: Option<(u16, u16, u32, u16)> = None;
        let mut raw_data: Option<&[u8]> = None;
        let mut raw_loops: Vec<(u32, u32)> = Vec::new();
        let mut cues: Vec<u32> = Vec::new();

        let mut pos = 12usize;
        while pos + 8 <= riff_end {
            let id = &data[pos..pos + 4];
            let size = u32_le(data, pos + 4) as usize;
            let body_start = pos + 8;
            let Some(body_end) = body_start.checked_add(size) else {
                return Err("WAV chunk size overflow".into());
            };
            if body_end > data.len() {
                return Err("truncated WAV chunk".into());
            }
            let body = &data[body_start..body_end];
            match id {
                b"fmt " => {
                    if body.len() < 16 {
                        return Err("truncated fmt chunk".into());
                    }
                    let mut tag = u16_le(body, 0);
                    let channels = u16_le(body, 2);
                    let rate = u32_le(body, 4);
                    let bits = u16_le(body, 14);
                    if tag == WAVE_FORMAT_EXTENSIBLE && body.len() >= 40 {
                        tag = u16_le(body, 24);
                    }
                    fmt = Some((tag, channels, rate, bits));
                }
                b"data" => {
                    raw_data = Some(body);
                }
                b"smpl" => {
                    parse_smpl(body, &mut raw_loops);
                }
                b"cue " => {
                    parse_cue(body, &mut cues);
                }
                _ => {}
            }
            pos = body_end + (size & 1);
        }

        let (tag, channels, rate, bits) = fmt.ok_or("missing fmt chunk")?;
        let raw = raw_data.ok_or("missing data chunk")?;
        if !(1..=2).contains(&channels) {
            return Err(format!("unsupported channel count {channels} (only 1 or 2 supported)"));
        }
        if !(8000..=1_048_575).contains(&rate) {
            return Err(format!("unsupported sample rate {rate} Hz"));
        }

        let mut pcm = decode_pcm(tag, bits, raw)?;
        let ch = channels as usize;
        if !pcm.len().is_multiple_of(ch) || pcm.is_empty() {
            return Err("empty or misaligned audio data".into());
        }
        let out_channels = if mono && channels == 2 {
            let mut folded = Vec::with_capacity(pcm.len() / 2);
            for pair in pcm.chunks_exact(2) {
                folded.push(((i32::from(pair[0]) + i32::from(pair[1])) / 2) as i16);
            }
            pcm = folded;
            1u8
        } else {
            channels as u8
        };

        let frames = (pcm.len() / usize::from(out_channels)) as u32;
        let loops = raw_loops
            .into_iter()
            .filter_map(|(start, end_incl)| {
                let end = end_incl.saturating_add(1).min(frames);
                (start < end && end <= frames).then_some((start, end))
            })
            .take(MAX_LOOPS)
            .collect();
        cues.retain(|&c| c < frames);
        cues.sort_unstable();
        cues.dedup();

        Ok(Self { rate, channels: out_channels, pcm, loops, cues })
    }
}

fn parse_smpl(body: &[u8], out: &mut Vec<(u32, u32)>) {
    if body.len() < 36 {
        return;
    }
    let count = (u32_le(body, 28) as usize).min(64);
    for i in 0..count {
        let at = 36 + i * 24;
        if at + 24 > body.len() {
            break;
        }
        let loop_type = u32_le(body, at + 4);
        let start = u32_le(body, at + 8);
        let end = u32_le(body, at + 12);
        // 0 = forward loop (standard in GrandOrgue / Hauptwerk)
        if loop_type == 0 && start <= end {
            out.push((start, end));
        }
    }
}

fn parse_cue(body: &[u8], out: &mut Vec<u32>) {
    if body.len() < 4 {
        return;
    }
    let count = (u32_le(body, 0) as usize).min(64);
    for i in 0..count {
        let at = 4 + i * 24;
        if at + 24 > body.len() {
            break;
        }
        // dwSampleOffset is at byte 20 of each 24-byte CuePoint
        out.push(u32_le(body, at + 20));
    }
}

/// Deterministic xorshift32 for TPDF dithering when reducing >16-bit audio.
struct Dither(u32);

impl Dither {
    fn next_tpdf(&mut self) -> f64 {
        let mut step = || {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 17;
            self.0 ^= self.0 << 5;
            f64::from(self.0) / f64::from(u32::MAX)
        };
        step() - step()
    }
}

fn decode_pcm(tag: u16, bits: u16, raw: &[u8]) -> Result<Vec<i16>, String> {
    let mut dither = Dither(0x6d2b_79f5);
    match (tag, bits) {
        (WAVE_FORMAT_PCM, 8) => Ok(raw.iter().map(|&b| (i16::from(b) - 128) << 8).collect()),
        (WAVE_FORMAT_PCM, 16) => Ok(raw.chunks_exact(2).map(|c| i16::from_le_bytes([c[0], c[1]])).collect()),
        (WAVE_FORMAT_PCM, 24) => Ok(raw
            .chunks_exact(3)
            .map(|c| {
                let v = (i32::from(c[0]) | (i32::from(c[1]) << 8) | (i32::from(c[2]) << 16)) << 8 >> 8;
                let scaled = f64::from(v) / 256.0 + dither.next_tpdf();
                scaled.round().clamp(f64::from(i16::MIN), f64::from(i16::MAX)) as i16
            })
            .collect()),
        (WAVE_FORMAT_PCM, 32) => Ok(raw
            .chunks_exact(4)
            .map(|c| {
                let v = i32::from_le_bytes([c[0], c[1], c[2], c[3]]);
                let scaled = f64::from(v) / 65536.0 + dither.next_tpdf();
                scaled.round().clamp(f64::from(i16::MIN), f64::from(i16::MAX)) as i16
            })
            .collect()),
        (WAVE_FORMAT_IEEE_FLOAT, 32) => Ok(raw
            .chunks_exact(4)
            .map(|c| {
                let v = f32::from_le_bytes([c[0], c[1], c[2], c[3]]);
                let scaled = f64::from(v.clamp(-1.0, 1.0)) * 32767.0 + dither.next_tpdf();
                scaled.round().clamp(f64::from(i16::MIN), f64::from(i16::MAX)) as i16
            })
            .collect()),
        _ => Err(format!("unsupported WAV format tag {tag}, {bits} bits")),
    }
}

fn u16_le(b: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([b[at], b[at + 1]])
}

fn u32_le(b: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]])
}
