# PINGER

*A lone salvage pilot dives a small submersible into a lightless trench. Every
ping that lets them see tells something else exactly where they are.*

A 2.5D top-down sonar horror / stealth exploration game, in Rust with Bevy 0.20.
**Status:** phase 0 (foundation, headless agent plumbing) is done; phase 1 (wave and phosphor sandbox) is in progress.

- Design: [`docs/design/pinger_game_design_document_v0_2.md`](docs/design/pinger_game_design_document_v0_2.md)
  and its [review](docs/design/gdd-review.md)
- Plan: [`docs/plan/README.md`](docs/plan/README.md)
- Architecture: [`docs/architecture.md`](docs/architecture.md)
- Contributing (humans and agents): [`AGENTS.md`](AGENTS.md)

## Quick start
```bash
# Fedora: sudo dnf install alsa-lib-devel systemd-devel libxkbcommon-devel wayland-devel vulkan-loader-devel
cargo dev              # run with hot reload + diagnostics
scripts/check.sh       # format, lint, test
```
Headphones strongly recommended (eventually).

© 2026 the PINGER authors. All rights reserved (see [`LICENSE`](LICENSE)).
