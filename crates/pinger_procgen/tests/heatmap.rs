//! P6-05: `trenchgen --heatmap SUMMARY.json --out DIR` rebuilds a generated
//! sector from a telemetry summary and writes the overview and the slice
//! images of every dive; a summary whose sector no longer matches (another
//! generator) is refused.

use std::path::PathBuf;
use std::process::Command;

use pinger_agent_protocol::PingKind;
use pinger_agent_protocol::telemetry::{
    ChamberRegion, ChamberShape, ChamberTracker, DiveTelemetry, DiveTelemetryOutcome,
    LostRoomsRule, PingRecord, RecordingInfo, ReplayCheck, SectorRef, TELEMETRY_FORMAT,
    TELEMETRY_VERSION, TelemetryConfig, TelemetrySummary, TrackSample, lost_rooms,
};
use pinger_core::Seed;
use pinger_procgen::heatmap::visited_slices;
use pinger_procgen::{GenConfig, GeneratedSector, generate};

/// The first accepted seed of the default config.
fn sector() -> (u64, GeneratedSector, GenConfig) {
    let cfg = GenConfig::default();
    for seed in 0..32 {
        if let Ok(s) = generate(Seed(seed), 0, &cfg) {
            return (seed, s, cfg);
        }
    }
    panic!("no accepted seed in 0..32");
}

/// A dive from the entry chamber's centre to the far end of its first
/// passage, a Pulse at the start, a Sweep at the end.
fn summary(seed: u64, s: &GeneratedSector, cfg: &GenConfig) -> TelemetrySummary {
    let g = &s.graph;
    let chambers: Vec<ChamberRegion> = g
        .chambers
        .iter()
        .enumerate()
        .map(|(i, c)| ChamberRegion {
            id: i as u32,
            name: format!("chamber {i}"),
            centre: [c.centre.x, c.centre.y, c.centre.z],
            radius_m: c.radius_m,
            top_m: c.top_m(),
            bottom_m: c.bottom_m(),
            shape: ChamberShape::Ellipsoid,
        })
        .collect();
    let entry = g.chambers[g.entry].centre;
    let p = g
        .passages
        .iter()
        .find(|p| p.from == g.entry || p.to == g.entry)
        .expect("a passage from the entry");
    let other = if p.from == g.entry { p.to } else { p.from };
    let to = g.chambers[other].centre;
    let mut tracker = ChamberTracker::new(chambers.clone(), 4.0);
    let n = 120u64;
    let samples: Vec<TrackSample> = (0..=n)
        .map(|k| {
            let t = k as f32 / n as f32;
            let pos = [
                entry.x + (to.x - entry.x) * t,
                entry.y + (to.y - entry.y) * t,
            ];
            let depth = entry.z + (to.z - entry.z) * t;
            let tick = 1 + 30 * k;
            let chamber = tracker.update(tick, [pos[0], pos[1], depth]);
            TrackSample {
                tick,
                pos,
                depth,
                chamber,
            }
        })
        .collect();
    let last = *samples.last().expect("samples");
    let pings = vec![
        PingRecord {
            tick: 1,
            kind: PingKind::Pulse,
            pos: samples[0].pos,
            depth: samples[0].depth,
            chamber: samples[0].chamber,
        },
        PingRecord {
            tick: last.tick,
            kind: PingKind::Sweep,
            pos: last.pos,
            depth: last.depth,
            chamber: last.chamber,
        },
    ];
    let rule = LostRoomsRule::default();
    let mut dive = DiveTelemetry {
        index: 0,
        start_tick: 0,
        end_tick: last.tick,
        outcome: DiveTelemetryOutcome::Lost,
        death_cause: None,
        debrief: None,
        sector: SectorRef::Generated {
            campaign: seed,
            index: 0,
            attempt: 0,
            seed,
            content_hash: s.content_hash(),
            procgen: ron::to_string(cfg).expect("ron"),
        },
        chambers,
        sample_every_ticks: 30,
        samples,
        pings,
        dry_clicks: vec![],
        impacts: vec![],
        recorders: vec![],
        extracted_tick: None,
        visits: tracker.finish(last.tick + 1),
        chamber_time: vec![],
        passage_ticks: 0,
        creatures: vec![],
        progress: vec![],
        lost_rooms: lost_rooms(&[], &[], &rule),
        thermoclines_m: Vec::new(),
        cues: Vec::new(),
        listener_triggers: Vec::new(),
        resources: None,
    };
    dive.derive(&rule);
    assert_eq!(dive.lost_rooms.chambers_visited, 2, "{:?}", dive.visits);
    TelemetrySummary {
        format: TELEMETRY_FORMAT.into(),
        version: TELEMETRY_VERSION,
        recording: RecordingInfo {
            seed,
            build: "test".into(),
            git_sha: None,
            backend: "headless-cpu".into(),
            channel: "fair".into(),
            ticks: last.tick,
            notes: 0,
            note_log: vec![],
        },
        replay: ReplayCheck {
            played_on: "headless-cpu".into(),
            comparable: true,
            compared: 0,
            matched: 0,
            first_divergence: None,
        },
        config: TelemetryConfig::default(),
        dives: vec![dive],
    }
}

