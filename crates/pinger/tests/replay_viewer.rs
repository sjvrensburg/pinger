//! P2-19: the replay viewer's sim side, headless (no window): the viewer's
//! feed path reproduces the recorded checksums (one tick per update and many),
//! seeking lands on the same state as straight playback, notes show at their
//! tick, and the spectator log holds the true track and the ping / impact /
//! dry-click markers of a scripted dive. Plus: nothing an agent can reach
//! reads the viewer.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use bevy::prelude::*;
use bevy::time::TimeUpdateStrategy;
use pinger::agent::{AgentSession, SessionConfig, SessionMode};
use pinger::cli::LaunchOptions;
use pinger::determinism::{WorldChecksum, install_replay};
use pinger::runtime::{HeadlessRunner, RuntimeMode, build_app, prepare_manual, update_once};
use pinger::sim::SimTick;
use pinger::viewer::notes::{active_notes, note_linger_ticks};
use pinger::viewer::spectator::MarkerKind;
use pinger::viewer::{
    ChecksumCheck, MapMode, Pacer, Playback, SpectatorLog, Speed, build_viewer_app, frame_ticks,
};
use pinger_agent_protocol::{
    Checksum, GameEventKind, PilotCommand, PingKind, PingRec, UiCommand, WaitEvent,
};
use pinger_core::units::FIXED_TICK_HZ;

const SEED: u64 = 21;

/// What the scripted dive did, from its own events.
struct Scripted {
    rec: PingRec,
    impacts: usize,
}

/// A short scripted dive, recorded: two Sweeps and two Ticks at once (the second
/// Tick refused: a dry click), a wait, a Tick and a Sweep, notes, then full ahead into the
/// chamber wall.
fn scripted() -> &'static Scripted {
    static REC: OnceLock<Scripted> = OnceLock::new();
    REC.get_or_init(|| {
        let mut s =
            AgentSession::new(SessionConfig::new(SessionMode::HeadlessCpu, SEED)).expect("session");
        s.act(UiCommand::Select { id: "dive".into() });
        s.step(5);
        assert_eq!(s.observe().screen, "dive");
        s.note("two sweeps, then two ticks too soon");
        for _ in 0..2 {
            s.ping_and_listen(PingKind::Sweep, None, 0.0)
                .expect("sweep");
        }
        s.ping_and_listen(PingKind::Tick, None, 0.0).expect("tick");
        s.ping_and_listen(PingKind::Tick, None, 0.0).expect("tick");
        s.step(1);
        s.step(9 * 60);
        s.note("charged again");
        s.ping_and_listen(PingKind::Tick, None, 1.0).expect("tick");
        s.ping_and_listen(PingKind::Sweep, Some(30.0), 1.0)
            .expect("sweep");
        s.note("full ahead");
        s.act(PilotCommand {
            throttle: 1.0,
            ..Default::default()
        });
        s.wait_until(WaitEvent::Impact, 60.0).expect("ram");
        s.hold(PilotCommand::default(), 2.0).expect("stop");
        let impacts = s
            .events()
            .iter()
            .filter(|e| matches!(e.kind, GameEventKind::Impact { .. }))
            .count();
        Scripted {
            rec: s.recording(),
            impacts,
        }
    })
}

fn end_tick(rec: &PingRec) -> u64 {
    rec.commands.next_tick() - 1
}

fn headless_opts(seed: u64) -> LaunchOptions {
    LaunchOptions {
        mode: RuntimeMode::HeadlessCpu,
        seed,
        replay: Some(PathBuf::from("scripted.pingrec")),
        ..Default::default()
    }
}

/// `pinger --headless cpu --replay`'s path: build, install, step.
fn straight(rec: &PingRec, ticks: u64) -> HeadlessRunner {
    let mut app = build_app(&headless_opts(rec.header.seed));
    install_replay(&mut app, rec).expect("install");
    let mut runner = HeadlessRunner::new(app);
    runner.step(ticks);
    runner
}

fn viewer(rec: &PingRec) -> App {
    build_viewer_app(&headless_opts(rec.header.seed), rec, None).expect("viewer app")
}

fn chain(app: &App) -> Checksum {
    app.world().resource::<WorldChecksum>().chain()
}

/// Run `app` (prepared) with `per_update` ticks per update up to `to`.
fn run_chunked(app: &mut App, to: u64, per_update: u32) {
    prepare_manual(app);
    app.insert_resource(TimeUpdateStrategy::FixedTimesteps(0));
    update_once(app); // starts the clock
    while app.world().resource::<SimTick>().0 < to {
        let left = to - app.world().resource::<SimTick>().0;
        app.insert_resource(TimeUpdateStrategy::FixedTimesteps(
            left.min(u64::from(per_update)) as u32,
        ));
        update_once(app);
    }
    assert_eq!(app.world().resource::<SimTick>().0, to);
}

