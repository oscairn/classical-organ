# Parameters

Ids are permanent. A stop, coupler, tremulant or shoe has the id of its slot in the [model](models.md), so another
model's stop in the same slot answers to the same parameter. Every slot has a parameter. A slot the model leaves empty is
called by its number and does nothing. The names and the modules of the others come from the model, and change with it.

| Id | Parameter | Range |
| --- | --- | --- |
| 0 | Volume | -60 to 12 dB |
| 1 | Tuning, the A above middle C | 390 to 470 Hz |
| 2 | Crescendo, over the model's steps, added to what is drawn | 0 to 100 % |
| 3 | Tutti, the crescendo's last step | Off, On |
| 4 | Bass Coupler: the lowest key held on the Great plays the Pedal's stops too, unless it is above the Bass Split | Off, On |
| 5 | Melody Coupler: the highest key held on the Great plays the Swell's stops too | Off, On |
| 6 | Bass Split: the highest key the Bass Coupler takes. It starts at the model's own (B3, MIDI key 59, in all of ours). C4 is middle C | C2 to G4, MIDI keys 36 to 67 |
| 10 | Wind Flexibility: how far the wind gives under load. 0 is a rigid supply, 100 the model's own | 0 to 200 % |
| 11 | Pipe Instability: how far each pipe wanders | 0 to 200 % |
| 12 | Chiff | 0 to 200 % |
| 20 | Tremulant Rate, of the model's own | 0 to 200 % |
| 21 | Tremulant Depth, of the model's own | 0 to 200 % |
| 30 to 39 | General pistons 1 to 10. On presses one: it draws its registration, the one set by hand or else the model's, puts everything else in, and goes back to Off. One with neither does nothing | Off, On |
| 40 | Set: while on, the next General pressed takes what is drawn as its registration, and Set goes back to Off. It is off in every sound that is opened | Off, On |
| 1000 to 1511 | Stops, slot 0 to 511 | Off, On |
| 2000 to 2063 | Couplers, slot 0 to 63 | Off, On |
| 2100 to 2115 | Tremulants, slot 0 to 15 | Off, On |
| 2200 to 2207 | Expression shoes, one for each of the model's enclosures | 0 to 100 % |

The Bass and Melody Couplers find their divisions by the ids `great`, `pedal` and `swell`, and do nothing in a model
without them. Like the model's couplers, they take the keys that are played, and no other coupler carries what they add.
They are not part of a model's registrations: choosing a model leaves them as they are, and sets the Bass Split to the
model's own. A sound saved before there was a Bass Split opens with the model's.

What Set gives a General is saved with the sound, by the ids of the model's stops, couplers and tremulants; the model
itself does not change. Choosing a model brings back the model's own Generals.

The model is no parameter: the host's picker chooses it (`oscairn.item-choice`, picker `model`). Choosing one draws its
own first registration. A saved sound names its model, and lists it and its samples as the assets it needs.

MIDI: notes on each division's channel, and controllers 120 (all sound off) and 123 (all notes off). An organ's keys have
no velocity, so it is not used.
