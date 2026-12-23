//! P0-11: golden samples in docs/agent/examples parse and round-trip, every
//! type round-trips through JSON, and the committed JSON Schema is current.

use pinger_agent_protocol::codec::{decode_line, encode_line};
use pinger_agent_protocol::{
    ArmOutcome, Backend, Channel, CueElevation, DiveEndCause, DiveOutcome, GameEvent,
    GameEventKind, HeardCue, HullSide, MacroAction, MacroStop, ObsConfig, Observation, PilotAction,
    PilotCommand, PingKind, Request, Response, SalientEvent, SandboxAction, ScopeFrame,
    ScopeOrientation, ScreenshotFrame, SettingRange, SettingValue, Severity, SoundBand, SwitchLamp,
    TrimSetting, UiCommand, WaitEvent, WarningKind,
};
use proptest::prelude::*;
use serde::Serialize;
use serde::de::DeserializeOwned;

const ROOT: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../..");

fn round_trip<T: Serialize + DeserializeOwned + PartialEq + std::fmt::Debug>(v: &T) {
    let line = encode_line(v).expect("encode");
    assert!(line.ends_with('\n') && line.matches('\n').count() == 1);
    let back: T = decode_line(&line).expect("decode");
    assert_eq!(&back, v);
}

fn golden<T: Serialize + DeserializeOwned + PartialEq + std::fmt::Debug>(file: &str) -> Vec<T> {
    let text = std::fs::read_to_string(format!("{ROOT}/docs/agent/examples/{file}")).expect("read");
    text.lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| {
            let v: T = decode_line(l).unwrap_or_else(|e| panic!("{file}: {e}\n{l}"));
            round_trip(&v);
            v
        })
        .collect()
}

#[test]
fn golden_requests_parse() {
    let reqs: Vec<Request> = golden("requests.jsonl");
    assert!(reqs.len() >= 15);
    assert!(matches!(
        reqs[2],
        Request::Reset {
            backend: Some(Backend::Gpu),
            channel: Channel::Oracle,
            ..
        }
    ));
    // Defaults for omitted fields.
    assert_eq!(
        reqs[1],
        Request::Reset {
            seed: Some(42),
            tunables: Default::default(),
            backend: None,
            channel: Channel::Fair,
            obs: ObsConfig::default(),
            salient: SalientEvent::ALL.to_vec(),
        }
    );
    // P2-14: observation options and the salient set; partial objects default.
    let Request::Reset { obs, salient, .. } = &reqs[19] else {
        panic!("expected a reset: {:?}", reqs[19])
    };
    assert!(obs.scope && obs.scope_png && !obs.fathometer_trace && !obs.screenshot);
    assert_eq!((obs.recent_events_s, obs.max_events), (30.0, 64));
    assert_eq!(salient, &[SalientEvent::Impact, SalientEvent::Warning]);
    assert!(matches!(
        reqs[20],
        Request::Macro {
            action: MacroAction::WaitUntil {
                until: WaitEvent::ArrivedAtHeading { .. },
                ..
            }
        }
    ));
}

