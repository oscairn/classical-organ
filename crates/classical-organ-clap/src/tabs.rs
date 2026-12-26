// SPDX-License-Identifier: AGPL-3.0-or-later
//! What the layout's stop tabs (Layouts/widgets/stops.slint) draw. A widget is given the values of its parameters and not
//! their names, so each block of stops is a feed of numbers (`oscairn.widget-data`): for each of its slots a word of marks
//! (0: no stop), then the footage and the name, three characters a number.
use std::ffi::{c_char, CStr};

use classical_organ_core::document::{Kind, Source, Stop};
use classical_organ_core::{Organ, BLOCK, STOPS};
use oscairn_plugin::clap_sys::host::clap_host;
use oscairn_plugin::clap_sys::id::clap_id;
use oscairn_plugin::clap_sys::plugin::clap_plugin;

// The extension, which the SDK this plugin is pinned to does not have yet (oscairn-clap/widget-data.h).
// shortcut: goes when the SDK has it, as `crate::shell` does.
pub const OSCAIRN_EXT_WIDGET_DATA: &CStr = c"oscairn.widget-data/draft-1";
/// The feed is read again only when the plugin says it changed.
pub const FOLLOWS_STATE: u32 = 1;

#[repr(C)]
pub struct FeedInfo {
    pub id: clap_id,
    pub name: [c_char; 64],
    pub max_length: u32,
    pub follows: u32,
}
#[repr(C)]
pub struct PluginWidgetData {
    pub feed_count: Option<unsafe extern "C" fn(*const clap_plugin) -> u32>,
    pub feed: Option<unsafe extern "C" fn(*const clap_plugin, u32, *mut FeedInfo) -> bool>,
    pub feed_read: Option<unsafe extern "C" fn(*const clap_plugin, clap_id, *mut f32, u32) -> u32>,
}
#[repr(C)]
pub struct HostWidgetData {
    pub feed_changed: Option<unsafe extern "C" fn(*const clap_host, clap_id)>,
}

/// One feed a block of stops.
pub const FEEDS: u32 = (STOPS / BLOCK) as u32;
/// Numbers of the footage and of the name (a name is at most 64 bytes).
const CHIP: usize = 3;
const NAME: usize = 22;
const SLOT: usize = 1 + CHIP + NAME;
pub const LENGTH: usize = BLOCK * SLOT;

const PRESENT: u8 = 1;
const REED: u8 = 2;
const VOICE_PALETTE: u8 = 4;
const PERCUSSION: u8 = 8;

/// Block `block` of the organ's stops.
pub fn numbers(organ: &Organ, block: usize) -> Vec<f32> {
    let mut out = vec![0.0; LENGTH];
    for stop in organ.stops.iter().filter(|s| usize::from(s.slot) / BLOCK == block) {
        let (name, chip, marks) = face(organ, stop);
        let slot = &mut out[usize::from(stop.slot) % BLOCK * SLOT..][..SLOT];
        slot[0] = f32::from(marks);
        write(&chip, &mut slot[1..=CHIP]);
        write(&name, &mut slot[1 + CHIP..]);
    }
    out
}

/// Three characters a number, the first the highest: a float holds 24 bits exactly.
fn write(text: &str, out: &mut [f32]) {
    let mut codes = text.chars().map(code);
    for n in out {
        *n = (0..3).fold(0, |n, _| n << 8 | u32::from(codes.next().unwrap_or(0))) as f32;
    }
}

/// Windows-1252's characters from 0x80 on that are not Latin-1's; a space where it has none.
const MORE: &str = "€ ‚ƒ„…†‡ˆ‰Š‹Œ Ž  ‘’“”•–—˜™š›œ žŸ";

/// A character's place in the widget's own list.
// shortcut: Windows-1252, others drawn as "?". More rows in both lists when a model's names need them.
fn code(c: char) -> u8 {
    match u8::try_from(c) {
        Ok(b) if !(0x7f..0xa0).contains(&b) => b,
        _ => MORE.chars().position(|m| m == c).map_or(b'?', |i| 0x80 + i as u8),
    }
}

