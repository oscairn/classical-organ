// SPDX-License-Identifier: AGPL-3.0-or-later
//! An organ's modeled pipes, ready to play at one sample rate, shared by every engine that plays them.
//!
//! Summing the waves is nearly all the time an organ takes to load, and nothing writes to them afterwards. So
//! [`Prepared::of`] gives the ones it has, to a second instance or to the next sound on the same organ, and keeps some
//! that no engine plays now. Main thread: it takes a lock and allocates.
use alloc::sync::{Arc, Weak};
use alloc::vec::Vec;
use core::cell::UnsafeCell;
use core::sync::atomic::{AtomicBool, Ordering};

use crate::document::{Organ, Rank, Source};
use crate::pipe::{self, Pipe};

/// Bytes kept for organs that may come back, the last played first. What an engine plays is shared past this too.
pub const KEEP: usize = 16 << 20;

#[derive(Debug)]
pub struct Prepared {
    pub(crate) waves: Vec<i16>,
    /// The pipes of the modeled ranks, rank after rank, key after key.
    pub(crate) pipes: Vec<Pipe>,
    /// Whose memory it counts as: see [`Prepared::charge`].
    charged: Lock<Weak<()>>,
}

struct Entry {
    organ: Arc<Organ>,
    rate: f32,
    shared: Weak<Prepared>,
    kept: Option<Arc<Prepared>>,
}

/// The last played at the end.
static ENTRIES: Lock<Vec<Entry>> = Lock::new(Vec::new());

/// The modeled pipes follow from the ranks alone: compared whole, so that an edited organ is never taken for the old one.
fn find(entries: &[Entry], ranks: &[Rank], rate: f32) -> Option<(usize, Arc<Prepared>)> {
    let same = |e: &Entry| e.rate == rate && (core::ptr::eq(&*e.organ.ranks, ranks) || *e.organ.ranks == *ranks);
    entries.iter().enumerate().filter(|(_, e)| same(e)).find_map(|(i, e)| Some((i, e.shared.upgrade()?)))
}

impl Prepared {
    /// The organ's pipes at `rate`: those there are, or new ones.
    pub fn of(organ: &Arc<Organ>, rate: f32) -> Arc<Self> {
        let there = ENTRIES.with(|entries| {
            let (i, shared) = find(entries, &organ.ranks, rate)?;
            entries[i..].rotate_left(1);
            Some(shared)
        });
        let new = there.unwrap_or_else(|| Arc::new(Self::new(organ, rate)));
        if new.pipes.is_empty() {
            return new;
        }
        // another thread may have made the same ones meanwhile: its are shared then, and these go
        let (shared, gone) = ENTRIES.with(|entries| {
            let shared = match find(entries, &organ.ranks, rate) {
                Some((i, shared)) => {
                    entries[i].kept = Some(shared.clone());
                    shared
                }
                None => {
                    let (shared, kept) = (Arc::downgrade(&new), Some(new.clone()));
                    entries.push(Entry { organ: organ.clone(), rate, shared, kept });
                    new.clone()
                }
            };
            (shared, trim(entries, KEEP))
        });
        drop(gone); // out of the lock: freeing takes a while
        shared
    }

    /// The organ's pipes at `rate` if there are any.
    pub fn existing(organ: &Organ, rate: f32) -> Option<Arc<Self>> {
        ENTRIES.with(|entries| find(entries, &organ.ranks, rate)).map(|(_, shared)| shared)
    }

    fn new(organ: &Organ, rate: f32) -> Self {
        let sine = pipe::sine();
        let (mut waves, mut pipes) = (Vec::new(), Vec::with_capacity(organ.modeled_pipes()));
        for (r, rank) in organ.ranks.iter().enumerate() {
            let Source::Modeled(voicing) = &rank.source else { continue };
            for key in rank.low..=rank.high {
                let seed = (r as u32) << 8 | u32::from(key);
                pipes.push(pipe::prepare(rank, voicing, key, seed, &sine, rate, &mut waves));
            }
        }
        waves.shrink_to_fit();
        Self { waves, pipes, charged: Lock::new(Weak::new()) }
    }

    pub fn bytes(&self) -> usize {
        size_of_val(&*self.waves) + size_of_val(&*self.pipes)
    }

    /// The bytes `holder` reports for it: all of them, or 0 while another holder that still lives reports them. So the
    /// holders' reports add up to what there is.
    pub fn charge(&self, holder: &Arc<()>) -> usize {
        let ours = self.charged.with(|charged| {
            if charged.strong_count() == 0 {
                *charged = Arc::downgrade(holder);
            }
            charged.as_ptr() == Arc::as_ptr(holder)
        });
        if ours {
            self.bytes()
        } else {
            0
        }
    }
}

/// Keeps the last played, up to `most` bytes, and forgets what is gone. Gives back what the caller is to free.
fn trim(entries: &mut Vec<Entry>, most: usize) -> Vec<Arc<Prepared>> {
    let (mut gone, mut total) = (Vec::new(), 0);
    for e in entries.iter_mut().rev() {
        total += e.kept.as_ref().map_or(0, |p| p.bytes());
        if total > most {
            gone.extend(e.kept.take());
        }
    }
    // `gone` still holds the ones just let go, so they are forgotten the next time
    entries.retain(|e| e.shared.strong_count() > 0);
    gone
}

/// A lock without the standard library. Held for a few comparisons and pushes, never while waves are summed or freed.
#[derive(Debug)]
struct Lock<T> {
    taken: AtomicBool,
    value: UnsafeCell<T>,
}

// SAFETY: `with` gives the value to one thread at a time.
unsafe impl<T: Send> Sync for Lock<T> {}

impl<T> Lock<T> {
    const fn new(value: T) -> Self {
        Self { taken: AtomicBool::new(false), value: UnsafeCell::new(value) }
    }
    /// `f` must not come back to the same lock.
    fn with<R>(&self, f: impl FnOnce(&mut T) -> R) -> R {
        struct Release<'a>(&'a AtomicBool);
        impl Drop for Release<'_> {
            fn drop(&mut self) {
                self.0.store(false, Ordering::Release);
            }
        }
        while self.taken.compare_exchange_weak(false, true, Ordering::Acquire, Ordering::Relaxed).is_err() {
            core::hint::spin_loop();
        }
        let _release = Release(&self.taken);
        // SAFETY: `taken` was false and is ours until `_release` drops, after `f`.
        f(unsafe { &mut *self.value.get() })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_last_played_are_kept_within_the_limit_and_the_playing_ones_stay_shared() {
        let organ = Arc::new(Organ::built_in());
        let made: Vec<_> = (0..3).map(|i| Arc::new(Prepared::new(&organ, 8000.0 + i as f32))).collect();
        let entry = |(i, p): (usize, &Arc<Prepared>)| Entry {
            organ: organ.clone(),
            rate: 8000.0 + i as f32,
            shared: Arc::downgrade(p),
            kept: Some(p.clone()),
        };
        let mut entries: Vec<Entry> = made.iter().enumerate().map(entry).collect();
        let most = made[1].bytes() + made[2].bytes();
        assert_eq!(trim(&mut entries, most).len(), 1);
        assert_eq!(entries.iter().map(|e| e.kept.is_some()).collect::<Vec<_>>(), [false, true, true]);
        let (_, first) = find(&entries, &organ.ranks, 8000.0).expect("an engine plays it");
        assert!(Arc::ptr_eq(&first, &made[0]));
        drop((first, made));
        assert_eq!(trim(&mut entries, most).len(), 0);
        assert_eq!(entries.len(), 2, "what nobody has is forgotten");
    }
}
