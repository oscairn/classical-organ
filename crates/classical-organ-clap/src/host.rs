// SPDX-License-Identifier: AGPL-3.0-or-later
//! What the plugin asks of its host beyond the SDK: the installed models and their samples (`oscairn.assets`), log lines,
//! and to be read again. Every call but `request_*` is the main thread's.
use std::ffi::{c_char, CStr, CString};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use classical_organ_core::document::{FORMAT, VERSION};
use oscairn_plugin::clap_sys::ext::{log::*, params::*, state::*};
use oscairn_plugin::clap_sys::host::clap_host;
use oscairn_plugin::sys;
use oscairn_sample_io::loader::sample_id;
use oscairn_sample_io::Found;

use crate::model::{self, Listed};
use crate::tabs::{self, HostWidgetData, OSCAIRN_EXT_WIDGET_DATA};

/// The plugin file's path, as the host gave it to the entry: the models beside it serve a host that lists none.
pub static PLUGIN_PATH: Mutex<Option<PathBuf>> = Mutex::new(None);

pub struct Host {
    host: *const clap_host,
    assets: *const sys::oscairn_host_assets,
    /// The draft of `assets`: an older one's table is shorter.
    draft: u8,
    log: *const clap_host_log,
    state: *const clap_host_state,
    params: *const clap_host_params,
    widget_data: *const HostWidgetData,
}
// SAFETY: tables the host keeps, unchanged, while the plugin lives; which thread may make which call is CLAP's rule, said
// above and kept by the callers.
unsafe impl Send for Host {}
// SAFETY: as Send.
unsafe impl Sync for Host {}

/// A host's function called, when it has it.
macro_rules! ask {
    ($table:expr, $f:ident, $($arg:expr),*) => {
        // SAFETY: a table the host keeps while the plugin lives, long enough for `$f` (its draft was checked)
        (!$table.is_null()).then(|| unsafe { (*$table).$f }).flatten().map(|f| unsafe { f($($arg),*) })
    };
}

impl Host {
    /// Looks the host's extensions up: from the plugin's `init` on.
    pub fn new(host: *const clap_host) -> Self {
        let extension = |id: *const c_char| ask!(host, get_extension, host, id).unwrap_or(std::ptr::null());
        let drafts = [(5, sys::OSCAIRN_EXT_ASSETS), (4, sys::OSCAIRN_EXT_ASSETS_DRAFT_4)];
        let assets = drafts.map(|(draft, id)| (draft, extension(id.as_ptr().cast())));
        let (draft, assets) = assets.into_iter().find(|(_, t)| !t.is_null()).unwrap_or((0, std::ptr::null()));
        Self {
            host,
            assets: assets.cast(),
            draft,
            log: extension(CLAP_EXT_LOG.as_ptr()).cast(),
            state: extension(CLAP_EXT_STATE.as_ptr()).cast(),
            params: extension(CLAP_EXT_PARAMS.as_ptr()).cast(),
            widget_data: extension(OSCAIRN_EXT_WIDGET_DATA.as_ptr()).cast(),
        }
    }

    pub fn log(&self, severity: clap_log_severity, message: &str) {
        let text = CString::new(message.replace('\0', "")).unwrap_or_default();
        if ask!(self.log, log, self.host, severity, text.as_ptr()).is_none() {
            eprintln!("Oscairn Classical Organ: {message}");
        }
    }
    pub fn mark_dirty(&self) {
        let _ = ask!(self.state, mark_dirty, self.host);
    }
    /// The model changed: the parameters' names, modules, defaults and values, which of them are hidden, and the stop
    /// tabs. Not from inside a call of the SDK's: the host asks for them at once, and the SDK answers when its call has
    /// returned.
    pub fn rescan(&self) {
        let all = CLAP_PARAM_RESCAN_INFO | CLAP_PARAM_RESCAN_TEXT | CLAP_PARAM_RESCAN_VALUES;
        let _ = ask!(self.params, rescan, self.host, all);
        for feed in 0..tabs::FEEDS {
            let _ = ask!(self.widget_data, feed_changed, self.host, feed);
        }
    }
    /// The parameters' values changed; not from inside a call of the SDK's either.
    pub fn rescan_values(&self) {
        let _ = ask!(self.params, rescan, self.host, CLAP_PARAM_RESCAN_VALUES);
    }
    /// Any thread: the host processes again (it does not while the plugin sleeps).
    pub fn request_process(&self) {
        let _ = ask!(self.host, request_process, self.host);
    }
    /// Any thread: the host calls `on_main_thread`.
    pub fn request_callback(&self) {
        let _ = ask!(self.host, request_callback, self.host);
    }

