// SPDX-License-Identifier: AGPL-3.0-or-later
//! What the SDK this plugin is pinned to does not offer yet, put around the plugin it makes: the host's model picker
//! (`oscairn.item-choice`) and parameter names that follow the model. The host gets a copy of the SDK's plugin table with
//! the same `plugin_data`, so that every call not replaced here goes to the SDK as it is.
// shortcut: goes when the SDK has both; then the plugin implements them itself.
use std::ffi::{c_char, c_void, CStr};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::ptr::{null, null_mut};
use std::sync::atomic::Ordering;
use std::sync::Arc;

use classical_organ_core::document::FORMAT;
use classical_organ_core::Organ;
use oscairn_plugin::clap_sys::events::*;
use oscairn_plugin::clap_sys::ext::log::CLAP_LOG_ERROR;
use oscairn_plugin::clap_sys::ext::params::*;
use oscairn_plugin::clap_sys::ext::state::*;
use oscairn_plugin::clap_sys::factory::plugin_factory::*;
use oscairn_plugin::clap_sys::host::clap_host;
use oscairn_plugin::clap_sys::id::clap_id;
use oscairn_plugin::clap_sys::plugin::*;
use oscairn_plugin::clap_sys::stream::clap_istream;
use oscairn_plugin::{sys, Class, Factory};

use crate::host::{put, Host};
use crate::model::{Listed, Model};
use crate::params::{self, Slot, TABLE};
use crate::plugin::{ClassicalOrgan, MADE};
use crate::shared::Shared;
use crate::tabs::{self, FeedInfo, PluginWidgetData, OSCAIRN_EXT_WIDGET_DATA};

/// The layout's `item-picker` (Layouts/classical-organ.json). Saved choices name it, so it stays.
const PICKER: &CStr = c"model";

/// The SDK's factory, which makes the plugins inside the shells.
pub static INNER: Factory = Factory::new(&[Class::of::<ClassicalOrgan>()]);

fn inner() -> *const clap_plugin_factory {
    // SAFETY: a NUL-terminated id.
    unsafe { INNER.get(CLAP_PLUGIN_FACTORY_ID.as_ptr()) }.cast()
}

pub static FACTORY: clap_plugin_factory = clap_plugin_factory {
    get_plugin_count: Some(count),
    get_plugin_descriptor: Some(descriptor),
    create_plugin: Some(create),
};

unsafe extern "C" fn count(_: *const clap_plugin_factory) -> u32 {
    1
}

unsafe extern "C" fn descriptor(_: *const clap_plugin_factory, index: u32) -> *const clap_plugin_descriptor {
    // SAFETY: the SDK's own factory and function.
    unsafe { (*inner()).get_plugin_descriptor.map_or(null(), |f| f(inner(), index)) }
}

#[repr(C)]
struct Shell {
    /// First: the host's pointer to it is a pointer to the shell.
    raw: clap_plugin,
    /// The SDK's.
    plugin: *const clap_plugin,
    host: *const clap_host,
    /// From `init` on.
    shared: Option<Arc<Shared>>,
    params: clap_plugin_params,
    state: clap_plugin_state,
}

unsafe extern "C" fn create(
    _: *const clap_plugin_factory,
    host: *const clap_host,
    id: *const c_char,
) -> *const clap_plugin {
    // SAFETY: the SDK's own factory, with what the host gave this one.
    let plugin = unsafe { (*inner()).create_plugin.map_or(null(), |f| f(inner(), host, id)) };
    // SAFETY: the SDK's plugin, or null.
    let Some(table) = (unsafe { plugin.as_ref() }) else { return null() };
    let ask = |id: &CStr| {
        // SAFETY: the SDK's function, which answers before `init` too, and a NUL-terminated id.
        table.get_extension.map_or(null(), |f| unsafe { f(plugin, id.as_ptr()) })
    };
    // SAFETY: what CLAP gives for the two ids, of an SDK that has both for every plugin with parameters.
    let (Some(&params), Some(&state)) = (unsafe {
        (
            ask(CLAP_EXT_PARAMS).cast::<clap_plugin_params>().as_ref(),
            ask(CLAP_EXT_STATE).cast::<clap_plugin_state>().as_ref(),
        )
    }) else {
        if let Some(f) = table.destroy {
            // SAFETY: the SDK's plugin, just created and never initialized.
            unsafe { f(plugin) };
        }
        return null();
    };
    let shell = Shell {
        raw: clap_plugin {
            init: Some(init),
            destroy: Some(destroy),
            get_extension: Some(get_extension),
            on_main_thread: Some(on_main_thread),
            ..*table
        },
        plugin,
        host,
        shared: None,
        params: clap_plugin_params { get_info: Some(get_info), ..params },
        state: clap_plugin_state { load: Some(load), ..state },
    };
    Box::into_raw(Box::new(shell)).cast()
}

