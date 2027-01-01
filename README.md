# PINGER

*A lone salvage pilot dives a small submersible into a lightless trench. Every
ping that lets them see tells something else exactly where they are.*

![The cockpit console during a dive: sonar, fathometer, bearing display, comms and life support](docs/images/dive.png)

| ![The sea breaks into the cockpit: a jet of white water across the instruments](docs/images/breach.jpg) | ![The flooded cockpit: every screen dark but the sonar](docs/images/flooded.jpg) |
|---|---|
| *Something heard you.* | *The sonar goes last.* |

A 2.5D top-down sonar horror game about stealth and exploration, in Rust with Bevy 0.20. There is no window
to look through: you fly by the sonar, by what you hear, and by what the ship above tells you.

- **Sound is simulated.** A ping is a wave that runs through the water, bends around rock and comes back.
- **A ping costs you.** Creatures hear it as well as you do. Go dark near them, move at speed when they are far.
- **Three dives are the whole game**, each in a generated cave. You have one sub, and one spare bottle of air.
- **Agents can play it.** The whole game runs without a screen and is driven by commands, so scripted and
  LLM pilots playtest it.

**Status:** playable from the first briefing to the ending on Linux ([`docs/linux.md`](docs/linux.md)) and
Windows ([`docs/windows.md`](docs/windows.md)). The browser version holds the first dive, runs in Chrome,
Firefox and Safari on an iPad, and has touch controls for tablets and phones ([`docs/web.md`](docs/web.md)).

## Play
**Play the first dive in your browser on [itch.io](https://stefan11767.itch.io/pinger).** The whole game is a download
for Windows or Linux, there or from the [releases page](https://github.com/sjvrensburg/pinger/releases)
([how the releases are made](docs/release.md)).

To build it yourself you need Rust (`rustup` picks the pinned version), [git-lfs](https://git-lfs.com) and, on Linux, a few
development packages:

```bash
# Fedora
sudo dnf install git-lfs alsa-lib-devel libxkbcommon-devel wayland-devel vulkan-loader-devel
# Debian, Ubuntu
sudo apt install git-lfs libasound2-dev libxkbcommon-dev libwayland-dev libvulkan-dev pkg-config

git lfs install && git lfs pull   # sound, font and pictures; without this they are small text files
cargo run --release
```
Wear headphones: direction is audible.

| Key | Does |
|---|---|
| `W` / `S`, `A` / `D` | throttle ahead / astern, turn |
| `1`, `2` | tick ping (all round), sweep ping (ahead) |
| `R` / `F`, `T` | trim up / down, hold this depth |
| `Q` | silent running |
| `Tab` | sonar range: long / close |
| `E` | recover a recorder in reach |
| `G` | throw a decoy |
| `O` | call for the bottle of air |

Every key, and how to change it: [`docs/controls.md`](docs/controls.md).

## Develop
```bash
cargo dev              # hot reload and diagnostics
scripts/check.sh       # format, lint, test: the gate for every change
cargo run -- --headless cpu --seed 1 --ticks 600   # no GPU, no window
```

- How to work here, for humans and agents: [`AGENTS.md`](AGENTS.md)
- Architecture: [`docs/architecture.md`](docs/architecture.md); decisions: [`docs/adr/`](docs/adr/README.md)
- Design: [`docs/design/pinger_game_design_document_v0_2.md`](docs/design/pinger_game_design_document_v0_2.md),
  its [review](docs/design/gdd-review.md) and the [decisions since](docs/design/open-questions.md)
  (these give the story away)
- Plan: [`docs/plan/README.md`](docs/plan/README.md)
- Playing it as an agent: [`docs/agent/README.md`](docs/agent/README.md)

## Licence
PINGER is free: play it, copy it, change it, share it, sell it.

- **The code** (with the shaders) is under [MIT](LICENSE-MIT) or [Apache 2.0](LICENSE-APACHE), whichever you prefer.
- **Everything else**, that is the sounds, voices, pictures, story, words, maps and documents, is in the public domain
  under [CC0 1.0](LICENSE-CC0). Most of the sounds and pictures were made with generative models;
  [`assets/LICENSES.md`](assets/LICENSES.md) says how each was made.
- **Parts by others** keep their own terms: the font VT323 (OFL), IRCAM's LISTEN data for headphones, and the
  [software libraries](packaging/THIRD-PARTY.txt).

Unless you say otherwise, what you contribute comes under the same licences.
