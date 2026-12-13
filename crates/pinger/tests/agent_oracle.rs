//! P3-11: the oracle observation channel, on `test_sector` with creatures
//! (a Latcher near the spawn that attaches to the idling sub, a Listener in
//! the A-B tunnel that hears its scrape, and a scripted Listener body with
//! no brain), headless (`headless-cpu`).
//!
//! * A fair observation's JSON, exactly as the transport writes it, never
//!   carries an oracle key, over a whole dive and at the process level
//!   (`pinger --agent stdio`).
//! * An oracle observation carries the true sub, every creature (by id)
//!   and the nav graph, equal to the world's state, and is deterministic;
//!   observing it never changes the run.
//! * Only sessions created with `channel: oracle` get it.

#[path = "support/ai_scenario.rs"]
mod ai_scenario;

use std::collections::BTreeSet;
use std::io::{BufRead, BufReader, Write};
use std::process::{Command, Stdio};

use ai_scenario::*;
use pinger::agent::observe::message;
use pinger::agent::{AgentSession, SessionConfig, SessionMode};
use pinger::ai::{
    CreatureNav, CreatureTuning, ListenerBody, ListenerBodyTuning, SpawnPoint, Species,
};
use pinger::tuning::{Tunable, Tuned};
use pinger_agent_protocol::codec::encode_line;
use pinger_agent_protocol::{
    Channel, ObsConfig, ObservationMsg, OracleCreature, OracleObservation, Response, UiCommand,
};
use pinger_core::TrenchPos;
use serde_json::Value;

/// Ticks per second.
const HZ: u64 = 60;

/// The Listener rests in the A-B tunnel (its middle node), ~110 m from the
/// spawn: it hears the Latcher's scrape, not the idling sub.
const LISTENER_HOME: TrenchPos = TrenchPos {
    x: 205.0,
    y: 312.5,
    z: 3058.5,
};

/// The id of the scripted Listener body (no creature has it).
const BARE_BODY_ID: u32 = 9;

/// Keys only the oracle may carry: positions and motion of anything, the
/// map, creature minds, hidden model state.
const ORACLE_ONLY: [&str; 44] = [
    "oracle",
    "creatures",
    "nav",
    "nodes",
    "edges",
    "footprint",
    "semi_major_m",
    "semi_minor_m",
    "interest",
    "last_heard",
    "track",
    "sigma_m",
    "target",
    "attached",
    "home",
    "state",
    "state_s",
    "since_heard_s",
    "layer",
    "thermocline_crossings",
    "x_m",
    "y_m",
    "z_m",
    "vx_mps",
    "vy_mps",
    "vz_mps",
    "heading_rad",
    "yaw_rate_rps",
    "ballast",
    "neutral_trim",
    "pump_flow",
    "in_contact",
    "resources",
    "battery_wh",
    "switches",
    "powered",
    "sector",
    "density_at_sub",
    "charge",
    "cycle_factor",
    "recorders",
    "recovered",
    "being_recovered",
    "buoy",
];

/// Names the fair observation also uses, for its own (gauge-precision or
/// unrelated) values: `id` (heard cues), `kind` (refused pings), `trim`,
/// `cavitating`, the resource gauges, the switch lamps, `sonar` (refused
/// pings), and the fathometer's thermoclines, column and sounding times.
const SHARED: [&str; 18] = [
    "id",
    "kind",
    "trim",
    "cavitating",
    "battery_pct",
    "o2_pct",
    "co2_pct",
    "temp_c",
    "hull_pct",
    "power_w",
    "scrubber",
    "heater",
    "thrusters",
    "sonar",
    "thermoclines_m",
    "ceiling_m",
    "floor_m",
    "t_s",
];

/// A Latcher 19 m from the spawn, a Listener in the A-B tunnel.
fn creatures() -> CreatureTuning {
    let mut t = latcher_near_spawn(0.0, 12.0, 15.0);
    t.listener.radius_m = 1.0;
    t.spawns.push(SpawnPoint {
        species: Species::Listener,
        at: LISTENER_HOME,
        patrol: Vec::new(),
    });
    t
}

