use super::*;
use pinger_agent_protocol::{
    BuoyBearing, DebriefReport, DiveEnd, DiveOutcome, FathometerAhead, FathometerAheadSample,
    FathometerBlip, FathometerSample, HudSystems, HudWarning, ImpactReadout, MapPassage, MapRoom,
    PassiveDot, ScreenshotFrame, SonarGauge, SonarReadout, SonarReady, SoundBand, TrimSetting,
    UiItem,
};

fn opts(after: Option<u64>) -> RenderOpts<'static> {
    RenderOpts {
        session: "s1",
        events_after: after,
        grid: false,
    }
}

fn heard_event(tick: u64) -> GameEvent {
    GameEvent {
        tick,
        kind: GameEventKind::Heard {
            cue_id: 12,
            signature_id: "listener.presence".into(),
            bearing_deg: Some(95),
            elevation: CueElevation::Below,
        },
    }
}

fn dive_obs() -> Observation {
    Observation {
        tick: 3720,
        time_s: 62.0,
        screen: "dive".into(),
        ui: Some(UiScreen {
            id: "dive".into(),
            ..Default::default()
        }),
        macro_result: Some(MacroResult {
            ticks: 120,
            stop: MacroStop::Salient,
            trigger: Some(heard_event(3720)),
        }),
        hud: Some(HudFrame {
            depth_m: 3040.4,
            depth_rating_m: 3150.0,
            heading_deg: 45,
            speed_mps: 0.9,
            throttle_pct: 50,
            trim: TrimSetting::Neutral,
            battery_pct: 99.4,
            power_w: 1280,
            o2_pct: 100.0,
            co2_pct: 0.5,
            hull_pct: 100.0,
            systems: HudSystems::default(),
            warnings: vec![HudWarning {
                kind: WarningKind::Co2,
                severity: Severity::Warning,
            }],
            sonar: Some(SonarGauge {
                segments: 5,
                lit: 3,
                ready: SonarReady {
                    tick: true,
                    sweep: true,
                },
            }),
            decoys: Some(3),
            cargo: Some(CargoFrame {
                recorders_aboard: 1,
                recorders_total: 3,
                in_reach: true,
                ..Default::default()
            }),
            ..Default::default()
        }),
        fathometer: Some(FathometerFrame {
            now_s: 62.0,
            sample_period_s: 0.1,
            history_s: 60.0,
            trace: vec![FathometerSample {
                t_s: 61.9,
                depth_m: 3040.4,
                ceiling_m: Some(3020.5),
                floor_m: Some(3059.5),
                floor_soft: false,
            }],
            depth_m: 3040.4,
            v_z_mps: 0.48,
            range_top_m: 2990.0,
            range_bottom_m: 3090.0,
            crush_depth_m: 3150.0,
            thermoclines_m: vec![3100.0],
            water_layer: 0,
            layer_above_m: None,
            layer_below_m: Some(3100.0),
            blips: vec![FathometerBlip {
                surface: EchoSurface::Floor,
                depth_m: 3059.4,
                soft: false,
                ping_t_s: 60.0,
                heard_t_s: 60.5,
            }],
            clearance_up_m: Some(18.7),
            clearance_down_m: Some(17.9),
            ahead: Some(FathometerAhead {
                ping_t_s: 60.0,
                bearing_deg: 44.6,
                reach_m: 60.0,
                advanced_m: 4.0,
                blocked_m: Some(30.0),
                samples: [
                    (2.0, Some(3020.5), Some(3059.5)),
                    (10.0, Some(3028.0), Some(3059.5)),
                    (20.0, Some(3031.2), Some(3052.0)),
                    (28.0, Some(3030.0), None),
                ]
                .into_iter()
                .map(|(range_m, ceiling_m, floor_m)| FathometerAheadSample {
                    range_m,
                    ceiling_m,
                    floor_m,
                    floor_soft: false,
                })
                .collect(),
            }),
            ..Default::default()
        }),
        impact: Some(ImpactReadout::default()),
        sonar: Some(SonarReadout::default()),
        passive: Some(PassiveReadout {
            bearing_deg: 73,
            range_m: 20.0,
            dots: vec![PassiveDot {
                east_m: 0.0,
                north_m: 8.0,
                intensity: 30,
            }],
        }),
        heard: Some(HearingReadout {
            active: vec![
                HeardCue {
                    id: 1,
                    signature_id: "scrubber".into(),
                    band: SoundBand::Low,
                    level_db: 55,
                    snr_db: -9,
                    onset_tick: 2,
                    duration_ticks: 3718,
                    is_self: true,
                    ..Default::default()
                },
                HeardCue {
                    id: 12,
                    signature_id: "listener.presence".into(),
                    band: SoundBand::Low,
                    level_db: 72,
                    snr_db: 12,
                    bearing_deg: Some(95),
                    elevation: CueElevation::Below,
                    muffle_db: 6,
                    across_layer: true,
                    onset_tick: 3600,
                    duration_ticks: 120,
                    is_self: false,
                },
            ],
            recent: vec![HeardCue {
                id: 9,
                signature_id: "recorder.beacon".into(),
                band: SoundBand::High,
                level_db: 45,
                snr_db: 3,
                bearing_deg: Some(300),
                onset_tick: 3400,
                duration_ticks: 100,
                ..Default::default()
            }],
        }),
        events: vec![
            GameEvent {
                tick: 3500,
                kind: GameEventKind::Warning {
                    id: "co2_warning".into(),
                    text: "CO2 HIGH".into(),
                    severity: Severity::Warning,
                },
            },
            heard_event(3720),
        ],
        ..Default::default()
    }
}

