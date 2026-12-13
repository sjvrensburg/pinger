//! Performance and soak log (P6-07): `pinger --perf-log FILE`.
//!
//! [`PerfLogPlugin`] appends one CSV row to `FILE` every
//! [`SAMPLE_FRAMES`] frames. Each row is the interval since the previous one:
//!
//! | Columns | What |
//! |---|---|
//! | `wall_s`, `frames`, `tick`, `state` | wall-clock seconds since the plugin started, frames so far, the fixed tick, the [`AppState`] |
//! | `frame_ms_*` | wall time between frame starts (in the windowed game: the frame rate, vsync included) |
//! | `hitches` | frames in the interval longer than [`HITCH_MS`] |
//! | `main_ms_*` | CPU time of the main schedule ([`Main`]: input, fixed ticks, `Update`, `PostUpdate`, extraction hand-off) |
//! | `fixed_ticks`, `fixed_ms_*` | fixed ticks run, and the CPU time of each ([`FixedMain`]: the rules; with the CPU wave backend also the solver) |
//! | `update_ms_*` | CPU time of `Update` + `PostUpdate` (presentation: HUD, CRT parameters, audio) |
//! | `gpu_*` | GPU ms per rendered frame from Bevy's render diagnostics (timestamp queries): see [`GPU_SPANS`] |
//! | `entities`, `images`, `meshes`, `materials`, `fonts`, `audio_samples` | live entities and asset counts (leak tracking) |
//! | `rss_mb` | the process's resident memory (Linux `/proc/self/status`) |
//! | `proc_vram_mb`, `proc_gtt_mb` | this process's GPU memory (Linux DRM `fdinfo`; amdgpu reports both) |
//! | `sys_vram_mb`, `sys_gtt_mb` | the whole GPU's (amdgpu `mem_info_*_used`; other processes included) |
//! | `loadavg` | the machine's 1-minute load average (Linux `/proc/loadavg`): wall-clock CPU times inflate when other processes compete |
//! | `runq_wait_ms` | ms this process's threads spent runnable but waiting for a CPU during the interval (Linux `schedstat`, all threads summed): high when other processes take the cores, so a hitch with a high value here is contention, not the game |
//!
//! `*_mean`, `*_p95` (nearest rank) and `*_max` are over the interval. A
//! value that cannot be measured here (no renderer, no timestamp queries, not
//! Linux) is left empty. `scripts/perf-summary.py` turns a log into the
//! tables in `docs/perf.md`; `scripts/perf-dive.sh` and `scripts/soak.sh`
//! produce logs.
//!
//! Presentation only: nothing here feeds back into the simulation, and the
//! game never adds it unless asked (timestamp queries cost a little). In the
//! windowed game it also keeps the app updating continuously while the window
//! is unfocused, so a measurement does not depend on focus.

use std::fs::{File, OpenOptions};
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};

use bevy::app::{FixedMainScheduleOrder, MainScheduleOrder};
use bevy::diagnostic::{DiagnosticsPlugin, DiagnosticsStore};
use bevy::ecs::schedule::ScheduleLabel;
use bevy::platform::time::Instant;
use bevy::prelude::*;

use crate::runtime::RuntimeMode;
use crate::sim::SimTick;
use crate::state::AppState;

/// Frames per CSV row (one second at 60 fps; one game second headless).
pub const SAMPLE_FRAMES: u32 = 60;

/// A frame longer than this is a hitch (1.5 frames at 60 Hz).
pub const HITCH_MS: f64 = 25.0;

/// GPU columns: (`gpu_<name>`, the render-diagnostic spans summed per frame).
/// The span names are Bevy's (`main_opaque_pass_2d`, ...) and ours
/// ([`crate::wave::diagnostics`]). The CRT composite is the only opaque 2D
/// draw (a `Material2d` quad, [`crate::crt`]); text and sprites are the
/// transparent 2D pass; `ui` is bevy_ui.
pub const GPU_SPANS: &[(&str, &[&str])] = &[
    ("wave", &["wave"]),
    ("fdtd", &["wave/fdtd"]),
    ("phosphor", &["wave/phosphor"]),
    ("crt", &["main_opaque_pass_2d"]),
    ("2d", &["main_transparent_pass_2d"]),
    ("ui", &["ui"]),
    ("post", &["tonemapping", "upscaling"]),
];

