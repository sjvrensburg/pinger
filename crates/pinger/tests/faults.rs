//! Q286: system knocks from hard impacts. The sub drives into a wall at
//! full throttle, gets a fault, and the fault clears after its time.
//! Deterministic: same seed twice gives the same checksum.

use bevy::prelude::*;
use pinger::command::PendingCommands;
use pinger::determinism::WorldChecksum;
use pinger::perception::HudState;
use pinger::runtime::RuntimeMode;
use pinger::testing::{headless_app_with, run_until, step_fixed};
use pinger::vessel::{HullImpact, VesselSystems};
use pinger::wave::WaveSystems;
use pinger::{AppState, LaunchOptions};
use pinger_agent_protocol::PilotCommand;

/// Every hull impact of the run.
#[derive(Resource, Default)]
struct Log {
    impacts: Vec<HullImpact>,
}

fn listen(mut impacts: MessageReader<HullImpact>, mut log: ResMut<Log>) {
    log.impacts.extend(impacts.read().copied());
}

fn hud(app: &mut App) -> HudState {
    app.world().resource::<HudState>().clone()
}

/// Enter a dive, drive at `throttle` until the first impact, then back to
/// idle and wait `wait_ticks` more. Returns the checksums and the faults
/// seen at the first impact tick.
fn drive_and_wait(throttle: f32, max_ticks: u64, wait_ticks: u64) -> (Vec<u64>, Vec<String>) {
    let mut app = headless_app_with(&LaunchOptions {
        mode: RuntimeMode::HeadlessCpu,
        dive: true,
        ..Default::default()
    });
    app.init_resource::<Log>().add_systems(
        FixedUpdate,
        listen
            .after(VesselSystems::Step)
            .before(WaveSystems::Commands),
    );
    run_until(
        &mut app,
        |w| *w.resource::<State<AppState>>().get() == AppState::Dive,
        10,
    )
    .expect("dive entered");
    step_fixed(&mut app, 1);
    app.world_mut()
        .resource_mut::<PendingCommands>()
        .set_pilot(PilotCommand {
            throttle,
            ..Default::default()
        });
    let mut faults_seen = Vec::new();
    for _ in 0..max_ticks {
        step_fixed(&mut app, 1);
        let h = hud(&mut app);
        let names: Vec<String> = h
            .faults
            .iter()
            .map(|f| format!("{:?} {}s", f.kind, f.seconds))
            .collect();
        if !names.is_empty() && faults_seen.is_empty() {
            faults_seen = names;
        }
        if !app.world().resource::<Log>().impacts.is_empty() && faults_seen.is_empty() {
            // Hit the wall but no fault yet — give it a few more ticks.
        }
        if !faults_seen.is_empty() && app.world().resource::<Log>().impacts.len() > 1 {
            // Got the fault, now wait with throttle off.
            app.world_mut()
                .resource_mut::<PendingCommands>()
                .set_pilot(PilotCommand::default());
            // Break the drive loop.
        }
    }
    assert!(
        !faults_seen.is_empty(),
        "never saw a fault within {max_ticks} ticks"
    );
    // Wait for the fault to clear.
    for _ in 0..wait_ticks {
        step_fixed(&mut app, 1);
    }
    let checksums: Vec<u64> = app
        .world()
        .resource::<WorldChecksum>()
        .history()
        .iter()
        .map(|c| c.checksum.0)
        .collect();
    // At the end, faults should be empty (the knock has cleared).
    let final_faults = hud(&mut app).faults;
    assert!(
        final_faults.is_empty(),
        "faults did not clear: {final_faults:?}"
    );
    (checksums, faults_seen)
}

#[test]
fn a_hard_impact_knocks_out_a_system_and_it_clears() {
    // Full throttle into the north wall of chamber A: bow → sonar fault.
    let (_checksums, faults) = drive_and_wait(1.0, 2000, 3600);
    assert!(!faults.is_empty(), "expected at least one fault, got none");
    println!("faults: {faults:?}");
    // The sonar should be faulted (bow impact at the north wall).
    assert!(
        faults.iter().any(|f| f.contains("SonarFault")),
        "expected a sonar fault: {faults:?}"
    );
}

#[test]
fn a_full_speed_knock_is_deterministic() {
    let (a_sums, a_faults) = drive_and_wait(1.0, 2000, 3600);
    let (b_sums, b_faults) = drive_and_wait(1.0, 2000, 3600);
    assert_eq!(a_faults, b_faults);
    assert_eq!(a_sums, b_sums);
}