#[test]
fn dive_snapshot() {
    let text = render(&dive_obs(), &opts(Some(3600)));
    let want = "\
[s1] tick 3720 (62.0 s) | screen dive
RESULT ran 120 ticks (2.0 s), stopped early: heard low breathing throb #12 brg 095 below
DEPTH 3040.4 m (rated 3150 m) | HEADING 045 | SPEED 0.9 m/s | THROTTLE 50% | TRIM neutral, pumps idle
POWER battery 99%, 1280 W | O2 100% | CO2 0.5% | HULL 100%
SYSTEMS scrubber on, thrusters on | silent running off
SONAR charge 3/5, ready: tick sweep | decoys 3
RECORD 1/3 | RECORDER IN REACH
WARNINGS ! CO2 HIGH
FATHOMETER rock above 3020.5 m, below 3059.5 m | sinking 0.48 m/s | strip 2990-3090 m, crush 3150 m, amber band at 3100 m (the strip changes tint there), tint at the caret: warm, amber marker on the bottom edge: LAYER 60 m | echoes: floor 3059.4 m (1.5 s ago) | water round the hull: 18 m above, 17 m below | ahead on 045 (pinged 2.0 s ago): rock closes the way 26 m ahead, lowest ceiling 3031 m at 16 m, highest floor 3052 m at 16 m, profile (m ahead: ceiling/floor) 0-10: 3028/3060, 10-20: 3031/3052, 20-26: 3030/open, from 26 solid rock at the depth you pinged from
HEARD
  low breathing throb #12: brg 095 below, 72 dB (snr +12), low, muffled 6 dB, dashed on the scope in the strip's cold tint, for 2.0 s
  own: scrubber 55 dB
  ended: regular high click #9: brg 300 level, 45 dB (snr +3), high, 3.7 s ago
PASSIVE beam 073, reach 20 m | faint dots 1, nearest m: N 8 NE - E - SE - S - SW - W - NW -
EVENTS
  [62.0 s] heard low breathing throb #12 brg 095 below
";
    assert_eq!(text, want, "\n--- got ---\n{text}");
    // Stable: the same observation renders the same text.
    assert_eq!(render(&dive_obs(), &opts(Some(3600))), text);
}

