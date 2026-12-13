# Windows build (P6-07)

The game cross-builds on the Linux dev box with MinGW-w64 (`x86_64-pc-windows-gnu`). No MSVC or
Windows machine is needed to build. Testing still needs one (see "Smoke test" below).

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
- **Graphics:** wgpu picks Vulkan or Direct3D 12 at run time. There is no build-time choice.
- **Audio:** cpal's WASAPI backend (`mmdevapi`). If no output device exists, the game falls back to a
  silent sink (P5-01).
- **Size (2026-12-13, 542dfc3):** `pinger.exe` is 107 MB unstripped and 72 MB stripped. Assets add
  7.9 MB, almost all of it the WAV files. The zip is 31 MB.

## Zip layout

```
pinger-windows-x86_64/
  pinger.exe
  README.txt        how to run, requirements, where settings live
  LICENSE.txt       the game's licence (proprietary)
  assets/
    LICENSES.md     third-party asset licences (VT323 OFL, generated sounds, ...)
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

## Smoke test (pending: needs a Windows machine)

`wine` is not installed on the dev box, so the executable has been built but **not run**. To test it on
a Windows 10/11 PC (or a VM with GPU passthrough):

1. Unzip and run `pinger.exe --headless cpu --seed 1 --ticks 600` in a terminal. It must print
   `mode=headless-cpu seed=1 ticks=600 checksum=0x…`. Compare it with the Linux build's for the same
   commit (`cargo run --release -- --headless cpu --seed 1 --ticks 600`). The two need not be equal:
   `f32::sin`, `exp`, `powf` and friends call the platform's C maths library (glibc on Linux, the
   MinGW/MSVCRT one on Windows), which may round differently. Then a `.pingrec` recorded on one OS
   diverges on the other (open question Q200). Record both values either way.
2. `pinger.exe --headless gpu --seed 1 --ticks 600` checks the GPU path without a window. The log line
   `AdapterInfo { … backend: Vulkan | Dx12 }` names the API.
3. Double-click `pinger.exe`: the title screen shows and the ping sounds play on the default output
   device. Play one whole dive: title → briefing → dive → debrief → title.
4. `pinger.exe --perf-log perf.csv` and a dive, then `scripts/perf-summary.py perf.csv --state Dive`
   on any machine with Python. This gives frame time, GPU passes and memory on that hardware
   ([perf.md](perf.md)). RSS and GPU memory columns are Linux-only and stay empty on Windows.

Things to watch: the window opens at 1600×900 logical pixels, so Windows display scaling enlarges it.
Check that the first frame comes up without a long shader-compile stall, that sound reaches
headphones (WASAPI shared mode), and that alt-tab and minimise do not stop the audio.