/// # Safety
/// `p` is a plugin [`create`] made, not yet destroyed, and `init` is not running.
unsafe fn shell<'a>(p: *const clap_plugin) -> &'a Shell {
    // SAFETY: the caller's; `raw` is the first field of a repr(C) Shell.
    unsafe { &*p.cast::<Shell>() }
}

/// `f`, with a panic kept from the host.
fn guarded<R>(fallback: R, f: impl FnOnce() -> R) -> R {
    catch_unwind(AssertUnwindSafe(f)).unwrap_or(fallback)
}

unsafe extern "C" fn init(p: *const clap_plugin) -> bool {
    if p.is_null() {
        return false;
    }
    // SAFETY: our plugin; the host makes no other call before this one returns (CLAP).
    let shell = unsafe { &mut *p.cast_mut().cast::<Shell>() };
    guarded(false, || {
        // SAFETY: the SDK's plugin and function.
        let made = unsafe { (*shell.plugin).init.is_some_and(|f| f(shell.plugin)) };
        let Some(shared) = MADE.take().filter(|_| made) else { return false };
        let _ = shared.host.set(Host::new(shell.host));
        shell.shared = Some(shared);
        true
    })
}

unsafe extern "C" fn destroy(p: *const clap_plugin) {
    if p.is_null() {
        return;
    }
    // SAFETY: our plugin, destroyed once (CLAP).
    let shell = unsafe { Box::from_raw(p.cast_mut().cast::<Shell>()) };
    // SAFETY: the SDK's plugin and function, as above.
    unsafe {
        if let Some(f) = (*shell.plugin).destroy {
            f(shell.plugin);
        }
    }
    guarded((), || drop(shell));
}

unsafe extern "C" fn get_extension(p: *const clap_plugin, id: *const c_char) -> *const c_void {
    if p.is_null() || id.is_null() {
        return null();
    }
    // SAFETY: our plugin, and the host's NUL-terminated id.
    let (shell, name) = unsafe { (shell(p), CStr::from_ptr(id)) };
    if name == CLAP_EXT_PARAMS {
        std::ptr::from_ref(&shell.params).cast()
    } else if name == CLAP_EXT_STATE {
        std::ptr::from_ref(&shell.state).cast()
    } else if name.to_bytes_with_nul() == sys::OSCAIRN_EXT_ITEM_CHOICE {
        std::ptr::from_ref(&ITEM_CHOICE).cast()
    } else if name == OSCAIRN_EXT_WIDGET_DATA {
        std::ptr::from_ref(&WIDGET_DATA).cast()
    } else {
        // SAFETY: the SDK's plugin and function.
        unsafe { (*shell.plugin).get_extension.map_or(null(), |f| f(shell.plugin, id)) }
    }
}

/// What the organ calls parameter `id` (None: it leaves the slot empty), and the module it is in; None for one that is
/// no slot.
fn names(organ: &Organ, id: u32) -> Option<(Option<&str>, String)> {
    let (name, module) = match params::slot(id)? {
        Slot::Stop(i) => {
            let stop = organ.stops.iter().find(|s| usize::from(s.slot) == i);
            let division = stop.map(|s| organ.divisions[usize::from(s.division)].name.replace('/', "-"));
            (stop.map(|s| &s.name), format!("Stops/{}", division.as_deref().unwrap_or("Unused")))
        }
        Slot::Coupler(i) => {
            (organ.couplers.iter().find(|c| usize::from(c.slot) == i).map(|c| &c.name), "Couplers".to_owned())
        }
        Slot::Tremulant(i) => {
            (organ.tremulants.iter().find(|t| usize::from(t.slot) == i).map(|t| &t.name), "Tremulants".to_owned())
        }
        Slot::Shoe(i) => (organ.enclosures.get(i).map(|e| &e.name), "Expression".to_owned()),
    };
    Some((name.map(String::as_str), module))
}

unsafe extern "C" fn get_info(p: *const clap_plugin, index: u32, info: *mut clap_param_info) -> bool {
    if p.is_null() || info.is_null() {
        return false;
    }
    // SAFETY: our plugin.
    let shell = unsafe { shell(p) };
    // SAFETY: the SDK has `get_info` (its table was copied from a static that does).
    let inner = unsafe { (*shell.plugin).get_extension.map(|f| f(shell.plugin, CLAP_EXT_PARAMS.as_ptr())) };
    let inner = inner.map(|t| t.cast::<clap_plugin_params>());
    // SAFETY: the SDK's table and function, the host's structure.
    if !inner.and_then(|t| unsafe { (*t).get_info }).is_some_and(|f| unsafe { f(p, index, info) }) {
        return false;
    }
    // SAFETY: the SDK filled it, so it is not null.
    let info = unsafe { &mut *info };
    guarded((), || {
        let Some(shared) = &shell.shared else { return };
        let organ = shared.main().model.organ.clone();
        if let Some((name, module)) = names(&organ, info.id) {
            put(&module, &mut info.module);
            match name {
                Some(name) => put(name, &mut info.name),
                None => info.flags |= CLAP_PARAM_IS_HIDDEN,
            }
        }
    });
    true
}

