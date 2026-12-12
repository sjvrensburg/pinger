# PINGER — Game Design Document (v0.2)

Working title. Alternatives: *Below the Layer*, *Crush Depth*, *Hydrophone*.

* **Genre:** 2.5D top-down sonar horror / stealth exploration
* **Perspective:** Top-down horizontal acoustic slice + diegetic vertical fathometer strip; the screen is the sonar display
* **Structure:** Dive-based expeditions into a procedurally generated trench
* **Target:** PC first (Linux, Windows), single player, headphones strongly recommended
* **Engine & Stack:** Bevy (Rust), custom `wgpu` WGSL compute shaders, HRTF spatial audio

---

## 1. One-line pitch

A lone salvage pilot dives a small submersible into a lightless trench to recover what a lost survey crew left behind — and every ping that lets them see tells something else exactly where they are.

---

## 2. Design pillars

1. **To see is to be heard.** Every bit of information the player gets through active sonar is paid for in exposure.
2. **Listening is a skill.** Passive listening (hearing without emitting) is safe but blind. You have to listen to play.
3. **The sub is a noisy body.** Motors, pumps, scrubbers, hull creaks, leaks — your own vessel is the main thing giving you away.
4. **Depth is dread.** Progress is measured in metres down. Buoyancy is physical, ceilings close overhead, and the depth gauge is never comforting.
5. **Mundane job, wrong place.** It's a contract. There's paperwork. The horror comes in around the edges of ordinary work.

---

## 3. Premise: what the sub is doing down there

### The setting

Near future. The **Kessler Deep** is a remote, fictional trench system that a deep-sea mining consortium, **Halvorsen Benthic**, has surveyed for mineral nodules. Eighteen months ago Halvorsen seeded the trench with **acoustic recorders**: autonomous hydrophone units that log seismic and biological sound for environmental compliance.

Then their crewed survey submersible, the **Tern** (two crew), went silent at depth. Its emergency pinger is still running, and the surface ship can hear it. Nobody has gone after it.

### The job

You are a **contract salvage pilot**. Halvorsen has hired you, a cheap independent with a small one-person submersible, for a deliberately vague contract:

* **Recover the acoustic recorders.** This is your stated job and what you get paid for.
* **Locate the Tern.** Officially for "insurance verification". Nobody uses the word "rescue".
* **Don't discuss the recordings** with anyone outside the company.

You work from a support vessel, the **MV Ostrander**, with a small crew. Your contact is the dive supervisor, **Moss**, who talks to you over the acoustic comms link during dives.

### Why this premise works

* **It gives the game a reason to make you listen.** The recorders hold hours of trench audio. Played back between dives, they double as the game's story and its tutorial: you hear the trench's creatures before you meet them and learn how they behave by ear.
* **It gives you a beacon to follow.** The Tern's pinger is the long-term "follow the sound" goal, and the obvious thing for something down there to imitate.
* **It keeps things mundane.** Contracts, pay, upgrades and a supervisor who's slightly too calm all ground the horror in a working job.
* **It leaves room for corporate guilt.** Why the recorders matter so much to Halvorsen is the slow-burn mystery.

---

## 4. Core loop

```
Surface (Ostrander)                          Dive
──────────────────                           ────
Review contract & depth target   ──►   Control ballast & descend through depth bands
Listen to recovered recordings         Navigate 2.5D caves via passive audio + pings
Repair / upgrade the sub               Find & recover recorders (and other salvage)
Talk to Moss and the crew       ◄──    Ascend to the extraction point before
                                       battery, oxygen, or hull integrity run out
```

* A **dive** lasts roughly 15–30 minutes.
* A full campaign is about 10–15 dives, each pushing deeper into the trench.
* Between dives, the ship is the only fully safe, lit space in the game. That contrast is deliberate.

---

## 5. The submersible & 2.5D depth mechanics

A one-person, battery-powered submersible: cramped and old, piloted in horizontal $(x, y)$ coordinates with a continuous vertical depth $z$ (in metres) and vertical velocity $v_z$.

### Systems and the noise they make

