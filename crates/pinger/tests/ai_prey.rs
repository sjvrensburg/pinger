//! P6-12: prey. Chatterer swarms in `test_sector`, headless, driven by
//! `PilotCommand`s only (the test reads the world as the oracle):
//!
//! * a Listener hunts a swarm with the sub dark and far away (no sub
//!   involvement) and the hunt ends in a catch (it feeds) or a lost track;
//! * a Listener hunting a swarm switches to the sub when the sub becomes the
//!   stronger quarry, and back to the swarm when it clicks again;
//! * swarms flee a Listener they hear, and go quiet;
//! * the pilot hears swarms and kills as world cues with a bearing, and
//!   fair observations carry no prey positions while the oracle lists them;
//! * prey are hashed and replay (the binary).

#[path = "support/ai_scenario.rs"]
mod ai_scenario;

use std::process::Command;

use ai_scenario::*;
use pinger::agent::observe::observation;
use pinger::agent::oracle::oracle;
use pinger::ai::{
    ChattererTuning, CreatureEventKind, CreatureTuning, Prey, SpawnPoint, Species, SwarmSpawn,
};
use pinger::perception::HearingState;
use pinger_agent_protocol::{Channel, ObsConfig};
use pinger_core::TrenchPos;
use pinger_fauna::{Brain, BrainState, PreyState, Quarry};

const HZ: u64 = 60;

/// Chamber D's centre (the wreck hall), 3165 m.
const D: TrenchPos = TrenchPos::new(390.0, 130.0, 3165.0);

fn dist(a: TrenchPos, b: TrenchPos) -> f32 {
    ((a.x - b.x).powi(2) + (a.y - b.y).powi(2) + (a.z - b.z).powi(2)).sqrt()
}

/// A Listener resting at D's centre, and `swarms` (home, route) of
/// Chatterers; nothing else.
fn listener_and_swarms(swarms: &[(TrenchPos, &[&str])]) -> CreatureTuning {
    CreatureTuning {
        spawn: true,
        spawns: vec![SpawnPoint {
            species: Species::Listener,
            at: D,
            patrol: Vec::new(),
        }],
        chatterer: ChattererTuning {
            swarms: swarms.len() as u32,
            spawns: swarms
                .iter()
                .map(|(at, route)| SwarmSpawn {
                    at: *at,
                    route: route.iter().map(|s| (*s).to_owned()).collect(),
                })
                .collect(),
            ..ChattererTuning::default()
        },
        ..CreatureTuning::default()
    }
}

/// A swarm grazing D's east side, 32 m from the Listener.
const EAST_D: TrenchPos = TrenchPos::new(415.0, 150.0, 3162.0);

fn prey(s: &Scenario) -> Vec<Prey> {
    let w = s.app.world();
    let mut q = w.try_query::<&Prey>().expect("prey query");
    let mut v: Vec<Prey> = q.iter(w).cloned().collect();
    v.sort_by_key(|p| p.id);
    v
}

/// Every tick for `seconds`: (Listener state label, its quarry while
/// engaged), collapsed to the changes.
fn listener_story(s: &mut Scenario, seconds: u64) -> Vec<(String, Option<Quarry>)> {
    let mut out: Vec<(String, Option<Quarry>)> = Vec::new();
    for _ in 0..seconds * HZ {
        s.step(1);
        let c = s.creature(1);
        let q = c.brain.state().engaged().then(|| c.brain.quarry());
        let now = (c.state_label().to_owned(), q);
        if out.last() != Some(&now) {
            out.push(now);
        }
    }
    out
}

#[test]
fn a_listener_hunts_a_swarm_and_catches_it() {
    // The sub dark in chamber A, far above: it plays no part.
    let mut s = Scenario::new_with(3, &listener_and_swarms(&[(EAST_D, &[])]), dark());
    let start = prey(&s)[0].clone();
    assert_eq!(start.members, 24);
    assert!(start.brain.vocal(&Default::default()), "grazing, clicking");
    let mut story = Vec::new();
    s.run_until(
        |s| {
            let c = s.creature(1);
            let now = (
                c.state_label().to_owned(),
                c.brain.state().engaged().then(|| c.brain.quarry()),
            );
            if story.last() != Some(&now) {
                story.push(now);
            }
            c.brain.state() == BrainState::Feed
        },
        30 * HZ,
    )
    .expect("a catch within 30 s");
    let hunt = story
        .iter()
        .position(|(st, q)| st == "hunt" && *q == Some(Quarry::Prey))
        .expect("hunts the swarm");
    assert!(
        story[hunt..].iter().any(|(st, _)| st == "feed"),
        "the hunt ends in a catch: {story:?}"
    );
    assert!(
        story.iter().all(|(_, q)| *q != Some(Quarry::Sub)),
        "never after the sub: {story:?}"
    );
    let ev = s.events();
    let caught: Vec<_> = ev
        .iter()
        .filter(|e| e.kind == CreatureEventKind::Caught)
        .collect();
    assert_eq!(caught.len(), 1, "{ev:?}");
    assert!(ev.iter().all(|e| e.kind != CreatureEventKind::Struck));
    // A third of the swarm is gone; the rest scattered.
    let p = prey(&s)[0].clone();
    assert_eq!((p.members, p.caught), (16, 1));
    assert!(
        matches!(p.brain.state(), PreyState::Flee { .. } | PreyState::Hide),
        "{:?}",
        p.brain.state()
    );
    // It feeds (still, deaf) for feed_s (30 s), then goes home: it has
    // braked to a stop 5 s after the catch.
    s.step(5 * HZ);
    let fed_at = s.creature(1).body.pos;
    s.step(20 * HZ);
    let c = s.creature(1);
    assert_eq!(c.brain.state(), BrainState::Feed);
    assert!(dist(c.body.pos, fed_at) < 1.0, "it holds still");
    assert_eq!(c.intent.speed_mps, 0.0);
    let more = s
        .run_until(|s| s.creature(1).brain.state() != BrainState::Feed, 6 * HZ)
        .expect("done feeding");
    let fed_s = (25 * HZ + more) as f32 / HZ as f32;
    assert!((fed_s - 30.0).abs() < 0.1, "fed {fed_s} s");
}

