# Chapel organs

Seven organ models with the stops, couplers and General pistons of two-manual church and home consoles. They are in
[`Models/chapel/`](../Models/chapel) and need plugin version 0.4.0, the first that reads a model's Bass Coupler range.

Only the consoles are copied. **The voicing is our own, by rule** (one recipe for a principal, one for a stopped flute, and
so on, [from recorded pipes](#voicing)): none of these instruments was recorded or measured, so do not expect a model to
sound like the instrument it is named after.
The names say which console a model follows. Rodgers, Allen and Johannus have not made, endorsed or checked them.

| Model | Great | Swell | Pedal | More voices | Generals 1–10 | Voicing |
| --- | --- | --- | --- | --- | --- | --- |
| Rodgers 790C | 9 + Chimes | 13 | 10 | 7, 2, 4 (VP) | factory Memory 1: 1–5 prelude and choir, 6–10 hymns | American Classic |
| Rodgers 788L | 12 + Chimes | 14 | 10 | 11, 8, 7 (VP) | factory Memory 1: hymns | American Classic |
| Rodgers Imagine 235 | 11 + Chimes | 13 | 9 | | ours: hymns | American Classic |
| Allen LD-34 | 11 + Chimes | 13 | 13 | 5, 6, 3 (2nd) | factory Memory 16: hymns | American Classic |
| Allen AP-22 | 11 + Chimes | 13 | 13 | 5, 6, 3 (2nd) | factory Memory 16: hymns | American Classic |
| Johannus Studio 170 | 10 | 11 | 7 | | ours: hymns | Dutch Romantic |
| Johannus Opus 250 | 14 | 14 | 8 | | ours: hymns | Dutch Romantic |

Hymn Generals go from a very soft verse to nearly full organ. Every model has Swell to Great, Great to Pedal and Swell to
Pedal, and a tremulant for each manual; the 790C has Swell Unison Off too. The crescendo follows the hymn Generals and
leaves out the stops that beat.

**American Classic** has steady wind and a clean attack. **Dutch Romantic** has darker pipes, more chiff and wind that
gives more. Both are our reading of the style.

## Sources

| Model | Stop list | Generals |
| --- | --- | --- |
| Rodgers 790C | [owner's manual](https://www.churchofjesuschrist.org/bc/content/shared/english/pdf/callings/music/organ-manuals/OrganManual_Rodgers_Model_790C_eng.pdf), "Stop specification" | the same, "Memory 1 General Preset Registrations" |
| Rodgers 788L | [brochure](https://dafferorgans.com/wp-content/uploads/Pre-owned/788l.pdf); its Geigen Diapason has the registration sheet's name, Geigen Principal | [registration sheet](https://www.churchofjesuschrist.org/bc/content/shared/english/pdf/callings/music/organ-manuals/OrganManual_Rodgers_Model_788L_Preset_Organ_Registrations.pdf) |
| Rodgers Imagine 235 | [brochure](https://www.rodgersinstruments.com/uploads/235_Brochure.pdf), the American Eclectic stops engraved on the tabs | |
| Allen LD-34 | an [organ course's list](https://sites.google.com/view/organtrainingcourse/church-organ-models/church-organ-stop-lists), second voices with it | [registration sheet](https://www.churchofjesuschrist.org/bc/content/shared/english/pdf/callings/music/organ-manuals/OrganManual_Allen_Model_LD34_Preset_Organ_Registrations_eng.pdf) |
| Allen AP-22 | no whole list found. Its registration sheet names only stops the LD-34 has, so it is given the LD-34's list, and the two models differ in name only | [registration sheet](https://www.churchofjesuschrist.org/bc/content/shared/english/pdf/callings/music/organ-manuals/OrganManual_Allen_Model_AP22_Preset_Organ_Registrations_eng.pdf) |
| Johannus Studio 170 | [brochure](https://www.johannus.com/assets/products/johannus-studio-170-370-brochure-en.pdf) | |
| Johannus Opus 250 | [a dealer's page](https://www.johdeheer.nl/item/johannus-opus-250-classic-organ.html); the maker's manual was not available | |

## Voicing

Harmonic levels were measured on recordings of other organs, each pipe's harmonics over 1.5 s of its held sound, then
smoothed over neighbouring pipes and harmonics: a room lifts and drowns single harmonics by 10 dB and more. No recording is
part of this repository, only the levels in [`tools/chapel_models.py`](../tools/chapel_models.py). The built-in organ has the
same ones. A pipe's harmonics follow the pitch it sounds, not its key, so a 2' or a mixture's pipe is as round as a
Principal's in that octave.

| Family | From | Ours |
| --- | --- | --- |
| Principal | Montre 8' (a) | |
| Stopped flute | Bourdon 8' (a) and the quiet stop of (b), whose harmonics are a stopped flute's | |
| Open flute | Flûte Harmonique 8' and Octavin 2' (a) | below key 60, where the recorded ranks change their kind of pipe |
| String | Gamba 8' (a) | the top octave |
| Trumpet, Oboe | Trompette 8' and Hautbois 8' (a) | the Oboe's top octave, and both beyond about the 20th harmonic, softer than recorded |
| Chimney flute, Gemshorn, Trombone, Tuba, Horn, Cromorne | | by rule from those above |
| Vox Humana, Chimes, Harp | | by rule |

- (a) The GrandOrgue demo sample set, recorded by Lars Palo, under the GPL 2 or later or CC BY-SA 2.5 SE, by choice.
- (b) The Pipe Organ of the [Versilian Community Sample Library](https://github.com/sgossner/VCSL), recorded by Simon
  Dalzell, CC0. Its loud registration was what we held the full 790C's octave levels against.

A Trompette's harmonics are within about 10 dB of each other up to 1 kHz in the bass and 3 kHz in the treble, then fall away. The levels of the stops
against each other are ours. Every pipe has its harmonics at phases of its own, and speaks from its octave
([models](models.md#ranks)).

## Where a model is not its console

- On the consoles a Voice Palette or second voice takes the place of the voice on the same tab. Here it is a stop of its
  own, marked (VP) or (2nd), and both can be drawn at once.
- Melody and Bass couplers are plugin parameters, the same for every model, added in
  [#14](https://github.com/oscairn/classical-organ/pull/14). A model says only how far up its Bass Coupler reaches
  (`bassCouplerTop`): B3, the Great's lowest two octaves, in all seven. For the 790C that is the owner's manual's default,
  keys 1 to 24, and it can be moved up to key 32 (G4) there as here. We found no key range in the Allen owner's manuals
  and have no document that gives one for the 788L, the Imagine 235 or the Johannus organs' Manual Bass: for those B3 is
  our choice.
- Left out: Manual Bass, Library and MIDI voices, antiphonal and real pipes, the 790C's Flute Tremulant II, Allen's
  Tuba Unenclosed Uncoupled, and the other styles of the Imagine 235 and the Johannus organs.
- Divisional pistons are not in the model format.
- The factory Generals cannot be changed on the consoles. Here [Set](parameters.md) changes a General for one sound, and
  the model keeps its own.
- The Opus 250 has two swell pedals. That the second one moves the Great and Pedal is our assumption.
- The makers do not publish which courses a mixture has or where it breaks: ours break back one course at each C.

## Changing them

[`tools/chapel_models.py`](../tools/chapel_models.py) holds the stop lists, registrations and voicing rules and writes
every `model.json`. `cargo test -p oscairn-classical-organ-core --test models` plays every stop and every General. They
are released together as the `chapel` model package ([`tools/release/models/chapel.conf`](../tools/release/models/chapel.conf)).
