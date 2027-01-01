A sonar horror game. A lone salvage pilot dives into a lightless trench; every ping that lets them see tells
something else where they are. Three dives, one sub, one spare bottle of air. Wear headphones.

**New in 1.2.0**
- Losing the sub is no longer a cut to a status screen. The cockpit dies around you, in a different way for each cause:
  the sea breaking in, the air running out, the battery going dead.
- The cabin turns red while the air is critical, and turns back when it is better.
- The sounds of the cabin and Moss's voice fade when a dive ends or a line is cut short. They used to stop dead.
- Fixed: a creature that keeps calling is now heard every time. It used to call once and go on in silence.
- The Listener's knock now warns of a bite within 40 seconds of the last knock. A bite could come more than two minutes
  after its warning.
- Fixed: a recorded dive could, now and then, play back differently from how it was flown. Recordings made with 1.1.0 may
  not play back in this version.

**Windows 10 or 11** (64-bit): download `pinger-windows-x86_64.zip`, unpack all of it, run `pinger.exe`. Windows may
warn about an unknown publisher, because the program is not signed: choose *More info*, then *Run anyway*.

**Linux** (64-bit, Ubuntu 22.04 or newer, or another system of that age): download `PINGER-x86_64.AppImage`, make it
executable (`chmod +x PINGER-x86_64.AppImage`) and run it.

Both need a graphics card with Vulkan or, on Windows, Direct3D 12. `pinger-web-demo.zip` is the first dive for a web
page; it needs a web server and does not start from a folder.

The controls are in the settings and in
[controls.md](https://github.com/sjvrensburg/pinger/blob/main/docs/controls.md). The game is free to play, copy, change,
share and sell: MIT or Apache-2.0 for the code, CC0 for the rest.