/// The dive, with a scripted Listener body 60 m east of and 30 m above the
/// spawn, the sub idling.
fn scenario(seed: u64) -> Scenario {
    let mut s = Scenario::new(seed, &creatures());
    let tuning = s.app.world().resource::<Tuned<ListenerBodyTuning>>().0;
    let at = spawn();
    s.app.world_mut().spawn(ListenerBody::new(
        BARE_BODY_ID,
        TrenchPos::new(at.x + 60.0, at.y, at.z - 30.0),
        0.5,
        &tuning,
    ));
    s.pilot(idle());
    s
}

/// `msg` as the transport writes it (one `observation` line), parsed back.
fn wire(msg: ObservationMsg) -> Value {
    let line = encode_line(&Response::Observation(Box::new(msg))).expect("encode");
    serde_json::from_str(&line).expect("JSON")
}

fn keys(v: &Value, out: &mut BTreeSet<String>) {
    match v {
        Value::Object(map) => {
            for (k, v) in map {
                out.insert(k.clone());
                keys(v, out);
            }
        }
        Value::Array(items) => items.iter().for_each(|v| keys(v, out)),
        _ => {}
    }
}

fn key_set(v: &Value) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    keys(v, &mut out);
    out
}

/// Fair and oracle messages of the scenario's world now.
fn both(s: &Scenario) -> (ObservationMsg, ObservationMsg) {
    let cfg = ObsConfig::default();
    let w = s.app.world();
    (
        message(w, Channel::Fair, &cfg),
        message(w, Channel::Oracle, &cfg),
    )
}

fn oracle_of(s: &Scenario) -> OracleObservation {
    both(s).1.oracle.expect("oracle data on the oracle channel")
}

/// Run until the Latcher holds on (it scrapes), then 6 s more (the
/// Listener hears it).
fn latch(s: &mut Scenario) {
    s.run_until(|s| s.creature(1).attached.is_some(), 60 * HZ)
        .expect("the Latcher attaches within a minute");
    s.step(6 * HZ);
}

#[test]
fn fair_observation_json_never_carries_oracle_keys() {
    let mut s = scenario(11);
    let mut fair_keys = BTreeSet::new();
    let mut oracle_keys = BTreeSet::new();
    let mut look = |s: &Scenario| {
        let (fair, oracle) = both(s);
        assert!(fair.oracle.is_none());
        let (fair, mut oracle) = (wire(fair), wire(oracle));
        assert!(fair.get("oracle").is_none(), "fair JSON has oracle data");
        assert_eq!(fair["channel"], "fair");
        // The same perception underneath: only the channel and `oracle` differ.
        let part = oracle
            .as_object_mut()
            .and_then(|m| m.remove("oracle"))
            .expect("an oracle part");
        oracle["channel"] = "fair".into();
        assert_eq!(oracle, fair);
        fair_keys.extend(key_set(&fair));
        oracle_keys.extend(key_set(&part));
    };
    // The whole approach and attachment, observed every half second.
    let mut attached = None;
    for i in 0..90 * 2 {
        look(&s);
        if attached.is_none() && s.creature(1).attached.is_some() {
            attached = Some(i);
        }
        if attached.is_some_and(|a| i > a + 12) {
            break;
        }
        s.step(HZ / 2);
    }
    assert!(attached.is_some(), "the Latcher attached");

    // Fair is full of what the cockpit shows (and heard the scrape) ...
    for shown in [
        "hud",
        "fathometer",
        "scope",
        "passive",
        "heard",
        "signature_id",
    ] {
        assert!(fair_keys.contains(shown), "fair lacks {shown:?}");
    }
    // ... and the oracle of the truth.
    for key in [
        "vessel",
        "creatures",
        "nav",
        "nodes",
        "edges",
        "footprint",
        "last_heard",
        "track",
        "interest",
        "attached",
        "resources",
        "powered",
    ] {
        assert!(oracle_keys.contains(key), "oracle lacks {key:?}");
    }
    let leaked: Vec<&str> = ORACLE_ONLY
        .into_iter()
        .filter(|k| fair_keys.contains(*k))
        .collect();
    assert!(leaked.is_empty(), "fair observation JSON has {leaked:?}");
    let overlap: BTreeSet<&String> = oracle_keys.intersection(&fair_keys).collect();
    let unexpected: Vec<&&String> = overlap
        .iter()
        .filter(|k| !SHARED.contains(&k.as_str()))
        .collect();
    assert!(
        unexpected.is_empty(),
        "oracle keys also in the fair JSON: {unexpected:?}"
    );
}

