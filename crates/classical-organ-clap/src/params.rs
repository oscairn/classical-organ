// SPDX-License-Identifier: AGPL-3.0-or-later
//! The parameters (docs/parameters.md). Their ids are permanent, and a stop, coupler, tremulant or shoe has the one of
//! its slot in the model, so every slot has a parameter whether the model fills it or not. The names here are the slots'
//! own: the loaded model's are put over them in `crate::shell`.
use classical_organ_core::{Controls, Registration, COUPLERS, ENCLOSURES, GENERALS, STOPS, TREMULANTS};
use oscairn_plugin::sys::oscairn_widget::{
    OSCAIRN_WIDGET_BUTTONS, OSCAIRN_WIDGET_KNOB, OSCAIRN_WIDGET_SLIDER, OSCAIRN_WIDGET_SWITCH,
};
use oscairn_plugin::{Param, Params};

pub const VOLUME: u32 = 0;
pub const TUNING: u32 = 1;
pub const CRESCENDO: u32 = 2;
pub const TUTTI: u32 = 3;
pub const BASS_COUPLER: u32 = 4;
pub const MELODY_COUPLER: u32 = 5;
pub const FLEXIBILITY: u32 = 10;
pub const INSTABILITY: u32 = 11;
pub const CHIFF: u32 = 12;
pub const TREMULANT_RATE: u32 = 20;
pub const TREMULANT_DEPTH: u32 = 21;
/// The General pistons: a value of On presses one, and it goes back to Off.
pub const GENERAL: u32 = 30;
/// The first slot's id of each kind.
pub const STOP: u32 = 1000;
pub const COUPLER: u32 = 2000;
pub const TREMULANT: u32 = 2100;
pub const SHOE: u32 = 2200;

/// The slots the built-in organ starts with, which are the table's defaults (its document's `initial`; a test compares).
const INITIAL: [u32; 6] = [0, 3, 8, 12, 17, 18];

/// What a parameter stands for in the model, by its slot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Slot {
    Stop(usize),
    Coupler(usize),
    Tremulant(usize),
    Shoe(usize),
}

pub fn slot(id: u32) -> Option<Slot> {
    let of = |first: u32, count: usize| id.checked_sub(first).map(|i| i as usize).filter(|i| *i < count);
    let stop = of(STOP, STOPS).map(Slot::Stop);
    let coupler = of(COUPLER, COUPLERS).map(Slot::Coupler);
    let tremulant = of(TREMULANT, TREMULANTS).map(Slot::Tremulant);
    stop.or(coupler).or(tremulant).or(of(SHOE, ENCLOSURES).map(Slot::Shoe))
}

/// Whether `r` has a slot drawn; None for a parameter that is no switch of the registration.
pub fn drawn(r: &Registration, id: u32) -> Option<bool> {
    match slot(id)? {
        Slot::Stop(i) => Some(r.stops.has(i)),
        Slot::Coupler(i) => Some(r.couplers >> i & 1 != 0),
        Slot::Tremulant(i) => Some(r.tremulants >> i & 1 != 0),
        Slot::Shoe(_) => None,
    }
}

/// `N` names of `L` bytes: `word`, then the slot counted from 1 in the bytes left.
const fn numbered<const N: usize, const L: usize>(word: &[u8]) -> [[u8; L]; N] {
    let mut names = [[0; L]; N];
    let mut i = 0;
    while i < N {
        let (mut at, mut n) = (L, i + 1);
        while at > word.len() {
            at -= 1;
            names[i][at] = b'0' + (n % 10) as u8;
            n /= 10;
        }
        while at > 0 {
            at -= 1;
            names[i][at] = word[at];
        }
        i += 1;
    }
    names
}

static GENERAL_NAMES: [[u8; 10]; GENERALS] = numbered(b"General ");
static STOP_NAMES: [[u8; 8]; STOPS] = numbered(b"Stop ");
static COUPLER_NAMES: [[u8; 10]; COUPLERS] = numbered(b"Coupler ");
static TREMULANT_NAMES: [[u8; 12]; TREMULANTS] = numbered(b"Tremulant ");
static SHOE_NAMES: [[u8; 12]; ENCLOSURES] = numbered(b"Expression ");