| System | Purpose | Noise | Player control |
| :--- | :--- | :--- | :--- |
| **Main thrusters** | Horizontal $(x, y)$ movement | Scales with throttle; cavitation above a threshold is very loud | Throttle, plus a "silent running" crawl |
| **Ballast pumps & vents** | Changes buoyancy trim to alter depth $z$ | Loud, short bursts (pumps thrum, air vents hiss) | Trim state (Positive, Neutral, Negative) + blow/flood impulse |
| **CO₂ scrubber** | Keeps you alive | Constant low hum | Can be switched off; CO₂ then builds up |
| **Heater** | Prevents systems freezing up | Ticking, clicking | Can be switched off; controls and ballast valves get sluggish |
| **Manipulator arm** | Grabs recorders and salvage | Mechanical whine | Context action |
| **Hull** | Keeps the water out | Creaks under pressure stress; leaks hiss | Depth management, patch kits |
| **Active sonar** | Seeing | The loudest thing you own | Ping type, cone angle, and power |
| **Hydrophone** | Passive listening | Silent | Always on; can be upgraded |

**Running silent** means switching systems off and trimming neutral buoyancy to drift without noise. You trade survival margins (CO₂, temperature, speed, depth control) for stealth.

### Continuous depth, ballast, and the "silent drop"

Rather than snapping between flat 2D rooms via elevator shafts, the sub moves continuously through a 3D trench volume sliced horizontally at its current depth $z$:

* **Active Acoustic Slice:** The main top-down sonar display renders the horizontal cross-section at your sub's exact depth $z$. As you sink or rise, narrow fissures open into caverns, or rock shelves close directly above you—cutting off a hasty vertical escape.
* **Bathymetric Ghost Contours:** Active pings emit in a shallow vertical cone. Geometry $10\text{–}20\text{ m}$ above or below your current slice returns faint, dashed contour lines (shifted slightly toward amber phosphor). You can see a drop-off before flooding ballast, or spot a massive shadow gliding $30\text{ m}$ beneath your keel.
* **The Thermocline Drop (Signature Escape):** If a predator triangulates you, you flood ballast in one noisy burst to go heavily negative, **kill the main thrusters and CO₂ scrubber**, and let gravity pull you silently downward across a thermal boundary while running completely dark.
* **Crush Depth & Hull Stress:** Below your rated depth, hull creaks act as involuntary acoustic pings that nearby creatures can hear.

### Resources

* **Battery:** Powers everything. Pinging and blowing ballast cost significant charge.
* **Oxygen and CO₂:** Oxygen runs down slowly; CO₂ climbs whenever the scrubber is off.
* **Hull integrity:** Damaged by impacts, attacks, and sustained pressure below rated depth.
* **Depth rating:** A structural limit pushed deeper by upgrades. Exceeding it briefly is possible, signalled by escalating hull groans and rising acoustic exposure.

---

## 6. Sonar & diegetic cockpit interface

The screen is black apart from the sub's hull outline, the vertical fathometer strip, and what sound reveals.

### Active sonar (seeing)

| Ping | Range | Detail | Exposure | Use |
| :--- | :--- | :--- | :--- | :--- |
| **Tick** | Short | High | Low | Careful moves through tight passages and overhangs |
| **Sweep** | Medium, forward cone | Medium | Medium, aimed | Scouting ahead without lighting up everything behind you |
| **Pulse** | Long, all directions | Low | Very high | Mapping a large cavern and vertical drop-offs. A last resort. |

* Sonar returns are driven by the **wave simulation** (Section 10). Surfaces light up as the wavefront hits them, then **fade slowly** like phosphor on an old CRT display.
* Fading returns are your **map memory**. There is no automap by default; upgrades add a crude plotter.
* **Acoustic materials** alter returns:
  * **Rock:** Sharp, clear returns; reflects sound strongly.
  * **Sediment / Silt:** Soaks up sound, giving dim, blurry returns, but muffles thruster noise when sitting near the bottom.
  * **Metal wreckage:** Rings and keeps glowing longer. Useful for navigation, dangerous for stealth.
  * **Hydrothermal vents:** High ambient noise floor; masks your movement while clouding local sonar returns.

### Passive sonar & the Vertical Fathometer Strip

* **Spatial Audio:** The sub always hears in 3D binaural audio (HRTF). Sounds arrive from the true bearing and elevation, muffled by rock geometry and thermal boundaries between you and the source.
* **Vertical Fathometer Strip (Right 12% of CRT):** Gives side-profile vertical awareness inside a top-down view:
  * **Seabed & Ceiling Trace:** Real-time vertical sonar profile directly above and below the sub, preventing blind ceiling collisions during panic ascents.
  * **Sub Caret & Velocity Vector:** Current depth $z$, vertical sink/rise speed $v_z$, and the red crush-depth threshold line.
  * **Thermocline Bands:** Shimmering horizontal lines marking sharp water-temperature gradients.
  * **Vertical Echo Blips:** Faint ticks above or below your caret when active sonar bounces off overhead or underfoot contacts.

