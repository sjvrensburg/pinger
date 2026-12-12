//! GPU timing of the wave backend (P1-10), published as Bevy [`Diagnostic`]s.
//!
//! The mechanism is Bevy's own render diagnostics: `dispatch_wave`
//! ([`super::render`]) opens a `time_span` over the frame's wave work and, per
//! tick, a `pass_span` over the substeps and one over the phosphor update.
//! With [`RenderDiagnosticsPlugin`] present, Bevy writes timestamp queries
//! around them, reads the results back a few frames later and adds them to the
//! [`DiagnosticsStore`] as `render/wave/…/elapsed_gpu`. Without the plugin the
//! spans are no-ops; without timestamp support (the adapter lacks
//! `TIMESTAMP_QUERY` / `…_INSIDE_ENCODERS` / `…_INSIDE_PASSES`) Bevy records
//! CPU time only and the `wave/*` GPU diagnostics stay empty.
//!
//! [`WaveDiagnosticsPlugin`] (dev overlay, P0-06, and the `gpu_perf_` bench)
//! adds the render plugin and republishes the spans under stable names:
//!
//! | Path | Per | Value |
//! |---|---|---|
//! | [`FDTD_MS`] | tick with substeps | GPU ms of the tick's N `wave_step` dispatches (field + envelope) |
//! | [`PHOSPHOR_MS`] | tick | GPU ms of the tick's `phosphor_update` |
//! | [`GPU_MS`] | rendered frame | GPU ms of all wave work in the frame: material copies, clears, steps, phosphor |
//! | [`SUBSTEPS`] | tick | N, from the [`WaveClock`] (either backend) |
//! | [`SUBSTEP_MS`] | tick with substeps | [`FDTD_MS`] / the mean N of the last [`SUBSTEP_WINDOW`] ticks that ran substeps |
//!
//! GPU timings arrive a few frames late and cannot be matched to an exact tick,
//! so the per-substep cost is a ratio of a measurement to the recent mean N:
//! exact when N is steady, smoothed when it alternates.
//!
//! Not part of gameplay: nothing here feeds back into the simulation, and the
//! game proper never adds this plugin (timestamp queries cost a little).

use std::collections::VecDeque;

use bevy::diagnostic::{
    Diagnostic, DiagnosticPath, Diagnostics, DiagnosticsStore, RegisterDiagnostic,
};
use bevy::platform::time::Instant;
use bevy::prelude::*;
use bevy::render::RenderApp;
use bevy::render::diagnostic::RenderDiagnosticsPlugin;

use super::{WaveClock, WaveSystems};

/// Name of the span over a frame's wave work (`render/wave/…`).
pub const SPAN_WAVE: &str = "wave";
/// Name of the span over a tick's substeps, nested in [`SPAN_WAVE`].
pub const SPAN_FDTD: &str = "fdtd";
/// Name of the span over a tick's phosphor update, nested in [`SPAN_WAVE`].
pub const SPAN_PHOSPHOR: &str = "phosphor";

/// GPU ms of one tick's FDTD substeps.
pub const FDTD_MS: DiagnosticPath = DiagnosticPath::const_new("wave/fdtd_ms");
/// GPU ms of one tick's phosphor update.
pub const PHOSPHOR_MS: DiagnosticPath = DiagnosticPath::const_new("wave/phosphor_ms");
/// GPU ms of all wave work in one rendered frame.
pub const GPU_MS: DiagnosticPath = DiagnosticPath::const_new("wave/gpu_ms");
/// Substeps run per tick.
pub const SUBSTEPS: DiagnosticPath = DiagnosticPath::const_new("wave/substeps");
/// GPU ms per FDTD substep.
pub const SUBSTEP_MS: DiagnosticPath = DiagnosticPath::const_new("wave/substep_ms");

