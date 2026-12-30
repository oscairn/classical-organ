# Organ models

A model is one whole organ: its divisions, stops, ranks, couplers, wind chests, swell boxes, tremulants and crescendo. The
built-in one, **Oscairn**, is compiled in
([`oscairn.json`](../crates/classical-organ-core/src/oscairn.json) is its document and a full example). Others are
library items of the type `org.oscairn.classical-organ.model` ([its
declaration](../Types/org.oscairn.classical-organ/model.json)): a folder `<name>.oorgan-model` holding `model.json`,
installed under `Items/org.oscairn.classical-organ.model/`.

A document is checked before anything is changed. An unknown field, an unknown reference or a value out of its range
refuses the whole document, with a message that says where. The largest document is 4 MiB.

## A small organ

```json
{
  "format": "org.oscairn.classical-organ.model",
  "version": 1,
  "info": {"id": "org.example.chamber-organ", "name": "Chamber Organ"},
  "chests": [{"id": "main", "capacity": 250, "supply": 1500, "enclosure": "box"}],
  "enclosures": [{"id": "box", "name": "Box", "closed": {"level": -14, "shelf_hz": 900, "shelf": -12}}],
  "divisions": [{"id": "manual", "name": "Manual", "channel": 1}],
  "ranks": [
    {
      "id": "flute", "source": "modeled", "footage": 8, "low": 36, "high": 96, "chest": "main", "spread": 0.4,
      "pipe": {
        "kind": "flue",
        "harmonics": [[36, [0, -30, -14, -40, -26]], [96, [0, -40, -30]]],
        "speaking": {"ms": [[36, 80], [96, 15]], "tilt": -8},
        "chiff": {"level": -18, "ms": [[36, 70], [96, 18]]},
        "breath": -56, "drift": 1, "variation": 0.5,
        "release": [[36, 150], [96, 50]]
      }
    }
  ],
  "stops": [
    {"slot": 0, "id": "gedackt-8", "name": "Gedackt 8'", "division": "manual", "ranks": [{"rank": "flute"}]},
    {"slot": 1, "id": "flute-4", "name": "Flute 4'", "division": "manual", "ranks": [{"rank": "flute", "shift": 12}]}
  ],
  "couplers": [{"slot": 0, "id": "octave", "name": "Octave", "from": "manual", "to": "manual", "shift": 12}],
  "tremulants": [{"slot": 0, "id": "tremulant", "name": "Tremulant", "chests": ["main"], "rate": 5.5, "depth": 0.1}],
  "initial": ["gedackt-8"],
  "crescendo": [["gedackt-8"], ["flute-4"], ["octave"]]
}
```

## Fields

`info` is the library's block: `id` and `name` are needed, and the other members the library writes are accepted. An id
is permanent: saved sounds name the model by it.

