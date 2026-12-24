// SPDX-License-Identifier: AGPL-3.0-or-later
//! `.osp` Sample Pack writer with a deterministic subset-FLAC encoder.
//!
//! Writes records verified by `samplepack::pack::write_record` (every frame decoded, CRC-checked,
//! MD5-checked, and SHA-256 sample-ID hashed) and deduplicates identical samples by their ID.
use std::collections::HashMap;
use std::fs::File;
use std::io::Write;
use std::path::Path;

use samplepack::flac::{self, crc16, crc8};
use samplepack::id::SampleId;
use samplepack::pack::{self, RecordParams, VerifyScratch, MAX_PACK, PAGE};

/// Block size for FLAC frames inside `.osp` records (power of two in `256..=4096`).
const BLOCK_SIZE: u32 = 1024;
/// Preload window in frames (multiple of 1024, up to 16384).
const PRELOAD_WINDOW: u32 = 4096;

/// Accumulates deduplicated 16-bit PCM recordings and writes a verified `.osp` pack.
pub struct PackBuilder {
    credit: String,
    by_id: HashMap<SampleId, usize>,
    records: Vec<Vec<u8>>,
    pcm_bytes: u64,
    scratch: Box<VerifyScratch>,
}

impl PackBuilder {
    pub fn new(credit: &str) -> Self {
        let mut credit = credit.to_owned();
        credit.truncate(pack::MAX_CREDIT);
        Self {
            credit,
            by_id: HashMap::new(),
            records: Vec::new(),
            pcm_bytes: 0,
            scratch: Box::new(VerifyScratch::new()),
        }
    }

    /// Adds a 16-bit interleaved PCM recording, returning its 64-hex-digit sample id.
    /// Identical recordings (same decoded PCM) are stored once.
    pub fn add(&mut self, pcm: &[i16], channels: u8, rate: u32) -> Result<String, String> {
        let ch = usize::from(channels);
        if !(1..=2).contains(&channels) || pcm.is_empty() || !pcm.len().is_multiple_of(ch) {
            return Err("invalid PCM buffer for sample pack".into());
        }
        let frames = (pcm.len() / ch) as u32;
        let (frame_data, table) = encode_flac(pcm, channels, rate, BLOCK_SIZE);
        let params = RecordParams {
            rate,
            channels,
            frames,
            block_size: BLOCK_SIZE,
            window: PRELOAD_WINDOW,
            credit: &self.credit,
            table: &table,
            frame_data: &frame_data,
        };
        let len = pack::record_len(&params).map_err(|e| format!("samplepack layout: {e:?}"))?;
        let mut buf = vec![0u8; len];
        let info = pack::write_record(&params, &mut self.scratch, &mut buf)
            .map_err(|e| format!("samplepack write_record: {e:?}"))?;

        let id = info.id;
        if !self.by_id.contains_key(&id) {
            self.by_id.insert(id, self.records.len());
            self.records.push(buf);
            self.pcm_bytes += (pcm.len() * 2) as u64;
        }
        Ok(hex(&id))
    }

    pub fn unique_samples(&self) -> usize {
        self.records.len()
    }

    /// Total uncompressed 16-bit PCM bytes across unique samples.
    pub fn pcm_bytes(&self) -> u64 {
        self.pcm_bytes
    }

    /// Writes the complete `.osp` pack (header, records, trailer) to `path`.
    pub fn write_to(&self, path: &Path) -> Result<u64, String> {
        let mut header = vec![0u8; PAGE];
        pack::write_pack_header(&mut header).map_err(|e| format!("pack header: {e:?}"))?;

        let mut pos = PAGE as u64;
        let mut entries = Vec::with_capacity(self.records.len());
        for rec in &self.records {
            let parsed = pack::Record::parse(rec, pos).map_err(|e| format!("record parse: {e:?}"))?;
            entries.push(parsed.entry());
            pos += rec.len() as u64;
        }
        let tlen = pack::trailer_len(entries.len()).map_err(|e| format!("trailer_len: {e:?}"))?;
        if pos + tlen as u64 > MAX_PACK as u64 {
            return Err("sample pack exceeds maximum size".into());
        }
        let mut trailer = vec![0u8; tlen];
        pack::write_trailer(&entries, pos, &mut trailer).map_err(|e| format!("write_trailer: {e:?}"))?;

        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
        }
        let mut f = File::create(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let io = |e: std::io::Error| format!("{}: {e}", path.display());
        f.write_all(&header).map_err(io)?;
        for rec in &self.records {
            f.write_all(rec).map_err(io)?;
        }
        f.write_all(&trailer).map_err(io)?;
        f.sync_data().map_err(io)?;
        Ok(pos + tlen as u64)
    }
}

