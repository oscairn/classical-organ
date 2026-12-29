// SPDX-License-Identifier: AGPL-3.0-or-later
//! Disk streaming integration tests through the CLAP plugin: per-sample RAM fast path (zero wakes for short
//! samples/loops), small-bank streaming for long samples, > 128 MiB model loading & streaming, and accurate
//! `oscairn.memory` reporting.
mod common;
use std::collections::HashMap;
use std::ffi::{c_char, c_void, CStr};
use std::path::{Path, PathBuf};
use std::ptr::null;
use std::sync::Mutex;

use classical_organ_convert::pack::PackBuilder;
use classical_organ_core::document::FORMAT;
use classical_organ_core::Engine;
use common::{choose, item, off, on, peak, play, sha, BLOCK, RATE};
use oscairn_classical_organ::clap_entry;
use oscairn_plugin::clap_sys::entry::clap_plugin_entry;
use oscairn_plugin::clap_sys::ext::params::CLAP_EXT_PARAMS;
use oscairn_plugin::clap_sys::ext::state::{clap_host_state, CLAP_EXT_STATE};
use oscairn_plugin::clap_sys::factory::plugin_factory::*;
use oscairn_plugin::clap_sys::host::clap_host;
use oscairn_plugin::clap_sys::plugin::{clap_plugin, clap_plugin_descriptor};
use oscairn_plugin::clap_sys::process::CLAP_PROCESS_SLEEP;
use oscairn_plugin::sys;
use oscairn_plugin::testing::Harness;

type PackEntry = (PathBuf, u64, u64, u64);
/// Multi-sample pack resolver for this integration test binary.
static PACKS: Mutex<Option<HashMap<String, PackEntry>>> = Mutex::new(None);

fn put_c(text: &str, field: &mut [c_char]) {
    assert!(text.len() < field.len());
    field.iter_mut().zip(text.bytes()).for_each(|(c, b)| *c = b as c_char);
}
fn get_c(field: &[c_char]) -> String {
    field.iter().take_while(|c| **c != 0).map(|c| *c as u8 as char).collect()
}

unsafe extern "C" fn resolve_sample(
    _: *const clap_host,
    r: *const sys::oscairn_asset_ref,
    path: *mut c_char,
    capacity: u32,
    at: *mut sys::oscairn_sample_location,
    message: *mut c_char,
    message_capacity: u32,
) -> bool {
    // SAFETY: the plugin's reference and output buffers of the capacities it reports.
    let (r, path, at, message) = unsafe {
        (
            &*r,
            std::slice::from_raw_parts_mut(path, capacity as usize),
            &mut *at,
            std::slice::from_raw_parts_mut(message, message_capacity as usize),
        )
    };
    let wanted = get_c(&r.path);
    let guard = PACKS.lock().unwrap();
    if let Some((pack, offset, length, preload)) = guard.as_ref().and_then(|m| m.get(&wanted)) {
        put_c(pack.to_str().unwrap(), path);
        *at = sys::oscairn_sample_location { offset: *offset, length: *length, preload: *preload };
        true
    } else {
        put_c("not installed", message);
        false
    }
}

static ASSETS: sys::oscairn_host_assets = sys::oscairn_host_assets {
    resolve: None,
    library_root: None,
    create: None,
    resolve_sample: Some(resolve_sample),
    item_count: None,
    item_get: None,
};
unsafe extern "C" fn mark_dirty(_: *const clap_host) {}
static STATE: clap_host_state = clap_host_state { mark_dirty: Some(mark_dirty) };

fn sdk(h: *const clap_host) -> &'static clap_host {
    // SAFETY: `create` sets `host_data` to the SDK's host, which outlives the plugin.
    unsafe { &*(*h).host_data.cast::<clap_host>() }
}
unsafe extern "C" fn rescan(h: *const clap_host, flags: u32) {
    // SAFETY: the SDK's host and params extension.
    unsafe {
        let table = (sdk(h).get_extension.unwrap())(sdk(h), CLAP_EXT_PARAMS.as_ptr());
        let table = &*table.cast::<oscairn_plugin::clap_sys::ext::params::clap_host_params>();
        (table.rescan.unwrap())(sdk(h), flags);
    }
}
static PARAMS: oscairn_plugin::clap_sys::ext::params::clap_host_params =
    oscairn_plugin::clap_sys::ext::params::clap_host_params { rescan: Some(rescan), clear: None, request_flush: None };
