# Oscairn Classical Organ

> **Status: In development** — the engine, the built-in organ and the model format are here; there is no release yet. Follow progress on the [roadmap issue](https://github.com/oscairn/classical-organ/issues/1).

Oscairn Classical Organ (`org.oscairn.classical-organ`) is a physically modeled and sampled pipe / classical organ instrument for Oscairn.

## What it does

Oscairn Classical Organ is made for liturgical, concert, and studio pipe organ performance:

- **Full pipe organ registrations** — support for large concert and cathedral specifications up to **512 stops**, couplers, divisions, and crescendo steps.
- **Instant playability or full sampled pipe sets** — play immediately with a lightweight physical-modeling engine, or load multi-loop sampled and hybrid pipe organs.
- **Open sample-set compatibility** — conversion support is planned for community GrandOrgue and Hauptwerk organ sets.

## How it works

The instrument unifies physical pipe modeling and multi-loop sample playback in a single organ architecture:

- **Physical modeling core** — synthesizes flue and reed pipe families in real time with wind-chest behavior and authentic speech transients, requiring zero sample downloads.
- **Hybrid & sampled engine** — plays multi-loop sustain samples and release tails per pipe, beside modeled ranks. Streaming them from disk is planned.
- **Console controls** — stop lists, swell pedals, tremulants, per-model crescendo steps and General pistons, which can be set from the console and are saved with the sound.

## Models & customization

Oscairn Classical Organ has a built-in **Oscairn** physical-modeling default so it plays out of the box with no extra downloads.

Additional organs — modeled, hybrid, or fully sampled — install as RFC 0052 model packages under `Items/org.oscairn.classical-organ.model/`, allowing players to switch between distinct historical instruments or package their own custom organ specifications.

## Further reading

- [Organ models](models.md) — the model format.
- [Chapel organs](chapel-organs.md) — Rodgers, Allen and Johannus consoles as models.
- [Parameters](parameters.md) — ids and ranges.
- [Design & roadmap (GitHub Issue #1)](https://github.com/oscairn/classical-organ/issues/1) — architecture notes and implementation milestones.
- [Repository README](../README.md) — project overview and license details.