#[test]
fn guidance_reads_as_the_cockpit_marks_it() {
    let leg = GuidanceFrame {
        leg: 1,
        goal: GuidanceGoal::Waypoint,
        bearing_deg: 45,
        distance_m: 220,
        depth_m: 3070,
        fix_tick: 3600,
        link: true,
        buoy_mark: Some(BuoyBearing {
            bearing_deg: 225,
            distance_m: 10,
            down_m: -10,
            fix_tick: 3600,
        }),
        ..Default::default()
    };
    assert_eq!(
        guidance_line(3720, &leg),
        "GUIDANCE from your last fix, 2.0 s ago: waypoint 1, the next point on the way, brg 045, \
         about 220 m, depth 3070 m | buoy brg 225, about 10 m, about 10 m shallower than that fix"
    );
    // A recorder is called by its height (Q291); right over it there is no
    // direction.
    let recorder = GuidanceFrame {
        goal: GuidanceGoal::Recorder,
        distance_m: 0,
        down_m: Some(15),
        buoy_mark: None,
        ..leg.clone()
    };
    assert_eq!(
        guidance_line(3600, &recorder),
        "GUIDANCE from your last fix, 0.0 s ago: waypoint 1, a recorder, right at that fix, about \
         15 m deeper than that fix"
    );
    let back = GuidanceFrame {
        goal: GuidanceGoal::Buoy,
        turn_back: true,
        ..leg.clone()
    };
    let text = guidance_line(3720, &back);
    assert!(text.contains(", the buoy, brg 045"), "{text}");
    assert!(
        text.ends_with("| Moss has turned you back to the buoy"),
        "{text}"
    );
    // Without a link the cockpit draws no marks.
    let down = GuidanceFrame {
        link: false,
        ..leg.clone()
    };
    assert_eq!(
        guidance_line(3720, &down),
        "GUIDANCE no link to Moss: no fix, no marks"
    );
    // It is in the observation's text, under the gauges.
    let mut obs = dive_obs();
    assert!(!render(&obs, &opts(None)).contains("GUIDANCE"));
    obs.guidance = Some(leg);
    let text = render(&obs, &opts(None));
    let at = |s: &str| text.find(s).unwrap_or_else(|| panic!("no {s} in {text}"));
    assert!(at("\nWARNINGS") < at("\nGUIDANCE") && at("\nGUIDANCE") < at("\nFATHOMETER"));
}

#[test]
fn the_briefings_map_reads_as_places_from_the_start() {
    let at = |east_m, north_m, depth_m| MapPoint {
        east_m,
        north_m,
        depth_m,
    };
    let obs = Observation {
        screen: "briefing".into(),
        briefing_map: Some(BriefingMapFrame {
            start_room: 0,
            start_depth_m: 3040,
            start_heading_deg: 45,
            buoy: Some(at(-10, 0, 3030)),
            layers_m: vec![3100],
            rooms: vec![
                MapRoom {
                    id: 0,
                    at: at(0, 0, 3040),
                    radius_m: 45,
                    top_m: 3020,
                    bottom_m: 3060,
                    recorders: 0,
                },
                MapRoom {
                    id: 1,
                    at: at(180, -90, 3070),
                    radius_m: 55,
                    top_m: 3040,
                    bottom_m: 3095,
                    recorders: 2,
                },
            ],
            passages: vec![MapPassage {
                from: 0,
                to: 1,
                radius_m: 10,
                path: vec![at(0, 0, 3040), at(180, -90, 3070)],
            }],
        }),
        ..Default::default()
    };
    let want = "\
[s1] tick 0 (0.0 s) | screen briefing
MAP (metres from the start; main passages only, side passages are not charted; in the dive it is on the pause screen)
  start: in room 0, depth 3040 m, heading 045 | thermal layers: 3100 m
  room 0: 0 E, 0 N, depth 3020-3060 m, about 90 m across
  room 1: 180 E, 90 S, depth 3040-3095 m, about 110 m across | 2 RECORDERS
  passage 0-1: about 20 m wide, (0 E, 0 N at 3040 m) (180 E, 90 S at 3070 m)
  buoy: 10 W, 0 N, depth 3030 m
";
    assert_eq!(render(&obs, &opts(None)), want);
}

#[test]
fn the_arm_says_how_its_attempt_ended() {
    // Q311: the lamp goes out after two seconds; the event does not.
    for (outcome, want) in [
        (ArmOutcome::Recovered, "RECORDER SECURED: it is aboard"),
        (
            ArmOutcome::Cancelled,
            "ARM CANCELLED: the recorder is not aboard",
        ),
        (
            ArmOutcome::NothingInReach,
            "NOTHING IN REACH: the arm found no recorder",
        ),
    ] {
        let mut obs = dive_obs();
        obs.events.push(GameEvent {
            tick: 3710,
            kind: GameEventKind::Arm { outcome },
        });
        let text = render(&obs, &opts(Some(3600)));
        assert!(text.contains(want), "{text}");
    }
}

