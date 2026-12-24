# Linux package (Q338)

One file, `PINGER-x86_64.AppImage`: the player makes it executable and starts it. Nothing is installed.

```bash
git lfs pull                   # audio and the font are git-lfs files: they must be real files
scripts/package-linux.sh       # → dist/PINGER-x86_64.AppImage
```

Needs `podman` (or `docker`), `mksquashfs` and, the first time, the network.

- **Built on an old system.** A Linux program needs at least the C library it was linked with. One built on
  the development machine asks for glibc 2.43 and starts on almost no player's computer. The script therefore
  compiles in a container of Ubuntu 22.04 (`packaging/linux/Containerfile`), and the game then asks for glibc
  2.35. The container has no network, sees the sources read-only and uses the host's Rust toolchain and crates.
- **What the player's system provides:** a Vulkan driver, `libasound`, `libwayland-client`, `libxkbcommon` and,
  on X11, the X libraries. Desktop systems have them.
- **What is inside:** the game with `assets/` beside it, the icon, `pinger.desktop`, the game's licence, and in front
  the [AppImage runtime](https://github.com/AppImage/type2-runtime) (release 20251108, checked by its SHA-256),
  a small program that mounts the rest. The runtime is MIT, with libfuse (LGPL 2.1) and others
  linked in; `RUNTIME-LICENSES.txt` in the package holds their texts. The game itself links none of it.
- **Without FUSE** (some containers and minimal systems): `./PINGER-x86_64.AppImage --appimage-extract-and-run`.
- Settings go to `~/.config/pinger`, the campaign to `~/.local/share/pinger`.

## Tested
2026-12-24: `--headless cpu --seed 1 --ticks 600` prints the same checksum on Ubuntu 22.04, Debian 12, Fedora 42,
Arch and the development machine (Fedora 44).
In a window (X11, software Vulkan) the console draws on Ubuntu 22.04, Debian 12 and Arch.
On the development machine it also draws on the AMD graphics card (`--headless gpu`).
**Not tested:** a Wayland window from the AppImage, and Nvidia and Intel graphics cards.