/// `--pace-hz`: a headless app runs at most `hz` updates per wall-clock
/// second, sleeping out the rest of each frame before it starts. The GPU then
/// idles between frames and its clocks drop, as behind vsync in the windowed
/// game, so headless measurements are comparable with the budgets. Time is
/// still the harness's (one update, one tick): the simulation is unchanged.
pub struct PacePlugin {
    /// Updates per second.
    pub hz: u32,
}

#[derive(ScheduleLabel, Debug, Clone, PartialEq, Eq, Hash)]
struct PacePoint;

/// When the previous paced frame started.
#[derive(Resource, Default)]
struct PaceClock(Option<Instant>);

impl Plugin for PacePlugin {
    fn build(&self, app: &mut App) {
        if self.hz == 0 {
            return;
        }
        let period = std::time::Duration::from_secs_f64(1.0 / f64::from(self.hz));
        app.world_mut()
            .resource_mut::<MainScheduleOrder>()
            .insert_before(First, PacePoint);
        app.init_resource::<PaceClock>().add_systems(
            PacePoint,
            move |mut clock: ResMut<PaceClock>| {
                if let Some(left) = clock.0.and_then(|t| period.checked_sub(t.elapsed())) {
                    std::thread::sleep(left);
                }
                clock.0 = Some(Instant::now());
            },
        );
    }
}

/// Writes the perf log. Added by [`crate::runtime::build_app`] for
/// `--perf-log`.
pub struct PerfLogPlugin {
    /// The CSV file (appended to; the header is written when it is empty).
    pub path: PathBuf,
}

#[derive(ScheduleLabel, Debug, Clone, PartialEq, Eq, Hash)]
struct PerfFrameStart;
#[derive(ScheduleLabel, Debug, Clone, PartialEq, Eq, Hash)]
struct PerfFrameEnd;
#[derive(ScheduleLabel, Debug, Clone, PartialEq, Eq, Hash)]
struct PerfUpdateStart;
#[derive(ScheduleLabel, Debug, Clone, PartialEq, Eq, Hash)]
struct PerfUpdateEnd;
#[derive(ScheduleLabel, Debug, Clone, PartialEq, Eq, Hash)]
struct PerfFixedStart;
#[derive(ScheduleLabel, Debug, Clone, PartialEq, Eq, Hash)]
struct PerfFixedEnd;

impl Plugin for PerfLogPlugin {
    fn build(&self, app: &mut App) {
        let writer = match PerfWriter::open(&self.path) {
            Ok(w) => w,
            Err(err) => {
                error!("--perf-log {}: {err}", self.path.display());
                return;
            }
        };
        if !app.is_plugin_added::<DiagnosticsPlugin>() {
            app.add_plugins(DiagnosticsPlugin);
        }
        let renders = app
            .world()
            .get_resource::<RuntimeMode>()
            .is_some_and(|m| m.renders());
        if renders && !app.is_plugin_added::<crate::wave::diagnostics::WaveDiagnosticsPlugin>() {
            app.add_plugins(crate::wave::diagnostics::WaveDiagnosticsPlugin);
        }
        if app.world().get_resource::<RuntimeMode>() == Some(&RuntimeMode::Windowed) {
            app.insert_resource(bevy::winit::WinitSettings::continuous());
        }
        {
            let mut order = app.world_mut().resource_mut::<MainScheduleOrder>();
            order.insert_before(First, PerfFrameStart);
            order.insert_before(Update, PerfUpdateStart);
            order.insert_after(PostUpdate, PerfUpdateEnd);
            order.insert_after(Last, PerfFrameEnd);
        }
        {
            let mut order = app.world_mut().resource_mut::<FixedMainScheduleOrder>();
            order.insert_before(FixedFirst, PerfFixedStart);
            order.insert_after(FixedLast, PerfFixedEnd);
        }
        app.insert_resource(writer)
            .insert_resource(PerfClock::new())
            .add_systems(PerfFrameStart, frame_start)
            .add_systems(PerfUpdateStart, update_start)
            .add_systems(PerfUpdateEnd, update_end)
            .add_systems(PerfFixedStart, fixed_start)
            .add_systems(PerfFixedEnd, fixed_end)
            .add_systems(PerfFrameEnd, frame_end);
    }
}