#[test]
fn an_event_names_a_sound_as_the_hydrophone_line_does() {
    let mut obs = dive_obs();
    let event = |sig: &str, cue_id| GameEvent {
        tick: 3710,
        kind: GameEventKind::Heard {
            cue_id,
            signature_id: sig.into(),
            bearing_deg: Some(90),
            elevation: CueElevation::Level,
        },
    };
    obs.heard.as_mut().expect("heard").active.push(HeardCue {
        id: 21,
        signature_id: "something.new".into(),
        band: SoundBand::Mid,
        ..Default::default()
    });
    obs.events = vec![
        event("something.new", 21),
        event("something.new", 22),
        event("chatterer.click", 23),
        event("listener.kill", 24),
    ];
    let text = render(&obs, &opts(None));
    for want in [
        "heard unfamiliar mid sound #21",
        "heard unfamiliar sound #22",
        "heard busy chittering patter #23",
        "heard heavy wet crunch, then scattering clicks #24",
    ] {
        assert!(text.contains(want), "no `{want}` in\n{text}");
    }
}

#[test]
fn all_events_without_a_previous_look() {
    let text = render(&dive_obs(), &opts(None));
    assert!(
        text.contains("[58.3 s] warning CO2 HIGH (warning)"),
        "{text}"
    );
    let none = render(&dive_obs(), &opts(Some(3720)));
    assert!(!none.contains("EVENTS"), "{none}");
}

#[test]
fn many_events_are_cut_to_the_newest() {
    let mut obs = dive_obs();
    obs.events = (0..20).map(heard_event).collect();
    let text = render(&obs, &opts(None));
    assert!(text.contains("EVENTS (8 earlier not shown)"), "{text}");
    assert!(
        text.contains("[0.1 s]") && !text.contains("[0.0 s]"),
        "{text}"
    );
}

#[test]
fn menu_and_debrief_snapshot() {
    let title = Observation {
        tick: 1,
        screen: "title".into(),
        ui: Some(UiScreen {
            id: "title".into(),
            title: "PINGER".into(),
            items: vec![
                UiItem::new("new_dive", "NEW DIVE"),
                UiItem::new("dive", "QUICK DIVE"),
            ],
            ..Default::default()
        }),
        events: vec![GameEvent {
            tick: 1,
            kind: GameEventKind::ScreenChanged {
                screen: "title".into(),
            },
        }],
        ..Default::default()
    };
    assert_eq!(
        render(&title, &opts(None)),
        "\
[s1] tick 1 (0.0 s) | screen title
SCREEN \"PINGER\"
  items: new_dive \"NEW DIVE\", dive \"QUICK DIVE\"
EVENTS
  [0.0 s] screen -> title
"
    );
    let debrief = Observation {
        tick: 1210,
        screen: "debrief".into(),
        ui: Some(UiScreen {
            id: "debrief".into(),
            title: "DIVE LOST".into(),
            body: vec![
                "SOMETHING LARGE FOUND THE HULL IN THE DARK.".into(),
                String::new(),
            ],
            items: vec![UiItem::new("title", "RETURN TO TITLE")],
            settings: vec![pinger_agent_protocol::UiSetting {
                key: "access.bearing_ring".into(),
                label: "BEARING RING".into(),
                value: SettingValue::Bool(false),
                range: SettingRange::Toggle,
            }],
            back: true,
        }),
        debrief: Some(DebriefReport {
            outcome: DiveOutcome::Lost,
            cause: Some(DiveEndCause::Listener),
            duration_s: 15,
            hull_pct: 0.0,
            recorders_recovered: 0,
            recorders_total: 3,
            success: false,
        }),
        dive_end: Some(DiveEnd {
            tick: 900,
            cause: DiveEndCause::Listener,
        }),
        events: vec![GameEvent {
            tick: 900,
            kind: GameEventKind::DiveEnded {
                cause: DiveEndCause::Listener,
            },
        }],
        ..Default::default()
    };
    let text = render(&debrief, &opts(None));
    assert_eq!(
        text,
        "\
[s1] tick 1210 (20.2 s) | screen debrief
SCREEN \"DIVE LOST\"
  | SOMETHING LARGE FOUND THE HULL IN THE DARK.
  |
  items: title \"RETURN TO TITLE\"
  back: yes
DEBRIEF lost (CONTACT) | 15 s | hull 0% | recorders 0/3 | contract not fulfilled
DIVE OVER at 15.0 s: CONTACT
EVENTS
  [15.0 s] DIVE OVER: CONTACT
"
    );
    // Settings show on the settings menu only, as on screen.
    let mut menu = debrief.clone();
    if let Some(ui) = menu.ui.as_mut() {
        ui.id = "settings".into();
    }
    assert!(
        render(&menu, &opts(None))
            .contains("  setting access.bearing_ring \"BEARING RING\" = false (on/off)\n")
    );
}