#[test]
fn a_hunt_on_a_swarm_that_runs_silent_is_lost() {
    // Up the C-D tunnel, 62 m from the Listener: it hears the Listener
    // coming in time, panics, then runs silent; the sub is dark in A.
    let swarm = TrenchPos::new(367.0, 192.0, 3157.5);
    let mut s = Scenario::new_with(3, &listener_and_swarms(&[(swarm, &[])]), dark());
    let mut fled = false;
    let mut silent_in_flight = false;
    // Sounds are emitted before the brain thinks, so the tick on which the
    // panic ends may still carry that tick's click: check from the tick after.
    let mut was_silent = false;
    let mut story: Vec<(String, Option<Quarry>)> = Vec::new();
    let brain_t = pinger_fauna::PreyBrainTuning::default();
    for _ in 0..70 * HZ {
        s.step(1);
        let p = prey(&s)[0].clone();
        if let PreyState::Flee { .. } = p.brain.state() {
            fled = true;
            if !p.brain.vocal(&brain_t) {
                silent_in_flight = true;
                if was_silent {
                    assert!(
                        p.own_sounds
                            .iter()
                            .all(|e| e.kind != pinger_core::EmissionKind::ChattererClick),
                        "no clicks once the panic is over"
                    );
                }
                was_silent = true;
            } else {
                was_silent = false;
            }
        } else {
            was_silent = false;
        }
        let c = s.creature(1);
        let now = (
            c.state_label().to_owned(),
            c.brain.state().engaged().then(|| c.brain.quarry()),
        );
        if story.last() != Some(&now) {
            story.push(now);
        }
    }
    assert!(fled && silent_in_flight);
    let hunt = story
        .iter()
        .position(|(st, q)| st == "hunt" && *q == Some(Quarry::Prey))
        .expect("hunts the swarm");
    assert!(
        story[hunt..].iter().any(|(st, _)| st == "lose_interest"),
        "the hunt ends in a lost track: {story:?}"
    );
    assert!(story.iter().all(|(st, _)| st != "feed"), "{story:?}");
    assert_eq!(prey(&s)[0].members, 24, "uncaught");
}

#[test]
fn a_hunt_on_a_swarm_turns_to_the_sub_when_the_sub_is_the_stronger_quarry_and_back() {
    // The swarm up the C-D tunnel; the sub idling in D, 30 m from the
    // Listener the other way. It prefers the clicking swarm (prey_bias) to
    // the humming sub; when the swarm runs silent the sub outscores it, and
    // the swarm's panic clicks win it back.
    let swarm = TrenchPos::new(367.0, 192.0, 3157.5);
    let mut s = Scenario::new_with(3, &listener_and_swarms(&[(swarm, &[])]), idle());
    s.place_sub(TrenchPos::new(405.0, 105.0, 3170.0));
    let story = listener_story(&mut s, 45);
    let hunts: Vec<Quarry> = story
        .iter()
        .filter(|(st, _)| st == "hunt")
        .filter_map(|(_, q)| *q)
        .collect();
    let mut seq = hunts.clone();
    seq.dedup();
    assert!(
        seq.windows(3)
            .any(|w| w == [Quarry::Prey, Quarry::Sub, Quarry::Prey]),
        "prey, then the sub, then prey again: {story:?}"
    );
    // The switches happen inside the hunt: no LoseInterest between them.
    let sub_hunt = story
        .iter()
        .position(|e| *e == ("hunt".to_owned(), Some(Quarry::Sub)))
        .expect("hunts the sub");
    assert_eq!(
        story[sub_hunt - 1],
        ("hunt".to_owned(), Some(Quarry::Prey)),
        "{story:?}"
    );
}