const fn text(name: &'static [u8]) -> &'static str {
    match core::str::from_utf8(name) {
        Ok(s) => s,
        Err(_) => panic!("a name is ASCII"),
    }
}

const ON_OFF: &[&str] = &["Off", "On"];

const fn switch(id: u32, name: &'static str, module: &'static str, on: bool) -> Param {
    let default = if on { 1.0 } else { 0.0 };
    Param::new(id, name, 0.0, 1.0, default).module(module).labels(ON_OFF).widget(OSCAIRN_WIDGET_SWITCH)
}

const fn percent(id: u32, name: &'static str, module: &'static str, max: f64, default: f64) -> Param {
    Param::new(id, name, 0.0, max, default).module(module).unit("%").widget(OSCAIRN_WIDGET_KNOB)
}

const GLOBALS: [Param; 11] = [
    Param::new(VOLUME, "Volume", -60.0, 12.0, 0.0).module("Main").unit("dB").widget(OSCAIRN_WIDGET_KNOB),
    Param::new(TUNING, "Tuning", 390.0, 470.0, 440.0).module("Main").unit("Hz").widget(OSCAIRN_WIDGET_KNOB),
    percent(CRESCENDO, "Crescendo", "Main", 100.0, 0.0).widget(OSCAIRN_WIDGET_SLIDER).priority(2),
    switch(TUTTI, "Tutti", "Main", false),
    switch(BASS_COUPLER, "Bass Coupler", "Main", false),
    switch(MELODY_COUPLER, "Melody Coupler", "Main", false),
    percent(FLEXIBILITY, "Wind Flexibility", "Wind", 200.0, 100.0),
    percent(INSTABILITY, "Pipe Instability", "Wind", 200.0, 100.0),
    percent(CHIFF, "Chiff", "Wind", 200.0, 100.0),
    percent(TREMULANT_RATE, "Tremulant Rate", "Tremulants", 200.0, 100.0),
    percent(TREMULANT_DEPTH, "Tremulant Depth", "Tremulants", 200.0, 100.0),
];

const COUNT: usize = GLOBALS.len() + GENERALS + ENCLOSURES + TREMULANTS + COUPLERS + STOPS;

pub static TABLE: [Param; COUNT] = {
    let mut table = [GLOBALS[0]; COUNT];
    let (mut at, mut i) = (0, 0);
    while i < GLOBALS.len() {
        table[at] = GLOBALS[i];
        (at, i) = (at + 1, i + 1);
    }
    i = 0;
    while i < GENERALS {
        table[at] =
            switch(GENERAL + i as u32, text(&GENERAL_NAMES[i]), "Generals", false).widget(OSCAIRN_WIDGET_BUTTONS);
        (at, i) = (at + 1, i + 1);
    }
    i = 0;
    while i < ENCLOSURES {
        table[at] = percent(SHOE + i as u32, text(&SHOE_NAMES[i]), "Expression", 100.0, 100.0)
            .widget(OSCAIRN_WIDGET_SLIDER)
            .priority(if i == 0 { 1 } else { 0 });
        (at, i) = (at + 1, i + 1);
    }
    i = 0;
    while i < TREMULANTS {
        table[at] = switch(TREMULANT + i as u32, text(&TREMULANT_NAMES[i]), "Tremulants", false);
        (at, i) = (at + 1, i + 1);
    }
    i = 0;
    while i < COUPLERS {
        table[at] = switch(COUPLER + i as u32, text(&COUPLER_NAMES[i]), "Couplers", false);
        (at, i) = (at + 1, i + 1);
    }
    i = 0;
    while i < STOPS {
        let (mut on, mut j) = (false, 0);
        while j < INITIAL.len() {
            on = on || INITIAL[j] == i as u32;
            j += 1;
        }
        table[at] = switch(STOP + i as u32, text(&STOP_NAMES[i]), "Stops", on);
        (at, i) = (at + 1, i + 1);
    }
    table
};

/// Gives the engine one parameter's value.
pub fn apply(c: &mut Controls, id: u32, value: f64) {
    let (part, on) = (value as f32 / 100.0, value >= 0.5);
    match id {
        VOLUME => c.volume_db = value as f32,
        TUNING => c.tuning = value as f32,
        CRESCENDO => c.crescendo = part,
        TUTTI => c.tutti = on,
        BASS_COUPLER => c.bass_coupler = on,
        MELODY_COUPLER => c.melody_coupler = on,
        FLEXIBILITY => c.flexibility = part,
        INSTABILITY => c.instability = part,
        CHIFF => c.chiff = part,
        TREMULANT_RATE => c.tremulant_rate = part,
        TREMULANT_DEPTH => c.tremulant_depth = part,
        _ => match slot(id) {
            Some(Slot::Stop(i)) => c.drawn.stops.set(i, on),
            Some(Slot::Coupler(i)) => c.drawn.set_coupler(i, on),
            Some(Slot::Tremulant(i)) => c.drawn.set_tremulant(i, on),
            Some(Slot::Shoe(i)) => c.shoes[i] = part,
            None => {}
        },
    }
}

/// Gives the engine every value there is.
pub fn apply_all(c: &mut Controls, params: &Params) {
    for (i, p) in TABLE.iter().enumerate() {
        apply(c, p.id, params.at(i));
    }
}