#[test]
fn a_silt_floor_reads_as_soft() {
    let mut obs = dive_obs();
    let hard = render(&obs, &opts(None));
    assert!(!hard.contains("silt"), "{hard}");
    let f = obs.fathometer.as_mut().expect("fathometer");
    f.trace[0].floor_soft = true;
    let ahead = f.ahead.as_mut().expect("ahead");
    for x in &mut ahead.samples[1..3] {
        x.floor_soft = true;
    }
    let text = render(&obs, &opts(None));
    assert!(text.contains("(a soft, blurred floor: silt)"), "{text}");
    assert!(
        text.contains("soft floor (silt) between 6 and 16 m"),
        "{text}"
    );
}

#[test]
fn never_names_a_creature() {
    // Q195, Q192: sounds are described, never named after what makes them.
    let cue = |sig: &str| HeardCue {
        signature_id: sig.into(),
        bearing_deg: Some(10),
        ..Default::default()
    };
    let mut obs = dive_obs();
    let heard = obs.heard.as_mut().expect("heard");
    heard.active = [
        "listener.presence",
        "latcher.scrape",
        "clatter.click",
        "siltback.rush",
    ]
    .into_iter()
    .map(cue)
    .collect();
    heard.recent = vec![cue("buoy.beacon"), cue("something.new")];
    obs.events.push(GameEvent {
        tick: 3720,
        kind: GameEventKind::Heard {
            cue_id: 3,
            signature_id: "latcher.scrape".into(),
            bearing_deg: None,
            elevation: CueElevation::Above,
        },
    });
    obs.dive_end = Some(DiveEnd {
        tick: 3720,
        cause: DiveEndCause::Listener,
    });
    let text = render(&obs, &opts(None)).to_lowercase();
    for name in [
        "listener",
        "latcher",
        "siltback",
        "creature",
        "beacon",
        "recorder.",
        "buoy.",
    ] {
        assert!(!text.contains(name), "`{name}` in\n{text}");
    }
    assert!(text.contains("wet scraping over a double knock"), "{text}");
    assert!(text.contains("low rush of pouring sediment"), "{text}");
    assert!(text.contains("unfamiliar low sound"), "{text}");
    assert!(text.contains("slow, loud high ping"), "{text}");
}

#[test]
fn cockpit_words() {
    assert_eq!(
        alarm_text(WarningKind::Co2, Severity::Warning),
        "! CO2 HIGH"
    );
    assert_eq!(
        alarm_text(WarningKind::Battery, Severity::Failure),
        "! BATTERY FLAT"
    );
    assert_eq!(
        alarm_text(WarningKind::Hull, Severity::Critical),
        "! HULL CRITICAL"
    );
    assert_eq!(
        alarm_text(WarningKind::OverDepth, Severity::Critical),
        "! OVER DEPTH"
    );
    let c = |arm, docking_pct, in_reach, at_buoy, aboard| CargoFrame {
        recorders_aboard: aboard,
        recorders_total: 3,
        in_reach,
        arm,
        arm_pct: 40,
        at_buoy,
        dock_ready: at_buoy && aboard == 3,
        docking_pct,
        ..Default::default()
    };
    assert_eq!(
        cargo_prompt(&c(ArmLamp::Working, None, true, false, 0)).as_deref(),
        Some("ARM WORKING 40%")
    );
    assert_eq!(
        cargo_prompt(&c(ArmLamp::Idle, Some(60), false, true, 1)).as_deref(),
        Some("DOCKING 60%")
    );
    assert_eq!(
        cargo_prompt(&c(ArmLamp::Idle, None, false, true, 0)).as_deref(),
        Some("BUOY: ARM TO DOCK")
    );
    assert_eq!(
        cargo_prompt(&c(ArmLamp::Idle, None, false, true, 2)).as_deref(),
        Some("BUOY: ARM TO DOCK")
    );
    assert_eq!(
        cargo_prompt(&c(ArmLamp::Idle, None, false, true, 3)).as_deref(),
        Some("AT BUOY: HOLD STILL")
    );
    assert_eq!(cargo_prompt(&c(ArmLamp::Idle, None, false, false, 2)), None);
    // Q326: the bottle of air.
    let b = |air, air_callable, air_in_reach, air_eta_s| {
        cargo_prompt(&CargoFrame {
            air,
            air_callable,
            air_in_reach,
            air_eta_s,
            ..c(ArmLamp::Idle, None, false, false, 1)
        })
    };
    use AirLamp::{Coming, Ready, Spent, Waiting};
    assert_eq!(b(Ready, true, false, None).as_deref(), Some("CALL FOR AIR"));
    assert_eq!(b(Ready, false, false, None), None);
    let coming = b(Coming, false, false, Some(90));
    assert_eq!(coming.as_deref(), Some("AIR COMING 90 S"));
    assert_eq!(
        b(Waiting, false, false, None).as_deref(),
        Some("AIR WAITING")
    );
    assert_eq!(
        b(Waiting, false, true, None).as_deref(),
        Some("AIR IN REACH")
    );
    assert_eq!(b(Spent, false, false, None), None);
    let filling = CargoFrame {
        air: Spent,
        air_flow_s: Some(42),
        ..c(ArmLamp::Idle, None, false, false, 1)
    };
    assert_eq!(cargo_prompt(&filling).as_deref(), Some("AIR FILLING 42 S"));
}

