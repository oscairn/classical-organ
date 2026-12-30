// SPDX-License-Identifier: AGPL-3.0-or-later
//! What the plugin and its shell share: the model (main thread), and the two places an engine passes through between the
//! main thread, which makes and frees it, and the audio thread, which plays it.
use std::ptr::null_mut;
use std::sync::atomic::{AtomicBool, AtomicPtr, Ordering};
use std::sync::{Mutex, MutexGuard, OnceLock, PoisonError};

use crate::host::Host;
use crate::model::{Model, Playing};

/// A place for one engine (and its optional disk streamer). Putting and taking neither lock nor allocate.
#[derive(Default)]
pub struct Place(AtomicPtr<Playing>);

impl Place {
    /// Puts `playing` here and gives back the one that was.
    pub fn put(&self, playing: Option<Box<Playing>>) -> Option<Box<Playing>> {
        let new = playing.map_or(null_mut(), Box::into_raw);
        let old = self.0.swap(new, Ordering::AcqRel);
        // SAFETY: only `Box::into_raw` above fills the place, and the swap makes this call the pointer's one owner.
        (!old.is_null()).then(|| unsafe { Box::from_raw(old) })
    }
    pub fn take(&self) -> Option<Box<Playing>> {
        self.put(None)
    }
    pub fn is_empty(&self) -> bool {
        self.0.load(Ordering::Acquire).is_null()
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        self.take();
    }
}

pub struct Shared {
    /// Set at the plugin's `init`.
    pub host: OnceLock<Host>,
    /// The engine the audio thread takes up at its next block.
    pub pending: Place,
    /// The engine it is done with, for the main thread to free.
    pub retired: Place,
    /// A piston moved the stops, and the host has not been told.
    pub moved: AtomicBool,
    /// Another model was chosen, so the General pistons set by hand are void.
    pub chosen: AtomicBool,
    /// Main thread; a lock because CLAP's rule and not the compiler's says so.
    main: Mutex<Main>,
}

pub struct Main {
    pub model: Model,
    /// The rate, while active.
    pub rate: Option<f32>,
}

impl Shared {
    pub fn new() -> Self {
        let main = Mutex::new(Main { model: Model::built_in(), rate: None });
        Self {
            host: OnceLock::new(),
            pending: Place::default(),
            retired: Place::default(),
            moved: AtomicBool::new(false),
            chosen: AtomicBool::new(false),
            main,
        }
    }
    /// Not on the audio thread, and not kept over a call to the host or the SDK: either may come back here.
    pub fn main(&self) -> MutexGuard<'_, Main> {
        self.main.lock().unwrap_or_else(PoisonError::into_inner)
    }
    /// Non-blocking lock for fallback reads when no active engine exists yet.
    pub fn try_main(&self) -> Option<MutexGuard<'_, Main>> {
        match self.main.try_lock() {
            Ok(guard) => Some(guard),
            Err(std::sync::TryLockError::Poisoned(e)) => Some(e.into_inner()),
            Err(std::sync::TryLockError::WouldBlock) => None,
        }
    }
    /// An engine for `model` at the active rate; while inactive, at one it is only checked at.
    pub fn prepare(&self, model: &Model) -> Result<Playing, String> {
        let rate = self.main().rate;
        model.engine(rate.unwrap_or(48000.0))
    }
    /// `model` is the instance's from now on, and `playing` what the audio thread takes up.
    pub fn publish(&self, model: Model, playing: Playing) {
        let mut main = self.main();
        main.model = model;
        if main.rate.is_some() {
            self.pending.put(Some(Box::new(playing)));
        }
        drop(main);
        if let Some(host) = self.host.get() {
            host.request_process();
        }
    }
}
