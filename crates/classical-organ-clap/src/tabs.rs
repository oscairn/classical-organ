// SPDX-License-Identifier: AGPL-3.0-or-later
//! What the layout's stop tabs (Layouts/widgets/stops.slint) draw. Stop names come from the widget's `names` input
//! (`oscairn/oscairn#951`); each block's feed (`oscairn.widget-data`) carries one word of marks per slot (0: no stop).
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

/// One feed a block of stops, one mark word per slot.
pub const FEEDS: u32 = (STOPS / BLOCK) as u32;
pub const LENGTH: usize = BLOCK;

const PRESENT: u8 = 1;
const REED: u8 = 2;
const VOICE_PALETTE: u8 = 4;
const PERCUSSION: u8 = 8;

/// Block `block` of the organ's stops.
pub fn numbers(organ: &Organ, block: usize) -> Vec<f32> {
    let mut out = vec![0.0; LENGTH];
    for stop in organ.stops.iter().filter(|s| usize::from(s.slot) / BLOCK == block) {
        out[usize::from(stop.slot) % BLOCK] = f32::from(marks(organ, stop));
    }
    out
}

/// A stop's marks: present, reed, voice palette, percussion.
fn marks(organ: &Organ, stop: &Stop) -> u8 {
    let mut m = PRESENT;
    for (rank, _) in &stop.ranks {
        if let Source::Modeled(pipe) = &organ.ranks[usize::from(*rank)].source {
            m |= if pipe.kind == Kind::Reed { REED } else { 0 } | if pipe.struck { PERCUSSION } else { 0 };
        }
    }
    let words: Vec<&str> = stop.name.split_whitespace().collect();
    if words.len() > 1 && words.contains(&"(VP)") {
        m |= VOICE_PALETTE;
    }
    m
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tab_says_its_marks() {
        let mut organ = Organ::built_in();
        let is = |organ: &Organ, block, slot, expected| {
            assert_eq!(numbers(organ, block)[slot] as u8, expected);
        };
        is(&organ, 0, 0, PRESENT);
        is(&organ, 0, 4, PRESENT);
        is(&organ, 0, 6, PRESENT);
        is(&organ, 0, 7, PRESENT | REED);
        is(&organ, 1, 7, PRESENT | REED);
        is(&organ, 0, 8, 0);
        assert!(numbers(&organ, 3).iter().all(|n| *n == 0.0));
        organ.stops[0].name = "Erzähler Celeste II 8' (VP)".into();
        is(&organ, 0, 0, PRESENT | VOICE_PALETTE);
        let rank = usize::from(organ.stops[0].ranks[0].0);
        let Source::Modeled(pipe) = &mut organ.ranks[rank].source else { unreachable!() };
        pipe.struck = true;
        is(&organ, 0, 0, PRESENT | VOICE_PALETTE | PERCUSSION);
    }

    #[test]
    fn the_widget_declares_names_and_block_size() {
        let widget = include_str!("../../../Layouts/widgets/stops.slint");
        assert!(widget.contains("in property <[string]> names;"));
        assert!(widget.contains(&format!("property <int> tabs: {BLOCK};")));
    }
}