/// The CSV file.
#[derive(Resource)]
struct PerfWriter {
    out: BufWriter<File>,
}

impl PerfWriter {
    fn open(path: &Path) -> std::io::Result<Self> {
        if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
            std::fs::create_dir_all(dir)?;
        }
        let file = OpenOptions::new().create(true).append(true).open(path)?;
        let empty = file.metadata()?.len() == 0;
        let mut out = BufWriter::new(file);
        if empty {
            writeln!(out, "{}", header())?;
            out.flush()?;
        }
        Ok(Self { out })
    }
}

/// The CSV header (one name per [`Row`] value, in order).
pub fn header() -> String {
    let mut cols: Vec<String> = ["wall_s", "frames", "tick", "state"]
        .iter()
        .map(|s| (*s).to_owned())
        .collect();
    for stat in ["frame_ms", "main_ms"] {
        cols.extend(stats_cols(stat));
    }
    cols.push("hitches".into());
    cols.push("fixed_ticks".into());
    cols.extend(stats_cols("fixed_ms"));
    cols.extend(stats_cols("update_ms"));
    cols.push("gpu_frames".into());
    cols.extend(stats_cols("gpu_total"));
    for (name, _) in GPU_SPANS {
        cols.extend(stats_cols(&format!("gpu_{name}")));
    }
    cols.extend(
        [
            "entities",
            "images",
            "meshes",
            "materials",
            "fonts",
            "audio_samples",
            "rss_mb",
            "proc_vram_mb",
            "proc_gtt_mb",
            "sys_vram_mb",
            "sys_gtt_mb",
            "loadavg",
            "runq_wait_ms",
        ]
        .iter()
        .map(|s| (*s).to_owned()),
    );
    cols.join(",")
}

fn stats_cols(name: &str) -> [String; 3] {
    [
        format!("{name}_mean"),
        format!("{name}_p95"),
        format!("{name}_max"),
    ]
}

/// Timestamps of the current frame and the interval's samples.
#[derive(Resource)]
struct PerfClock {
    started: Instant,
    frames: u64,
    frame_start: Option<Instant>,
    prev_frame_start: Option<Instant>,
    update_start: Option<Instant>,
    fixed_start: Option<Instant>,
    /// The newest render-diagnostic time already read.
    gpu_seen: Option<Instant>,
    /// Run-queue wait of the process at the previous row, ms.
    runq_wait: Option<f64>,
    frame_ms: Vec<f64>,
    main_ms: Vec<f64>,
    fixed_ms: Vec<f64>,
    update_ms: Vec<f64>,
    gpu_total: Vec<f64>,
    gpu: Vec<Vec<f64>>,
}

impl PerfClock {
    fn new() -> Self {
        Self {
            started: Instant::now(),
            frames: 0,
            frame_start: None,
            prev_frame_start: None,
            update_start: None,
            fixed_start: None,
            gpu_seen: None,
            runq_wait: memory::runqueue_wait_ms(),
            frame_ms: Vec::new(),
            main_ms: Vec::new(),
            fixed_ms: Vec::new(),
            update_ms: Vec::new(),
            gpu_total: Vec::new(),
            gpu: vec![Vec::new(); GPU_SPANS.len()],
        }
    }

    fn clear_interval(&mut self) {
        self.frame_ms.clear();
        self.main_ms.clear();
        self.fixed_ms.clear();
        self.update_ms.clear();
        self.gpu_total.clear();
        for g in &mut self.gpu {
            g.clear();
        }
    }
}

fn ms_since(t: Instant) -> f64 {
    t.elapsed().as_secs_f64() * 1000.0
}

fn frame_start(mut clock: ResMut<PerfClock>) {
    let now = Instant::now();
    if let Some(prev) = clock.prev_frame_start {
        let dt = now.duration_since(prev).as_secs_f64() * 1000.0;
        clock.frame_ms.push(dt);
    }
    clock.prev_frame_start = Some(now);
    clock.frame_start = Some(now);
}