/// Where Bevy publishes the spans (`render/<span path>/elapsed_gpu`).
const RENDER_FDTD: DiagnosticPath = DiagnosticPath::const_new("render/wave/fdtd/elapsed_gpu");
const RENDER_PHOSPHOR: DiagnosticPath =
    DiagnosticPath::const_new("render/wave/phosphor/elapsed_gpu");
const RENDER_WAVE: DiagnosticPath = DiagnosticPath::const_new("render/wave/elapsed_gpu");

/// Measurements kept per `wave/*` diagnostic (10 s of ticks at 60 Hz).
pub const HISTORY: usize = 600;
/// Ticks with substeps averaged for [`SUBSTEP_MS`].
pub const SUBSTEP_WINDOW: usize = 32;

/// Adds Bevy's render diagnostics and publishes the `wave/*` timings.
/// Added by the dev overlay and the perf bench; harmless without a renderer
/// (then only [`SUBSTEPS`] is measured).
pub struct WaveDiagnosticsPlugin;

impl Plugin for WaveDiagnosticsPlugin {
    fn build(&self, app: &mut App) {
        if app.get_sub_app(RenderApp).is_some() && !app.is_plugin_added::<RenderDiagnosticsPlugin>()
        {
            app.add_plugins(RenderDiagnosticsPlugin);
        }
        for path in [FDTD_MS, PHOSPHOR_MS, GPU_MS, SUBSTEP_MS] {
            app.register_diagnostic(
                Diagnostic::new(path)
                    .with_suffix("ms")
                    .with_max_history_length(HISTORY),
            );
        }
        app.register_diagnostic(Diagnostic::new(SUBSTEPS).with_max_history_length(HISTORY))
            .init_resource::<WaveTimingState>()
            .add_systems(FixedUpdate, record_substeps.after(WaveSystems::Clock))
            .add_systems(Update, publish_gpu_timings);
    }
}

/// What [`publish_gpu_timings`] has copied so far, and the recent N.
#[derive(Resource, Debug, Default)]
pub struct WaveTimingState {
    copied: [Option<Instant>; 3],
    /// N of the last [`SUBSTEP_WINDOW`] ticks that ran substeps.
    active_substeps: VecDeque<u32>,
}

impl WaveTimingState {
    /// Mean N over the recent ticks that ran substeps.
    pub fn mean_substeps(&self) -> Option<f64> {
        mean(self.active_substeps.iter().map(|&n| f64::from(n)))
    }

    fn push_substeps(&mut self, n: u32) {
        if n == 0 {
            return;
        }
        if self.active_substeps.len() == SUBSTEP_WINDOW {
            self.active_substeps.pop_front();
        }
        self.active_substeps.push_back(n);
    }
}

fn record_substeps(
    clock: Res<WaveClock>,
    mut state: ResMut<WaveTimingState>,
    mut diagnostics: Diagnostics,
) {
    let n = clock.last.substeps;
    state.push_substeps(n);
    diagnostics.add_measurement(&SUBSTEPS, || f64::from(n));
}

/// Copy the measurements Bevy synced since the last run into `wave/*`.
fn publish_gpu_timings(mut store: ResMut<DiagnosticsStore>, mut state: ResMut<WaveTimingState>) {
    let mean_n = state.mean_substeps();
    let sources = [
        (RENDER_FDTD, FDTD_MS),
        (RENDER_PHOSPHOR, PHOSPHOR_MS),
        (RENDER_WAVE, GPU_MS),
    ];
    for (k, (src, dst)) in sources.into_iter().enumerate() {
        let new = match store.get(&src) {
            Some(d) => fresh(d.measurements().map(|m| (m.time, m.value)), state.copied[k]),
            None => continue,
        };
        let Some(&(last, _)) = new.last() else {
            continue;
        };
        state.copied[k] = Some(last);
        for &(time, value) in &new {
            add(&mut store, &dst, time, value);
            if k == 0
                && let Some(per) = per_substep_ms(value, mean_n)
            {
                add(&mut store, &SUBSTEP_MS, time, per);
            }
        }
    }
}