### Sound layers (thermoclines & SOFAR channels)

* **Thermoclines:** Boundaries where water temperature drops sharply. Sound waves refract and attenuate heavily across them (roughly $95\%\text{–}98\%$ energy loss). Crossing a thermocline applies a steep low-pass filter to external audio and causes brief static distortion on the sonar CRT.
* **SOFAR Sound Channels:** Occasional thin depth bands trapped *between* two sharp thermoclines where sound waves bounce internally rather than dissipating vertically. Inside a sound channel, passive listening carries across the entire sector—but even a low-throttle hum travels far enough to wake distant predators.

---

## 7. What lives down there

There are no glowing eyes and no visible monsters in the usual sense. Everything is known through sound, ghost contours, or where sound fails to return.

### Fauna

**Chatterers**
Swarms of small clicking crustaceans clinging to rock faces and vent chimneys. They raise the local ambient noise floor: they cover your sound (stealth by rhythm — moving while they are loud), but they also clutter your sonar and scatter abruptly when you ping, creating a bright, noisy ripple that gives you away.

**Mimics**
Mid-sized creatures that repeat acoustic patterns. They answer your pings with delayed false echoes—placing phantom walls and phantom openings on your CRT—and can copy the mechanical hum of your own scrubber. Later they begin imitating the Tern's pinger and clipped fragments of comms audio.

**Latchers**
Slow, eel-like organisms that home in on hull vibration and attach to the outer casing. Their scraping creates continuous noise that broadcasts your position. You can dislodge one by shutting down all systems and holding dead still, scraping the hull against rock (taking hull damage), or firing an electric deterrent pulse (loud and battery-heavy).

**The Listener (Apex)**
Something immense. You never see its full outline on a single slice. It appears on sonar as an **acoustic absence**—a moving void where pings enter and nothing reflects back, accompanied by faint dashed ghost contours $20\text{–}40\text{ m}$ above or below your depth plane. It hunts purely by sound, tracks across thermal bands using vertical chimneys, and grows bolder as dives go deeper.

### Behaviour rules

* Creatures investigate **where a sound originated**, not your current coordinates. Throwable decoys ("clatter charges") and timed ballast releases let you misdirect threats.
* Every creature has a distinct acoustic signature (click cadence, resonant frequency, movement rhythm) taught through the recovered recorders before you encounter it in the dark.

---

## 8. Story through sound

There are no cutscenes. The story is delivered entirely through four diegetic audio channels:

1. **Acoustic recorders:** Recovered units played back on the *Ostrander*'s hydrophone console between dives. Early units contain baseline biology; later units capture the *Tern*'s dives, hull-conducted crew dialogue, and rhythmic acoustic anomalies.
2. **Moss on comms:** Your dive supervisor guides you from the surface. Comms degrade with depth and thermocline crossings. In deeper dives, Moss's voice occasionally arrives on the hydrophone from the wrong bearing.
3. **The Tern's pinger:** Steady and faint at first. As you descend past $3,000\text{ m}$, a second pinger begins answering it out of phase.
4. **The ship:** Brief conversations between dives with the *Ostrander* crew (winch operator, sonar tech, Halvorsen company rep). Shifting crew morale acts as the campaign's narrative clock.

### Three-act outline

* **Act 1 — The Job ($1,000\text{–}3,000\text{ m}$):** Routine recorder recovery while mastering buoyancy, silent running, and passive listening. Early recordings capture strange biological clicks; the final recorder of Act 1 preserves the exact moment the *Tern* first heard something answer its active ping.
* **Act 2 — The Answer ($3,000\text{–}6,000\text{ m}$):** Mimics and the Listener appear. Recovered logs reveal that Halvorsen's high-energy seismic airgun surveys triggered the trench's awakening. The company rep prioritizes recorder retrieval over the *Tern*'s crew. A second pinger echoes from a nearby chamber.
* **Act 3 — The Tern ($6,000\text{ m}$ and below rated depth):** Descending past crush-depth margins to reach the wreck. The *Tern*'s final black-box audio reveals its crew was lured down by an imitated pinger. Moss's voice on comms becomes unreliable.

### Ending (draft)

You reach the *Tern*. Its emergency pinger has been dead for months; the beacon you tracked was never hers. You recover her final recorder and begin the emergency ascent. On the final climb through the upper thermocline, the *Ostrander*'s surface homing beacon begins broadcasting from two different bearings.