fn update_start(mut clock: ResMut<PerfClock>) {
    clock.update_start = Some(Instant::now());
}

fn update_end(mut clock: ResMut<PerfClock>) {
    if let Some(t) = clock.update_start.take() {
        clock.update_ms.push(ms_since(t));
    }
}

fn fixed_start(mut clock: ResMut<PerfClock>) {
    clock.fixed_start = Some(Instant::now());
}

fn fixed_end(mut clock: ResMut<PerfClock>) {
    if let Some(t) = clock.fixed_start.take() {
        clock.fixed_ms.push(ms_since(t));
    }
}

/// Close the frame: main time, the GPU spans Bevy synced this frame, and a
/// row every [`SAMPLE_FRAMES`] frames.
fn frame_end(world: &mut World) {
    let gpu = world
        .get_resource::<DiagnosticsStore>()
        .map(|store| {
            let seen = world.resource::<PerfClock>().gpu_seen;
            gpu_frames(store, seen)
        })
        .unwrap_or_default();
    let row_due = {
        let mut clock = world.resource_mut::<PerfClock>();
        if let Some(t) = clock.frame_start.take() {
            clock.main_ms.push(ms_since(t));
        }
        for frame in gpu {
            clock.gpu_seen = Some(frame.time);
            clock.gpu_total.push(frame.total);
            for (k, v) in frame.spans.into_iter().enumerate() {
                if let Some(v) = v {
                    clock.gpu[k].push(v);
                }
            }
        }
        clock.frames += 1;
        clock.frames.is_multiple_of(u64::from(SAMPLE_FRAMES))
    };
    if row_due {
        let first = world.resource::<PerfClock>().frames == u64::from(SAMPLE_FRAMES);
        if first && let Some(store) = world.get_resource::<DiagnosticsStore>() {
            let spans: Vec<&str> = store
                .iter()
                .map(|d| d.path().as_str())
                .filter(|p| p.ends_with("/elapsed_gpu"))
                .collect();
            info!("perf-log: GPU spans {spans:?}");
        }
        let row = Row::sample(world);
        let line = row.to_csv();
        if let Some(mut w) = world.get_resource_mut::<PerfWriter>() {
            let res = writeln!(w.out, "{line}").and_then(|()| w.out.flush());
            if let Err(err) = res {
                error!("--perf-log: {err}");
            }
        }
        world.resource_mut::<PerfClock>().clear_interval();
    }
}

/// One rendered frame's GPU time, read back from the render diagnostics.
#[derive(Debug, Clone, PartialEq)]
pub struct GpuFrame {
    /// When Bevy synced it (shared by every span of the frame).
    pub time: Instant,
    /// Sum of the top-level spans (all timed GPU work of the frame).
    pub total: f64,
    /// Per [`GPU_SPANS`] entry: the sum of its spans, if any ran.
    pub spans: Vec<Option<f64>>,
}

/// The frames whose GPU spans arrived after `seen`, oldest first. A span that
/// ran more than once in a frame (one per camera, one per tick) is summed.
pub fn gpu_frames(store: &DiagnosticsStore, seen: Option<Instant>) -> Vec<GpuFrame> {
    let mut frames: Vec<GpuFrame> = Vec::new();
    for diag in store.iter() {
        let path = diag.path().as_str();
        let Some(span) = path
            .strip_prefix("render/")
            .and_then(|p| p.strip_suffix("/elapsed_gpu"))
        else {
            continue;
        };
        let top_level = !span.contains('/');
        let column = GPU_SPANS
            .iter()
            .position(|(_, spans)| spans.contains(&span));
        if !top_level && column.is_none() {
            continue;
        }
        for m in diag.measurements() {
            if seen.is_some_and(|s| m.time <= s) {
                continue;
            }
            let frame = match frames.iter_mut().position(|f| f.time == m.time) {
                Some(i) => &mut frames[i],
                None => {
                    frames.push(GpuFrame {
                        time: m.time,
                        total: 0.0,
                        spans: vec![None; GPU_SPANS.len()],
                    });
                    let last = frames.len() - 1;
                    &mut frames[last]
                }
            };
            if top_level {
                frame.total += m.value;
            }
            if let Some(k) = column {
                *frame.spans[k].get_or_insert(0.0) += m.value;
            }
        }
    }
    frames.sort_by_key(|f| f.time);
    frames
}

