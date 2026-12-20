//! Play the whole current campaign through fair observations and commands.
//! Usage: cargo run --release -p pinger_playtest --example campaign -- SEED OUT.pingrec
//! Optional PINGER_GAME selects an isolated baseline binary; PINGER_CADENCE=sparing
//! uses fewer sonar pings, without changing the game or granting extra information.
//! PINGER_DECOYS=1 spends the normal clatter rack on heard warning calls.
//! PINGER_REPORT writes a machine-readable outcome, including failed dives.
use std::error::Error;
use std::process::Command;

use pinger_agent_protocol::client::ProcessClient;
use pinger_agent_protocol::{MacroAction, PilotAction, Request, Response, UiCommand};
use pinger_bots::{Cadence, Navigator, NavigatorConfig, Policy};

fn ui(id: &str) -> Vec<Request> {
    vec![
        Request::Act {
            pilot: None,
            ui: vec![UiCommand::Select { id: id.into() }],
        },
        Request::Step { ticks: 3 },
    ]
}

fn main() -> Result<(), Box<dyn Error>> {
    let mut args = std::env::args().skip(1);
    let seed = args.next().unwrap_or_else(|| "4".into()).parse()?;
    let path = args.next().ok_or("supply an output replay path")?;
    let max_dives: u32 = std::env::var("PINGER_ATTEMPTS")
        .unwrap_or_else(|_| "9".into())
        .parse()?;
    let mut cmd = Command::new(
        std::env::var("PINGER_GAME").unwrap_or_else(|_| "target/release/pinger".into()),
    );
    cmd.args([
        "--headless",
        "cpu",
        "--agent",
        "stdio",
        "--wave-threads",
        "1",
        "--no-record",
    ]);
    if let Ok(tuning) = std::env::var("PINGER_TUNING") {
        cmd.args(["--tunables", &tuning]);
    }
    let mut game = ProcessClient::spawn(cmd)?;
    game.hello("campaign-polish-fair")?;
    let mut obs = game.request_observation(&Request::Reset {
        seed: Some(seed),
        tunables: Default::default(),
        backend: None,
        channel: Default::default(),
        obs: Navigator::run_config(seed).obs,
        salient: Navigator::run_config(seed).salient,
    })?;
    let cadence = match std::env::var("PINGER_CADENCE").as_deref() {
        Err(_) | Ok("normal") => Cadence::default(),
        Ok("sparing") => Cadence::sparing(),
        Ok(_) => return Err("PINGER_CADENCE must be normal or sparing".into()),
    };
    let config = NavigatorConfig {
        cadence,
        ..Default::default()
    };
    let mut bot = Navigator::with_config(config.clone());
    let mut director = pinger_bots::ViewDirector::default();
    let use_decoys = std::env::var("PINGER_DECOYS").is_ok_and(|v| v == "1");
    let mut last_decoy_s = f64::NEG_INFINITY;
    let mut dives = 0;
    let mut last_minute = 0;
    let mut completed = false;
    let mut debriefs = Vec::new();
    let mut decoy_times = Vec::new();
    // Retries remain part of the same run and replay. No teleporting, chart
    // injection, oracle channel, save manipulation or resource overrides.
    let result = (|| -> Result<(), Box<dyn Error>> {
        loop {
            if obs.oracle.is_some() {
                return Err("oracle leaked into fair run".into());
            }
            if obs.time_s > 7200.0 {
                return Err("campaign exceeded two game hours".into());
            }
            let minute = (obs.time_s / 60.0) as u64;
            if minute != last_minute {
                last_minute = minute;
                println!(
                    "minute {minute}: {:?}; hud {:?}",
                    obs.campaign,
                    obs.hud
                        .as_ref()
                        .map(|h| (h.hull_pct, h.o2_pct, h.co2_pct, h.decoys))
                );
            }
            let requests = match obs.screen.as_str() {
                "title" => ui("new_campaign"),
                "briefing" => {
                    if dives >= max_dives {
                        break;
                    }
                    dives += 1;
                    bot = Navigator::with_config(config.clone());
                    last_decoy_s = f64::NEG_INFINITY;
                    println!("dive {dives}: {:?}", obs.campaign);
                    ui("start_dive")
                }
                "debrief" => {
                    println!("debrief: {:?}; campaign {:?}", obs.debrief, obs.campaign);
                    debriefs.push(serde_json::json!({
                        "time_s": obs.time_s,
                        "debrief": obs.debrief,
                        "campaign": obs.campaign,
                    }));
                    game.request_ok(&Request::SaveReplay { path: path.clone() })?;
                    if obs.campaign.as_ref().is_some_and(|c| c.complete) {
                        completed = true;
                        break;
                    }
                    ui("new_dive")
                }
                "extraction" => ui("continue"),
                "dive" => {
                    let mut requests = bot.act(&obs);
                    // Spend a real charge only on a warning the pilot heard.
                    // One per encounter window, never a refill or an oracle query.
                    if use_decoys
                        && obs.time_s - last_decoy_s >= 30.0
                        && obs
                            .hud
                            .as_ref()
                            .and_then(|h| h.decoys)
                            .is_some_and(|n| n > 0)
                        && obs.heard.as_ref().is_some_and(|h| {
                            h.active
                                .iter()
                                .any(|c| !c.is_self && c.signature_id == "listener.warning")
                        })
                    {
                        for request in &mut requests {
                            if let Request::Act {
                                pilot: Some(pilot), ..
                            }
                            | Request::Macro {
                                action: MacroAction::Hold { pilot, .. },
                            } = request
                            {
                                pilot.actions.push(PilotAction::Decoy);
                                last_decoy_s = obs.time_s;
                                decoy_times.push(obs.time_s);
                                println!(
                                    "clatter charge at {:.1} s on a heard warning",
                                    obs.time_s
                                );
                                break;
                            }
                        }
                    }
                    // Q298: the sonar up large, so the replay shows it.
                    director.direct(&obs, &mut requests);
                    if requests.is_empty() {
                        vec![Request::Step { ticks: 30 }]
                    } else {
                        requests
                    }
                }
                _ => vec![Request::Step { ticks: 3 }],
            };
            for request in requests {
                match game.request(&request)? {
                    Response::Observation(next) => obs = *next,
                    Response::Error { message, .. } => return Err(message.into()),
                    _ => {}
                }
            }
        }
        Ok(())
    })();
    game.request_ok(&Request::SaveReplay { path })?;
    game.close()?;
    if let Ok(path) = std::env::var("PINGER_REPORT") {
        std::fs::write(
            path,
            serde_json::to_vec_pretty(&serde_json::json!({
                "seed": seed,
                "completed": completed,
                "attempts": dives,
                "debriefs": debriefs,
                "decoy_times_s": decoy_times,
                "error": result.as_ref().err().map(ToString::to_string),
            }))?,
        )?;
    }
    result?;
    if !completed {
        return Err("campaign incomplete".into());
    }
    println!("campaign complete in {dives} dives");
    Ok(())
}