unsafe extern "C" fn extension(_: *const clap_host, id: *const c_char) -> *const c_void {
    // SAFETY: NUL-terminated extension id.
    let name = unsafe { CStr::from_ptr(id) };
    if name.to_bytes_with_nul() == sys::OSCAIRN_EXT_ASSETS {
        std::ptr::from_ref(&ASSETS).cast()
    } else if name == CLAP_EXT_STATE {
        std::ptr::from_ref(&STATE).cast()
    } else if name == CLAP_EXT_PARAMS {
        std::ptr::from_ref(&PARAMS).cast()
    } else {
        null()
    }
}
unsafe extern "C" fn request(h: *const clap_host) {
    // SAFETY: SDK host.
    unsafe { (sdk(h).request_process.unwrap())(sdk(h)) }
}
unsafe extern "C" fn callback(h: *const clap_host) {
    // SAFETY: SDK host.
    unsafe { (sdk(h).request_callback.unwrap())(sdk(h)) }
}
fn inner_factory() -> &'static clap_plugin_factory {
    // SAFETY: plugin entry and factory id.
    unsafe { &*(clap_entry.get_factory.unwrap())(CLAP_PLUGIN_FACTORY_ID.as_ptr()).cast() }
}
unsafe extern "C" fn count(_: *const clap_plugin_factory) -> u32 {
    1
}
unsafe extern "C" fn descriptor(_: *const clap_plugin_factory, i: u32) -> *const clap_plugin_descriptor {
    // SAFETY: plugin factory.
    unsafe { (inner_factory().get_plugin_descriptor.unwrap())(inner_factory(), i) }
}
unsafe extern "C" fn create(
    _: *const clap_plugin_factory,
    host: *const clap_host,
    id: *const c_char,
) -> *const clap_plugin {
    // SAFETY: SDK host.
    let between = clap_host {
        host_data: host.cast_mut().cast(),
        get_extension: Some(extension),
        request_process: Some(request),
        request_callback: Some(callback),
        ..unsafe { *host }
    };
    // SAFETY: plugin factory.
    unsafe { (inner_factory().create_plugin.unwrap())(inner_factory(), Box::leak(Box::new(between)), id) }
}
static FACTORY: clap_plugin_factory = clap_plugin_factory {
    get_plugin_count: Some(count),
    get_plugin_descriptor: Some(descriptor),
    create_plugin: Some(create),
};
unsafe extern "C" fn get_factory(_: *const c_char) -> *const c_void {
    std::ptr::from_ref(&FACTORY).cast()
}
unsafe extern "C" fn init(path: *const c_char) -> bool {
    // SAFETY: plugin entry.
    unsafe { (clap_entry.init.unwrap())(path) }
}
static ENTRY: clap_plugin_entry = clap_plugin_entry {
    clap_version: oscairn_plugin::CLAP_VERSION,
    init: Some(init),
    deinit: None,
    get_factory: Some(get_factory),
};

fn stream_plugin() -> Harness {
    Harness::new(&ENTRY, c"org.oscairn.classical-organ", RATE, 1024).unwrap()
}

fn memory_of(p: &Harness) -> sys::oscairn_memory {
    // SAFETY: `oscairn.memory` extension table.
    let table = unsafe { p.extension::<sys::oscairn_plugin_memory>(sys::OSCAIRN_EXT_MEMORY) }.unwrap();
    let mut out = sys::oscairn_memory::default();
    // SAFETY: plugin call on main thread.
    assert!(unsafe { table.estimate.unwrap()(p.plugin(), RATE, BLOCK as u32, &mut out) });
    out
}