/// Mean, nearest-rank p95 and max of `v` (`None` when empty).
pub fn stats(v: &[f64]) -> Option<[f64; 3]> {
    if v.is_empty() {
        return None;
    }
    let mut sorted = v.to_vec();
    sorted.sort_by(f64::total_cmp);
    let n = sorted.len();
    let mean = sorted.iter().sum::<f64>() / n as f64;
    // Nearest rank: ceil(0.95 n), 1-based.
    let rank = (n * 95).div_ceil(100).max(1);
    Some([mean, sorted[rank - 1], sorted[n - 1]])
}

/// One CSV row.
#[derive(Debug, Clone, Default)]
struct Row {
    cells: Vec<String>,
}

impl Row {
    fn push(&mut self, v: impl ToString) {
        self.cells.push(v.to_string());
    }

    fn push_opt(&mut self, v: Option<f64>, decimals: usize) {
        self.cells
            .push(v.map_or_else(String::new, |v| format!("{v:.decimals$}")));
    }

    fn push_stats(&mut self, v: &[f64]) {
        match stats(v) {
            Some(s) => {
                for x in s {
                    self.cells.push(format!("{x:.4}"));
                }
            }
            None => self
                .cells
                .extend([String::new(), String::new(), String::new()]),
        }
    }

    fn sample(world: &mut World) -> Self {
        let mut row = Self::default();
        let tick = world.get_resource::<SimTick>().map_or(0, |t| t.0);
        let state = world
            .get_resource::<State<AppState>>()
            .map_or_else(|| "-".to_owned(), |s| format!("{:?}", s.get()));
        let clock = world.resource::<PerfClock>();
        row.push(format!("{:.3}", clock.started.elapsed().as_secs_f64()));
        row.push(clock.frames);
        row.push(tick);
        row.push(state);
        row.push_stats(&clock.frame_ms);
        row.push_stats(&clock.main_ms);
        row.push(clock.frame_ms.iter().filter(|&&ms| ms > HITCH_MS).count());
        row.push(clock.fixed_ms.len());
        row.push_stats(&clock.fixed_ms);
        row.push_stats(&clock.update_ms);
        row.push(clock.gpu_total.len());
        row.push_stats(&clock.gpu_total);
        for g in &clock.gpu {
            row.push_stats(g);
        }
        row.push(world.entities().count_spawned());
        let count = |n: Option<usize>| n.map(|n| n as f64);
        row.push_opt(count(asset_count::<Image>(world)), 0);
        row.push_opt(count(asset_count::<Mesh>(world)), 0);
        let materials = [
            asset_count::<ColorMaterial>(world),
            asset_count::<crate::crt::CrtMaterial>(world),
            asset_count::<crate::fathometer::FathometerMaterial>(world),
        ]
        .into_iter()
        .flatten()
        .reduce(|a, b| a + b);
        row.push_opt(count(materials), 0);
        row.push_opt(count(asset_count::<Font>(world)), 0);
        row.push_opt(
            count(asset_count::<bevy_seedling::prelude::AudioSample>(world)),
            0,
        );
        let mem = memory::sample();
        row.push_opt(mem.rss_mb, 1);
        row.push_opt(mem.proc_vram_mb, 1);
        row.push_opt(mem.proc_gtt_mb, 1);
        row.push_opt(mem.sys_vram_mb, 1);
        row.push_opt(mem.sys_gtt_mb, 1);
        row.push_opt(mem.loadavg, 2);
        let wait = memory::runqueue_wait_ms();
        let last = world.resource::<PerfClock>().runq_wait;
        row.push_opt(wait.zip(last).map(|(now, then)| now - then), 1);
        world.resource_mut::<PerfClock>().runq_wait = wait;
        row
    }

