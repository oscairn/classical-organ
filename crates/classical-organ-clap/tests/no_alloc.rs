// SPDX-License-Identifier: AGPL-3.0-or-later
//! `process` allocates and frees nothing: not for notes and stops, and not when the organ changes under them.
mod common;
use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;

use common::*;
use oscairn_classical_organ::params;
use oscairn_plugin::testing::Send;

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
fn process_allocates_nothing() {
    let other = item("no-alloc", &sha('a'), &other_organ());
    let mut p = plugin();
    let mut out = [vec![0.0; BLOCK], vec![0.0; BLOCK]];
    let mut calls = 0;
    for i in 0..4000i32 {
        if i % 500 == 250 {
            choose(&p, (i % 1000 == 250).then_some(&other)).unwrap();
            p.main_thread();
        }
        let key = 36 + (i * 7 % 61) as i16;
        let stop = Send::Param { time: 9, id: 1000 + (i * 5 % 110) as u32, value: f64::from(i % 2) };
        let set = Send::Param { time: 20, id: params::SET, value: f64::from(i % 3 == 0) };
        let general = Send::Param { time: 20, id: params::GENERAL + (i % 10) as u32, value: f64::from(i % 7 == 0) };
        let events = [
            on(i, key),
            stop,
            set,
            general,
            Send::NoteOff { time: 64, id: i - 20, key: 36 + ((i - 20) * 7 % 61) as i16 },
        ];
        let before = CALLS.with(Cell::get);
        p.process(&mut [], &mut out, &events);
        calls += CALLS.with(Cell::get) - before;
        if i % 50 == 0 {
            p.main_thread(); // frees the organ that went
        }
    }
    assert_eq!(calls, 0);
}
