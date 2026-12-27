// SPDX-License-Identifier: AGPL-3.0-or-later
//! The SDK's test host, with what it lacks put between: `oscairn.assets` with items and a sample pack, `clap.state`.
#![allow(dead_code)]
use std::cell::{Cell, RefCell};
use std::ffi::{c_char, c_void, CStr, CString};
use std::path::{Path, PathBuf};
use std::ptr::null;

use classical_organ_core::document::{BUILT_IN, FORMAT};
use oscairn_classical_organ::clap_entry;
use oscairn_plugin::clap_sys::entry::clap_plugin_entry;
use oscairn_plugin::clap_sys::ext::params::{clap_plugin_params, CLAP_EXT_PARAMS};
use oscairn_plugin::clap_sys::ext::state::{clap_host_state, CLAP_EXT_STATE};
use oscairn_plugin::clap_sys::factory::plugin_factory::*;
use oscairn_plugin::clap_sys::host::clap_host;
use oscairn_plugin::clap_sys::plugin::{clap_plugin, clap_plugin_descriptor};
use oscairn_plugin::sys;
use oscairn_plugin::testing::{Harness, Send};

pub const RATE: f64 = 48000.0;
pub const BLOCK: usize = 128;

thread_local! {
    /// The items this thread's host lists.
    pub static ITEMS: RefCell<Vec<sys::oscairn_item>> = const { RefCell::new(Vec::new()) };
    /// The one sample it has: its id and its pack.
    pub static SAMPLE: RefCell<Option<(String, PathBuf)>> = const { RefCell::new(None) };
    pub static DIRTY: Cell<u32> = const { Cell::new(0) };
    /// The feeds the plugin said changed, a bit each.
    pub static FED: Cell<u32> = const { Cell::new(0) };
    /// The plugin made last, which a rescan reads at once, as a host does.
    static PLUGIN: Cell<*const clap_plugin> = const { Cell::new(null()) };
}

fn put(text: &str, field: &mut [c_char]) {
    assert!(text.len() < field.len());
    field.iter_mut().zip(text.bytes()).for_each(|(c, b)| *c = b as c_char);
}
pub fn get(field: &[c_char]) -> String {
    field.iter().take_while(|c| **c != 0).map(|c| *c as u8 as char).collect()
}

unsafe extern "C" fn item_count(_: *const clap_host, type_: *const c_char, max: u32) -> u32 {
    // SAFETY: the plugin's NUL-terminated type.
    assert_eq!((unsafe { CStr::from_ptr(type_) }.to_str(), max), (Ok(FORMAT), 1));
    ITEMS.with_borrow(|items| items.len() as u32)
}
unsafe extern "C" fn item_get(_: *const clap_host, index: u32, out: *mut sys::oscairn_item) -> bool {
    // SAFETY: the plugin's structure to fill.
    ITEMS.with_borrow(|items| items.get(index as usize).map(|i| unsafe { *out = *i }).is_some())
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
    // SAFETY: the plugin's reference, fields and buffers of the sizes it says.
    let (r, path, at, message) = unsafe {
        let path = std::slice::from_raw_parts_mut(path, capacity as usize);
        (&*r, path, &mut *at, std::slice::from_raw_parts_mut(message, message_capacity as usize))
    };
    SAMPLE.with_borrow(|sample| match sample {
        Some((id, pack)) if get(&r.path) == format!("sample:{id}") => {
            put(pack.to_str().unwrap(), path);
            // where a pack's first record is; no length: the plugin looks it up
            *at = sys::oscairn_sample_location { offset: 4096, length: 0, preload: 0 };
            true
        }
        _ => {
            put("not installed", message);
            false
        }
    })
}
static ASSETS: sys::oscairn_host_assets = sys::oscairn_host_assets {
    resolve: None,
    library_root: None,
    create: None,
    resolve_sample: Some(resolve_sample),
    item_count: Some(item_count),
    item_get: Some(item_get),
};
unsafe extern "C" fn mark_dirty(_: *const clap_host) {
    DIRTY.set(DIRTY.get() + 1);
}
static STATE: clap_host_state = clap_host_state { mark_dirty: Some(mark_dirty) };

/// `oscairn.widget-data`, the plugin's side and the host's, which the SDK does not have yet.
#[repr(C)]
pub struct FeedInfo {
    pub id: u32,
    pub name: [c_char; 64],
    pub max_length: u32,
    pub follows: u32,
}
#[repr(C)]
pub struct FeedTable {
    pub count: unsafe extern "C" fn(*const clap_plugin) -> u32,
    pub info: unsafe extern "C" fn(*const clap_plugin, u32, *mut FeedInfo) -> bool,
    pub read: unsafe extern "C" fn(*const clap_plugin, u32, *mut f32, u32) -> u32,
}
unsafe extern "C" fn feed_changed(_: *const clap_host, feed: u32) {
    FED.set(FED.get() | 1 << feed);
}
static WIDGET_DATA: unsafe extern "C" fn(*const clap_host, u32) = feed_changed;