fn register_pack(path: &Path) -> Vec<String> {
    let pack = oscairn_sample_io::Pack::open(path).unwrap();
    // Read offsets from the pack trailer directly via `samplepack` so every sample resolves at its exact offset.
    let bytes = std::fs::read(path).unwrap();
    let parsed = samplepack::pack::Pack::open(&bytes).unwrap();
    let mut map = HashMap::new();
    let mut ids = Vec::new();
    for entry in parsed.entries() {
        let hex = oscairn_sample_io::loader::hex(&entry.id);
        map.insert(format!("sample:{hex}"), (path.to_path_buf(), entry.offset, entry.length, entry.preload));
        ids.push(hex);
    }
    drop(pack);
    *PACKS.lock().unwrap() = Some(map);
    ids
}

fn play_streamed(
    p: &mut Harness,
    frames: usize,
    events: &[oscairn_plugin::testing::Send],
) -> (Vec<f32>, Vec<(i32, usize)>, i32) {
    // Pace rendering in 1024-frame chunks (~21 ms of audio at 48 kHz) with a brief yield between chunks so the
    // background disk thread can refill the 4096-frame ring reliably even in unthrottled release builds on busy CI runners.
    const CHUNK: usize = 1024;
    let mut out = Vec::with_capacity(frames);
    let mut ended = Vec::new();
    let mut status = -1;
    let mut pending = events;
    while out.len() < frames {
        let want = CHUNK.min(frames - out.len());
        let offset = out.len();
        let (chunk, chunk_ended, chunk_status) = play(p, want, pending);
        out.extend_from_slice(&chunk);
        ended.extend(chunk_ended.into_iter().map(|(id, t)| (id, t + offset)));
        status = chunk_status;
        pending = &[];
        if out.len() < frames {
            std::thread::sleep(std::time::Duration::from_millis(4));
        }
    }
    (out, ended, status)
}

