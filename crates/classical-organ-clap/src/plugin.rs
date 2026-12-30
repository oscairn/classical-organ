// SPDX-License-Identifier: AGPL-3.0-or-later
//! The plugin as the SDK runs it: notes and parameters to the engine, its sound to the host, and the saved state.
use std::cell::Cell;
use std::sync::atomic::Ordering;
use std::sync::Arc;

use classical_organ_core::document::FORMAT;
use classical_organ_core::{Controls, Organ, Registration, GENERALS};
use oscairn_plugin::clap_sys::ext::log::{CLAP_LOG_ERROR, CLAP_LOG_WARNING};
use oscairn_plugin::clap_sys::plugin_features;
use oscairn_plugin::{Asset, AudioPort, Block, Descriptor, Event, Host, Memory, Note, NotePort, Param, Params};
use oscairn_plugin::{Plugin, Status, VoiceContext, VoiceNote};
use serde_json::{json, Value};

use crate::denormals::Ftz;
use crate::model::{resolve, Item, Model, Pistons, Playing, Resolved};
use crate::notes::Notes;
use crate::params::{self, Slot, TABLE};
use crate::shared::Shared;

thread_local! {
    /// What the plugin just made shares: the SDK makes the plugin, and the shell around it takes this at once.
    pub static MADE: Cell<Option<Arc<Shared>>> = const { Cell::new(None) };
}

/// A choked note's end, ms: the engine's cut is silent before it.
const CHOKE_MS: f64 = 8.0;

pub struct ClassicalOrgan {
    shared: Arc<Shared>,
    /// None until the first block.
    engine: Option<Box<Playing>>,
    /// The last model's, while its pipes die away.
    outgoing: Option<Box<Playing>>,
    notes: Notes,
    /// The General pistons set by hand, over the model's. Void once `Shared::chosen` says so.
    pistons: [Option<Registration>; GENERALS],
    /// The pipes the host's voice budget lets it keep (0: no limit).
    voice_limit: usize,
}

impl ClassicalOrgan {
    /// Audio thread: takes up the engine the main thread prepared, once the one before the last is out of the way.
    fn adopt(&mut self, params: &Params) {
        if self.shared.pending.is_empty() || self.outgoing.is_some() || !self.shared.retired.is_empty() {
            return;
        }
        let Some(mut playing) = self.shared.pending.take() else { return };
        params::apply_all(&mut playing.engine.controls, params);
        playing.engine.silence(); // shoes and volume start where they are, not on their way there
        playing.engine.held = self.notes.held();
        playing.engine.set_limit(self.voice_limit);
        if let Some(mut old) = self.engine.replace(playing) {
            (old.engine.held, old.engine.cut) = ([0; 16], true);
            old.engine.follow();
            self.outgoing = Some(old);
        }
    }

    /// The keys changed. With `cut` the pipes that end do so in a few milliseconds.
    fn follow(&mut self, cut: bool) {
        if let Some(playing) = &mut self.engine {
            playing.engine.held = self.notes.held();
            playing.engine.cut = cut;
            playing.engine.follow();
        }
    }

    /// General piston `i`: its stops, couplers and tremulants are drawn, and all the others go in. With Set on it takes
    /// what is drawn instead, and Set goes off.
    fn press(&mut self, i: usize, params: &Params) {
        params.set(params::GENERAL + i as u32, 0.0);
        if self.shared.chosen.swap(false, Ordering::AcqRel) {
            self.pistons = [None; GENERALS];
        }
        if params.get(params::SET) >= 0.5 {
            params.set(params::SET, 0.0);
            self.pistons[i] = Some(params::registration(params));
        } else {
            self.recall(i, params);
        }
        self.shared.moved.store(true, Ordering::Release);
        if let Some(host) = self.shared.host.get() {
            host.request_callback();
        }
    }

    fn recall(&mut self, i: usize, params: &Params) {
        self.adopt(params);
        // without an engine the plugin is not active (or failed to activate): never block on the main mutex
        let Some(organ) = self
            .engine
            .as_ref()
            .map(|p| p.engine.organ().clone())
            .or_else(|| self.shared.try_main().map(|m| m.model.organ.clone()))
        else {
            return;
        };
        // a piston neither set nor in the model moves nothing
        if let Some(general) = self.pistons[i].as_ref().or(organ.generals.get(i)) {
            for p in &TABLE {
                let Some(on) = params::drawn(general, p.id) else { continue };
                params.set(p.id, f64::from(on));
                if let Some(playing) = &mut self.engine {
                    params::apply(&mut playing.engine.controls, p.id, f64::from(on));
                }
            }
        }
    }