#[test]
fn the_scripted_dive_did_what_it_says() {
    let s = scripted();
    assert!(s.impacts >= 1, "it hit the wall");
    assert_eq!(s.rec.header.channel, "fair");
    assert_eq!(s.rec.notes.len(), 3);
}

/// The viewer's feed path, one tick per update or many (fast playback),
/// gives the recorded checksums, and the same chain as `--replay`.
#[test]
fn viewer_playback_matches_the_recording() {
    let rec = &scripted().rec;
    let end = end_tick(rec);
    let want = chain(straight(rec, end).app());
    assert_eq!(
        straight(rec, end)
            .app()
            .world()
            .resource::<WorldChecksum>()
            .history(),
        rec.checkpoints.as_slice(),
        "the straight replay reproduces the recording"
    );

    let mut one = HeadlessRunner::new(viewer(rec));
    one.step(end);
    assert_eq!(chain(one.app()), want, "the viewer state is not hashed");
    let check = one.app().world().resource::<ChecksumCheck>();
    assert_eq!(check.first_divergence, None);
    assert_eq!(check.matched, rec.checkpoints.len());

    for per_update in [7, 97, 2000] {
        let mut app = viewer(rec);
        run_chunked(&mut app, end, per_update);
        assert_eq!(chain(&app), want, "{per_update} ticks per update");
        let check = app.world().resource::<ChecksumCheck>();
        assert_eq!(
            (check.first_divergence, check.matched),
            (None, rec.checkpoints.len())
        );
    }
}

/// A broken recording is flagged at its first bad checkpoint, and playback
/// goes on to the end.
#[test]
fn divergence_is_marked_and_playback_continues() {
    let mut rec = scripted().rec.clone();
    let bad = rec.checkpoints[2].tick;
    rec.checkpoints[2].checksum = Checksum(1);
    let end = end_tick(&rec);
    let mut runner = HeadlessRunner::new(viewer(&rec));
    runner.step(end);
    assert_eq!(runner.tick(), end);
    let check = runner.app().world().resource::<ChecksumCheck>();
    assert_eq!(check.first_divergence, Some(bad));
    assert_eq!(check.matched, rec.checkpoints.len() - 1);
}

/// Seeking forward (max-speed chunks from the pacer, as the window does)
/// and restarting at a tick (a fresh viewer fast-forwarded there) land on
/// the state straight playback reaches.
#[test]
fn seek_and_restart_land_on_straight_playback() {
    let rec = &scripted().rec;
    let target = end_tick(rec) * 2 / 3;
    let want = chain(straight(rec, target).app());
    let want_log = {
        let mut r = HeadlessRunner::new(viewer(rec));
        r.step(target);
        r.app().world().resource::<SpectatorLog>().clone()
    };

    // Seek: the windowed pacing decision, frame by frame.
    let mut app = viewer(rec);
    prepare_manual(&mut app);
    app.insert_resource(TimeUpdateStrategy::FixedTimesteps(0));
    update_once(&mut app);
    let mut playback = Playback {
        speed: Speed::X4,
        paused: false,
        step: 0,
        seek_to: None,
        seek_from: 0,
        map: MapMode::Overview,
        help: false,
        pacer: Pacer::default(),
    };
    playback.seek(0, target);
    let mut frames = 0;
    while app.world().resource::<SimTick>().0 < target {
        let tick = app.world().resource::<SimTick>().0;
        let n = frame_ticks(&mut playback, tick, end_tick(rec), 1.0 / 60.0);
        assert!(playback.seek_to.is_some() && n > 0);
        app.insert_resource(TimeUpdateStrategy::FixedTimesteps(n));
        update_once(&mut app);
        playback.pacer.observe_cost(n, 0.0005 * f64::from(n));
        frames += 1;
    }
    assert_eq!(app.world().resource::<SimTick>().0, target);
    assert_eq!(chain(&app), want, "seek");
    assert!(frames < target / 10, "seeks in big steps ({frames} frames)");
    assert_eq!(app.world().resource::<SpectatorLog>(), &want_log);

    // Restart at the target: a fresh viewer, fast-forwarded.
    let mut opts = headless_opts(rec.header.seed);
    opts.viewer.start_tick = Some(target);
    let mut app = build_viewer_app(&opts, rec, None).expect("viewer");
    let seek = app.world().resource::<Playback>().seek_to;
    assert_eq!(seek, Some(target), "--start-s seeks");
    run_chunked(&mut app, target, 500);
    assert_eq!(chain(&app), want, "restart");
}