    fn to_csv(&self) -> String {
        self.cells.join(",")
    }
}

fn asset_count<A: Asset>(world: &World) -> Option<usize> {
    world.get_resource::<Assets<A>>().map(Assets::len)
}

/// Process and GPU memory, where the platform says.
pub mod memory {
    /// One reading; `None` where unknown.
    #[derive(Debug, Clone, Copy, Default, PartialEq)]
    pub struct MemorySample {
        /// Resident set of this process, MiB.
        pub rss_mb: Option<f64>,
        /// This process's VRAM, MiB (DRM fdinfo).
        pub proc_vram_mb: Option<f64>,
        /// This process's GTT (GPU-mapped system memory), MiB.
        pub proc_gtt_mb: Option<f64>,
        /// The GPU's VRAM in use by everyone, MiB.
        pub sys_vram_mb: Option<f64>,
        /// The GPU's GTT in use by everyone, MiB.
        pub sys_gtt_mb: Option<f64>,
        /// The machine's 1-minute load average.
        pub loadavg: Option<f64>,
    }

    /// Read everything now.
    pub fn sample() -> MemorySample {
        #[cfg(target_os = "linux")]
        {
            linux::sample()
        }
        #[cfg(not(target_os = "linux"))]
        {
            MemorySample::default()
        }
    }

    /// Total ms the process's threads have waited on a run queue (runnable,
    /// no CPU free) since they started; Linux only.
    pub fn runqueue_wait_ms() -> Option<f64> {
        #[cfg(target_os = "linux")]
        {
            let dir = std::fs::read_dir("/proc/self/task").ok()?;
            let mut total_ns = 0.0;
            for task in dir.flatten() {
                if let Some(ns) = std::fs::read_to_string(task.path().join("schedstat"))
                    .ok()
                    .and_then(|s| schedstat_wait_ns(&s))
                {
                    total_ns += ns;
                }
            }
            Some(total_ns / 1e6)
        }
        #[cfg(not(target_os = "linux"))]
        {
            None
        }
    }

    /// The run-queue wait (second field, ns) of a `schedstat` line.
    pub fn schedstat_wait_ns(text: &str) -> Option<f64> {
        text.split_whitespace().nth(1)?.parse().ok()
    }

    /// The number in a `key: <n> [unit]` line of `/proc` text, in KiB
    /// (no unit: bytes for DRM fdinfo, as the spec says; `kB` and `KiB`: KiB;
    /// `MiB`: MiB).
    pub fn kib_field(text: &str, key: &str) -> Option<f64> {
        let line = text.lines().find(|l| {
            l.strip_prefix(key)
                .is_some_and(|rest| rest.starts_with(':'))
        })?;
        let mut parts = line[key.len() + 1..].split_whitespace();
        let n: f64 = parts.next()?.parse().ok()?;
        Some(match parts.next() {
            Some("kB" | "KiB") => n,
            Some("MiB") => n * 1024.0,
            Some("GiB") => n * 1024.0 * 1024.0,
            _ => n / 1024.0,
        })
    }

    #[cfg(target_os = "linux")]
    mod linux {
        use std::collections::BTreeMap;

        use super::{MemorySample, kib_field};

        pub(super) fn sample() -> MemorySample {
            let rss_mb = std::fs::read_to_string("/proc/self/status")
                .ok()
                .and_then(|s| kib_field(&s, "VmRSS"))
                .map(|k| k / 1024.0);
            let (proc_vram_mb, proc_gtt_mb) = drm_fdinfo();
            let (sys_vram_mb, sys_gtt_mb) = amdgpu_sysfs();
            let loadavg = std::fs::read_to_string("/proc/loadavg")
                .ok()
                .and_then(|s| s.split_whitespace().next()?.parse().ok());
            MemorySample {
                rss_mb,
                proc_vram_mb,
                proc_gtt_mb,
                sys_vram_mb,
                sys_gtt_mb,
                loadavg,
            }
        }