#[test]
fn per_sample_fast_path_and_over_128_mib_bank_streaming() {
    // 1. Short samples & loops inside preload (<= 250 ms): 100% RAM-resident with ZERO disk-thread wakeups.
    let sweep = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/sweep.osp");
    let sweep_ids = register_pack(&sweep);
    let small_doc = format!(
        r#"{{"format":"{FORMAT}","version":1,"info":{{"id": "test.small-ram","name":"Small RAM"}},
        "chests":[{{"id":"c","capacity":400,"supply":2000}}],
        "divisions":[{{"id":"d","name":"Great","channel":1}}],
        "ranks":[{{"id":"r","source":"sampled","footage":8,"low":60,"high":60,"chest":"c","pipes":[{{"key":60,
          "attacks":[{{"sample":"{}","loops":[[2000,9000]]}}],
          "releases":[{{"sample":"{}","start":29000}}]}}]}}],
        "stops":[{{"slot":0,"id":"s","name":"Flauto 8'","division":"d","ranks":[{{"rank":"r"}}]}}],"initial":["s"]}}"#,
        sweep_ids[0], sweep_ids[0]
    );
    let mut p = stream_plugin();
    let wakes_before = oscairn_sample_io::hooks::wakes();
    choose(&p, Some(&item("small-ram", &sha('1'), &small_doc))).unwrap();
    let mem_small = memory_of(&p);
    assert_eq!(mem_small.context_bytes, Engine::CONTEXT_BYTES as u64, "short-only bank must not allocate stream pool");
    let (sound, ..) = play(&mut p, 48_000, &[on(1, 60)]);
    assert!(peak(&sound[24_000..]) > 0.01);
    let (_, ended, status) = play(&mut p, 9600, &[off(1, 60)]);
    assert_eq!((ended.len(), status), (1, CLAP_PROCESS_SLEEP));
    assert_eq!(oscairn_sample_io::hooks::wakes(), wakes_before, "short-only bank must have zero disk-thread wakeups");

    // 2. Small bank (< 1 MiB decoded PCM) with a long loop (> MAX_LOOP_BODY) and long release (> preload):
    //    streams automatically per-sample regardless of small total bank size.
    let mut small_stream_builder = PackBuilder::new("small-stream-test");
    let mut attack_pcm = Vec::with_capacity(64_000 * 2);
    for i in 0..64_000 {
        let s = (14000.0 * (std::f64::consts::TAU * 480.0 * i as f64 / 48000.0).sin()) as i16;
        attack_pcm.push(s);
        attack_pcm.push(s);
    }
    let mut release_pcm = Vec::with_capacity(24_000 * 2);
    for i in 0..24_000 {
        let s = (9000.0 * (std::f64::consts::TAU * 240.0 * i as f64 / 48000.0).sin()) as i16;
        release_pcm.push(s);
        release_pcm.push(s);
    }
    let small_attack_id = small_stream_builder.add(&attack_pcm, 2, 48000).unwrap();
    let small_release_id = small_stream_builder.add(&release_pcm, 2, 48000).unwrap();
    assert!(small_stream_builder.pcm_bytes() < (1 << 20));
    let small_stream_pack =
        Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("small-stream-organ-{}.osp", std::process::id()));
    small_stream_builder.write_to(&small_stream_pack).unwrap();
    register_pack(&small_stream_pack);

    let small_stream_doc = format!(
        r#"{{"format":"{FORMAT}","version":1,"info":{{"id": "test.small-stream","name":"Small Stream"}},
        "chests":[{{"id":"c","capacity":100000,"supply":1000000}}],
        "divisions":[{{"id":"d","name":"Great","channel":1}}],
        "ranks":[{{"id":"r","source":"sampled","footage":8,"low":60,"high":60,"chest":"c","pipes":[
          {{"key":60,"attacks":[{{"sample":"{small_attack_id}","loops":[[12000,40000]]}}],"releases":[{{"sample":"{small_release_id}"}}]}}
        ]}}],
        "stops":[{{"slot":0,"id":"s","name":"Principal 8'","division":"d","ranks":[{{"rank":"r"}}]}}],"initial":["s"]}}"#
    );
    choose(&p, Some(&item("small-stream", &sha('3'), &small_stream_doc))).unwrap();
    p.main_thread();
    let mem_small_stream = memory_of(&p);
    let expected_stream_ctx = (Engine::CONTEXT_BYTES
        + Engine::stream_context_bytes(oscairn_sample_io::default_ring_budget(256, 2048)))
        as u64;
    assert_eq!(
        mem_small_stream.context_bytes, expected_stream_ctx,
        "small bank with long samples must stream automatically and report exact ring pool bytes"
    );
    let (sound, ..) = play_streamed(&mut p, 48_000, &[on(1, 60)]);
    let last_nonzero = sound.iter().rposition(|&x| x.abs() > 1e-4).unwrap_or(0);
    assert!(
        peak(&sound[30_000..]) > 0.1,
        "small-bank streamed pipe loop must keep sounding past preload head (head={:.4}, mid={:.4}, tail={:.4}, last_nonzero={last_nonzero}, wakes={})",
        peak(&sound[..12_000]),
        peak(&sound[12_000..24_000]),
        peak(&sound[30_000..]),
        oscairn_sample_io::hooks::wakes() - wakes_before,
    );
    let (tail, ended, status) = play_streamed(&mut p, 30_000, &[off(1, 60)]);
    assert!(
        peak(&tail[14_000..20_000]) > 0.05,
        "small-bank streamed release tail must keep sounding past preload head"
    );
    assert_eq!((ended.len(), status), (1, CLAP_PROCESS_SLEEP));
    assert!(oscairn_sample_io::hooks::wakes() > wakes_before, "small-bank streamed sample must wake disk thread");

    // 3. Large bank (> 128 MiB decoded PCM): lifts the old 128 MiB cap, preloads only ~250 ms heads,
    //    streams pipe loops (> MAX_LOOP_BODY) and release tails via `oscairn-sample-io`, and reports accurate memory.
    let mut builder = PackBuilder::new("large-organ-test");
    // 1 playable stereo pipe with real tone (64,000 frames) + 1 playable stereo release (24,000 frames = 0.5 s)
    // + 34 distinct constant-value stereo samples of 1,000,000 frames each (4 MiB PCM each = 136 MiB total > 128 MiB!).
    // Constant FLAC blocks compress to ~12 bytes each so the whole > 136 MiB pack builds in milliseconds!
    let attack_id = builder.add(&attack_pcm, 2, 48000).unwrap();
    let release_id = builder.add(&release_pcm, 2, 48000).unwrap();
    let mut filler_ids = Vec::new();
    let mut filler = vec![0i16; 1_000_000 * 2];
    for k in 1..=34i16 {
        filler.fill(k);
        filler_ids.push(builder.add(&filler, 2, 48000).unwrap());
    }
    assert!(builder.pcm_bytes() > (128 << 20), "pack must exceed 128 MiB PCM, got {}", builder.pcm_bytes());

    let large_pack = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("large-organ-{}.osp", std::process::id()));
    builder.write_to(&large_pack).unwrap();
    register_pack(&large_pack);

    let mut pipes_json = format!(
        r#"{{"key":60,"attacks":[{{"sample":"{attack_id}","loops":[[12000,40000]]}}],"releases":[{{"sample":"{release_id}"}}]}}"#
    );
    for (idx, fid) in filler_ids.iter().enumerate() {
        let key = 61 + idx;
        pipes_json.push_str(&format!(r#",{{"key":{key},"attacks":[{{"sample":"{fid}","loops":[[12000,40000]]}}]}}"#));
    }
    let large_doc = format!(
        r#"{{"format":"{FORMAT}","version":1,"info":{{"id": "test.large-organ","name":"Large Organ"}},
        "chests":[{{"id":"c","capacity":100000,"supply":1000000}}],
        "divisions":[{{"id":"d","name":"Great","channel":1}}],
        "ranks":[{{"id":"r","source":"sampled","footage":8,"low":60,"high":{},"chest":"c","pipes":[{pipes_json}]}}],
        "stops":[{{"slot":0,"id":"s","name":"Principal 8'","division":"d","ranks":[{{"rank":"r"}}]}}],"initial":["s"]}}"#,
        60 + filler_ids.len()
    );

    choose(&p, Some(&item("large-organ", &sha('2'), &large_doc))).unwrap();
    p.main_thread();

    let mem_large = memory_of(&p);
    assert_eq!(
        mem_large.context_bytes, expected_stream_ctx,
        "streaming organ must report exact stream context bytes for configured ring budget"
    );
    // 36 regions * ~12,000 frames * 4 bytes ≈ 1.7 MiB preloaded, far below the 136+ MiB total PCM!
    assert!(
        mem_large.asset_bytes < (8 << 20),
        "expected only ~250 ms heads in RAM (< 8 MiB), got {} bytes",
        mem_large.asset_bytes
    );

    // Sustain key 60 well past the 250 ms preload head (12,000 frames) into the streamed loop,
    // then release into the streamed release tail (24,000 frames).
    let (sound, ..) = play_streamed(&mut p, 48_000, &[on(1, 60)]);
    assert!(peak(&sound[30_000..]) > 0.1, "streamed pipe loop must keep sounding past preload head");
    let (tail, ended, status) = play_streamed(&mut p, 30_000, &[off(1, 60)]);
    assert!(peak(&tail[14_000..20_000]) > 0.05, "streamed release tail must keep sounding past preload head");
    assert_eq!((ended.len(), status), (1, CLAP_PROCESS_SLEEP));
    assert!(oscairn_sample_io::hooks::wakes() > wakes_before, "streamed bank must wake disk thread");

    // Cleanly retire streaming engine back to built-in modeled organ.
    choose(&p, None).unwrap();
    play(&mut p, BLOCK * 4, &[]);
    p.main_thread();
}