#[test]
fn oracle_matches_the_true_state() {
    let mut s = scenario(12);
    latch(&mut s);
    let o = oracle_of(&s);

    // The sub, exactly.
    let sub = s.sub();
    let v = o.vessel.expect("vessel");
    assert_eq!(
        (v.x_m, v.y_m, v.z_m),
        (sub.state.pos.x, sub.state.pos.y, sub.state.pos.z)
    );
    assert_eq!(
        (v.vx_mps, v.vy_mps, v.vz_mps),
        (sub.state.vel.x, sub.state.vel.y, sub.state.vel.z)
    );
    assert_eq!(v.heading_rad, sub.state.heading);
    assert_eq!(v.ballast, sub.state.ballast);
    assert_eq!(v.resources.hull_pct, sub.resources.hull_pct);
    assert_eq!(v.resources.battery_wh, sub.resources.battery_wh);
    assert!(
        v.switches.scrubber && v.powered.scrubber,
        "idling: on and running"
    );

    // Every creature by id: the Latcher, the Listener, the bare body.
    let ids: Vec<u32> = o.creatures.iter().map(|c| c.id).collect();
    assert_eq!(ids, [1, 2, BARE_BODY_ID]);
    for (got, c) in o.creatures.iter().zip(s.creatures()) {
        let m = c.brain.memory();
        assert_eq!(got.kind, c.species.label());
        assert_eq!(
            (got.x_m, got.y_m, got.z_m),
            (c.body.pos.x, c.body.pos.y, c.body.pos.z)
        );
        assert_eq!(
            (got.vx_mps, got.vy_mps, got.vz_mps),
            (c.body.vel.x, c.body.vel.y, c.body.vel.z)
        );
        assert_eq!(got.heading_rad, c.body.heading);
        assert_eq!(got.state, c.state_label());
        assert_eq!(got.interest, m.interest);
        assert_eq!(got.attached, c.attached.is_some());
        let heard = m.last_heard.as_ref().map(|h| {
            (
                h.origin_estimate.x,
                h.origin_estimate.y,
                h.origin_estimate.z,
                h.sigma_m,
                h.t_arrival_s,
            )
        });
        let got_heard = got
            .last_heard
            .map(|e| (e.x_m, e.y_m, e.z_m, e.sigma_m, e.t_s));
        assert_eq!(got_heard, heard);
        assert_eq!(got.track.map(|t| t.sigma_m), m.track.map(|t| t.sigma_m));
        assert_eq!(
            (got.home.x_m, got.home.y_m, got.home.z_m),
            (m.territory.home.x, m.territory.home.y, m.territory.home.z)
        );
        // Only the Listener has a body (P3-06: on its own entity).
        let f = got.footprint.map(|f| (f.x_m, f.y_m, f.heading_rad));
        let want = (c.species == Species::Listener).then_some((
            c.body.pos.x,
            c.body.pos.y,
            c.body.heading,
        ));
        assert_eq!(f, want, "{}'s footprint", got.kind);
    }
    let latcher = &o.creatures[0];
    assert_eq!(
        (latcher.kind.as_str(), latcher.state.as_str()),
        ("latcher", "attached")
    );
    assert!(latcher.attached && latcher.last_heard.is_some() && latcher.interest > 0.0);
    let listener = &o.creatures[1];
    assert_eq!(listener.kind, "listener");
    assert!(
        listener.last_heard.is_some() && listener.interest > 0.0,
        "the Listener heard the scrape: {listener:?}"
    );
    let body: &OracleCreature = &o.creatures[2];
    let tuning = s.app.world().resource::<Tuned<ListenerBodyTuning>>().0;
    assert_eq!(
        (body.kind.as_str(), body.state.as_str()),
        ("listener", "body")
    );
    let f = body.footprint.expect("a body's footprint");
    assert_eq!((f.x_m, f.y_m), (body.x_m, body.y_m));
    assert_eq!(f.heading_rad, 0.5);
    assert_eq!(f.semi_major_m, 0.5 * tuning.length_m);
    assert_eq!(f.semi_minor_m, 0.5 * tuning.width_m);
    assert_eq!(f.bottom_m - f.top_m, tuning.height_m);

    // The nav graph, in graph order.
    let nav = o.nav.expect("nav graph");
    let bytes = serde_json::to_string(&nav).expect("JSON").len();
    println!("nav graph: {bytes} bytes of JSON");
    assert!(
        bytes < 8_000,
        "small enough to send every observation (Q56)"
    );
    let truth = &s.app.world().resource::<CreatureNav>().0;
    assert_eq!(nav.nodes.len(), truth.nodes().len());
    assert_eq!(nav.edges.len(), truth.edges().len());
    for (i, (n, t)) in nav.nodes.iter().zip(truth.nodes()).enumerate() {
        assert_eq!(n.id as usize, i);
        assert_eq!(n.name, t.name);
        assert_eq!((n.x_m, n.y_m, n.z_m), (t.pos.x, t.pos.y, t.pos.z));
        assert_eq!(
            (n.top_m, n.bottom_m, n.layer),
            (t.band.top_m, t.band.bottom_m, t.layer)
        );
    }
    for (e, t) in nav.edges.iter().zip(truth.edges()) {
        assert_eq!((e.a, e.b), (t.a.0, t.b.0));
        assert_eq!(e.length_m, t.length_m);
        assert_eq!(e.thermocline_crossings, t.thermocline_crossings);
    }
    // Three passages of three edges each, plus their chamber ends.
    let count = |k: &str| nav.edges.iter().filter(|e| e.kind == k).count();
    assert_eq!(count("chimney"), 2, "the chimney's two halves");
    assert_eq!(count("chamber") + count("tunnel") + count("chimney"), 12);
    assert!(nav.edges.iter().any(|e| e.thermocline_crossings > 0));
    assert_eq!(
        nav.nodes.iter().filter(|n| n.kind == "chamber").count(),
        4,
        "one node per chamber centre"
    );
}