pub fn hex(id: &[u8]) -> String {
    id.iter().map(|b| format!("{b:02x}")).collect()
}

// ---------------------------------------------------------------------------
// Minimal deterministic subset-FLAC encoder (constant / verbatim / fixed 0..4)
// ---------------------------------------------------------------------------

struct Bits {
    out: Vec<u8>,
    acc: u64,
    n: u32,
}

impl Bits {
    fn new() -> Self {
        Self { out: Vec::new(), acc: 0, n: 0 }
    }
    fn put(&mut self, count: u32, v: u64) {
        if count == 0 {
            return;
        }
        self.acc = (self.acc << count) | (v & ((1u64 << count) - 1));
        self.n += count;
        while self.n >= 8 {
            self.out.push((self.acc >> (self.n - 8)) as u8);
            self.n -= 8;
        }
    }
    fn unary(&mut self, mut zeros: u64) {
        while zeros >= 32 {
            self.put(32, 0);
            zeros -= 32;
        }
        self.put(zeros as u32 + 1, 1);
    }
    fn align(&mut self) {
        if self.n > 0 {
            self.put(8 - self.n, 0);
        }
    }
}

fn encode_flac(pcm: &[i16], channels: u8, rate: u32, block_size: u32) -> (Vec<u8>, Vec<u32>) {
    let ch = usize::from(channels);
    let total_frames = pcm.len() / ch;
    let bs = block_size as usize;
    let blocks = total_frames.div_ceil(bs);
    let mut data = Vec::new();
    let mut table = Vec::with_capacity(blocks + 1);
    let mut left = Vec::with_capacity(bs);
    let mut right = Vec::with_capacity(bs);

    for b in 0..blocks {
        table.push(data.len() as u32);
        let start = b * bs;
        let n = bs.min(total_frames - start);
        left.clear();
        right.clear();
        if ch == 1 {
            for i in 0..n {
                left.push(i32::from(pcm[start + i]));
            }
            let frame = encode_frame(&[&left], 0, rate, b as u32);
            data.extend_from_slice(&frame);
        } else {
            for i in 0..n {
                left.push(i32::from(pcm[(start + i) * 2]));
                right.push(i32::from(pcm[(start + i) * 2 + 1]));
            }
            // Try independent (1) and mid-side (10); pick smaller.
            let indep = encode_frame(&[&left, &right], 1, rate, b as u32);
            let mut mid = Vec::with_capacity(n);
            let mut side = Vec::with_capacity(n);
            for i in 0..n {
                mid.push((left[i] + right[i]) >> 1);
                side.push(left[i] - right[i]);
            }
            let ms = encode_frame(&[&mid, &side], 10, rate, b as u32);
            if ms.len() < indep.len() {
                data.extend_from_slice(&ms);
            } else {
                data.extend_from_slice(&indep);
            }
        }
    }
    table.push(data.len() as u32);
    (data, table)
}

fn encode_frame(chans: &[&[i32]], assignment: u32, rate: u32, block_number: u32) -> Vec<u8> {
    let n = chans[0].len();
    let mut b = Bits::new();
    // Sync code (14 bits) + reserved (1) + blocking strategy (1: 0 = fixed)
    b.put(16, 0xfff8);
    // Block size code (4 bits)
    let (bs_code, bs_ext): (u64, Option<(u32, u64)>) = match n {
        256 => (8, None),
        512 => (9, None),
        1024 => (10, None),
        2048 => (11, None),
        4096 => (12, None),
        _ if n <= 256 => (6, Some((8, (n - 1) as u64))),
        _ => (7, Some((16, (n - 1) as u64))),
    };
    // Sample rate code (4 bits)
    let (sr_code, sr_ext): (u64, Option<(u32, u64)>) = match rate {
        8000 => (4, None),
        16000 => (5, None),
        22050 => (6, None),
        24000 => (7, None),
        32000 => (8, None),
        44100 => (9, None),
        48000 => (10, None),
        96000 => (11, None),
        _ if rate < 256_000 && rate.is_multiple_of(1000) => (12, Some((8, u64::from(rate / 1000)))),
        _ if rate <= 65535 => (13, Some((16, u64::from(rate)))),
        _ if rate.is_multiple_of(10) && rate / 10 <= 65535 => (14, Some((16, u64::from(rate / 10)))),
        _ => (13, Some((16, 48000))), // unreachable for standard audio rates
    };
    b.put(4, bs_code);
    b.put(4, sr_code);
    // Channel assignment (4) + sample size (3: 4 = 16-bit) + reserved (1)
    b.put(4, u64::from(assignment));
    b.put(3, 4);
    b.put(1, 0);
    // UTF-8 coded frame number
    put_utf8(&mut b, u64::from(block_number));
    if let Some((bits, val)) = bs_ext {
        b.put(bits, val);
    }
    if let Some((bits, val)) = sr_ext {
        b.put(bits, val);
    }
    let hcrc = crc8(&b.out);
    b.put(8, u64::from(hcrc));

    for (i, &samples) in chans.iter().enumerate() {
        let bps = if assignment == 10 && i == 1 { 17 } else { 16 };
        encode_subframe(&mut b, samples, bps);
    }
    b.align();
    let fcrc = crc16(&b.out);
    b.put(16, u64::from(fcrc));
    b.out
}

