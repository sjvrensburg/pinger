# The flood of the cabin (Q351)

`assets/art/flood/flood.bin` is a film of simulated water. The game plays it over the live console when the
hull breaks or the Listener bites (`console::flood`). It was made here, from nothing but these scripts:

| Step | Command | What it does |
|---|---|---|
| 1 | `blender -b --python sim.py -- SIMDIR 96 135` | the water (Mantaflow): two holes in the sides, one above, and the rest of the boat welling up from the footwell |
| 2 | `blender -b SIMDIR/sim.blend --python dump.py -- SIMDIR $(seq 1 135)` | surface and velocity of every frame as arrays |
| 3 | `python drops.py SIMDIR 165 0.5` | spray, foam and bubbles, millions of them, carried by that water |
| 4 | `blender -b SIMDIR/sim.blend --python render.py -- SIMDIR/light 768 432 24 light $(seq 1 150)` | the water's own light in front of a dark console (Cycles, CPU) |
| 5 | `blender -b SIMDIR/sim.blend --python render.py -- SIMDIR/uv 768 432 12 uv $(seq 1 150)` | which part of the console each pixel sees through the water, and how clearly |
| 6 | `python pack.py SIMDIR ../../assets/art/flood/flood.bin 78` | one JPEG per frame in one file; its layout is in `assets/shaders/flood.wgsl` |

Blender 5.2, and a Python with numpy, scipy, numba and pillow. Use a full path for `SIMDIR`, outside the repository
or under `out/`: it grows to several GB. Steps 4 and 5 take hours on a laptop's CPU and skip frames that exist, so
they can be stopped and run side by side. `render.py`'s mode `look` draws single frames with a still of the console behind.

`render.py` uses the CPU, or the GPU with `DEVICE=GPU` (AMD, HIP). It switches hardware ray tracing off: with it, Fedora's
Blender 5.2.6 crashes on the lead's Radeon 8060S, even on an empty scene.

The holes open at 0.07, 0.95 and 1.7 s. `sim.py` and `drops.py` both have these times, and the blows in
`assets/tuning/death_scene.ron` and the sounds of `scripts/sfx/death-mix.py` follow them.