    fn end(&mut self, asked: &Note, cut: bool, block: &Block) {
        let tail = self.engine.as_ref().map_or(0, |p| p.engine.tail());
        self.notes.off(asked, if cut { (CHOKE_MS * 0.001 * block.rate()) as u32 } else { tail }, cut);
        self.follow(cut);
    }
}

/// The parameter and the id of every stop, coupler and tremulant.
fn switches(organ: &Organ) -> impl Iterator<Item = (u32, &String)> {
    let stops = organ.stops.iter().map(|s| (params::STOP + u32::from(s.slot), &s.id));
    let couplers = organ.couplers.iter().map(|c| (params::COUPLER + u32::from(c.slot), &c.id));
    let tremulants = organ.tremulants.iter().map(|t| (params::TREMULANT + u32::from(t.slot), &t.id));
    stops.chain(couplers).chain(tremulants)
}

/// The ids of the stops, couplers and tremulants `on` says are drawn.
fn names(organ: &Organ, on: impl Fn(u32) -> bool) -> Vec<&str> {
    switches(organ).filter(|(id, _)| on(*id)).map(|(_, name)| name.as_str()).collect()
}

/// What `ids` draw on `organ`; one it does not have is left out.
fn registration(organ: &Organ, ids: &[String]) -> Registration {
    let mut c = Controls::default();
    switches(organ).filter(|(_, name)| ids.contains(name)).for_each(|(id, _)| params::apply(&mut c, id, 1.0));
    c.drawn
}

/// The state beyond the parameters: the model by name, and what is drawn by the model's own ids. `generals` is there only
/// when a piston was set by hand: a list like the model's, null for a piston left as the model has it. `bassSplit` is the
/// parameter again: the SDK does not say which ones a state had, and one without it gets the model's.
fn body(model: &Model, params: &Params, pistons: &[Option<Registration>; GENERALS]) -> Value {
    let item = model.item.as_ref().map(|i| json!({ "type": FORMAT, "id": i.id, "sha256": i.sha256 }));
    let (drawn, unplaced) = match &model.unplaced {
        Some(drawn) => (json!(drawn), true),
        None => (json!(names(&model.organ, |id| params.get(id) >= 0.5)), false),
    };
    let mut body = json!({ "model": item, "drawn": drawn, "bassSplit": params.get(params::BASS_SPLIT) });
    if unplaced {
        body["unplaced"] = Value::Bool(true);
    }
    let set = |(i, piston): (usize, &Option<Registration>)| match piston {
        Some(r) => json!(names(&model.organ, |id| params::drawn(r, id) == Some(true))),
        None => json!(model.pistons.get(i)),
    };
    let generals: Vec<Value> = pistons.iter().enumerate().map(set).collect();
    if generals.iter().any(|g| !g.is_null()) {
        body["generals"] = Value::Array(generals);
    }
    body
}

/// What [`body`] wrote.
struct Saved {
    item: Option<Item>,
    drawn: Vec<String>,
    pistons: Pistons,
    /// None in a state from before the parameter.
    split: Option<f64>,
    /// True when only `drawn` says what is drawn ([`Model::unplaced`]).
    unplaced: bool,
}

fn read_body(body: &[u8]) -> Option<Saved> {
    const MAX_STATE_BODY: usize = 256 * 1024;
    if body.len() > MAX_STATE_BODY {
        return None;
    }
    let body: Value = serde_json::from_slice(body).ok()?;
    let text = |v: &Value| v.as_str().map(str::to_owned);
    let safe_field =
        |v: &Value| v.as_str().filter(|s| s.len() <= 64 && !s.chars().any(char::is_control)).map(str::to_owned);
    let item = match body.get("model")? {
        Value::Null => None,
        m if m.get("type")? == FORMAT => {
            let id = safe_field(m.get("id")?)?;
            if id.is_empty() {
                return None;
            }
            let sha256 = safe_field(m.get("sha256")?)?;
            Some(Item { id, sha256 })
        }
        _ => return None,
    };
    let ids = |v: &Value| Some(v.as_array()?.iter().filter_map(text).collect::<Vec<_>>());
    // not in a state from before pistons could be set
    let pistons = match body.get("generals") {
        Some(generals) => generals.as_array()?.iter().map(ids).collect(),
        None => Pistons::new(),
    };
    let split = body.get("bassSplit").and_then(Value::as_f64);
    let unplaced = body.get("unplaced") == Some(&Value::Bool(true));
    Some(Saved { item, drawn: ids(body.get("drawn")?)?, pistons, split, unplaced })
}