#[test]
fn oracle_observations_are_deterministic_and_change_nothing() {
    let run = |observe: bool| {
        let mut s = scenario(13);
        let mut seen = Vec::new();
        for _ in 0..60 {
            if observe {
                let a = wire(both(&s).1);
                assert_eq!(a, wire(both(&s).1), "observing twice gives the same");
                seen.push(a);
            }
            s.step(HZ / 2);
        }
        (s.checksums(), seen)
    };
    let (quiet, none) = run(false);
    let (a_sums, a) = run(true);
    let (b_sums, b) = run(true);
    assert!(none.is_empty() && !quiet.is_empty());
    assert_eq!(quiet, a_sums, "observing the oracle changed the run");
    assert_eq!(a_sums, b_sums);
    assert_eq!(a, b, "the same seed gives the same oracle observations");
    // The creatures moved, so the sequence says something.
    let first = &a[0]["oracle"]["creatures"][0];
    assert!(a.iter().any(|o| &o["oracle"]["creatures"][0] != first));
}

#[test]
fn only_oracle_sessions_get_the_oracle() {
    let session = |channel: Channel, oracle_nav: bool| {
        let mut cfg = SessionConfig::new(SessionMode::HeadlessCpu, 4).with_channel(channel);
        cfg.wave_threads = Some(1);
        cfg.obs.oracle_nav = oracle_nav;
        let mut s = AgentSession::new(cfg).expect("session");
        s.act(UiCommand::Select { id: "dive".into() });
        s.step(3);
        assert_eq!(s.observe().screen, "dive");
        s
    };
    let fair = session(Channel::Fair, true);
    assert!(fair.oracle().is_none());
    assert!(fair.observe_msg().oracle.is_none());
    assert_eq!(fair.recording().header.channel, "fair");

    let oracle = session(Channel::Oracle, true);
    let msg = oracle.observe_msg();
    assert_eq!(msg.channel, Channel::Oracle);
    let o = msg.oracle.expect("oracle");
    assert_eq!(Some(&o), oracle.oracle().as_ref());
    // The default world: a Latcher resting at home on C's silt bed and a
    // Listener patrolling the deep side (P3-06, Q53), its body linked.
    assert_eq!(o.creatures.len(), 2);
    assert_eq!(
        (o.creatures[0].kind.as_str(), o.creatures[0].state.as_str()),
        ("latcher", "idle")
    );
    assert_eq!(
        (o.creatures[1].kind.as_str(), o.creatures[1].state.as_str()),
        ("listener", "patrol")
    );
    assert!(o.creatures[1].footprint.is_some());
    assert!(o.nav.is_some());
    // The test sector has one graph: the sub's is the creatures' (P4-11).
    assert_eq!(o.sub_nav, o.nav);
    assert_eq!(oracle.recording().header.channel, "oracle");
    // The fair part is the same whichever the channel.
    assert_eq!(oracle.observe().hud, fair.observe().hud);

    let no_nav = session(Channel::Oracle, false);
    let o = no_nav.oracle().expect("oracle");
    assert!(o.nav.is_none() && o.sub_nav.is_none());
    assert!(o.vessel.is_some() && !o.creatures.is_empty());
}

