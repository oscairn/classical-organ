# Saved test states

Saved states of Oscairn Classical Organ (plugin id `org.oscairn.classical-organ`), one folder per
published version, each written by that version's CLAP `state.save` implementation. `cargo test`
loads every `.state` file under `tests/states/` through the plugin's CLAP entry points
(`saved_test_states_open_and_sound`): each must open cleanly, round-trip through `state.save`, and
render finite, non-silent audio. The `oscairn/packages` `state-check` job plays these same files
against published builds.

## Versions covered

- `0.1.0`: initial release (built-in modeled Oscairn classical organ; `oscairn-plugin` CLAP state).
- `0.2.0`: v0.2.0 release (built-in modeled Oscairn classical organ; `oscairn-plugin` CLAP state).
- `0.3.0`: v0.3.0 release (built-in modeled Oscairn classical organ; `oscairn-plugin` CLAP state).
- `0.3.1`: v0.3.1 release (built-in modeled Oscairn classical organ; `oscairn-plugin` CLAP state).
- `0.4.1`: v0.4.1 release (built-in modeled Oscairn classical organ; `oscairn-plugin` CLAP state).
- `0.5.1`: v0.5.1 release (built-in modeled Oscairn classical organ; `oscairn-plugin` CLAP state).
- `0.5.2`: v0.5.2 release (built-in modeled Oscairn classical organ; `oscairn-plugin` CLAP state).
- `0.6.0`: v0.6.0 release (Rodgers-style No Retrigger Bass Coupler mode, RT audio hardening, and compact layout).
- `0.7.0`: v0.7.0 release (`oscairn/samplepack` disk streaming for sampled pipe organ banks).
- `0.7.1`: v0.7.1 release (per-sample streaming, configurable ring pool, and ring-aware voice stealing).
- `0.7.2`: v0.7.2 release (2048 polyphony/desktop stream rings and `oscairn/samplepack@ff5e3888`).
- `0.7.3`: v0.7.3 release (deep audit pass 1 RT hardening and `oscairn/samplepack@97a69d1`).
- `0.7.4`: v0.7.4 release (deep audit pass 2 RT/FFI hardening and `oscairn/samplepack@d18e3b8`).

## The files

- `default-oscairn.state`: fresh instance at defaults (built-in Oscairn organ).
- `full-great-coupled.state`: Great stops 1-3 drawn with Swell-to-Great coupler engaged.
- `swell-tremulant.state`: Swell Stopped Flute 8' coupled to Great with Swell Tremulant on and shoe at 70%.

## Regenerating 0.1.0 states

```sh
cargo test --test plugin generate_0_1_0_states -- --ignored
```
