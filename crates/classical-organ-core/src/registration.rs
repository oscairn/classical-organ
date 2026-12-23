// SPDX-License-Identifier: AGPL-3.0-or-later
//! What is drawn, as fixed bit sets: copying, comparing and joining registrations touches no heap.
use crate::STOPS;

/// A set of stop slots.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct StopSet([u64; STOPS / 64]);

impl StopSet {
    /// Whether `slot` is in the set; a slot past the last never is.
    pub fn has(&self, slot: usize) -> bool {
        self.0.get(slot / 64).is_some_and(|w| w >> (slot % 64) & 1 != 0)
    }
    /// Puts `slot` in or takes it out; a slot past the last is ignored.
    pub fn set(&mut self, slot: usize, on: bool) {
        if let Some(w) = self.0.get_mut(slot / 64) {
            *w = *w & !(1 << (slot % 64)) | u64::from(on) << (slot % 64);
        }
    }
    pub fn len(&self) -> usize {
        self.0.iter().map(|w| w.count_ones() as usize).sum()
    }
    pub fn is_empty(&self) -> bool {
        self.0 == [0; STOPS / 64]
    }
    pub fn union(mut self, other: &Self) -> Self {
        for (a, b) in self.0.iter_mut().zip(other.0) {
            *a |= b;
        }
        self
    }
}

/// Drawn stops, couplers and tremulants; the last two by slot, one bit each.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Registration {
    pub stops: StopSet,
    pub couplers: u64,
    pub tremulants: u16,
}

impl Registration {
    pub fn union(self, other: &Self) -> Self {
        Self {
            stops: self.stops.union(&other.stops),
            couplers: self.couplers | other.couplers,
            tremulants: self.tremulants | other.tremulants,
        }
    }
    pub fn set_coupler(&mut self, slot: usize, on: bool) {
        debug_assert!(slot < crate::COUPLERS);
        self.couplers = self.couplers & !(1 << slot) | u64::from(on) << slot;
    }
    pub fn set_tremulant(&mut self, slot: usize, on: bool) {
        debug_assert!(slot < crate::TREMULANTS);
        self.tremulants = self.tremulants & !(1 << slot) | u16::from(on) << slot;
    }
}