---

## 9. Procedural generation & 2.5D layered trench data model

### Fixed structure, generated contents

* **Fixed per campaign:** Depth band progression, narrative beats, creature unlocks, and total dive count.
* **Generated per seed:** 3D trench sector geometry, thermocline depths, recorder/salvage placement, creature patrol territories, and acoustic material distribution.
* **Per dive:** Each dive spans $1\text{–}2$ vertical bands along a persistent **descent spine** so macro landmarks remain recognizable across consecutive dives while secondary passages shift.

### 2.5D Layered Trench Data Layout

To achieve continuous vertical movement ($z$) without incurring the memory and compute cost of a full 3D wave simulation, each trench sector (e.g., $1,024\text{ m} \times 1,024\text{ m}$ horizontally by $500\text{ m}$ vertically) is stored as a compressed stack of **2D Acoustic Slices** spaced every $\Delta z = 5\text{ m}$ ($100$ slices per sector):

```rust
/// Compact per-cell acoustic properties stored on CPU and uploaded to GPU slice textures.
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
pub struct AcousticCell {
    /// 0.0 = open water, 1.0 = solid rock/wreckage. Interpolated vertically between slices.
    pub density: f32,
    /// Boundary reflection coefficient [0.0..1.0] (Rock ~0.92, Metal ~0.98, Silt ~0.25).
    pub reflection: f32,
    /// Energy damping per step [0.0..1.0] (Open water ~0.002, Silt/Vents ~0.15).
    pub absorption: f32,
    /// Local ambient noise generation (vents, chatterer colonies) [0.0..1.0].
    pub ambient_noise: f32,
}

/// CPU-side 2.5D sector volume sampled dynamically around the submersible's current depth `z`.
pub struct TrenchSectorVolume {
    pub grid_dim: u32,          // e.g., 1024 x 1024 world cells (1 cell = 1.0 m)
    pub slice_count: u32,       // e.g., 100 slices covering 500 m of vertical depth
    pub z_origin_meters: f32,   // Top depth of this sector (e.g., 3000.0 m)
    pub slice_spacing_m: f32,   // 5.0 m between stored horizontal slices
    /// Flattened [slice_idx][y * grid_dim + x]
    pub cells: Vec<AcousticCell>,
    /// Depths (in metres) where sharp temperature gradients attenuate vertical sound transfer.
    pub thermocline_depths: Vec<f32>,
}
```

#### Runtime Slice Interpolation & Ghost Sampling
1. **Primary Simulation Slice (`z`):** Every frame (or whenever $\Delta z > 0.25\text{ m}$), a lightweight GPU compute pass linearly interpolates the two nearest CPU/GPU slices ($\lfloor z / 5 \rfloor$ and $\lceil z / 5 \rceil$) into the active $512 \times 512$ local wave-simulation material texture centered on the sub.
2. **Upper & Lower Ghost Slices (`z - 15 m` and `z + 15 m`):** Two lower-resolution ($256 \times 256$) material textures represent the ceiling and floor bands $15\text{ m}$ above and below the sub. When a ping fires, edge-detection differences between the active slice and the ghost slices render as **dashed bathymetric contour lines**, letting the player read vertical chimneys and drop-offs in top-down view.
3. **Vertical Fathometer Raycast:** A $1\text{D}$ column lookup directly at the sub's $(x, y)$ across all $100$ slices feeds the right-hand Vertical Fathometer Strip with exact distance-to-ceiling and distance-to-seabed in real time.

### Generation pipeline (per sector)

1. **3D Macro Graph (`petgraph`):** Generates interconnected chambers and vertical chimneys in **loops** so players always have flanking or vertical escape routes.
2. **3D Cave Carving (`noise` + Cellular Automata):** Carves organic tunnels across the $100$ vertical slices, ensuring navigable vertical clearances ($\ge 15\text{ m}$) along main shafts while creating tight overhangs elsewhere.
3. **Acoustic Material Pass:** Deposits silt in low-gradient basins, vents along tectonic fault lines, and metallic wreckage near survey waypoints.
4. **Thermocline Placement:** Places horizontal thermal boundaries and occasional high-carry SOFAR channels between major depth bands.
5. **Headless Sim Readability Check:** Executes $3\text{–}5$ simulated pings per chamber using the FDTD solver during generation, rejecting seeds that produce unreadable acoustic clutter or dead zones.
6. **Ecology Seeding:** Places chatterer swarms near vents, mimics in high-echo chambers, latchers in silt beds, and Listener patrol loops spanning connected vertical shafts.