/// The binary as an agent server (`--agent stdio`, no recording).
fn server() -> std::process::Child {
    Command::new(env!("CARGO_BIN_EXE_pinger"))
        .args(["--agent", "stdio", "--headless", "cpu", "--no-record"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn pinger --agent stdio")
}

#[test]
fn a_fair_agent_over_stdio_never_sees_oracle_keys() {
    let creatures = ron::to_string(&creatures()).expect("RON");
    let mut child = server();
    let mut stdin = child.stdin.take().expect("stdin");
    let mut stdout = BufReader::new(child.stdout.take().expect("stdout"));
    let mut send = |req: Value| -> Value {
        writeln!(stdin, "{req}").expect("write");
        stdin.flush().expect("flush");
        let mut line = String::new();
        stdout.read_line(&mut line).expect("read");
        serde_json::from_str(&line).unwrap_or_else(|e| panic!("{e}: {line}"))
    };
    send(serde_json::json!({"type":"hello","protocol_version":1,"client":"p3-11"}));
    let mut dive = |channel: &str| -> (BTreeSet<String>, usize) {
        let reset = send(serde_json::json!({
            "type": "reset", "seed": 11, "channel": channel,
            "tunables": { (CreatureTuning::NAME): creatures },
        }));
        assert_eq!(reset["type"], "observation", "{reset}");
        send(serde_json::json!({"type":"act","ui":[{"type":"select","id":"dive"}]}));
        let mut seen = key_set(&reset);
        let mut lines = 1;
        for _ in 0..20 {
            let obs = send(serde_json::json!({"type":"step","ticks":60}));
            assert_eq!(obs["channel"], channel);
            seen.extend(key_set(&obs));
            lines += 1;
        }
        (seen, lines)
    };
    let (fair, n) = dive("fair");
    let leaked: Vec<&str> = ORACLE_ONLY
        .into_iter()
        .filter(|k| fair.contains(*k))
        .collect();
    assert!(leaked.is_empty(), "{n} fair lines carried {leaked:?}");
    assert!(fair.contains("hud"), "the dive was observed");
    let (oracle, _) = dive("oracle");
    for key in ["oracle", "creatures", "nav", "x_m"] {
        assert!(oracle.contains(key), "oracle lines lack {key:?}");
    }
    send(serde_json::json!({"type":"close"}));
    drop(stdin);
    let status = child.wait().expect("exit");
    assert!(status.success(), "{status}");
}