#[test]
fn golden_responses_parse() {
    let resps: Vec<Response> = golden("responses.jsonl");
    assert!(resps.len() >= 8);
    let Response::Observation(obs) = &resps[2] else {
        panic!("expected an observation")
    };
    assert_eq!(obs.events.len(), 2);
    assert!(obs.oracle.is_none());
    assert!(obs.scope.is_none());
    // P1-13: the scope frame, base64 planes.
    let Response::Observation(obs) = &resps[4] else {
        panic!("expected an observation with a scope")
    };
    let scope = obs.scope.as_ref().expect("scope");
    assert!(scope.is_consistent());
    assert_eq!(scope.orientation, ScopeOrientation::NorthUp);
    assert_eq!(scope.green_at(1, 2), Some(255));
    assert_eq!(scope.green_at(2, 1), Some(200));
    assert!(scope.amber.iter().all(|&a| a == 0));
    assert!(obs.oracle.is_none());
    assert!(obs.screenshot.is_none());
    // P1-14: a full-screen CRT image (base64 PNG) and the tick it shows.
    let Response::Observation(obs) = &resps[5] else {
        panic!("expected an observation with a screenshot")
    };
    let shot = obs.screenshot.as_ref().expect("screenshot");
    assert_eq!((shot.tick, shot.width, shot.height), (120, 2, 1));
    assert!(shot.tick <= obs.tick);
    assert!(
        shot.png.starts_with(b"\x89PNG\r\n\x1a\n"),
        "{:?}",
        &shot.png[..8]
    );
    assert!(obs.scope.is_none());
    // P2-14: HUD, fathometer, impacts, events with severities, macro result.
    let Response::Observation(obs) = &resps[10] else {
        panic!("expected a dive observation")
    };
    let hud = obs.hud.as_ref().expect("hud");
    assert_eq!(hud.heading_deg, 0);
    assert_eq!(hud.systems.scrubber, SwitchLamp::Off);
    assert_eq!(hud.warnings[0].kind, WarningKind::Co2);
    let result = obs.macro_result.as_ref().expect("macro result");
    assert_eq!(result.stop, MacroStop::Salient);
    assert!(matches!(
        result.trigger.as_ref().map(|t| &t.kind),
        Some(GameEventKind::Impact {
            side: HullSide::Bow,
            ..
        })
    ));
    assert!(matches!(
        &obs.events[0].kind,
        GameEventKind::Warning {
            severity: Severity::Warning,
            ..
        }
    ));
    assert_eq!(obs.fathometer.as_ref().map(|f| f.trace.len()), Some(1));
    assert_eq!(obs.impact.and_then(|i| i.last).map(|l| l.tick), Some(1834));
    assert!(obs.oracle.is_none());
    let Response::Observation(obs) = &resps[11] else {
        panic!("expected an oracle observation")
    };
    let oracle = obs.oracle.as_ref().expect("oracle");
    assert_eq!(oracle.vessel.map(|v| v.x_m), Some(110.0));
    assert_eq!(
        oracle.sector.as_ref().map(|s| s.thermoclines_m.len()),
        Some(1)
    );
    // P3-10: what the hydrophone hears, and the `heard` event that ended a
    // `wait_until(heard_new_cue)`.
    let Response::Observation(obs) = &resps[12] else {
        panic!("expected an observation with heard cues")
    };
    let heard = obs.heard.as_ref().expect("heard");
    assert_eq!(heard.active.len(), 2);
    let own = &heard.active[0];
    assert!(own.is_self && own.bearing_deg.is_none());
    let cue = &heard.active[1];
    assert_eq!(cue.signature_id, "impact");
    assert_eq!(cue.band, SoundBand::Low);
    assert_eq!(cue.bearing_deg, Some(95));
    assert_eq!(cue.elevation, CueElevation::Below);
    assert_eq!(heard.recent[0].duration_ticks, 3);
    let trigger = obs.macro_result.as_ref().and_then(|m| m.trigger.as_ref());
    let Some(GameEventKind::Heard { cue_id, .. }) = trigger.map(|t| &t.kind) else {
        panic!("a heard trigger: {trigger:?}")
    };
    assert_eq!(*cue_id, cue.id);
    assert!(SalientEvent::HeardCue.matches(&obs.events[0].kind));
    assert!(!SalientEvent::Impact.matches(&obs.events[0].kind));
    // Q311: the arm's result, which stops a macro.
    let Response::Observation(obs) = &resps[16] else {
        panic!("expected an observation with the arm's result")
    };
    assert_eq!(
        obs.events[0].kind,
        GameEventKind::Arm {
            outcome: ArmOutcome::Cancelled
        }
    );
    assert!(SalientEvent::Arm.matches(&obs.events[0].kind));
    // Missing fields take defaults; unknown ones are ignored.
    let sparse: HeardCue =
        serde_json::from_str(r#"{"id":1,"signature_id":"pump","future":true}"#).expect("parse");
    assert_eq!(sparse.elevation, CueElevation::Level);
    assert_eq!(sparse.bearing_deg, None);
    round_trip(&**obs);
    // P3-11: the oracle's creatures and nav graph, beside the fair fields.
    let Response::Observation(obs) = &resps[13] else {
        panic!("expected an oracle observation with creatures")
    };
    let oracle = obs.oracle.as_ref().expect("oracle");
    let vessel = oracle.vessel.expect("vessel");
    assert_eq!(vessel.trim, TrimSetting::Neutral);
    assert!(vessel.powered.scrubber && vessel.resources.hull_pct == 100.0);
    let ids: Vec<u32> = oracle.creatures.iter().map(|c| c.id).collect();
    assert_eq!(ids, [1, 2], "sorted by id");
    let latcher = &oracle.creatures[0];
    assert_eq!(
        (latcher.kind.as_str(), latcher.state.as_str()),
        ("latcher", "attached")
    );
    assert!(latcher.attached && latcher.footprint.is_none());
    assert_eq!(latcher.last_heard.map(|e| e.sigma_m), Some(2.0));
    let listener = &oracle.creatures[1];
    assert_eq!(listener.state, "investigate");
    assert!(listener.target.is_some() && listener.track.is_none());
    assert_eq!(listener.footprint.map(|f| f.semi_major_m), Some(15.0));
    let nav = oracle.nav.as_ref().expect("nav");
    assert_eq!((nav.nodes.len(), nav.edges.len()), (3, 2));
    assert_eq!(nav.edges[1].kind, "tunnel");
    assert!(obs.hud.is_none(), "the fair part is the message's own");

    // P6-01: the screen model, and the debrief with its numbers.
    let Response::Observation(obs) = &resps[14] else {
        panic!("expected a briefing observation")
    };
    let ui = obs.ui.as_ref().expect("ui");
    assert_eq!(
        (obs.screen.as_str(), ui.id.as_str()),
        ("briefing", "briefing")
    );
    assert_eq!(
        ui.item("start_dive").map(|i| i.label.as_str()),
        Some("BEGIN DESCENT")
    );
    assert!(ui.back && ui.body.len() == 6);
    assert_eq!(ui.settings[0].range, SettingRange::Toggle);
    assert!(obs.debrief.is_none() && obs.hud.is_none());
    round_trip(&**obs);
    let Response::Observation(obs) = &resps[15] else {
        panic!("expected a debrief observation")
    };
    let report = obs.debrief.expect("debrief");
    assert_eq!(report.outcome, DiveOutcome::Lost);
    assert_eq!(report.cause, Some(DiveEndCause::Co2Blackout));
    assert_eq!(obs.dive_end.map(|e| e.cause), report.cause);
    assert_eq!(obs.ui.as_ref().map(|u| u.items.len()), Some(2));
    round_trip(&**obs);

    // Old warnings without a severity still parse (default: warning).
    let old: GameEvent =
        serde_json::from_str(r#"{"tick":1,"type":"warning","id":"x","text":"X"}"#).expect("parse");
    assert!(matches!(
        old.kind,
        GameEventKind::Warning {
            severity: Severity::Warning,
            ..
        }
    ));
}

#[test]
fn scope_frames_round_trip_in_observations() {
    let size = 128u32;
    let n = (size * size) as usize;
    let frame = ScopeFrame {
        size,
        orientation: ScopeOrientation::HeadingUp,
        up_deg: 90.0,
        metres_per_px: 4.0,
        saturation: 1.0,
        gamma: 2.2,
        green: (0..n).map(|i| (i * 7 % 256) as u8).collect(),
        amber: (0..n).map(|i| (i % 3) as u8).collect(),
        contact: (0..n).map(|i| (i % 5) as u8).collect(),
        png: Some(vec![0x89, b'P', b'N', b'G', 0, 1, 2]),
    };
    let resp = Response::Observation(Box::new(
        Observation {
            tick: 7,
            time_s: 7.0 / 60.0,
            screen: "sandbox".into(),
            scope: Some(frame),
            ..Default::default()
        }
        .into(),
    ));
    round_trip(&resp);
    let line = encode_line(&resp).expect("encode");
    let with_screenshot = Response::Observation(Box::new(
        Observation {
            screenshot: Some(ScreenshotFrame {
                tick: 5,
                width: 960,
                height: 540,
                png: (0..1000u32).map(|i| (i * 13 % 256) as u8).collect(),
            }),
            ..Default::default()
        }
        .into(),
    ));
    round_trip(&with_screenshot);
    // Three 128² planes (the contact plane is only sent while a creature's
    // outline glows): 3 · 21 848 base64 characters plus a little JSON.
    assert!(line.len() < 3 * 21_848 + 400, "{} bytes", line.len());
}

#[test]
fn committed_schema_is_current() {
    let path = format!("{ROOT}/docs/agent/protocol.schema.json");
    let committed = std::fs::read_to_string(&path).unwrap_or_default();
    assert!(
        committed == pinger_agent_protocol::json_schema(),
        "{path} is stale: cargo run -p pinger_agent_protocol --bin schema > docs/agent/protocol.schema.json"
    );
}

// --- property round trips -------------------------------------------------

fn arb_f32() -> impl Strategy<Value = f32> {
    prop_oneof![Just(0.0f32), -1.0f32..1.0, -1e6f32..1e6]
}

fn arb_ping() -> impl Strategy<Value = PingKind> {
    prop_oneof![Just(PingKind::Tick), Just(PingKind::Sweep)]
}

fn arb_action() -> impl Strategy<Value = PilotAction> {
    prop_oneof![
        (arb_ping(), proptest::option::of(arb_f32()))
            .prop_map(|(kind, aim_deg)| PilotAction::Ping { kind, aim_deg }),
        Just(PilotAction::Blow),
        Just(PilotAction::Flood),
        Just(PilotAction::Retrim),
        Just(PilotAction::Manipulator),
        Just(PilotAction::Decoy),
    ]
}

fn arb_pilot() -> impl Strategy<Value = PilotCommand> {
    (
        arb_f32(),
        arb_f32(),
        prop_oneof![
            Just(TrimSetting::Positive),
            Just(TrimSetting::Neutral),
            Just(TrimSetting::Negative)
        ],
        any::<[bool; 4]>(),
        prop::collection::vec(arb_action(), 0..3),
    )
        .prop_map(
            |(throttle, yaw, trim, [scrubber, heater, thrusters, silent_running], actions)| {
                PilotCommand {
                    throttle,
                    yaw,
                    trim,
                    scrubber,
                    heater,
                    thrusters,
                    silent_running,
                    actions,
                }
            },
        )
}

fn arb_ui() -> impl Strategy<Value = UiCommand> {
    prop_oneof![
        "[a-z_]{1,12}".prop_map(|id| UiCommand::Select { id }),
        Just(UiCommand::Back),
        Just(UiCommand::Advance),
        (
            any::<u32>(),
            proptest::option::of((any::<u64>(), any::<u32>(), any::<u32>()))
        )
            .prop_map(|(begun, run)| UiCommand::LoadCampaign {
                save: pinger_agent_protocol::CampaignSave {
                    begun,
                    run: run.map(|(seed, sector, dives)| pinger_agent_protocol::CampaignRun {
                        seed,
                        sector,
                        dives,
                        lost: dives / 2,
                        recorders: sector,
                        bottle_used: dives % 2 == 1,
                        over: sector % 2 == 1,
                    }),
                },
            }),
        ("[a-z.]{1,12}", any::<bool>()).prop_map(|(key, b)| UiCommand::SetSetting {
            key,
            value: SettingValue::Bool(b)
        }),
        ("[a-z.]{1,12}", -1e6f64..1e6).prop_map(|(key, n)| UiCommand::SetSetting {
            key,
            value: SettingValue::Number(n)
        }),
        ("[a-z.]{1,12}", "[a-z ]{0,12}").prop_map(|(key, t)| UiCommand::SetSetting {
            key,
            value: SettingValue::Text(t)
        }),
        (arb_f32(), arb_f32()).prop_map(|(dx_m, dy_m)| UiCommand::Sandbox {
            action: SandboxAction::Pan { dx_m, dy_m }
        }),
        any::<bool>().prop_map(|paused| UiCommand::Sandbox {
            action: SandboxAction::SetPaused { paused }
        }),
        any::<u32>().prop_map(|substeps| UiCommand::Sandbox {
            action: SandboxAction::Step { substeps }
        }),
        (arb_ping(), arb_f32(), arb_f32()).prop_map(|(kind, x_m, y_m)| UiCommand::Sandbox {
            action: SandboxAction::PingAt { kind, x_m, y_m }
        }),
    ]
}

fn arb_request() -> impl Strategy<Value = Request> {
    prop_oneof![
        (any::<u32>(), ".{0,16}").prop_map(|(protocol_version, client)| Request::Hello {
            protocol_version,
            client
        }),
        (any::<u64>(), any::<bool>(), any::<bool>()).prop_map(|(seed, gpu, oracle)| {
            Request::Reset {
                seed: seed.is_multiple_of(2).then_some(seed),
                tunables: [("wave".to_string(), "(courant: 0.5)".to_string())].into(),
                backend: match seed % 3 {
                    0 => None,
                    _ if gpu => Some(Backend::Gpu),
                    _ => Some(Backend::Cpu),
                },
                channel: if oracle {
                    Channel::Oracle
                } else {
                    Channel::Fair
                },
                obs: ObsConfig {
                    screenshot: gpu,
                    ..Default::default()
                },
                salient: if oracle {
                    Vec::new()
                } else {
                    SalientEvent::default_set()
                },
            }
        }),
        Just(Request::Observe),
        (
            proptest::option::of(arb_pilot()),
            prop::collection::vec(arb_ui(), 0..3)
        )
            .prop_map(|(pilot, ui)| Request::Act { pilot, ui }),
        any::<u64>().prop_map(|ticks| Request::Step { ticks }),
        (arb_pilot(), arb_f32()).prop_map(|(pilot, seconds)| Request::Macro {
            action: MacroAction::Hold { pilot, seconds }
        }),
        (arb_f32(), arb_f32()).prop_map(|(depth_m, max_seconds)| Request::Macro {
            action: MacroAction::WaitUntil {
                until: WaitEvent::ArrivedAtDepth {
                    depth_m,
                    tolerance_m: 1.0
                },
                max_seconds
            }
        }),
        (arb_ping(), proptest::option::of(arb_f32()), arb_f32()).prop_map(
            |(ping, aim_deg, seconds)| Request::Macro {
                action: MacroAction::PingAndListen {
                    ping,
                    aim_deg,
                    seconds
                }
            }
        ),
        ".{0,64}".prop_map(|text| Request::Note { text }),
        "[a-z/.]{1,20}".prop_map(|path| Request::SaveReplay { path }),
        Just(Request::Close),
    ]
}

proptest! {
    #[test]
    fn requests_round_trip(req in arb_request()) {
        round_trip(&req);
    }
}