### Wrecks of your own

If your sub is lost on a dive, you forfeit that haul and Halvorsen issues a replacement hull (deducting fees and standing). **Your previous sub persists in the trench as a metallic wreck** at the exact $(x, y, z)$ where it imploded or lost power—its emergency pinger still pulsing, its cargo recoverable, and its hull signature ready to be imitated by Mimics.

---

## 10. Technical architecture (Bevy & Rust)

Moving from Godot 4 to **Bevy (Rust)** aligns the engine directly with *Pinger*'s core technical demands: a custom GPU finite-difference time-domain (FDTD) wave simulation, zero-stall GPU-to-CPU acoustic AI sampling, and dual-bus HRTF spatial audio.

### Bevy Crate & Subsystem Stack

| Subsystem | Bevy / Rust Implementation | Architectural Role |
| :--- | :--- | :--- |
| **Core ECS & Scheduling** | `bevy` (`FixedUpdate` + `RenderApp`) | Deterministic physics/buoyancy at `60 Hz`; decoupled render-world wave stepping |
| **Wave Sim & CRT** | Custom `RenderGraph` `Node` + `wgpu` WGSL compute shaders | Ping-pong FDTD pressure integration, phosphor decay, and CRT scanline/curvature pass |
| **AI Acoustic Readback** | Async `wgpu` staging buffer (`BufferSlice::map_async`) | Reads wave amplitude & wavefront gradient for `< 64` listener entities without stalling frames |
| **Spatial Audio & HRTF** | `bevy_seedling` (Firewheel) + `hrtf` / custom biquad DSP | Splits dry internal hull foley from occluded, thermocline-filtered binaural external audio |
| **Procedural Generation** | `petgraph` + `noise` + `rayon` | Parallel 2.5D slice carving and headless acoustic readability verification |
| **Diegetic Cockpit UI** | `bevy_ui` + custom WGSL material shaders | Renders the Vertical Fathometer Strip, bathythermograph trace, and phosphor typography |

### Bevy `RenderGraph` & Acoustic Pipeline

```
[Main World (ECS)]                                  [Render World (wgpu)]
──────────────────                                  ─────────────────────
1. Sub & Creature Systems                           2. Extract Acoustic Emitters & Listeners
   - Emit pings, thruster cavitation,                  - Upload Emitter/Listener storage buffers
     ballast blows, hull creaks                        - Interpolate 2.5D slice at sub depth `z`
                                                                  │
                                                                  ▼
                                                    3. Compute Pass A: `fdtd_wave_step.wgsl`
                                                       - Update 512x512 pressure & velocity grid
                                                       - Apply rock/silt reflection & absorption
                                                                  │
                                                                  ▼
                                                    4. Compute Pass B: `sample_listeners.wgsl`
                                                       - Sample pressure & gradient at AI coords
                                                       - Copy <2 KB result to staging buffer
                                                                  │
                                                                  ▼
5. Async Readback System (1-frame lag) ◄────────────── Map staging buffer (`map_async`)
   - Feed heard amplitude & bearing to AI                         │
   - Feed external hydrophone bus DSP                             ▼
                                                    6. Compute Pass C: `phosphor_display.wgsl`
                                                       - Accumulate wave energy into CRT persistence
                                                       - Composite ghost contours + Fathometer
```

### WGSL Compute Shaders (M1 Core Implementation)

Below is the core WGSL shader pair driving the 2D FDTD scalar wave equation and CRT phosphor persistence buffer in Bevy's `RenderGraph`:

```wgsl
// assets/shaders/fdtd_wave_step.wgsl
// Ping-pong 2D FDTD scalar wave equation with acoustic material boundaries.

struct SimParams {
    grid_size: vec2<u32>,       // (512, 512)
    courant_sq: f32,            // (c * dt / dx)^2 <= 0.5 for 2D stability (e.g., 0.45)
    global_damping: f32,        // Base water viscous attenuation (e.g., 0.997)
    sub_world_delta: vec2<i32>, // Grid shift when submarine moves across cells
    emitter_count: u32,
    time: f32,
};

struct AcousticEmitter {
    grid_pos: vec2<f32>,
    amplitude: f32,
    frequency_hz: f32,
};

@group(0) @binding(0) var<uniform> params: SimParams;
// RG32Float: R = current pressure p(t), G = previous pressure p(t - 1)
@group(0) @binding(1) var wave_in: texture_2d<f32>;
@group(0) @binding(2) var wave_out: texture_storage_2d<rg32float, write>;
// RGBA16Float: R = density, G = reflection, B = absorption, A = ambient_noise
@group(0) @binding(3) var material_map: texture_2d<f32>;
@group(0) @binding(4) var<storage, read> emitters: array<AcousticEmitter>;

fn sample_pressure(coord: vec2<i32>) -> f32 {
    let clamped = clamp(coord, vec2<i32>(0), vec2<i32>(params.grid_size) - vec2<i32>(1));
    let mat = textureLoad(material_map, clamped, 0);
    // Solid walls (density > 0.85) enforce Neumann/Robin reflection boundary
    if (mat.r > 0.85) {
        return 0.0;
    }
    return textureLoad(wave_in, clamped, 0).r;
}

@compute @workgroup_size(16, 16, 1)
fn main(@builtin(global_invocation_id) gid: vec3<u32>) {
    if (gid.x >= params.grid_size.x || gid.y >= params.grid_size.y) {
        return;
    }

    let coord = vec2<i32>(gid.xy);
    let shifted_coord = coord + params.sub_world_delta;
    let mat = textureLoad(material_map, coord, 0);

    // Inside solid rock: zero out wave energy
    if (mat.r > 0.85) {
        textureStore(wave_out, coord, vec4<f32>(0.0, 0.0, 0.0, 0.0));
        return;
    }

    // Read shifted previous states so wave field stays anchored to world space as sub moves
    var p_curr = 0.0;
    var p_prev = 0.0;
    if (all(shifted_coord >= vec2<i32>(0)) && all(shifted_coord < vec2<i32>(params.grid_size))) {
        let prev_state = textureLoad(wave_in, shifted_coord, 0);
        p_curr = prev_state.r;
        p_prev = prev_state.g;
    }

    // 5-point discrete Laplacian with boundary reflection scaling
    let p_n = sample_pressure(shifted_coord + vec2<i32>(0, 1));
    let p_s = sample_pressure(shifted_coord + vec2<i32>(0, -1));
    let p_e = sample_pressure(shifted_coord + vec2<i32>(1, 0));
    let p_w = sample_pressure(shifted_coord + vec2<i32>(-1, 0));

    // Check adjacent wall cells to scale reflected energy by material reflection coeff
    let adj_wall_mask = f32(textureLoad(material_map, coord + vec2<i32>(0, 1), 0).r > 0.85)
                      + f32(textureLoad(material_map, coord + vec2<i32>(0, -1), 0).r > 0.85)
                      + f32(textureLoad(material_map, coord + vec2<i32>(1, 0), 0).r > 0.85)
                      + f32(textureLoad(material_map, coord + vec2<i32>(-1, 0), 0).r > 0.85);

    let boundary_loss = select(1.0, mix(0.65, 1.0, mat.g), adj_wall_mask > 0.0);
    let laplacian = (p_n + p_s + p_e + p_w) - 4.0 * p_curr;

    // FDTD time-step integration with material-specific silt/vent damping
    let damping = params.global_damping * (1.0 - mat.b * 0.25) * boundary_loss;
    var p_next = damping * (2.0 * p_curr - p_prev + params.courant_sq * laplacian);

    // Inject active acoustic sources (pings, thruster cavitation, ballast blows, fauna)
    let cell_pos = vec2<f32>(gid.xy);
    for (var i: u32 = 0u; i < params.emitter_count; i = i + 1u) {
        let emitter = emitters[i];
        let dist = distance(cell_pos, emitter.grid_pos);
        if (dist < 2.5) {
            let falloff = 1.0 - (dist / 2.5);
            p_next += emitter.amplitude * falloff;
        }
    }

    // Subtle stochastic thermal/vent shimmer from ambient_noise channel
    if (mat.a > 0.01) {
        let hash = fract(sin(dot(cell_pos + params.time, vec2<f32>(12.9898, 78.233))) * 43758.5453);
        p_next += (hash - 0.5) * mat.a * 0.035;
    }

    textureStore(wave_out, coord, vec4<f32>(clamp(p_next, -4.0, 4.0), p_curr, 0.0, 0.0));
}
```

