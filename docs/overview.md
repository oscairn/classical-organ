# Oscairn Classical Organ

> **Status: Planned** — Oscairn Classical Organ is currently in design and planning. Follow progress on the [roadmap issue](https://github.com/oscairn/classical-organ/issues/1).

Oscairn Classical Organ (`org.oscairn.classical-organ`) is a planned physically modeled and sampled pipe / classical organ instrument for Oscairn.

## What it will do

Oscairn Classical Organ is being designed for liturgical, concert, and studio pipe organ performance:

- **Full pipe organ registrations** — support for large concert and cathedral specifications up to **512 stops**, couplers, divisions, and programmable crescendo steps.
- **Instant playability or full sampled pipe sets** — play immediately with a lightweight physical-modeling engine, or load rich multi-loop sampled and hybrid pipe organs.
- **Open sample-set compatibility** — planned conversion support for community GrandOrgue and Hauptwerk organ sets.

## How it will work

The instrument will unify physical pipe modeling and streamed multi-loop sample playback in a single organ architecture:

- **Physical modeling core** — synthesizes flue and reed pipe families in real time with wind-chest behavior and authentic speech transients, requiring zero sample downloads.
- **Hybrid & sampled engine** — streams multi-loop sustain and release samples per pipe with natural room release tails and division-level voicing.
- **Console controls** — stop lists, combination pistons, swell pedals, and per-model crescendo steps tailored for both stage keyboards and multi-manual organ consoles.

## Models & customization

Oscairn Classical Organ will ship with a built-in **Oscairn** physical-modeling default so it plays out of the box with no extra downloads.

Additional organs — modeled, hybrid, or fully sampled — will install as RFC 0052 model packages under `Items/org.oscairn.classical-organ.model/`, allowing players to switch between distinct historical instruments or package their own custom organ specifications.

## Further reading

- [Design & roadmap (GitHub Issue #1)](https://github.com/oscairn/classical-organ/issues/1) — architecture notes and implementation milestones.
- [Repository README](../README.md) — project overview and license details.