| List | At most | Members |
| --- | --- | --- |
| `chests` | 32 | `id`; `capacity`, the air it stores, and `supply`, the air that comes in, both in pipes for one unit of pressure; `enclosure`, the swell box it stands in, if any |
| `enclosures` | 8 | `id`, `name`; `closed`: the box's `level` in dB with the shoe closed, and `shelf`, what is lost beyond it above `shelf_hz` |
| `divisions` | 8 | `id`, `name`; `channel`, its MIDI channel, 1 to 16. A channel no division has plays the first. The [Bass and Melody Couplers](parameters.md) work between the ids `great`, `pedal` and `swell` |
| `ranks` | 512 | [below](#ranks) |
| `stops` | 512 | `slot`, `id`, `name`, `division`; `ranks`, 1 to 16 of `{"rank", "shift"}`, `shift` in semitones above the key |
| `couplers` | 64 | `slot`, `id`, `name`; `from`, the division whose keys it takes, `to`, the one that sounds, and `shift` in semitones; or `"unison_off": true` in place of `to`: `from`'s own keys no longer sound it |
| `tremulants` | 16 | `slot`, `id`, `name`; the `chests` it shakes, `rate` in Hz, `depth` as a part of the pressure |
| `initial` | | the stops, couplers and tremulants drawn when the organ is chosen, by id |
| `crescendo` | 128 | its steps after "none", each a list of ids it adds to the steps before |
| `generals` | 10 | what the General pistons draw, each a list of ids. A piston puts in every stop, coupler and tremulant it does not name. From plugin version 0.3.0: older ones refuse a document that has it |
| `bassCouplerTop` | | no list but one MIDI key, 36 to 67 (C2 to G4): the highest key of the Great the [Bass Coupler](parameters.md) takes, where the Bass Split starts. Without it, 59 (B3). From plugin version 0.4.0: older ones refuse a document that has it |
| `bassCouplerMode` | | optional: `"lowest"` (the default: always plays the lowest key held on the Great at or below the Bass Split) or `"noRetrigger"` (Rodgers-style: latches only on a fresh lowest key-down at or below the Bass Split; releasing the latched key while higher keys remain held silences the pedal until a fresh lowest key-down) |

A **slot** ties a coupler or tremulant to a parameter ([ids](parameters.md)), so it is permanent too: automation
and saved sounds follow it. A stop's `slot` gives its order: the plugin counts each division's stops in that order from the
start of the division's own block of 32 parameters. So a new stop goes after the others of its division, and a new
division after the other divisions. An enclosure's slot is its place in the list. Stops, couplers and tremulants share one set of
ids.

A pipe that several stops or couplers ask for sounds once, as in an organ. Couplers take the keys that are played, not
the ones another coupler adds.

A stop of two or more modeled ranks whose pipes are in tune with each other (a mixture, a cornet, a sesquialtera) sounds
as **one pipe a key**, so a Mixture IV costs what a Principal does. That needs nothing in the document. The ranks must be
of one `kind`, chest and `wind`; on every key their pitches must be different whole multiples of one frequency, within 2.5
cents (a celeste's are not, and it stays two pipes); and no other stop may play them, unless it plays the same list. Each
harmonic is as loud as its own rank has it. What the one pipe does not have is what the ranks do to each other and apart:

- they do not beat against each other: harmonics that fall together have their mean level;
- they come to speech, wander and die away together, at the mean of the ranks' times, and share one noise;
- all the harmonics stand at one place between left and right, with the ranks' level on either side;
- a rank that a stop plays at several `shift`s does not share a pipe between two keys.

### Ranks

`id`; `source`, `modeled` or `sampled`; `footage`, 8 for a rank that sounds the key's own pitch; `low` and `high`, its
first and last key; `chest`; `level` in dB; `spread`, how far left and right its pipes stand, 0 to 1; and `wind`:
`airflow`, the air of its middle C pipe (1), and what a whole unit of pressure does to its `pitch` in cents (40) and
`level` in dB (12).

Values that change over a rank are `[key, value]` points with straight lines between them. A key is a MIDI key.

A **modeled** rank has `pipe`:

| Member | What it is |
| --- | --- |
| `kind` | `flue` or `reed`: a reed sounds almost whole at once and starts a little flat |
| `harmonics` | `[key, [dB, ...]]` points: each harmonic's level from the first, at most 64 |
| `speaking` | `ms`, the time to come to speech, and `tilt`, how much softer each next harmonic is until then, dB. A flue pipe speaks from its octave: its first harmonic starts 6 dB down, its second 6 dB up, its third 4 dB up, and the tilt goes on from there |
| `chiff` | optional: the noise of the attack, `level` in dB and `ms` |
| `breath` | optional: the noise of the sounding pipe, dB |
| `detune` | cents off, for a celeste |
| `drift`, `variation` | how far a pipe wanders, in cents, and how much each differs from its neighbours, 0 to 1 |
| `release` | the time it dies away in, ms |
| `struck` | optional, `true` for chimes or a harp: the pipe dies away by `release` as soon as it has spoken, whether its key is held or not. From plugin version 0.3.0 |

A **sampled** rank has `pipes`, a list by rising `key`. A key without one is silent. Each pipe has `tune` (cents),
`level` (dB) and

- `attacks`, 1 to 4 of `{"sample", "loops", "max_silence_ms"}`. `loops` is up to 16 `[start, end]` pairs of frames, the
  end not played: the pipe plays to the end of one, goes to its start, and draws the next among those still ahead.
  `max_silence_ms` chooses the attack by how long the pipe has been silent: the limits rise and the last has none.
- `releases`, up to 4 of `{"sample", "start", "max_hold_ms"}`. `start` is the first frame, for a tail inside the attack's
  own recording. `max_hold_ms` chooses the tail by how long the key was held, in the same way. Without releases, the loop
  fades.

A `sample` is the id of a sample in an installed Oscairn Sample Pack (64 hex digits). Modeled and sampled ranks may stand
in one organ, on the same chests and in the same boxes.

## Converting GrandOrgue and Hauptwerk sets

`oscairn-organ-convert` (`crates/classical-organ-convert`) converts GrandOrgue (`.organ` / ODF) and unencrypted
Hauptwerk (`.Organ_Hauptwerk_xml`) organ definitions into an RFC 0052 model folder
(`Items/org.oscairn.classical-organ.model/<slug>.oorgan-model/model.json`) and a deduplicated `.osp` sample pack
(`Samples/<slug>.osp`):

```sh
cargo run --release -p oscairn-classical-organ-convert -- path/to/organ.organ --out ./converted
cargo run --release -p oscairn-classical-organ-convert -- path/to/organ.Organ_Hauptwerk_xml --out ./converted --mono --max-releases 2
```

Encrypted Hauptwerk sample sets are refused. Every skipped or approximated element (such as pistons, console panels, or
excess divisions) is listed in the conversion report, along with the total uncompressed PCM size.

## Limits today

- Short samples and short loops stay in RAM; longer pipe loops and release tails preload ~250 ms heads and stream from
  disk via `oscairn-sample-io` (default ring pool: 256 on embedded Linux ARM/AArch64, 2048 on desktop, overridable via
  `OSCAIRN_MAX_STREAM_RINGS`).
- A release joins its loop with a short crossfade, not matched in phase.
- At most 2048 pipes sound at once, or fewer if the host sets a limit (`oscairn.voice-budget`). Past that, the quietest
  of those dying away go first. Then whole ranks go, the ones least heard in what is played: soft flutes, strings and
  celestes before Principals, mixtures, reeds and the pedal's 16'. How much a rank is heard is worked out from its
  `level`, `harmonics` and `footage` and its swell box; a sampled rank counts by its `level`. Each key of each division
  keeps at least one pipe while there are as many, and the pipes of an octave coupler go before those of the played keys.
  A rank with room for some of its keys alone keeps the lowest and the highest. Pipes given up come back at the next key,
  or under held keys once the limit is half as high again or an eighth past all that is asked for.
- A stop plays each of its ranks at one interval. A mixture that breaks back is made of ranks that each cover a part of
  the keyboard, as in the [chapel organs](chapel-organs.md).