fn trenchgen(args: &[&std::ffi::OsStr]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_trenchgen"))
        .args(args)
        .output()
        .expect("run trenchgen")
}

#[test]
fn heatmap_writes_images_for_a_generated_sector() {
    let (seed, s, cfg) = sector();
    let sum = summary(seed, &s, &cfg);
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("heatmap");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("dir");
    let path = dir.join("summary.json");
    sum.save(&path).expect("save");
    let out = dir.join("images");
    let run = trenchgen(&[
        "--heatmap".as_ref(),
        path.as_os_str(),
        "--out".as_ref(),
        out.as_os_str(),
    ]);
    let stdout = String::from_utf8_lossy(&run.stdout);
    assert!(
        run.status.success(),
        "{stdout}\n{}",
        String::from_utf8_lossy(&run.stderr)
    );
    let slices = visited_slices(&sum.dives[0], &s.volume);
    assert!(slices.len() >= 2, "the track changes depth: {slices:?}");
    let mut want = vec!["dive00_overview.png".to_string()];
    want.extend(slices.iter().map(|k| format!("dive00_slice_{k:02}.png")));
    for name in &want {
        let img = image::open(out.join(name))
            .unwrap_or_else(|e| panic!("{name}: {e}"))
            .to_rgb8();
        assert_eq!(
            (img.width(), img.height()),
            (s.volume.width(), s.volume.height()),
            "{name}"
        );
    }
    let mut written: Vec<String> = std::fs::read_dir(&out)
        .expect("out")
        .map(|e| e.expect("entry").file_name().to_string_lossy().into_owned())
        .collect();
    written.sort();
    want.sort();
    assert_eq!(written, want);
    assert!(stdout.contains("2 chambers visited, 0 lost"), "{stdout}");

    // The overview shows the track: a pixel halfway along is not the plan's.
    let overview = image::open(out.join("dive00_overview.png"))
        .expect("png")
        .to_rgb8();
    let mid = sum.dives[0].samples[60];
    let px = overview.get_pixel(mid.pos[0] as u32, s.volume.height() - mid.pos[1] as u32);
    assert_ne!(px.0, [40, 40, 40], "rock colour under the track");

    // A sector that no longer matches is refused.
    let mut stale = sum.clone();
    if let SectorRef::Generated { content_hash, .. } = &mut stale.dives[0].sector {
        *content_hash ^= 1;
    }
    let path = dir.join("stale.json");
    stale.save(&path).expect("save");
    let run = trenchgen(&[
        "--heatmap".as_ref(),
        path.as_os_str(),
        "--out".as_ref(),
        dir.join("stale").as_os_str(),
    ]);
    assert!(!run.status.success());
    assert!(
        String::from_utf8_lossy(&run.stderr).contains("differs from the dived one"),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );
}