/// The notes a session wrote show at their tick, and are gone later.
#[test]
fn notes_show_at_their_tick() {
    let rec = &scripted().rec;
    let linger = note_linger_ticks(Speed::X1);
    for note in &rec.notes {
        let before: Vec<&str> = active_notes(&rec.notes, note.tick.saturating_sub(1), linger)
            .iter()
            .map(|n| n.text.as_str())
            .collect();
        let at: Vec<&str> = active_notes(&rec.notes, note.tick, linger)
            .iter()
            .map(|n| n.text.as_str())
            .collect();
        assert!(at.contains(&note.text.as_str()), "{at:?} at {}", note.tick);
        if note.tick > 0 {
            assert!(!before.contains(&note.text.as_str()));
        }
        let later: Vec<&str> = active_notes(&rec.notes, note.tick + linger, linger)
            .iter()
            .map(|n| n.text.as_str())
            .collect();
        assert!(!later.contains(&note.text.as_str()));
    }
    assert_eq!(linger, (4.0 * FIXED_TICK_HZ) as u64);
}

/// The spectator log of the scripted dive: the true track from the spawn,
/// one marker per ping that reached the water (by kind), the refused Tick,
/// and the hull impacts at the wall.
#[test]
fn spectator_log_of_a_scripted_dive() {
    let s = scripted();
    let mut runner = HeadlessRunner::new(viewer(&s.rec));
    runner.step(end_tick(&s.rec));
    let log = runner.app().world().resource::<SpectatorLog>().clone();
    let spawn = pinger_trench::fixtures::shared_test_sector().spawn;
    let first = log.track.first().expect("a track");
    assert!(
        (first.pos - Vec2::new(spawn.x, spawn.y)).length() < 0.5,
        "starts at the spawn: {first:?}"
    );
    assert!((first.depth - spawn.z).abs() < 0.5);
    let last = log.track.last().expect("track");
    assert!(
        (last.pos - first.pos).length() > 10.0,
        "it moved: {first:?} -> {last:?}"
    );
    assert!(log.track.windows(2).all(|w| w[0].tick < w[1].tick));
    assert_eq!(log.pings(pinger_core::PingKind::Sweep), 3);
    assert_eq!(
        log.pings(pinger_core::PingKind::Tick),
        2,
        "one Tick refused"
    );
    assert_eq!(log.dry_clicks(), 1);
    assert_eq!(log.impacts(), s.impacts);
    // The last Sweep fired 30 degrees to starboard of north.
    let sweep = log
        .markers
        .iter()
        .filter_map(|m| match m.kind {
            MarkerKind::Ping {
                kind: pinger_core::PingKind::Sweep,
                heading,
            } => Some(heading),
            _ => None,
        })
        .next_back()
        .expect("sweep");
    assert!(
        (sweep.x - 0.5).abs() < 1e-3 && (sweep.y - 0.866).abs() < 1e-3,
        "{sweep:?}"
    );
    // Impacts are at the wall, ahead of where the sub started.
    for m in log
        .markers
        .iter()
        .filter(|m| matches!(m.kind, MarkerKind::Impact { .. }))
    {
        assert!(m.pos.y > first.pos.y, "{m:?}");
    }
    assert!(log.now.is_some());
    // The prey swarms (P6-12) as the world has them, in id order.
    let world = runner.app_mut().world_mut();
    let mut swarms: Vec<(u32, f32, f32, u32)> = world
        .query::<&pinger::ai::Prey>()
        .iter(world)
        .map(|p| (p.id.0, p.body.pos.x, p.body.pos.y, p.members))
        .collect();
    swarms.sort_by_key(|s| s.0);
    let marks: Vec<(u32, f32, f32, u32)> = log
        .prey
        .iter()
        .map(|p| (p.id, p.pos.x, p.pos.y, p.members))
        .collect();
    assert_eq!(marks, swarms);
    assert_eq!(log.creatures.is_empty(), log.prey.is_empty(), "{log:?}");
}

fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).expect("read dir") {
        let path = entry.expect("entry").path();
        if path.is_dir() {
            rust_files(&path, out);
        } else if path.extension().is_some_and(|e| e == "rs") {
            out.push(path);
        }
    }
}