#[test]
fn the_pilot_hears_swarms_and_kills_and_fair_observations_carry_no_prey() {
    // The sub dark in chamber D, 40 m from the swarm; the Listener hunts it.
    let mut s = Scenario::new_with(3, &listener_and_swarms(&[(EAST_D, &[])]), dark());
    s.place_sub(TrenchPos::new(370.0, 165.0, 3160.0));
    let mut cues: Vec<pinger::perception::HeardCue> = Vec::new();
    for _ in 0..25 * HZ {
        s.step(1);
        let h = s.app.world().resource::<HearingState>();
        for c in h.active().chain(h.recent()) {
            if !cues.iter().any(|k| k.id == c.id) {
                cues.push(*c);
            }
        }
    }
    let ids: Vec<&str> = cues.iter().map(|c| c.signature_id).collect();
    let click = cues
        .iter()
        .find(|c| c.signature_id == "chatterer.click")
        .unwrap_or_else(|| panic!("the swarm's clicks are heard: {ids:?}"));
    assert!(!click.is_self);
    assert!(click.bearing_deg.is_some(), "a contact, with a bearing");
    let kill = cues
        .iter()
        .find(|c| c.signature_id == "listener.kill")
        .expect("the catch is heard");
    assert!(kill.bearing_deg.is_some());

    // Fair: nothing of the swarm but those cues. The oracle lists it apart.
    let fair = observation(s.app.world(), Channel::Fair, &ObsConfig::default());
    let json = serde_json::to_value(&fair).expect("json");
    let text = json.to_string();
    assert!(!text.contains("\"prey\""), "{text}");
    assert!(!text.contains("members"), "{text}");
    assert!(
        !text.contains("chatterer\""),
        "only as a cue signature: {text}"
    );
    let p = prey(&s)[0].clone();
    let o = oracle(s.app.world(), &ObsConfig::default());
    assert_eq!(o.prey.len(), 1);
    assert_eq!(o.prey[0].kind, "chatterer");
    assert_eq!((o.prey[0].x_m, o.prey[0].y_m), (p.body.pos.x, p.body.pos.y));
    assert_eq!(o.prey[0].members, 16);
    assert!(o.creatures.iter().all(|c| c.kind != "chatterer"));
    assert_eq!(o.creatures[0].state, "feed");
}

#[test]
fn prey_are_hashed_and_replay() {
    let run = |t: &CreatureTuning| {
        let mut s = Scenario::new_with(4, t, dark());
        s.place_sub(TrenchPos::new(395.0, 175.0, 3160.0));
        s.step(15 * HZ);
        s
    };
    let a = run(&listener_and_swarms(&[(EAST_D, &[])]));
    let b = run(&listener_and_swarms(&[(EAST_D, &[])]));
    assert_eq!(prey(&a), prey(&b));
    assert_eq!(a.checksums(), b.checksums());
    // The swarm is in the checksum.
    let none = run(&listener_and_swarms(&[]));
    assert_ne!(a.checksums(), none.checksums());
    let mut moved = listener_and_swarms(&[(EAST_D, &[])]);
    moved.chatterer.spawns[0].at.x += 0.01;
    assert_ne!(a.checksums().last(), run(&moved).checksums().last());
}

/// The game binary, headless, without a display.
fn pinger(args: &[&str]) -> (i32, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_pinger"))
        .args(args)
        .env_remove("DISPLAY")
        .env_remove("WAYLAND_DISPLAY")
        .output()
        .expect("spawn pinger");
    (
        out.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&out.stdout).into_owned(),
    )
}

#[test]
fn a_dive_with_the_shipped_swarms_records_and_replays_through_the_binary() {
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("ai_prey");
    std::fs::create_dir_all(&dir).expect("tmp dir");
    // The shipped tunables, and a copy without prey.
    let noprey = dir.join("tuning-noprey");
    std::fs::create_dir_all(&noprey).expect("dir");
    let shipped = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/tuning");
    for e in std::fs::read_dir(&shipped).expect("assets/tuning") {
        let path = e.expect("entry").path();
        let text = std::fs::read_to_string(&path).expect("read");
        let text = if path.file_name().is_some_and(|n| n == "creatures.ron") {
            assert!(text.contains("swarms: 3,"));
            text.replace("swarms: 3,", "swarms: 0,")
        } else {
            text
        };
        std::fs::write(noprey.join(path.file_name().expect("name")), text).expect("write");
    }
    for sector in ["test", "generated"] {
        let rec = dir.join(format!("{sector}.pingrec"));
        let rec = rec.to_str().expect("utf8");
        let args = [
            "--headless",
            "cpu",
            "--wave-threads",
            "1",
            "--dive",
            "--sector",
            sector,
            "--seed",
            "2",
            "--ticks",
            "1200",
        ];
        let (code, with) = pinger(&[&args[..], &["--record", rec]].concat());
        assert_eq!(code, 0, "{with}");
        let (code, again) = pinger(&args);
        assert_eq!((code, &again), (0, &with), "deterministic");
        let (code, out) = pinger(&["--headless", "cpu", "--replay", rec]);
        assert_eq!(code, 0, "{out}");
        assert!(out.contains("replay ok"), "{out}");
        let (code, without) =
            pinger(&[&args[..], &["--tunables", noprey.to_str().expect("utf8")]].concat());
        assert_eq!(code, 0, "{without}");
        assert_ne!(with, without, "{sector}: the swarms are in the checksum");
    }
}