fn add(store: &mut DiagnosticsStore, path: &DiagnosticPath, time: Instant, value: f64) {
    if let Some(d) = store.get_mut(path) {
        d.add_measurement(bevy::diagnostic::DiagnosticMeasurement { time, value });
    }
}

/// The measurements strictly newer than `after` (all of them if `None`), in
/// order. Bevy stamps every measurement of one synced frame with the same
/// instant, so a frame is never copied twice or half.
pub fn fresh(
    measurements: impl IntoIterator<Item = (Instant, f64)>,
    after: Option<Instant>,
) -> Vec<(Instant, f64)> {
    measurements
        .into_iter()
        .filter(|&(t, _)| after.is_none_or(|a| t > a))
        .collect()
}

/// GPU ms per substep from one tick's FDTD time and the recent mean N.
pub fn per_substep_ms(fdtd_ms: f64, mean_substeps: Option<f64>) -> Option<f64> {
    mean_substeps
        .filter(|&n| n > 0.0)
        .map(|n| fdtd_ms / n)
        .filter(|v| v.is_finite())
}

/// Arithmetic mean of the finite values (`None` if there are none).
pub fn mean(values: impl IntoIterator<Item = f64>) -> Option<f64> {
    let (sum, n) = values
        .into_iter()
        .filter(|v| v.is_finite())
        .fold((0.0, 0u32), |(s, n), v| (s + v, n + 1));
    (n > 0).then(|| sum / f64::from(n))
}

/// Summary statistics of a timing series (the perf bench, `docs/perf.md`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TimingSummary {
    /// Samples (finite values only).
    pub count: usize,
    /// Arithmetic mean.
    pub mean: f64,
    /// Median (mean of the middle two for an even count).
    pub median: f64,
    /// Smallest sample.
    pub min: f64,
    /// 95th percentile (nearest rank).
    pub p95: f64,
    /// Largest sample.
    pub max: f64,
}

impl TimingSummary {
    /// Summarise the finite values of `values` (`None` if there are none).
    pub fn of(values: impl IntoIterator<Item = f64>) -> Option<Self> {
        let mut v: Vec<f64> = values.into_iter().filter(|x| x.is_finite()).collect();
        if v.is_empty() {
            return None;
        }
        v.sort_by(f64::total_cmp);
        let n = v.len();
        let median = if n % 2 == 1 {
            v[n / 2]
        } else {
            (v[n / 2 - 1] + v[n / 2]) / 2.0
        };
        // Nearest rank: the smallest value with at least 95 % of samples at or below it.
        let rank = (0.95 * n as f64).ceil() as usize;
        Some(Self {
            count: n,
            mean: v.iter().sum::<f64>() / n as f64,
            median,
            min: v[0],
            p95: v[rank.clamp(1, n) - 1],
            max: v[n - 1],
        })
    }
}