/// The SDK's host, which the host between goes to for the rest.
fn sdk(h: *const clap_host) -> &'static clap_host {
    // SAFETY: a host `create` made, whose data is the SDK's host, which outlives the plugin.
    unsafe { &*(*h).host_data.cast::<clap_host>() }
}
unsafe extern "C" fn extension(_: *const clap_host, id: *const c_char) -> *const c_void {
    // SAFETY: the plugin's NUL-terminated id.
    let name = unsafe { CStr::from_ptr(id) };
    if name.to_bytes_with_nul() == sys::OSCAIRN_EXT_ASSETS {
        std::ptr::from_ref(&ASSETS).cast()
    } else if name == CLAP_EXT_STATE {
        std::ptr::from_ref(&STATE).cast()
    } else if name == CLAP_EXT_PARAMS {
        std::ptr::from_ref(&PARAMS).cast()
    } else if name == c"oscairn.widget-data/draft-1" {
        std::ptr::from_ref(&WIDGET_DATA).cast()
    } else {
        null()
    }
}
unsafe extern "C" fn rescan(h: *const clap_host, flags: u32) {
    // SAFETY: the SDK's host and its table.
    unsafe {
        let table = (sdk(h).get_extension.unwrap())(sdk(h), CLAP_EXT_PARAMS.as_ptr());
        let table = &*table.cast::<oscairn_plugin::clap_sys::ext::params::clap_host_params>();
        (table.rescan.unwrap())(sdk(h), flags);
        let p = PLUGIN.get();
        let params = &*((*p).get_extension.unwrap())(p, CLAP_EXT_PARAMS.as_ptr()).cast::<clap_plugin_params>();
        let mut info = std::mem::zeroed();
        assert!((0..(params.count.unwrap())(p)).all(|i| (params.get_info.unwrap())(p, i, &mut info)));
    }
}
static PARAMS: oscairn_plugin::clap_sys::ext::params::clap_host_params =
    oscairn_plugin::clap_sys::ext::params::clap_host_params { rescan: Some(rescan), clear: None, request_flush: None };
unsafe extern "C" fn request(h: *const clap_host) {
    // SAFETY: the SDK's host.
    unsafe { (sdk(h).request_process.unwrap())(sdk(h)) }
}
unsafe extern "C" fn callback(h: *const clap_host) {
    // SAFETY: the SDK's host.
    unsafe { (sdk(h).request_callback.unwrap())(sdk(h)) }
}

fn factory() -> &'static clap_plugin_factory {
    // SAFETY: the plugin's entry, and the type its factory id gives.
    unsafe { &*(clap_entry.get_factory.unwrap())(CLAP_PLUGIN_FACTORY_ID.as_ptr()).cast() }
}
unsafe extern "C" fn count(_: *const clap_plugin_factory) -> u32 {
    1
}
unsafe extern "C" fn descriptor(_: *const clap_plugin_factory, i: u32) -> *const clap_plugin_descriptor {
    // SAFETY: the plugin's factory.
    unsafe { (factory().get_plugin_descriptor.unwrap())(factory(), i) }
}
unsafe extern "C" fn create(
    _: *const clap_plugin_factory,
    host: *const clap_host,
    id: *const c_char,
) -> *const clap_plugin {
    // SAFETY: the SDK's host.
    let between = clap_host {
        host_data: host.cast_mut().cast(),
        get_extension: Some(extension),
        request_process: Some(request),
        request_callback: Some(callback),
        ..unsafe { *host }
    };
    // leaked: it lives as long as any plugin of the test
    // SAFETY: the plugin's factory, as a host calls it.
    let p = unsafe { (factory().create_plugin.unwrap())(factory(), Box::leak(Box::new(between)), id) };
    PLUGIN.set(p);
    p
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
    // SAFETY: the SDK's call, passed on.
    unsafe { (clap_entry.init.unwrap())(path) }
}
static ENTRY: clap_plugin_entry = clap_plugin_entry {
    clap_version: oscairn_plugin::CLAP_VERSION,
    init: Some(init),
    deinit: None,
    get_factory: Some(get_factory),
};

pub fn plugin_at_rate(rate: f64) -> Result<Harness, String> {
    Harness::new(&ENTRY, c"org.oscairn.classical-organ", rate, 1024)
}

pub fn plugin() -> Harness {
    plugin_at_rate(RATE).unwrap()
}