unsafe extern "C" fn load(p: *const clap_plugin, stream: *const clap_istream) -> bool {
    if p.is_null() || stream.is_null() {
        return false;
    }
    // SAFETY: our plugin.
    let shell = unsafe { shell(p) };
    // SAFETY: the SDK's plugin, table and function, the host's stream.
    let loaded = unsafe {
        let table = (*shell.plugin).get_extension.map(|f| f(shell.plugin, CLAP_EXT_STATE.as_ptr()));
        let table = table.and_then(|t| t.cast::<clap_plugin_state>().as_ref());
        table.and_then(|t| t.load).is_some_and(|f| f(p, stream))
    };
    // after the SDK's call and not from the plugin's: the host reads the names at once
    if let Some(host) = shell.shared.as_ref().filter(|_| loaded).and_then(|s| s.host.get()) {
        host.rescan();
    }
    loaded
}

unsafe extern "C" fn on_main_thread(p: *const clap_plugin) {
    if p.is_null() {
        return;
    }
    // SAFETY: our plugin.
    let shell = unsafe { shell(p) };
    // SAFETY: the SDK's plugin and function.
    unsafe {
        if let Some(f) = (*shell.plugin).on_main_thread {
            f(shell.plugin);
        }
    }
    // after the SDK's call, as in `load`
    let Some(shared) = shell.shared.as_ref().filter(|s| s.moved.swap(false, Ordering::AcqRel)) else { return };
    if let Some(host) = shared.host.get() {
        host.rescan_values();
        host.mark_dirty();
    }
}

static WIDGET_DATA: PluginWidgetData =
    PluginWidgetData { feed_count: Some(feed_count), feed: Some(feed), feed_read: Some(feed_read) };

unsafe extern "C" fn feed_count(_: *const clap_plugin) -> u32 {
    tabs::FEEDS
}

unsafe extern "C" fn feed(_: *const clap_plugin, index: u32, info: *mut FeedInfo) -> bool {
    // SAFETY: the host's structure to fill, or null.
    let Some(info) = (unsafe { info.as_mut() }).filter(|_| index < tabs::FEEDS) else { return false };
    *info = FeedInfo { id: index, name: [0; 64], max_length: tabs::LENGTH as u32, follows: tabs::FOLLOWS_STATE };
    put(&format!("stops-{index}"), &mut info.name);
    true
}

unsafe extern "C" fn feed_read(p: *const clap_plugin, feed: clap_id, out: *mut f32, capacity: u32) -> u32 {
    if p.is_null() || out.is_null() || feed >= tabs::FEEDS {
        return 0;
    }
    // SAFETY: our plugin.
    let shell = unsafe { shell(p) };
    guarded(0, || {
        let Some(shared) = &shell.shared else { return 0 };
        let organ = shared.main().model.organ.clone();
        let numbers = tabs::numbers(&organ, feed as usize);
        let n = numbers.len().min(capacity as usize);
        // SAFETY: the host's buffer of `capacity` floats.
        unsafe { std::slice::from_raw_parts_mut(out, n) }.copy_from_slice(&numbers[..n]);
        n as u32
    })
}

static ITEM_CHOICE: sys::oscairn_plugin_item_choice =
    sys::oscairn_plugin_item_choice { set_item: Some(set_item), get_item: Some(get_item) };

unsafe extern "C" fn set_item(
    p: *const clap_plugin,
    picker: *const c_char,
    type_: *const c_char,
    item: *const sys::oscairn_item,
    message: *mut c_char,
    message_capacity: u32,
) -> bool {
    if p.is_null() {
        return false;
    }
    // SAFETY: our plugin; the host's strings, NUL-terminated or null, and its item or null.
    let (shell, item) = unsafe { (shell(p), item.as_ref()) };
    // SAFETY: as above.
    let is = |s: *const c_char, wanted: &[u8]| !s.is_null() && unsafe { CStr::from_ptr(s) }.to_bytes() == wanted;
    let chosen = guarded(Err("the plugin failed on it".to_owned()), || {
        if !is(picker, PICKER.to_bytes()) {
            return Err(format!("the only picker is '{}'", PICKER.to_string_lossy()));
        }
        if !is(type_, FORMAT.as_bytes()) {
            return Err(format!("the picker takes items of type {FORMAT}"));
        }
        shell.choose(item)
    });
    let Err(why) = chosen else { return true };
    if let Some(host) = shell.shared.as_ref().and_then(|s| s.host.get()) {
        host.log(CLAP_LOG_ERROR, &format!("organ model refused: {why}"));
    }
    if !message.is_null() && message_capacity > 0 {
        // SAFETY: the host's buffer of that many bytes.
        put(&why, unsafe { std::slice::from_raw_parts_mut(message, message_capacity as usize) });
    }
    false
}

