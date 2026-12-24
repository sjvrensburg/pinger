# Windows build (P6-07)

The game cross-builds on the Linux dev box with MinGW-w64 (`x86_64-pc-windows-gnu`). No MSVC or
Windows machine is needed to build.

## Build

One-time setup (Fedora):

```bash
sudo dnf install mingw64-gcc            # the linker and the C runtime (static)
rustup target add x86_64-pc-windows-gnu # already listed in rust-toolchain.toml
```

Build and package:

```bash
git lfs pull                     # audio and the font are git-lfs files: they must be real files
scripts/package-windows.sh       # → dist/pinger-windows-x86_64/ and dist/pinger-windows-x86_64.zip
```

The script runs `cargo build --release --target x86_64-pc-windows-gnu -p pinger --bin pinger`, strips
the executable, copies the assets, and zips the result. It refuses to package git-lfs pointer files.
A plain `cargo build --release --target x86_64-pc-windows-gnu -p pinger` also works and writes
`target/x86_64-pc-windows-gnu/release/pinger.exe`.

What the build needs and does not need:

- **No runtime DLLs to ship.** The executable imports only Windows system DLLs (`kernel32`, `user32`,
  `dxgi`, `mmdevapi`, `msvcrt`, `api-ms-win-core-*`, ...). The MinGW runtime (`libgcc`,
  `winpthread`) is linked statically. Check with
  `x86_64-w64-mingw32-objdump -p pinger.exe | grep "DLL Name"`.
- **Icon:** `crates/pinger/build.rs` puts `packaging/icon/pinger.ico` into the executable with `windres`,
  which comes with MinGW. `scripts/make-icon.py` draws it.
- **Graphics:** wgpu picks Vulkan or Direct3D 12 at run time. There is no build-time choice.
- **Audio:** cpal's WASAPI backend (`mmdevapi`). If no output device exists, the game falls back to a
  silent sink (P5-01).
- **Size (2026-12-13, 6469633):** `pinger.exe` is 107 MB unstripped and 72 MB stripped. Assets add
  7.9 MB, almost all of it the WAV files. The zip is 31 MB.

## Zip layout

```
pinger-windows-x86_64/
  pinger.exe
  README.txt        how to run, requirements, where settings live
  LICENSE.txt       what is under which licence (code MIT or Apache-2.0, the rest CC0)
  licences/         the licence texts, THIRD-PARTY.txt (the Rust libraries), WINDOWS-RUNTIME.txt (MinGW-w64)
  assets/
    LICENSES.md     where each asset came from, and its licence
    audio/          *.wav + foley.ron
    fonts/          VT323-Regular.ttf + VT323-OFL.txt
    settings/       audio.ron (defaults)
    shaders/        *.wgsl
    text/           briefing, credits, debrief (RON)
    tuning/         every tunable (RON)
```

The game reads `assets/` from the directory that contains `pinger.exe`. This is Bevy's default when
`BEVY_ASSET_ROOT` is not set. Under `cargo`, `.cargo/config.toml` sets that variable to the
workspace. The tunables directory follows the same rule. A binary started outside cargo without
`assets/` beside it logs "not read ... using defaults" for every tunable and fails to load its
shaders. `assets/maps/` holds test fixtures only and is not shipped.

Player settings go to `%APPDATA%\pinger\settings.ron` (P6-04). Opt-in playtest recordings
(`--record-dir`) go wherever that flag points.

## Tested on Windows 11 (2026-12-24)
In a virtual machine (Windows 11 Enterprise, build 26100) without a graphics card, so Direct3D 12 draws in software
("Microsoft Basic Render Driver"). That shows that everything works, not how fast it is.

| Check | Result |
|---|---|
| `pinger.exe --headless cpu --seed 1 --ticks 600` | `checksum=0x1986fbe998f34d80`, the same as on Linux for that commit |
| A recording of a dive, played on the other system | diverges, both ways (after 2 s and 53 s): the C maths libraries round differently, see Q200 |
| `--headless gpu --replay … --export-frames` | the frames look the same as on Linux (root mean square difference 0.4 %) |
| Started from the desktop | title, menus, console, sonar, keys and recording work; 4 to 6 frames a second at 800×450 in software |
| The window | fits a screen with 200 % display scaling (before Q338 it was cut off); `F11` fills the screen and back; the icon shows in the title bar and the taskbar |
| Sound | Windows' level meter shows the hull's hum, clear peaks at each ping, and silence after quitting |

**Not tested:** a real graphics card, Windows 10, and frame rates (`pinger.exe --perf-log perf.csv` and a dive, then
`scripts/perf-summary.py perf.csv --state Dive`, [perf.md](perf.md)).

The program is not signed, so Windows warns about an unknown publisher at the first start
("More info", then "Run anyway").
