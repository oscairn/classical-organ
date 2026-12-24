# Oscairn Classical Organ (`org.oscairn.classical-organ`)

A physically modeled and sampled pipe / classical organ CLAP instrument for the [Oscairn](https://oscairn.org) synth platform.

- **Plugin ID**: `org.oscairn.classical-organ`
- **Built-in default model**: `Oscairn` (pure physical modeling, zero sample download required)
- **Additional organ models**: installed via RFC 0052 model packages (`Items/org.oscairn.classical-organ.model/`), supporting modeled, hybrid, and sampled organ sets (up to 512 stops, multi-loop sustain and release samples, per-model crescendo steps). GrandOrgue / Hauptwerk conversion is planned.
- **Design & roadmap**: tracked in [oscairn/classical-organ#1](https://github.com/oscairn/classical-organ/issues/1).

## What is here

- [`crates/classical-organ-core`](crates/classical-organ-core): the engine, `no_std`, without allocation while playing.
- [`crates/classical-organ-clap`](crates/classical-organ-clap): the CLAP plugin, on the Oscairn plugin SDK.
- [`crates/classical-organ-convert`](crates/classical-organ-convert): CLI (`oscairn-organ-convert`) to convert GrandOrgue (`.organ`) and unencrypted Hauptwerk (`.Organ_Hauptwerk_xml`) sample sets into RFC 0052 models and `.osp` sample packs.
- [`Types/`](Types), [`Layouts/`](Layouts): the model type's declaration and the plugin's screens.
- [Organ models](docs/models.md) and [parameters](docs/parameters.md).

## Building

With the Rust toolchain of `rust-toolchain.toml` (rustup installs it):

```sh
cargo build --release   # target/release/liboscairn_classical_organ.{so,dylib} or oscairn_classical_organ.dll: the .clap
cargo test --release --workspace
```

Rename the library to `oscairn-classical-organ.clap` and put `Layouts/` beside it.

## License

GNU Affero General Public License v3.0 — see [LICENSE](LICENSE).
