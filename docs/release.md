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

## itch.io (Q344)
The page is <https://stefan11767.itch.io/pinger>, public since 2026-12-24. After a release, `release.yml` calls `.github/workflows/itch.yml`, which
downloads the files of that release, compares them with `SHA256SUMS` and pushes them with `butler`, itch.io's
uploader, to the channels `windows`, `linux` and `html`. To put any release there by hand:
```bash
gh workflow run itch.yml -f tag=v1.0.0
```
A channel whose files did not change is skipped. The API key is the repository secret `BUTLER_API_KEY`. The text,
the pictures and the settings of the page (the `html` file is ticked "This file will be played in the browser", frame
of 1280×720, landscape on phones) are edited on itch.io and no upload changes them.