impl Plugin for ClassicalOrgan {
    const DESCRIPTOR: Descriptor = Descriptor {
        id: c"org.oscairn.classical-organ",
        name: c"Oscairn Classical Organ",
        vendor: c"Oscairn",
        version: c"0.7.4",
        description: c"A pipe organ: modeled and sampled ranks, couplers, wind, swell, tremulants and crescendo",
        url: c"https://github.com/oscairn/classical-organ",
        features: &[plugin_features::CLAP_PLUGIN_FEATURE_INSTRUMENT, plugin_features::CLAP_PLUGIN_FEATURE_STEREO],
    };
    const PARAMS: &'static [Param] = &TABLE;
    /// 2: each division's stops have a block of slots of their own.
    const STATE_VERSION: u32 = 2;
    const AUDIO_OUTPUTS: &'static [AudioPort] = &[AudioPort::STEREO];
    const NOTE_INPUTS: &'static [NotePort] = &[NotePort::CLAP_AND_MIDI];
    const DECLARES_MEMORY: bool = true;
    const LISTS_ASSETS: bool = true;
    const VOICE_BUDGET: bool = true;

    fn new(_host: Host) -> Self {
        let shared = Arc::new(Shared::new());
        MADE.set(Some(shared.clone()));
        Self { shared, engine: None, outgoing: None, notes: Notes::new(), pistons: [None; GENERALS], voice_limit: 0 }
    }

    fn accepts_rate(rate: f64) -> bool {
        (8000.0..=768_000.0).contains(&rate)
    }

    fn activate(&mut self, rate: f64, _max_frames: u32) {
        self.deactivate();
        let mut main = self.shared.main();
        main.rate = Some(rate as f32);
        match main.model.engine(rate as f32) {
            Ok(engine) => drop(self.shared.pending.put(Some(Box::new(engine)))),
            // checked when it was chosen, at this rate or another: silence, and a line that says why
            Err(e) => {
                if let Some(host) = self.shared.host.get() {
                    host.log(CLAP_LOG_ERROR, &format!("the model cannot play at {rate} Hz: {e}"));
                }
            }
        }
    }

    fn deactivate(&mut self) {
        self.shared.main().rate = None;
        (self.engine, self.outgoing) = (None, None);
        self.shared.pending.take();
        self.shared.retired.take();
        self.notes.clear();
    }

    fn reset(&mut self) {
        self.notes.clear();
        for playing in [&mut self.engine, &mut self.outgoing].into_iter().flatten() {
            playing.engine.silence();
            if let Some(streamer) = &playing.streamer {
                if playing.engine.take_wake() {
                    streamer.wake();
                }
            }
        }
    }

    fn event(&mut self, event: &Event, block: &mut Block) {
        match *event {
            Event::NoteOn { note, .. } => {
                if let Some(out) = self.notes.on(note) {
                    block.note_end(out, 0);
                }
                self.follow(false);
            }
            Event::NoteOff { note, .. } => self.end(&note, false, block),
            Event::Choke(note) => self.end(&note, true, block),
            Event::Param { id, value, note } if note == Note::ANY => {
                if let Some(i) = id.checked_sub(params::GENERAL).filter(|i| *i < GENERALS as u32) {
                    if value >= 0.5 {
                        self.press(i as usize, block.params());
                    }
                    return;
                }
                if let Some(playing) = &mut self.engine {
                    params::apply(&mut playing.engine.controls, id, value);
                }
            }
            // all sound off, all notes off
            Event::Midi { port, data: [status, controller @ (120 | 123), _] } if status & 0xf0 == 0xb0 => {
                let note = Note { port: port as i16, channel: i16::from(status & 0x0f), ..Note::ANY };
                self.end(&note, controller == 120, block);
            }
            _ => {}
        }
    }