fn put_utf8(b: &mut Bits, v: u64) {
    if v < 0x80 {
        b.put(8, v);
    } else if v < 0x800 {
        b.put(8, 0xc0 | (v >> 6));
        b.put(8, 0x80 | (v & 0x3f));
    } else if v < 0x10000 {
        b.put(8, 0xe0 | (v >> 12));
        b.put(8, 0x80 | ((v >> 6) & 0x3f));
        b.put(8, 0x80 | (v & 0x3f));
    } else if v < 0x20_0000 {
        b.put(8, 0xf0 | (v >> 18));
        b.put(8, 0x80 | ((v >> 12) & 0x3f));
        b.put(8, 0x80 | ((v >> 6) & 0x3f));
        b.put(8, 0x80 | (v & 0x3f));
    } else {
        b.put(8, 0xf8 | (v >> 24));
        b.put(8, 0x80 | ((v >> 18) & 0x3f));
        b.put(8, 0x80 | ((v >> 12) & 0x3f));
        b.put(8, 0x80 | ((v >> 6) & 0x3f));
        b.put(8, 0x80 | (v & 0x3f));
    }
}

fn encode_subframe(b: &mut Bits, x: &[i32], bps: u32) {
    let n = x.len();
    // Constant subframe
    if x.iter().all(|&v| v == x[0]) {
        b.put(8, 0x00);
        b.put(bps, x[0] as u64);
        return;
    }
    let verbatim_bits = 8 + u64::from(bps) * n as u64;
    let mut best_bits = verbatim_bits;
    let mut best: Option<(usize, u32, bool, Vec<i64>)> = None;

    for order in 0..=4usize {
        if order > n {
            break;
        }
        let Some(res) = fixed_residual(x, order) else { continue };
        let count = (n - order) as u64;
        if count == 0 {
            continue;
        }
        // Single partition (porder = 0) with optimal Rice parameter k
        let mut best_k = 0u32;
        let mut best_wide = false;
        let mut best_res_bits = u64::MAX;
        for k in 0..24u32 {
            let mut sum_q = 0u64;
            for &r in &res[order..] {
                sum_q += zigzag(r) >> k;
            }
            let wide = k >= 15;
            let header = if wide { 2 + 4 + 5 } else { 2 + 4 + 4 };
            let bits = header + count * (u64::from(k) + 1) + sum_q;
            if bits < best_res_bits {
                best_res_bits = bits;
                best_k = k;
                best_wide = wide;
            }
        }
        let total = 8 + u64::from(bps) * order as u64 + best_res_bits;
        if total < best_bits {
            best_bits = total;
            best = Some((order, best_k, best_wide, res));
        }
    }

    let Some((order, k, wide, res)) = best else {
        // Verbatim
        b.put(8, 0x02);
        for &v in x {
            b.put(bps, v as u64);
        }
        return;
    };

    // Fixed subframe header: 0 + type (001000..001100 = 8 + order) + wasted=0
    b.put(8, (8 + order as u64) << 1);
    for &v in &x[..order] {
        b.put(bps, v as u64);
    }
    // Residual: method (0 = 4-bit, 1 = 5-bit), partition order = 0, Rice parameter k
    b.put(2, u64::from(wide));
    b.put(4, 0);
    b.put(if wide { 5 } else { 4 }, u64::from(k));
    for &r in &res[order..] {
        let u = zigzag(r);
        b.unary(u >> k);
        b.put(k, u);
    }
}

fn fixed_residual(x: &[i32], order: usize) -> Option<Vec<i64>> {
    let n = x.len();
    let mut cur: Vec<i64> = x.iter().map(|&v| i64::from(v)).collect();
    for o in 1..=order {
        for i in (o..n).rev() {
            cur[i] -= cur[i - 1];
        }
    }
    if cur[order..].iter().any(|v| v.abs() >= (1 << 30)) {
        return None;
    }
    let _ = flac::MAX_BLOCK;
    Some(cur)
}

fn zigzag(v: i64) -> u64 {
    ((v << 1) ^ (v >> 63)) as u64
}