/// The spectator map is oracle presentation for humans: nothing an agent can
/// reach (perception, the agent API, the protocol crate) reads the viewer.
#[test]
fn nothing_agent_facing_reads_the_viewer() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut files = Vec::new();
    for dir in [
        root.join("src/perception"),
        root.join("src/agent"),
        root.join("../pinger_agent_protocol/src"),
    ] {
        rust_files(&dir, &mut files);
    }
    assert!(files.len() > 10);
    for f in files {
        let text = std::fs::read_to_string(&f).expect("read");
        for needle in ["viewer", "SpectatorLog", "spectator"] {
            assert!(
                !text.contains(needle),
                "{} mentions {needle}: the spectator map must not reach agents",
                f.display()
            );
        }
    }
}

/// `--export-frames` (needs a GPU): a short clip of the scripted dive
/// becomes numbered PNG frames of the requested size, paced in ticks, with
/// the scope, map and text drawn (not blank).
#[test]
#[ignore = "needs a GPU: PINGER_GPU_TESTS=1 scripts/check.sh"]
fn gpu_export_writes_png_frames() {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("replay-export");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("dir");
    let rec_path = dir.join("scripted.pingrec");
    scripted().rec.save(&rec_path).expect("save");
    let frames = dir.join("frames");
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_pinger"))
        .args([
            "--headless",
            "gpu",
            "--replay",
            &rec_path.display().to_string(),
            "--export-frames",
            &frames.display().to_string(),
            "--screen-size",
            "480x270",
            "--export-speed",
            "4",
            "--export-from-s",
            "1",
            "--export-to-s",
            "2.5",
        ])
        .env_remove("DISPLAY")
        .env_remove("WAYLAND_DISPLAY")
        .output()
        .expect("run the export");
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.status.success(),
        "{stdout}\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
    // 1.5 s at 4x and 30 fps: 90 ticks, a frame every 8.
    let want = pinger::viewer::pacing::export_frame_count(60, 150, 30, Speed::X4);
    assert_eq!(want, 12);
    assert!(
        stdout.contains(&format!("export frames={want} ticks=60..150")),
        "{stdout}"
    );
    assert!(!stdout.contains("diverged"), "{stdout}");
    for i in 0..want {
        let path = pinger::viewer::export::frame_path(&frames, i);
        let img = image::open(&path)
            .unwrap_or_else(|e| panic!("{}: {e}", path.display()))
            .into_rgb8();
        assert_eq!(img.dimensions(), (480, 270), "{}", path.display());
        let lit = img.pixels().filter(|p| p.0.iter().any(|&c| c > 40)).count();
        assert!(lit > 2000, "{}: only {lit} lit pixels", path.display());
    }
    assert!(!pinger::viewer::export::frame_path(&frames, want).exists());
}

/// `--export-audio` (Q252, needs a GPU): the same clip at real time also
/// gives a WAV of the game's sound over the exported ticks, 800 stereo
/// frames per tick at 48 kHz, and it is not silent (the sub's own hull
/// sounds at the least).
#[test]
#[ignore = "needs a GPU: PINGER_GPU_TESTS=1 scripts/check.sh"]
fn gpu_export_writes_the_sound_of_the_exported_ticks() {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("replay-export-audio");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("dir");
    let rec_path = dir.join("scripted.pingrec");
    scripted().rec.save(&rec_path).expect("save");
    let frames = dir.join("frames");
    let wav = dir.join("sound").join("clip.wav");
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_pinger"))
        .args([
            "--headless",
            "gpu",
            "--replay",
            &rec_path.display().to_string(),
            "--export-frames",
            &frames.display().to_string(),
            "--export-audio",
            &wav.display().to_string(),
            "--screen-size",
            "480x270",
            "--export-from-s",
            "1",
            "--export-to-s",
            "2.5",
        ])
        .env_remove("DISPLAY")
        .env_remove("WAYLAND_DISPLAY")
        .output()
        .expect("run the export");
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.status.success(),
        "{stdout}\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
    // 1.5 s at real time and 30 fps: 90 ticks, a frame every 2.
    let want = pinger::viewer::pacing::export_frame_count(60, 150, 30, Speed::X1);
    assert_eq!(want, 46);
    assert!(
        stdout.contains(&format!("export frames={want} ticks=60..150")),
        "{stdout}"
    );
    assert!(stdout.contains("audio_frames=72000"), "{stdout}");
    assert!(!stdout.contains("diverged"), "{stdout}");
    let mut reader = hound::WavReader::open(&wav).expect("the wav");
    let spec = reader.spec();
    assert_eq!((spec.channels, spec.sample_rate), (2, 48_000));
    let samples: Vec<i16> = reader
        .samples::<i16>()
        .map(|s| s.expect("sample"))
        .collect();
    assert_eq!(samples.len(), 2 * 72_000);
    let peak = samples.iter().map(|s| s.unsigned_abs()).max().unwrap_or(0);
    assert!(peak > 30, "silent: peak {peak}");
}