    fn render(&mut self, block: &mut Block) {
        let _ftz = Ftz::new();
        self.adopt(block.params());
        let frames = block.frames() as u32;
        let mut silent = true;
        if let Some([left, right]) = block.outputs::<2>(0) {
            for playing in [&mut self.engine, &mut self.outgoing].into_iter().flatten() {
                playing.engine.render(left, right);
                if let Some(streamer) = &playing.streamer {
                    if playing.engine.take_wake() {
                        streamer.wake();
                    }
                }
                silent &= playing.engine.active() == 0;
            }
        }
        self.notes.pass(frames, silent, |note, at| block.note_end(note, at));
        if self.outgoing.as_ref().is_some_and(|old| old.engine.active() == 0) {
            // the place is empty: `adopt` waits for that before there is an outgoing engine
            self.shared.retired.put(self.outgoing.take());
            if let Some(host) = self.shared.host.get() {
                host.request_callback();
            }
        }
    }

    fn status(&self, _input_silent: bool) -> Status {
        let sounds = self.engine.as_ref().is_some_and(|p| p.engine.active() > 0) || self.outgoing.is_some();
        if sounds || !self.notes.is_empty() || !self.shared.pending.is_empty() {
            Status::Continue
        } else {
            Status::Sleep
        }
    }

    fn tail(&self) -> u32 {
        self.engine.as_ref().map_or(0, |p| p.engine.tail())
    }

    fn on_main_thread(&mut self) {
        self.shared.retired.take();
    }

    fn save_state(&self, params: &Params, out: &mut Vec<u8>) -> bool {
        // the SDK's own format: the body needs the parameters, which `save` does not get
        let void = self.shared.chosen.load(Ordering::Acquire);
        let pistons = if void { &[None; GENERALS] } else { &self.pistons };
        let body = body(&self.shared.main().model, params, pistons).to_string();
        let values = TABLE.iter().enumerate().map(|(i, p)| (p.id, params.at(i)));
        *out = oscairn_plugin::write_state(Self::STATE_VERSION, values, body.as_bytes());
        true
    }

    fn load(&mut self, version: u32, body: &[u8], params: &Params) -> Result<(), String> {
        let Saved { item: saved, drawn, pistons, split, unplaced } =
            read_body(body).ok_or("the state's model is malformed")?;
        let unplaced = unplaced || version < 2;
        let host = self.shared.host.get().ok_or("a state before the plugin's init")?;
        let ready = |model: Model| self.shared.prepare(&model).map(|engine| (model, engine));
        let mut changed = false;
        let mut loaded = None;
        if let Some(item) = &saved {
            let models = host.models();
            let found = match resolve(&models, item) {
                Resolved::Same(m) => Ok(m),
                Resolved::Changed(m) => {
                    changed = true;
                    let why = "has changed since this was saved; the installed one plays";
                    host.log(CLAP_LOG_WARNING, &format!("the organ model {} {why}", item.id));
                    Ok(m)
                }
                Resolved::Missing => Err("it is not installed".to_owned()),
            };
            loaded = match found.and_then(|m| Model::load(m, host)).and_then(ready) {
                Ok(both) => Some(both),
                Err(e) => {
                    let why = format!("the organ model {} cannot play, Oscairn plays instead: {e}", item.id);
                    host.log(CLAP_LOG_ERROR, &why);
                    Some(ready(Model::missing(item.clone(), pistons.clone(), unplaced.then(|| drawn.clone())))?)
                }
            };
        }
        let (model, engine) = match loaded {
            Some(both) => both,
            None => ready(Model::built_in())?,
        };
        if (changed || unplaced) && !model.missing {
            // its slots may have moved: what was drawn is drawn by name
            for p in TABLE.iter().filter(|p| !matches!(params::slot(p.id), None | Some(Slot::Shoe(_)))) {
                let on = names(&model.organ, |id| id == p.id).iter().any(|n| drawn.iter().any(|d| d == n));
                params.set(p.id, f64::from(on));
            }
        }
        self.pistons = [None; GENERALS];
        if !model.missing {
            for (piston, ids) in self.pistons.iter_mut().zip(&pistons) {
                *piston = ids.as_ref().map(|ids| registration(&model.organ, ids));
            }
        }
        self.shared.chosen.store(false, Ordering::Release);
        let split = split.filter(|s| s.is_finite()).map(|s| s.round().clamp(36.0, 67.0));
        params.set(params::BASS_SPLIT, split.unwrap_or(model.organ.bass_coupler_top.into()));
        // a sound never opens ready to overwrite a piston
        params.set(params::SET, 0.0);
        self.shared.publish(model, engine);
        Ok(())
    }

