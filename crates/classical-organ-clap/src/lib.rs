// SPDX-License-Identifier: AGPL-3.0-or-later
//! Oscairn Classical Organ, a CLAP plugin around `classical_organ_core`.
//!
//! - [`params`]: the parameter table and its permanent ids.
//! - `plugin`: notes, parameters, sound and state, on the Oscairn plugin SDK.
//! - `shell`: the host's model picker and the model's names for the parameters.
//! - `tabs`: the numbers the layout's stop tab widget draws.
//! - `model`, `host`: which model plays, and what the host is asked for it.
//! - `shared`: what passes between the main and the audio thread.
mod denormals;
mod host;
mod model;
mod notes;
pub mod params;
mod plugin;
mod shared;
mod shell;
mod tabs;

use std::ffi::{c_char, c_void, CStr};
use std::sync::PoisonError;

use oscairn_plugin::clap_sys::entry::clap_plugin_entry;
use oscairn_plugin::clap_sys::factory::plugin_factory::CLAP_PLUGIN_FACTORY_ID;

unsafe extern "C" fn init(path: *const c_char) -> bool {
    if !path.is_null() {
        // SAFETY: the host's NUL-terminated path (CLAP).
        let path = unsafe { host::given_path(path) };
        *host::PLUGIN_PATH.lock().unwrap_or_else(PoisonError::into_inner) = Some(path);
    }
    true
}

unsafe extern "C" fn deinit() {}

unsafe extern "C" fn get_factory(id: *const c_char) -> *const c_void {
    // SAFETY: the host's NUL-terminated id (CLAP).
    if !id.is_null() && unsafe { CStr::from_ptr(id) } == CLAP_PLUGIN_FACTORY_ID {
        std::ptr::from_ref(&shell::FACTORY).cast()
    } else {
        std::ptr::null()
    }
}

/// The CLAP entry point.
#[no_mangle]
#[allow(non_upper_case_globals)]
pub static clap_entry: clap_plugin_entry = clap_plugin_entry {
    clap_version: oscairn_plugin::CLAP_VERSION,
    init: Some(init),
    deinit: Some(deinit),
    get_factory: Some(get_factory),
};