        /// This process's GPU memory from the DRM fdinfo of its open device
        /// files, one count per DRM client.
        fn drm_fdinfo() -> (Option<f64>, Option<f64>) {
            let Ok(dir) = std::fs::read_dir("/proc/self/fdinfo") else {
                return (None, None);
            };
            let mut clients: BTreeMap<String, (Option<f64>, Option<f64>)> = BTreeMap::new();
            for entry in dir.flatten() {
                let Ok(text) = std::fs::read_to_string(entry.path()) else {
                    continue;
                };
                let Some(client) = text
                    .lines()
                    .find_map(|l| l.strip_prefix("drm-client-id:"))
                    .map(|c| c.trim().to_owned())
                else {
                    continue;
                };
                let pick = |region: &str| {
                    kib_field(&text, &format!("drm-memory-{region}"))
                        .or_else(|| kib_field(&text, &format!("drm-resident-{region}")))
                        .map(|k| k / 1024.0)
                };
                clients.insert(client, (pick("vram"), pick("gtt")));
            }
            if clients.is_empty() {
                return (None, None);
            }
            let sum = |f: fn(&(Option<f64>, Option<f64>)) -> Option<f64>| {
                clients.values().filter_map(f).reduce(|a, b| a + b)
            };
            (sum(|c| c.0), sum(|c| c.1))
        }

        /// The GPU-wide counters of the first amdgpu card.
        fn amdgpu_sysfs() -> (Option<f64>, Option<f64>) {
            let Ok(dir) = std::fs::read_dir("/sys/class/drm") else {
                return (None, None);
            };
            let mut cards: Vec<_> = dir.flatten().map(|e| e.path()).collect();
            cards.sort();
            for card in cards {
                let read = |name: &str| {
                    std::fs::read_to_string(card.join("device").join(name))
                        .ok()
                        .and_then(|s| s.trim().parse::<f64>().ok())
                        .map(|b| b / (1024.0 * 1024.0))
                };
                let vram = read("mem_info_vram_used");
                if vram.is_some() {
                    return (vram, read("mem_info_gtt_used"));
                }
            }
            (None, None)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stats_are_mean_nearest_rank_p95_and_max() {
        assert_eq!(stats(&[]), None);
        assert_eq!(stats(&[2.0]), Some([2.0, 2.0, 2.0]));
        let v: Vec<f64> = (1..=100).map(f64::from).collect();
        let [mean, p95, max] = stats(&v).expect("non-empty");
        assert!((mean - 50.5).abs() < 1e-9);
        assert_eq!(p95, 95.0);
        assert_eq!(max, 100.0);
        let [_, p95, _] = stats(&[5.0, 1.0, 3.0]).expect("non-empty");
        assert_eq!(p95, 5.0, "ceil(0.95 * 3) = 3rd of 3");
    }

    #[test]
    fn kib_fields_parse_units() {
        let status = "Name:\tpinger\nVmRSS:\t  204800 kB\nVmSwap:\t0 kB\n";
        assert_eq!(memory::kib_field(status, "VmRSS"), Some(204_800.0));
        assert_eq!(memory::kib_field(status, "VmHWM"), None);
        let fdinfo = "drm-driver:\tamdgpu\ndrm-client-id:\t42\ndrm-memory-vram:\t3 MiB\n\
                      drm-memory-gtt:\t512 KiB\ndrm-total-cpu:\t2048\n";
        assert_eq!(memory::kib_field(fdinfo, "drm-memory-vram"), Some(3072.0));
        assert_eq!(memory::kib_field(fdinfo, "drm-memory-gtt"), Some(512.0));
        assert_eq!(memory::kib_field(fdinfo, "drm-total-cpu"), Some(2.0));
        // A key that is a prefix of another is not confused with it.
        assert_eq!(memory::kib_field(fdinfo, "drm-memory"), None);
        assert_eq!(
            memory::schedstat_wait_ns("123456 7890000 42\n"),
            Some(7_890_000.0)
        );
        assert_eq!(memory::schedstat_wait_ns("1"), None);
    }

    #[test]
    fn header_and_row_have_the_same_columns() {
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, bevy::state::app::StatesPlugin))
            .insert_resource(PerfClock::new());
        let row = Row::sample(app.world_mut());
        assert_eq!(header().split(',').count(), row.cells.len());
    }
}