/// A stop as its tab has it: the name without what is said beside it, its footage (or a mixture's ranks), its marks.
fn face(organ: &Organ, stop: &Stop) -> (String, String, u8) {
    let mut marks = PRESENT;
    for (rank, _) in &stop.ranks {
        if let Source::Modeled(pipe) = &organ.ranks[usize::from(*rank)].source {
            marks |= if pipe.kind == Kind::Reed { REED } else { 0 } | if pipe.struck { PERCUSSION } else { 0 };
        }
    }
    let mut words: Vec<&str> = stop.name.split_whitespace().collect();
    if words.len() > 1 && words.contains(&"(VP)") {
        words.retain(|w| *w != "(VP)");
        marks |= VOICE_PALETTE;
    }
    let feet = |w: &&str| w.starts_with(|c: char| c.is_ascii_digit()) && w.ends_with(['\'', '’', '′']);
    let ranks = |w: &&str| w.starts_with(['I', 'V', 'X']) && w.chars().all(|c| "IVX-".contains(c));
    let at = words.iter().position(feet).or_else(|| words.iter().rposition(ranks));
    let mut chip = String::new();
    if let Some(at) = at {
        // 2 2/3' is two words
        let whole = |w: &&str| w.chars().all(|c| c.is_ascii_digit());
        let from = if at > 0 && words[at].contains('/') && whole(&words[at - 1]) { at - 1 } else { at };
        let said = words[from..=at].join(" ");
        if words.len() > at + 1 - from && said.chars().count() <= CHIP * 3 {
            words.drain(from..=at);
            chip = said;
        }
    }
    (words.join(" "), chip, marks)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(numbers: &[f32], slot: usize) -> (u8, String, String) {
        let s = &numbers[slot * SLOT..][..SLOT];
        let text = |n: &[f32]| -> String {
            let codes = n.iter().flat_map(|n| (*n as u32).to_be_bytes()[1..].to_vec()).filter(|b| *b != 0);
            codes
                .map(
                    |b| if (0x80..0xa0).contains(&b) { MORE.chars().nth(b as usize - 0x80).unwrap() } else { b.into() },
                )
                .collect()
        };
        (s[0] as u8, text(&s[1..=CHIP]), text(&s[1 + CHIP..]))
    }

    #[test]
    fn a_tab_says_the_name_the_footage_and_the_marks() {
        let mut organ = Organ::built_in();
        let is = |organ: &Organ, block, slot, marks, chip: &str, name: &str| {
            assert_eq!(read(&numbers(organ, block), slot), (marks, chip.into(), name.into()));
        };
        is(&organ, 0, 0, PRESENT, "8'", "Principal");
        is(&organ, 0, 4, PRESENT, "2 2/3'", "Twelfth");
        is(&organ, 0, 6, PRESENT, "III", "Mixture");
        is(&organ, 0, 7, PRESENT | REED, "8'", "Trumpet");
        is(&organ, 1, 7, PRESENT | REED, "8'", "Oboe");
        is(&organ, 0, 8, 0, "", "");
        assert!(numbers(&organ, 3).iter().all(|n| *n == 0.0));
        for (given, marks, chip, name) in [
            ("Erzähler Celeste II 8' (VP)", PRESENT | VOICE_PALETTE, "8'", "Erzähler Celeste II"),
            ("Viola 16' (2nd)", PRESENT, "16'", "Viola (2nd)"),
            ("Chœur – Złoty", PRESENT, "", "Chœur – Z?oty"),
            ("8'", PRESENT, "", "8'"),
            ("IV", PRESENT, "", "IV"),
            ("Vox Humana", PRESENT, "", "Vox Humana"),
            (&"é".repeat(32), PRESENT, "", &"é".repeat(32)),
            (&"x".repeat(64), PRESENT, "", &"x".repeat(64)),
        ] {
            organ.stops[0].name = given.into();
            is(&organ, 0, 0, marks, chip, name);
        }
        let rank = usize::from(organ.stops[0].ranks[0].0);
        let Source::Modeled(pipe) = &mut organ.ranks[rank].source else { unreachable!() };
        pipe.struck = true;
        assert_eq!(read(&numbers(&organ, 0), 0).0, PRESENT | PERCUSSION);
    }

    #[test]
    fn the_widget_has_the_same_characters_and_sizes() {
        let widget = include_str!("../../../Layouts/widgets/stops.slint");
        let list = widget.split_once("chars: [").unwrap().1.split_once("];").unwrap().0;
        let list: Vec<String> = serde_json::from_str(&format!("[{list}]")).unwrap();
        assert_eq!(list.len(), 256);
        for (i, text) in list.iter().enumerate().filter(|(_, text)| !text.is_empty()) {
            let mut c = text.chars();
            assert_eq!((c.next().map(code), c.next()), (Some(i as u8), None), "{text}");
        }
        let missing = (0x20..=0xff).filter(|i| list[*i].is_empty()).count();
        assert_eq!(missing, 1 + MORE.matches(' ').count(), "DEL and the places Windows-1252 leaves empty");
        for (name, value) in [("slot", SLOT), ("chip", CHIP), ("tabs", BLOCK)] {
            assert!(widget.contains(&format!("property <int> {name}: {value};")), "{name}");
        }
    }
}