```wgsl
// assets/shaders/phosphor_display.wgsl
// Converts wave pressure into CRT phosphor persistence + ghost depth contours.

struct DisplayParams {
    decay_rate: f32,          // Phosphor persistence decay per frame (e.g., 0.988)
    edge_gain: f32,           // Highlights wall reflections over open-water wavefronts
    ghost_contour_alpha: f32, // Visibility of +/- 15 m vertical bathymetry contours
};

@group(0) @binding(0) var<uniform> display: DisplayParams;
@group(0) @binding(1) var wave_tex: texture_2d<f32>;
@group(0) @binding(2) var material_map: texture_2d<f32>;
@group(0) @binding(3) var ghost_slice_map: texture_2d<f32>; // R = upper (-15m), G = lower (+15m)
@group(0) @binding(4) var persistence_in: texture_2d<f32>;
@group(0) @binding(5) var persistence_out: texture_storage_2d<rgba16float, write>;

@compute @workgroup_size(16, 16, 1)
fn main(@builtin(global_invocation_id) gid: vec3<u32>) {
    let dims = textureDimensions(wave_tex);
    if (gid.x >= dims.x || gid.y >= dims.y) {
        return;
    }

    let coord = vec2<i32>(gid.xy);
    let p = abs(textureLoad(wave_tex, coord, 0).r);
    let mat = textureLoad(material_map, coord, 0);
    let prev_phosphor = textureLoad(persistence_in, coord, 0);

    // Detect if this water cell borders a solid surface on the active slice
    let near_wall = f32(
        textureLoad(material_map, coord + vec2<i32>(1, 0), 0).r > 0.85 ||
        textureLoad(material_map, coord + vec2<i32>(-1, 0), 0).r > 0.85 ||
        textureLoad(material_map, coord + vec2<i32>(0, 1), 0).r > 0.85 ||
        textureLoad(material_map, coord + vec2<i32>(0, -1), 0).r > 0.85
    );

    // Walls flare brightly when struck by a wave and hold phosphor glow longest
    let return_intensity = p * mix(0.35, display.edge_gain * mat.g, near_wall);

    // Ghost contours: dashed amber tint where +/- 15 m layers differ from current slice
    let ghost = textureLoad(ghost_slice_map, coord, 0);
    let vertical_diff = abs(ghost.r - mat.r) + abs(ghost.g - mat.r);
    let dash_pattern = step(0.5, fract(f32(gid.x + gid.y) * 0.125));
    let ghost_energy = p * step(0.4, vertical_diff) * dash_pattern * display.ghost_contour_alpha;

    // R = primary green phosphor energy, G = amber ghost/danger energy
    let new_primary = max(prev_phosphor.r * display.decay_rate, return_intensity);
    let new_amber = max(prev_phosphor.g * (display.decay_rate * 0.985), ghost_energy);

    textureStore(persistence_out, coord, vec4<f32>(new_primary, new_amber, 0.0, 1.0));
}
```

### Dual-Bus Audio Architecture

* **Internal Hull Bus:** Dry, close-mic mono/stereo foley (scrubber hum, heater ticks, hull pressure groans, ballast valve hisses) routed directly to master output without world occlusion.
* **External Hydrophone Bus:** All external sounds pass through per-emitter biquad low-pass filters (cutoff frequency governed by wall occlusion path length and whether a thermocline sits between source and sub) before entering an HRTF binaural spatializer.

### Accessibility

* Gamepad/controller haptics tied to hull impacts, ballast blows, and low-frequency Listener proximity.
* Optional reduced-precision visual bearing ring around the sub's reticle for loud passive contacts—supporting deaf/hard-of-hearing players without replacing listening for hearing players.

---

## 11. Progression and upgrades

Purchased with contract pay between dives. Every upgrade opens a new tactical option or shifts a risk/reward trade-off rather than granting flat stat inflation.

| Upgrade | Effect | Trade-off / Cost |
| :--- | :--- | :--- |
| **Quiet propeller** | Raises horizontal speed threshold before cavitation occurs | High purchase cost |
| **Variable-buoyancy micro-pump** | Allows slow, quiet depth trim changes without loud ballast blows | Very slow vertical climb/descent rate |
| **Better hydrophone** | Tighter passive bearing arcs; detects quieter distant contacts | — |
| **Waterfall display** | Adds a rolling frequency-vs-time history strip to the cockpit | Consumes CRT screen space |
| **Narrow-beam sonar** | Tight, low-exposure directional sweep | Narrow field of view |
| **Sonar plotter** | Logs faded sonar returns onto a persistent sector chart | Does not track moving threats or Mimic false echoes |
| **Clatter charges** | Throwable acoustic decoys that sink and emit ping-like clicks | Limited expendable inventory |
| **Electric deterrent** | Shakes off Latchers and stuns small fauna | Extremely loud; drains heavy battery |
| **Hull reinforcement** | Extends safe crush-depth rating | Increases mass and ballast pump power draw |
| **Battery bank** | Extends dive endurance | — |

