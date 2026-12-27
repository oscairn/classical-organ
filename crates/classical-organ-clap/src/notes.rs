// SPDX-License-Identifier: AGPL-3.0-or-later
//! The host's notes: which keys they hold, and when each has ended.
use oscairn_plugin::Note;

/// Notes at once, those whose pipes die away included.
const NOTES: usize = 256;

#[derive(Clone, Copy)]
struct Active {
    note: Note,
    /// None while the key is held; then samples until the note has ended.
    left: Option<u32>,
}

pub struct Notes {
    active: Vec<Active>,
}

/// Whether the host's `asked` names `note`: -1 names any.
fn names(asked: &Note, note: &Note) -> bool {
    (asked.id == -1 || asked.id == note.id)
        && (asked.port == -1 || asked.port == note.port)
        && (asked.channel == -1 || asked.channel == note.channel)
        && (asked.key == -1 || asked.key == note.key)
}

impl Notes {
    pub fn new() -> Self {
        Self { active: Vec::with_capacity(NOTES) }
    }
    pub fn is_empty(&self) -> bool {
        self.active.is_empty()
    }
    pub fn clear(&mut self) {
        self.active.clear();
    }

    /// Adds a note, in the place of one that is ending when there is no other. Gives back the note that has no place.
    pub fn on(&mut self, note: Note) -> Option<Note> {
        if !(0..128).contains(&note.key) {
            return Some(note);
        }
        let new = Active { note, left: None };
        if self.active.len() < NOTES {
            self.active.push(new);
            return None;
        }
        let ending = self.active.iter_mut().filter(|a| a.left.is_some()).min_by_key(|a| a.left);
        ending.map_or(Some(note), |a| Some(std::mem::replace(a, new).note))
    }

    /// The keys of the notes `asked` names go up; their notes end in `tail` samples. With `cut`, notes already
    /// releasing are shortened to `tail` too.
    pub fn off(&mut self, asked: &Note, tail: u32, cut: bool) {
        for a in self.active.iter_mut().filter(|a| names(asked, &a.note)) {
            match &mut a.left {
                None => a.left = Some(tail),
                Some(left) if cut => *left = (*left).min(tail),
                Some(_) => {}
            }
        }
    }

    /// Every note, those whose pipes die away included.
    pub fn all(&self) -> impl Iterator<Item = &Note> {
        self.active.iter().map(|a| &a.note)
    }

    /// The keys held, by MIDI channel.
    pub fn held(&self) -> [u128; 16] {
        let mut held = [0; 16];
        for a in self.active.iter().filter(|a| a.left.is_none()) {
            held[a.note.channel.max(0) as usize & 15] |= 1 << a.note.key;
        }
        held
    }

    /// `frames` samples pass. `ended` takes each note that ends in them, with its sample, and says whether the host did;
    /// a note it did not is ended again at the next run. With `silent`, no pipe sounds any more.
    pub fn pass(&mut self, frames: u32, silent: bool, mut ended: impl FnMut(Note, u32) -> bool) {
        self.active.retain_mut(|a| {
            let Some(left) = &mut a.left else { return true };
            if *left <= frames || silent {
                let at = (*left).min(frames);
                *left = 0;
                return !ended(a.note, at);
            }
            *left -= frames;
            true
        });
    }
}