/// A model document in a folder of its own, as an item the host lists.
pub fn item(name: &str, sha256: &str, document: &str) -> sys::oscairn_item {
    let folder = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("{name}-{}.oorgan-model", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let path = folder.join("model.json");
    std::fs::write(&path, document).unwrap();
    let id = document.split("\"id\": \"").nth(1).unwrap().split('"').next().unwrap();
    let mut item = sys::oscairn_item { version: 1, ..Default::default() };
    put(FORMAT, &mut item.type_);
    put(id, &mut item.id);
    put(name, &mut item.name);
    put(sha256, &mut item.sha256);
    put(path.to_str().unwrap(), &mut item.path);
    item
}
/// The built-in organ under another id, its first stop under another name and with the last slot, so the last of the
/// Great's.
pub fn other_organ() -> String {
    let text = BUILT_IN.replace("org.oscairn.classical-organ.oscairn", "test.other").replace(
        r#""slot": 0, "id": "gt-principal-8", "name": "Principal 8'""#,
        r#""slot": 100, "id": "gt-principal-8", "name": "Montre 8'""#,
    );
    assert!(text.contains("Montre 8'") && text.contains("test.other"));
    text
}
pub fn sha(digit: char) -> String {
    digit.to_string().repeat(64)
}

/// Chooses `item` for `picker` as items of `type_`; Err: the message.
pub fn choose_for(p: &Harness, picker: &CStr, type_: &str, item: Option<&sys::oscairn_item>) -> Result<(), String> {
    // SAFETY: the extension's own table type.
    let choice = unsafe { p.extension::<sys::oscairn_plugin_item_choice>(sys::OSCAIRN_EXT_ITEM_CHOICE) }.unwrap();
    let type_ = CString::new(type_).unwrap();
    let mut message = [0 as c_char; 256];
    let item = item.map_or(null(), std::ptr::from_ref);
    // SAFETY: the plugin's function with live arguments, on this (the main) thread.
    let ok = unsafe {
        (choice.set_item.unwrap())(p.plugin(), picker.as_ptr(), type_.as_ptr(), item, message.as_mut_ptr(), 256)
    };
    if ok {
        Ok(())
    } else {
        Err(get(&message))
    }
}
pub fn choose(p: &Harness, item: Option<&sys::oscairn_item>) -> Result<(), String> {
    choose_for(p, c"model", FORMAT, item)
}
pub fn chosen(p: &Harness) -> Option<(String, String)> {
    // SAFETY: the extension's own table type.
    let choice = unsafe { p.extension::<sys::oscairn_plugin_item_choice>(sys::OSCAIRN_EXT_ITEM_CHOICE) }.unwrap();
    let (mut id, mut sha256) = ([0 as c_char; 65], [0 as c_char; 65]);
    // SAFETY: as in `choose_for`.
    let ok = unsafe { (choice.get_item.unwrap())(p.plugin(), c"model".as_ptr(), id.as_mut_ptr(), sha256.as_mut_ptr()) };
    ok.then(|| (get(&id), get(&sha256)))
}

pub fn name(p: &Harness, id: u32) -> (String, String) {
    let info = p.param_info(id).unwrap();
    (get(&info.name), get(&info.module))
}
pub fn value(p: &Harness, id: u32) -> f64 {
    // SAFETY: the params extension's table type.
    let params = unsafe { p.extension::<clap_plugin_params>(CLAP_EXT_PARAMS.to_bytes_with_nul()) }.unwrap();
    let mut v = f64::NAN;
    // SAFETY: the plugin's function and our value.
    assert!(unsafe { (params.get_value.unwrap())(p.plugin(), id, &mut v) });
    v
}

/// What each asset the state needs is called.
pub fn assets(p: &Harness) -> Vec<String> {
    // SAFETY: the extension's own table type.
    let table = unsafe { p.extension::<sys::oscairn_plugin_asset_dependencies>(sys::OSCAIRN_EXT_ASSET_DEPENDENCIES) };
    let table = table.unwrap();
    // SAFETY: the plugin's functions and our structure.
    unsafe {
        (0..(table.count.unwrap())(p.plugin()))
            .map(|i| {
                let mut r = sys::oscairn_asset_ref::default();
                assert!((table.get.unwrap())(p.plugin(), i, &mut r) && (table.optional.unwrap())(p.plugin(), i));
                get(&r.path)
            })
            .collect()
    }
}

/// `frames` samples in blocks, the events in the first: the sound's left side, the notes ended with their samples, and
/// the last block's status.
pub fn play(p: &mut Harness, frames: usize, events: &[Send]) -> (Vec<f32>, Vec<(i32, usize)>, i32) {
    let (mut sound, mut ended, mut status) = (Vec::new(), Vec::new(), -1);
    let mut events = events;
    while sound.len() < frames {
        let mut out = [vec![0.0; BLOCK], vec![0.0; BLOCK]];
        let (s, ends) = p.process(&mut [], &mut out, events);
        ended.extend(ends.iter().map(|e| (e.id, sound.len() + e.time as usize)));
        (status, events) = (s, &[]);
        assert!(out.iter().flatten().all(|x| x.is_finite()));
        sound.extend(&out[0]);
    }
    (sound, ended, status)
}
pub fn on(id: i32, key: i16) -> Send {
    Send::NoteOn { time: 0, id, key, velocity: 0.8 }
}
pub fn off(id: i32, key: i16) -> Send {
    Send::NoteOff { time: 0, id, key }
}
pub fn peak(x: &[f32]) -> f32 {
    x.iter().fold(0.0, |m, x| m.max(x.abs()))
}