/// The dev overlay's wave timing lines (smoothed values).
pub fn overlay_lines(store: &DiagnosticsStore) -> Vec<String> {
    let value = |path: &DiagnosticPath| store.get(path).and_then(Diagnostic::smoothed);
    let n = store.get(&SUBSTEPS).and_then(Diagnostic::value);
    let n = n.map_or_else(|| "-".to_string(), |n| format!("{n:.0}"));
    let Some(fdtd) = value(&FDTD_MS) else {
        return vec![
            format!("wave: N = {n} substeps/tick"),
            "wave GPU: no timings (CPU backend or no timestamp queries)".to_string(),
        ];
    };
    let ms = |v: Option<f64>| v.map_or_else(|| "  -  ".to_string(), |v| format!("{v:5.3}"));
    vec![
        format!("wave: N = {n} substeps/tick"),
        format!("wave GPU {} ms / frame", ms(value(&GPU_MS))),
        format!(
            "  fdtd   {} ms / tick ({} ms / substep)",
            ms(Some(fdtd)),
            ms(value(&SUBSTEP_MS))
        ),
        format!("  phosph {} ms / tick", ms(value(&PHOSPHOR_MS))),
    ]
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    #[test]
    fn fresh_skips_what_was_copied() {
        let t0 = Instant::now();
        let t1 = t0 + Duration::from_millis(16);
        let t2 = t1 + Duration::from_millis(16);
        // Two ticks synced in one frame share an instant.
        let all = [(t0, 1.0), (t1, 2.0), (t1, 3.0), (t2, 4.0)];
        assert_eq!(fresh(all, None), all.to_vec());
        assert_eq!(fresh(all, Some(t0)), vec![(t1, 2.0), (t1, 3.0), (t2, 4.0)]);
        assert_eq!(fresh(all, Some(t1)), vec![(t2, 4.0)]);
        assert!(fresh(all, Some(t2)).is_empty());
    }

    #[test]
    fn per_substep_divides_by_the_mean() {
        assert_eq!(per_substep_ms(1.6, Some(8.0)), Some(0.2));
        assert_eq!(per_substep_ms(1.0, Some(0.0)), None);
        assert_eq!(per_substep_ms(1.0, None), None);
        assert_eq!(per_substep_ms(f64::NAN, Some(2.0)), None);
    }

    #[test]
    fn mean_ignores_non_finite_values() {
        assert_eq!(mean([1.0, 2.0, f64::NAN, 3.0]), Some(2.0));
        assert_eq!(mean([f64::INFINITY]), None);
        assert_eq!(mean(std::iter::empty()), None);
    }

    #[test]
    fn substep_window_keeps_recent_active_ticks() {
        let mut s = WaveTimingState::default();
        assert_eq!(s.mean_substeps(), None);
        s.push_substeps(0);
        assert_eq!(s.mean_substeps(), None, "paused ticks do not count");
        for _ in 0..SUBSTEP_WINDOW {
            s.push_substeps(16);
        }
        s.push_substeps(1);
        s.push_substeps(2);
        // Window full: the two oldest 16s are gone.
        let expect = (16.0 * (SUBSTEP_WINDOW - 2) as f64 + 3.0) / SUBSTEP_WINDOW as f64;
        assert_eq!(s.mean_substeps(), Some(expect));
    }

    #[test]
    fn summary_statistics() {
        let s = TimingSummary::of([4.0, 1.0, 3.0, 2.0, f64::NAN]).expect("values");
        assert_eq!(s.count, 4);
        assert_eq!(s.mean, 2.5);
        assert_eq!(s.median, 2.5);
        assert_eq!((s.min, s.max), (1.0, 4.0));
        assert_eq!(s.p95, 4.0);
        let odd = TimingSummary::of([5.0, 1.0, 3.0]).expect("values");
        assert_eq!(odd.median, 3.0);
        let many = TimingSummary::of((1..=100).map(f64::from)).expect("values");
        assert_eq!(many.p95, 95.0);
        assert_eq!(TimingSummary::of([f64::NAN]), None);
    }

    #[test]
    fn overlay_without_timings_says_so() {
        let mut store = DiagnosticsStore::default();
        store.add(Diagnostic::new(SUBSTEPS));
        store
            .get_mut(&SUBSTEPS)
            .expect("registered")
            .add_measurement(bevy::diagnostic::DiagnosticMeasurement {
                time: Instant::now(),
                value: 3.0,
            });
        let lines = overlay_lines(&store);
        assert_eq!(lines[0], "wave: N = 3 substeps/tick");
        assert!(lines[1].contains("no timings"));

        store.add(Diagnostic::new(FDTD_MS));
        store
            .get_mut(&FDTD_MS)
            .expect("registered")
            .add_measurement(bevy::diagnostic::DiagnosticMeasurement {
                time: Instant::now(),
                value: 0.25,
            });
        let lines = overlay_lines(&store);
        assert_eq!(lines.len(), 4);
        assert!(lines[2].contains("0.250 ms / tick"), "{lines:?}");
    }
}