    fn param_default(&self, id: u32) -> Option<f64> {
        params::initial(&self.shared.main().model.organ, id)
    }

    fn memory(&self, rate: f64, _max_frames: u32) -> Option<Memory> {
        let main = self.shared.main();
        let (waves, samples) = main.model.bytes(rate as f32);
        Some(Memory { shared_bytes: waves, context_bytes: main.model.context_bytes(), asset_bytes: samples })
    }

    fn assets(&self, out: &mut Vec<Asset>) {
        let main = self.shared.main();
        // the built-in organ plays without them, so the host may load the state with any of them missing
        let mut add = |path: String, sha256: &str| {
            out.push(Asset { library: String::new(), path, sha256: sha256.to_owned(), optional: true });
        };
        if let Some(item) = &main.model.item {
            add(format!("{FORMAT}:{}", item.id), &item.sha256);
        }
        for id in main.model.organ.samples() {
            add(format!("sample:{id}"), id);
        }
    }

    fn set_voice_limits(&mut self, limit: u32, contexts: &[VoiceContext]) {
        // one sound: the smallest limit given, 0 being none
        let given = contexts.iter().map(|c| c.limit).chain([limit]).filter(|&l| l > 0);
        self.voice_limit = given.min().unwrap_or(0) as usize;
        if let Some(playing) = &mut self.engine {
            playing.engine.set_limit(self.voice_limit);
        }
    }

    fn active_voices(&self) -> (u32, f64) {
        let engines = [&self.engine, &self.outgoing].into_iter().flatten();
        (engines.map(|p| p.engine.active()).sum::<usize>() as u32, 0.0)
    }

    fn voice_notes(&self, out: &mut [VoiceNote]) -> usize {
        // a note's pipes are those on its key: a coupler sounds the same key on another division's ranks
        // shortcut: an octave coupler's or an extended rank's pipes on another key count for that key's note, if any
        let mut keys = [(0u32, 0.0f32); 128];
        for (key, loudness) in [&self.engine, &self.outgoing].into_iter().flatten().flat_map(|p| p.engine.pipes()) {
            let k = &mut keys[usize::from(key) & 127];
            *k = (k.0 + 1, k.1.max(loudness));
        }
        let mut n = 0;
        let sounding = self.notes.all().map(|note| (note, keys[note.key as usize & 127])).filter(|(_, k)| k.0 > 0);
        for (slot, (note, (voices, loudness))) in out.iter_mut().zip(sounding) {
            *slot = VoiceNote {
                note_id: note.id,
                port_index: note.port,
                channel: note.channel,
                key: note.key,
                voices,
                loudness,
            };
            n += 1;
        }
        n
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn read_body_rejects_oversized_empty_id_and_control_chars() {
        let good = format!(r#"{{"model":{{"type":"{FORMAT}","id":"com.example.a","sha256":"abc"}},"drawn":[]}}"#);
        let parsed = read_body(good.as_bytes()).expect("valid state body");
        assert_eq!(parsed.item, Some(Item { id: "com.example.a".into(), sha256: "abc".into() }));

        let empty_id = format!(r#"{{"model":{{"type":"{FORMAT}","id":"","sha256":"abc"}},"drawn":[]}}"#);
        assert!(read_body(empty_id.as_bytes()).is_none());

        let ctrl_id = format!(r#"{{"model":{{"type":"{FORMAT}","id":"bad\nid","sha256":"abc"}},"drawn":[]}}"#);
        assert!(read_body(ctrl_id.as_bytes()).is_none());

        let huge = format!("{}{good}", " ".repeat(260 * 1024));
        assert!(read_body(huge.as_bytes()).is_none());
    }
}