unsafe extern "C" fn get_item(
    p: *const clap_plugin,
    picker: *const c_char,
    id: *mut c_char,
    sha256: *mut c_char,
) -> bool {
    if p.is_null() {
        return false;
    }
    // SAFETY: our plugin; the host's string, NUL-terminated or null.
    let (shell, known) = unsafe { (shell(p), !picker.is_null() && CStr::from_ptr(picker) == PICKER) };
    if !known || id.is_null() || sha256.is_null() {
        return false;
    }
    guarded(false, || {
        let Some(item) = shell.shared.as_ref().and_then(|s| s.main().model.item.clone()) else { return false };
        // SAFETY: the host's two fields of 65 bytes (the extension's rule).
        let (id, sha256) =
            unsafe { (std::slice::from_raw_parts_mut(id, 65), std::slice::from_raw_parts_mut(sha256, 65)) };
        put(&item.id, id);
        put(&item.sha256, sha256);
        true
    })
}

impl Shell {
    /// Main thread: plays `item`, or the built-in organ, with the stops it starts with. On Err nothing has changed.
    fn choose(&self, item: Option<&sys::oscairn_item>) -> Result<(), String> {
        let shared = self.shared.as_ref().ok_or("not initialized")?;
        let host = shared.host.get().ok_or("not initialized")?;
        let model = match item {
            Some(item) => Model::load(&Listed::from_item(item)?, host)?,
            None => Model::built_in(),
        };
        let engine = shared.prepare(&model)?;
        // before the engine is there to take them up
        self.draw(&model.organ);
        shared.chosen.store(true, Ordering::Release);
        shared.publish(model, engine);
        host.rescan();
        host.mark_dirty();
        Ok(())
    }

    /// Sets every stop, coupler and tremulant and the Bass Split to the organ's own start, through the SDK's `flush`.
    fn draw(&self, organ: &Organ) {
        let event = |id: clap_id, value: f64| clap_event_param_value {
            header: clap_event_header {
                size: size_of::<clap_event_param_value>() as u32,
                time: 0,
                space_id: CLAP_CORE_EVENT_SPACE_ID,
                type_: CLAP_EVENT_PARAM_VALUE,
                flags: 0,
            },
            param_id: id,
            cookie: null_mut(),
            note_id: -1,
            port_index: -1,
            channel: -1,
            key: -1,
            value,
        };
        let values = TABLE.iter().filter_map(|p| Some((p.id, params::initial(organ, p.id)?)));
        let events: Vec<clap_event_param_value> = values.map(|(id, value)| event(id, value)).collect();
        unsafe extern "C" fn size(l: *const clap_input_events) -> u32 {
            // SAFETY: the list below, its ctx the Vec.
            unsafe { (*(*l).ctx.cast::<Vec<clap_event_param_value>>()).len() as u32 }
        }
        unsafe extern "C" fn get(l: *const clap_input_events, i: u32) -> *const clap_event_header {
            // SAFETY: as in `size`.
            let events = unsafe { &*(*l).ctx.cast::<Vec<clap_event_param_value>>() };
            events.get(i as usize).map_or(null(), |e| std::ptr::from_ref(e).cast())
        }
        unsafe extern "C" fn refuse(_: *const clap_output_events, _: *const clap_event_header) -> bool {
            false
        }
        let list =
            clap_input_events { ctx: std::ptr::from_ref(&events).cast_mut().cast(), size: Some(size), get: Some(get) };
        let out = clap_output_events { ctx: null_mut(), try_push: Some(refuse) };
        if let Some(flush) = self.params.flush {
            // SAFETY: the SDK's function; the lists live through the call.
            unsafe { flush(self.plugin, &list, &out) }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ffi_callbacks_reject_null_plugin_pointer() {
        // SAFETY: testing explicit null-pointer guards in our CLAP shell callbacks.
        unsafe {
            assert!(!init(null()));
            destroy(null());
            assert!(get_extension(null(), CLAP_EXT_PARAMS.as_ptr()).is_null());
            assert!(!get_info(null(), 0, null_mut()));
            assert!(!load(null(), null()));
            on_main_thread(null());
            assert_eq!(feed_read(null(), 0, null_mut(), 0), 0);
            assert!(!set_item(null(), null(), null(), null(), null_mut(), 0));
            assert!(!get_item(null(), null(), null_mut(), null_mut()));
        }
    }
}
