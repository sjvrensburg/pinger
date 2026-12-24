# Making a release (Q340)

`.github/workflows/release.yml` builds the three packages on GitHub with the scripts used locally, starts the game
from two of them, and publishes them as a [release](https://github.com/sjvrensburg/pinger/releases).

0. If the dependencies changed since the last release, run `scripts/third-party.sh`; it writes the licences of the
   libraries that go into every package (`licences/THIRD-PARTY.txt`).
1. Set `version` in `Cargo.toml` (`[workspace.package]`), run `cargo check` so that `Cargo.lock` follows, commit and
   push `main`. Wait until the `check` workflow is green.
2. Tag that commit and push the tag. It must name the same version, else the workflow stops.
   ```bash
   git tag v1.0.0 && git push origin v1.0.0
   ```

The text of the release is `packaging/release-notes.md`.

| File | What | Tried on GitHub |
|---|---|---|
| `pinger-windows-x86_64.zip` | the game for Windows ([windows.md](windows.md)) | Windows Server 2025, headless |
| `PINGER-x86_64.AppImage` | the game for Linux ([linux.md](linux.md)) | Ubuntu 22.04, headless |
| `pinger-web-demo.zip` | the first dive for a browser ([web.md](web.md)), `index.html` at its top, as itch.io wants it | no: run `scripts/web-smoke.mjs` locally |
| `SHA256SUMS` | checksums of the three | |

To build the packages without a release, start the workflow by hand (`gh workflow run release.yml`) and fetch them
with `gh run download`. The machines there have no graphics card, so try each package on a real one before a release.

**itch.io** is not connected yet: its page comes first. `butler`, itch.io's uploader, can run in the same workflow
with an API key kept as a repository secret.