    /// The models installed: the host's library items, or for a host without them the items beside the plugin.
    pub fn models(&self) -> Vec<Listed> {
        if self.draft >= 5 {
            let format = CString::new(FORMAT).unwrap_or_default();
            let count = ask!(self.assets, item_count, self.host, format.as_ptr(), VERSION).unwrap_or(0);
            let items = (0..count.min(sys::OSCAIRN_ITEMS_MAX)).map_while(|i| {
                let mut item = sys::oscairn_item::default();
                ask!(self.assets, item_get, self.host, i, &mut item)?.then_some(item)
            });
            return items.filter_map(|item| Listed::from_item(&item).ok()).collect();
        }
        let plugin = PLUGIN_PATH.lock().unwrap_or_else(PoisonError::into_inner).clone();
        match plugin.as_deref().and_then(Path::parent).filter(|dir| !dir.as_os_str().is_empty()) {
            Some(dir) => model::in_folder(&dir.join("Items").join(FORMAT), |why| {
                self.log(CLAP_LOG_WARNING, &format!("model refused: {why}"));
            }),
            None => Vec::new(),
        }
    }

    /// Where the host has the sample `id` (64 hex digits).
    pub fn sample(&self, id: &str) -> Result<Found, String> {
        let name = format!("sample:{id}");
        let digest = sample_id(name.as_bytes()).ok_or("not a sample id")?;
        if self.draft < 4 {
            return Err("the host cannot resolve sample references (oscairn.assets draft 4)".into());
        }
        let mut reference = sys::oscairn_asset_ref::default();
        put(&name, &mut reference.path);
        put(id, &mut reference.sha256);
        let (mut path, mut message) = ([0 as c_char; 4096], [0 as c_char; 256]);
        let mut at = sys::oscairn_sample_location::default();
        let (p, m) = (path.as_mut_ptr(), message.as_mut_ptr());
        let (np, nm) = (path.len() as u32, message.len() as u32);
        let found = ask!(self.assets, resolve_sample, self.host, &reference, p, np, &mut at, m, nm);
        if found != Some(true) {
            return Err(format!("cannot resolve it: {}", get(&message).unwrap_or_default()));
        }
        let path = get_path(&path).ok_or("the host gave no path")?;
        Found::at(&path, at.offset, &digest, at.length, at.preload)
    }
}

/// The text of a fixed field; None when it has no end or is not UTF-8.
pub fn get(field: &[c_char]) -> Option<String> {
    let bytes: Vec<u8> = field.iter().take_while(|c| **c != 0).map(|c| *c as u8).collect();
    (bytes.len() < field.len()).then(|| String::from_utf8(bytes).ok()).flatten()
}

/// The path of a fixed field.
pub fn get_path(field: &[c_char]) -> Option<PathBuf> {
    let bytes: Vec<u8> = field.iter().take_while(|c| **c != 0).map(|c| *c as u8).collect();
    (!bytes.is_empty() && bytes.len() < field.len()).then(|| system_path(&bytes))
}

/// A path from the system's own bytes (UTF-8 on Windows).
fn system_path(bytes: &[u8]) -> PathBuf {
    #[cfg(unix)]
    let path = <std::ffi::OsStr as std::os::unix::ffi::OsStrExt>::from_bytes(bytes);
    #[cfg(not(unix))]
    let path = String::from_utf8_lossy(bytes).into_owned();
    PathBuf::from(path)
}

/// The path a host gave as a string.
///
/// # Safety
/// `s` is a NUL-terminated string.
pub unsafe fn given_path(s: *const c_char) -> PathBuf {
    // SAFETY: the caller's.
    system_path(unsafe { CStr::from_ptr(s) }.to_bytes())
}

/// Writes `text` into a fixed field with its end, cut at a character when it is too long.
pub fn put(text: &str, field: &mut [c_char]) {
    let Some(room) = field.len().checked_sub(1) else { return };
    let mut n = text.len().min(room);
    while !text.is_char_boundary(n) {
        n -= 1;
    }
    field.iter_mut().zip(&text.as_bytes()[..n]).for_each(|(c, b)| *c = *b as c_char);
    field[n] = 0;
}
