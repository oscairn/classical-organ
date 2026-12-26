// SPDX-License-Identifier: AGPL-3.0-or-later
//! Playing allocates and frees nothing, whatever changes under the keys.
mod common;
use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;

use common::*;

struct Counting;
thread_local!(static CALLS: Cell<usize> = const { Cell::new(0) });

// SAFETY: the system's allocator, counted.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        CALLS.with(|c| c.set(c.get() + 1));
        // SAFETY: the caller's.
        unsafe { System.alloc(l) }
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        CALLS.with(|c| c.set(c.get() + 1));
        // SAFETY: the caller's.
        unsafe { System.dealloc(p, l) }
    }
}
#[global_allocator]
static COUNTING: Counting = Counting;

#[test]
fn playing_allocates_nothing() {
    let mut e = built_in();
    let (mut l, mut r) = ([0.0; 128], [0.0; 128]);
    let before = CALLS.with(Cell::get);
    for i in 0..3000usize {
        let key = 36 + (i * 7 % 61) as u8;
        if i % 3 == 0 {
            e.held[i % 3] ^= 1 << key;
        }
        let slot = e.organ().stops[i * 5 % 22].slot;
        e.controls.drawn.stops.set(slot.into(), i % 2 == 0);
        e.controls.drawn.set_coupler(i % 8, i % 5 == 0);
        e.controls.tutti = i % 97 > 90;
        e.controls.bass_coupler = i % 11 > 4;
        e.controls.bass_split = 36 + (i % 32) as u8;
        e.controls.melody_coupler = i % 13 > 6;
        e.controls.shoes[0] = (i % 100) as f32 / 100.0;
        if i % 50 == 0 {
            e.set_limit([0, 40, 5][i / 50 % 3]);
        }
        if i == 2000 {
            e.silence();
        }
        e.render(&mut l, &mut r);
    }
    assert_eq!(CALLS.with(Cell::get) - before, 0);
}