fn frame(size: u32) -> ScopeFrame {
    ScopeFrame {
        size,
        metres_per_px: 4.0,
        saturation: 4.0,
        gamma: 2.0,
        green: vec![0; (size * size) as usize],
        amber: vec![0; (size * size) as usize],
        ..Default::default()
    }
}

/// A room 20 m in radius with a crack 8 m wide that runs on to 40 m in the
/// east: the two bearings in it stand out.
#[test]
fn the_ping_line_shows_an_opening_in_the_wall() {
    let size = 128u32;
    let mut f = frame(size);
    f.metres_per_px = 1.0;
    assert_eq!(ping_line(&f), None, "dark");
    for y in 0..size {
        for x in 0..size {
            let (dx, dy) = (x as f32 + 0.5 - 64.0, y as f32 + 0.5 - 64.0);
            let r = dx.hypot(dy);
            let crack = dx > 0.0 && dy.abs() < 4.0;
            let wall = if crack {
                (39.5..41.0).contains(&dx)
            } else {
                (19.3..20.7).contains(&r)
            };
            f.green[(y * size + x) as usize] = if wall { 80 } else { 6 };
        }
    }
    let s = ping_line(&f).expect("drawn");
    assert!(s.starts_with("THE PING DREW walls, bearing:m 000:"), "{s}");
    let at = |b: &str| -> f32 {
        let i = s.find(&format!(" {b}:")).expect("bearing") + 5;
        s[i..]
            .split(' ')
            .next()
            .and_then(|m| m.parse().ok())
            .expect("metres")
    };
    assert!(at("090") > 38.0, "{s}");
    for b in ["060", "120", "180", "270"] {
        assert!((18.0..22.0).contains(&at(b)), "{b}: {s}");
    }
    // The sub's own glow, 4 m off in the north, does not hide the wall.
    f.green[(60 * size + 64) as usize] = 200;
    assert!((18.0..22.0).contains(&at("000")), "{s}");
    assert_eq!(ping_line(&f).as_ref(), Some(&s));
    // Heading up at 090, the same picture's crack is in the south.
    f.up_deg = 90.0;
    let turned = ping_line(&f).expect("drawn");
    assert!(
        turned.contains(" 180:4") || turned.contains(" 180:39"),
        "{turned}"
    );
    f.green.pop();
    assert_eq!(ping_line(&f), None, "unreadable");
}

/// The glow round the sub fades outwards. Where the ping reached no wall, its
/// edge is not one: an opening must not read as rock beside the hull.
#[test]
fn the_ping_line_does_not_take_the_subs_glow_for_a_wall() {
    let size = 128u32;
    let mut f = frame(size);
    f.metres_per_px = 1.0;
    for y in 0..size {
        for x in 0..size {
            let (dx, dy) = (x as f32 + 0.5 - 64.0, y as f32 + 0.5 - 64.0);
            let r = dx.hypot(dy);
            // A wall all round but for the west, which is open water.
            let wall = (29.3..30.7).contains(&r) && (dx > 0.0 || dy.abs() > 12.0);
            f.green[(y * size + x) as usize] = if wall {
                60
            } else {
                (90.0 - 5.0 * r).max(0.0) as u8
            };
        }
    }
    let s = ping_line(&f).expect("drawn");
    assert!(s.contains(" 270:- "), "{s}");
    assert!(s.contains(" 090:30 ") || s.contains(" 090:29 "), "{s}");
}