---

## 12. Vertical slice (first prototype — Bevy)

**Core question:** *Is navigating a 2.5D trench by wave-simulated sonar and vertical ballast control while being hunted tense and readable?*

### Scope

1. One procedurally generated sector ($6\text{–}8$ chambers across $200\text{ m}$ of vertical depth) with loops, vertical chimneys, and one thermocline boundary.
2. Bevy `RenderGraph` pipeline running `fdtd_wave_step.wgsl` and `phosphor_display.wgsl` with Tick, Sweep, Pulse, and +/- 15 m ghost contours.
3. Submersible controller with horizontal throttle (plus cavitation), ballast trim / noisy ballast blow, scrubber toggle, battery, and the Vertical Fathometer Strip.
4. Dual-bus spatial audio with passive listening, thermocline muffling, and optional reduced-precision bearing indicator.
5. One Latcher and one simplified Listener driven by async GPU-to-ECS wave sampling.
6. Three acoustic recorders to recover and an extraction buoy near the upper thermocline.

### Success criteria

* Players navigate 2.5D chambers and vertical chimneys using pings + the fathometer without getting lost in more than ~20% of rooms.
* Players instinctively cut thrusters, scrubber, and active pings the moment they hear an unfamiliar signature on the hydrophone.
* Flooding ballast to drop silently beneath a thermocline to shake the Listener feels like an emergent survival maneuver.
* Playtesters describe the sonar in both visual and auditory terms (*"I saw the ceiling closing in"* and *"I heard it circle above the layer"*).

### Milestones

| # | Milestone | Bevy Implementation & Outcome |
| :--- | :--- | :--- |
| **M1** | **`wgpu` Wave & Phosphor Sandbox** | Custom `RenderGraph` compute pass running `fdtd_wave_step.wgsl` and `phosphor_display.wgsl` on a hand-built test cavern with rock, silt, and metal. |
| **M2** | **2.5D Sub Controller & Fathometer** | ECS movement, cavitation noise curve, ballast buoyancy physics, slice interpolation, and the Vertical Fathometer Strip. |
| **M3** | **GPU-to-ECS Acoustic AI** | `sample_listeners.wgsl` + async staging buffer feeding wave amplitude and wavefront bearing to a Latcher and Listener across one thermocline. |
| **M4** | **Procedural 2.5D Band & Validation** | `petgraph` loop generator + 3D slice carving + automated headless FDTD ping check rejecting unreadable layouts. |
| **M5** | **Dual-Bus Spatial Audio Pass** | Separate internal hull audio from HRTF external hydrophone audio with thermocline low-pass filtering and learnable creature signatures. |
| **M6** | **Vertical Slice Playtest** | Full 1-sector dive ($6\text{–}8$ chambers, $3$ recorders, extraction point) evaluated against the success criteria. |

---

## 13. Open questions

1. **Ending:** Keep the two-pingers surface beacon ending, or lean into a bleaker revelation where the *Ostrander* was ordered to recover the recorders and scuttle the contract?
2. **Permadeath:** Replacement sub leaving your old wreck in the trench as default, with an optional single-hull hardcore mode?
3. **Moss:** Should Moss remain genuinely loyal (making Mimic voice imitation far more unsettling), or be complicit in Halvorsen's cover-up?
4. **Cockpit diegesis:** Keep the entire screen as the integrated CRT sonar + fathometer console, or allow glancing away at physical circuit breakers and hull leak patches?
5. **Microphone input:** Optional opt-in mic input where real-world coughing or breathing feeds into the sub's internal hull noise bus?

---

## 14. Tone references

* **Audio:** Real deep-sea hydrophone recordings (NOAA Vents Program), submarine active/passive sonar training tapes, low-frequency structural hull stress recordings.
* **Visual:** Vintage CRT PPI (Plan Position Indicator) sonar scopes, bathythermograph paper traces, monochrome green phosphor with sparse amber/red danger indicators.
* **Fiction:** *The Terror*, *Soma*, *Iron Lung*, and deep-ocean cosmic/corporate horror where the abyss is indifferent rather than malicious.