#[test]
fn scope_summary_and_grid() {
    let mut f = frame(16);
    assert_eq!(scope_line(&f), "SCOPE north up, rim 32 m | dark");
    f.green[3 * 16 + 3] = 20;
    assert_eq!(
        scope_line(&f),
        "SCOPE north up, rim 32 m | dim green glow only"
    );
    f.green[2 * 16 + 8] = 90; // 5.5 px north (and a little east): N, 22 m
    f.amber[8 * 16 + 13] = 50; // 5.5 px east: E, 22 m
    assert_eq!(
        scope_line(&f),
        "SCOPE north up, rim 32 m | nearest, m: bright green N 22 NE - E - SE - S - SW - W - NW - \
         | amber N - NE - E 22 SE - S - SW - W - NW -"
    );
    let grid = scope_grid(&f);
    let rows: Vec<&str> = grid.lines().collect();
    assert_eq!(rows.len(), 17, "{grid}");
    assert!(rows[0].starts_with("SCOPE GRID 16x16, 4.0 m per cell, north up"));
    assert_eq!(rows[1 + 2], "|        #       |");
    assert_eq!(rows[1 + 3], "|   .            |");
    assert_eq!(rows[1 + 8], "|        @    a  |");
    // A creature's outline 5.5 px south is called out apart from the walls.
    let mut c = f.clone();
    c.contact = vec![0; 16 * 16];
    c.green[13 * 16 + 8] = 90;
    c.contact[13 * 16 + 8] = 90;
    assert!(
        scope_line(&c).ends_with(
            " | CONTACT (the outline of something alive, in yellow) \
             N - NE - E - SE - S 22 SW - W - NW -"
        ),
        "{}",
        scope_line(&c)
    );
    let grid = scope_grid(&c);
    let rows: Vec<&str> = grid.lines().collect();
    assert!(rows[0].contains("C the outline of something alive"));
    assert_eq!(rows[1 + 13], "|        C       |");
    // Heading up at 090: the top of the image is east.
    f.up_deg = 90.0;
    assert!(
        scope_line(&f)
            .starts_with("SCOPE 090 up, rim 32 m | nearest, m: bright green N - NE - E 22")
    );
    // A broken frame says so instead of panicking.
    f.green.pop();
    assert!(scope_line(&f).contains("unreadable"));
    assert_eq!(scope_grid(&f), "");
}

#[test]
fn grid_is_rendered_on_request() {
    let mut obs = dive_obs();
    obs.scope = Some(frame(64));
    let plain = render(&obs, &opts(None));
    assert!(plain.contains("SCOPE north up, rim 128 m | dark"));
    assert!(!plain.contains("SCOPE GRID"));
    let with = render(
        &obs,
        &RenderOpts {
            grid: true,
            ..opts(None)
        },
    );
    assert!(with.contains("SCOPE GRID 32x32, 8.0 m per cell"), "{with}");
}

fn png(w: u32, h: u32) -> Vec<u8> {
    let img = image::RgbImage::from_pixel(w, h, image::Rgb([0, 200, 0]));
    let mut out = std::io::Cursor::new(Vec::new());
    img.write_to(&mut out, image::ImageFormat::Png)
        .expect("encode");
    out.into_inner()
}

#[test]
fn images() {
    let mut obs = dive_obs();
    assert!(image_png(&obs, 4).is_none(), "no scope, no screenshot");
    obs.scope = Some(ScopeFrame {
        png: Some(png(3, 3)),
        ..frame(3)
    });
    let (bytes, caption) = image_png(&obs, 4).expect("scope image");
    let img = image::load_from_memory(&bytes).expect("a png");
    assert_eq!((img.width(), img.height()), (12, 12));
    assert_eq!(caption, "scope at tick 3720, 12 m across, north up");
    let (same, _) = image_png(&obs, 1).expect("unscaled");
    assert_eq!(same, png(3, 3));
    obs.screenshot = Some(ScreenshotFrame {
        tick: 3718,
        width: 2,
        height: 1,
        png: png(2, 1),
    });
    let (shot, caption) = image_png(&obs, 4).expect("screenshot first");
    assert_eq!(shot, png(2, 1));
    assert_eq!(caption, "screen 2x1 at tick 3718");
}
