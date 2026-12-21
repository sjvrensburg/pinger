//! The run matrix: agents × tunable variants × seeds, in one sector kind.

use std::fmt;

use crate::tunables::Variant;

/// A bot that can play a playtest run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Agent {
    /// `cautious` (P3-12): flies the briefing quietly, runs dark on a
    /// threat cue, crosses thermocline shafts by the drop.
    Cautious,
    /// `reckless` (P3-12): the same route, loudly.
    Reckless,
    /// `waypoint_pilot` (P2-16): the route, ignoring the hydrophone.
    WaypointPilot,
    /// `quiet` (Q241): the route at the crawl, silent running, heater off,
    /// the scrubber only for air; it ignores the hydrophone too. The map
    /// scores' quiet pilot.
    Quiet,
    /// `stealthy` (Q243): the route at speed; dark while it hears the
    /// Listener, and it leaves on the warning call. The play the game means
    /// to reward.
    Stealthy,
    /// `navigator` (Q260): no briefing; it flies on Moss's calls, the
    /// scope and the fathometer, as a player must, with the `stealthy`
    /// reactions to the Listener.
    Navigator,
    /// `navigator_sparing` (Q260): the same, pinging only for fixes
    /// ([`Cadence::sparing`](pinger_bots::Cadence::sparing)): no pings just
    /// to look, a fix at three quarters of the called distance.
    NavigatorSparing,
    /// `completionist` (P4-11): an **oracle** bot that recovers every
    /// recorder and extracts (a playability reference, not a fair player).
    Completionist,
}

impl Agent {
    /// Every agent, in report order.
    pub const ALL: [Agent; 8] = [
        Agent::Cautious,
        Agent::Reckless,
        Agent::WaypointPilot,
        Agent::Quiet,
        Agent::Stealthy,
        Agent::Navigator,
        Agent::NavigatorSparing,
        Agent::Completionist,
    ];

    /// Its name on the command line and in reports.
    pub fn name(self) -> &'static str {
        match self {
            Self::Cautious => "cautious",
            Self::Reckless => "reckless",
            Self::WaypointPilot => "waypoint_pilot",
            Self::Quiet => "quiet",
            Self::Stealthy => "stealthy",
            Self::Navigator => "navigator",
            Self::NavigatorSparing => "navigator_sparing",
            Self::Completionist => "completionist",
        }
    }

    /// Parse a name.
    pub fn parse(s: &str) -> Result<Self, String> {
        Self::ALL
            .into_iter()
            .find(|a| a.name() == s.trim())
            .ok_or_else(|| {
                format!(
                    "unknown agent `{s}` (expected {})",
                    Self::ALL.map(Agent::name).join(", ")
                )
            })
    }

    /// It plays from the fair channel (else: the oracle).
    pub fn is_fair(self) -> bool {
        self != Self::Completionist
    }

    /// It flies a briefing (a route on paper): its goal is the route's end.
    /// In the test sector that is the ring route; in a generated sector the
    /// chart is the contract's tour, which ends in extraction (open
    /// question Q180). The `navigator` gets no briefing: Moss's calls lead
    /// it to the contract.
    pub fn flies_route(self) -> bool {
        self.is_fair() && !matches!(self, Self::Navigator | Self::NavigatorSparing)
    }

    /// Whether it can play `sector`. Every agent plays both: the fair bots
    /// get a chart of a generated sector (open question Q180,
    /// `run::briefing_for`).
    pub fn plays(self, _sector: SectorKind) -> bool {
        true
    }
}

impl fmt::Display for Agent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// Which sectors the runs dive.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SectorKind {
    /// The hand-built test sector (the default dive); the run seed varies
    /// the creatures' and the hydrophone's chances, not the map.
    Test,
    /// Generated sector 0 of campaign `seed` (`procgen.ron`; with the
    /// game's usual retries, as `--sector generated --seed N`).
    Generated,
    /// Generated sector `index` of campaign `seed`: a later sector, where
    /// the map's threat span (Q245) and the Listener (Q246) are harder.
    GeneratedAt(u32),
}

impl SectorKind {
    /// `test` or `generated`.
    pub fn name(self) -> &'static str {
        match self {
            Self::Test => "test",
            Self::Generated | Self::GeneratedAt(_) => "generated",
        }
    }

    /// The sector index in the campaign, for a generated sector.
    pub fn index(self) -> Option<u32> {
        match self {
            Self::Test => None,
            Self::Generated => Some(0),
            Self::GeneratedAt(i) => Some(i),
        }
    }

    /// Parse a name: `test`, `generated`, or `generated:N` (sector index
    /// `N`; `generated:0` is `generated`).
    pub fn parse(s: &str) -> Result<Self, String> {
        let bad = || format!("unknown sector `{s}` (expected test, generated or generated:N)");
        match s.trim() {
            "test" => Ok(Self::Test),
            "generated" => Ok(Self::Generated),
            other => match other.strip_prefix("generated:").map(str::parse::<u32>) {
                Some(Ok(0)) => Ok(Self::Generated),
                Some(Ok(i)) => Ok(Self::GeneratedAt(i)),
                _ => Err(bad()),
            },
        }
    }

    /// The `dive` tunables override that picks it for run seed `seed`
    /// (`None`: the default dive, the test sector).
    pub fn dive_override(self, seed: u64) -> Option<String> {
        self.index().map(|index| {
            format!(
                "(sector: Generated(campaign: Some({seed}), index: {index}, retries: {GENERATED_RETRIES}))"
            )
        })
    }
}

/// Retries of a rejected generated seed: the game's default for
/// `--sector generated` (`trench::sector::DEFAULT_RETRIES`).
pub const GENERATED_RETRIES: u32 = 16;

/// Parse a seed list: `1..50` (end excluded, as in Rust), `1..=50`, `7`,
/// or comma-separated parts of those (`1..=5,9,20..22`). Duplicates are
/// dropped; the order is kept.
pub fn parse_seeds(s: &str) -> Result<Vec<u64>, String> {
    let num = |t: &str| {
        t.trim()
            .parse::<u64>()
            .map_err(|_| format!("--seeds `{s}`: `{t}` is not a seed"))
    };
    let mut out: Vec<u64> = Vec::new();
    for part in s.split(',').map(str::trim).filter(|p| !p.is_empty()) {
        let range: Vec<u64> = if let Some((a, b)) = part.split_once("..=") {
            (num(a)?..=num(b)?).collect()
        } else if let Some((a, b)) = part.split_once("..") {
            (num(a)?..num(b)?).collect()
        } else {
            vec![num(part)?]
        };
        if range.is_empty() {
            return Err(format!("--seeds `{s}`: `{part}` is empty"));
        }
        for seed in range {
            if !out.contains(&seed) {
                out.push(seed);
            }
        }
    }
    if out.is_empty() {
        return Err(format!("--seeds `{s}`: no seeds"));
    }
    Ok(out)
}

/// One run of the matrix.
#[derive(Debug, Clone, PartialEq)]
pub struct RunSpec {
    /// Who plays.
    pub agent: Agent,
    /// The run seed (and, generated, the campaign seed).
    pub seed: u64,
    /// The tunables variant.
    pub variant: Variant,
    /// Which sector.
    pub sector: SectorKind,
}

impl RunSpec {
    /// A stable file name: `cautious_speed60_s0007` (`_gen` for generated).
    pub fn id(&self) -> String {
        let sector = match self.sector {
            SectorKind::Test => String::new(),
            SectorKind::Generated => "_gen".into(),
            SectorKind::GeneratedAt(i) => format!("_gen{i}"),
        };
        format!(
            "{}_{}{sector}_s{:04}",
            self.agent.name(),
            self.variant.slug(),
            self.seed
        )
    }

    /// The session tunables overrides: the variant's and the sector's.
    pub fn tunables(&self) -> std::collections::BTreeMap<String, String> {
        let mut t = self.variant.overrides.clone();
        if let Some(dive) = self.sector.dive_override(self.seed) {
            t.insert("dive".into(), dive);
        }
        t
    }
}

/// The runs of `agents` × `variants` × `seeds` in `sector`, agent-major,
/// then variant, then seed; and the agents left out because they cannot
/// play `sector` ([`Agent::plays`]).
pub fn expand(
    agents: &[Agent],
    variants: &[Variant],
    seeds: &[u64],
    sector: SectorKind,
) -> (Vec<RunSpec>, Vec<Agent>) {
    let mut runs = Vec::new();
    let mut skipped = Vec::new();
    for &agent in agents {
        if !agent.plays(sector) {
            skipped.push(agent);
            continue;
        }
        for variant in variants {
            for &seed in seeds {
                runs.push(RunSpec {
                    agent,
                    seed,
                    variant: variant.clone(),
                    sector,
                });
            }
        }
    }
    (runs, skipped)
}

/// Parse `cautious,reckless,...`.
pub fn parse_agents(s: &str) -> Result<Vec<Agent>, String> {
    let mut out = Vec::new();
    for a in s.split(',').filter(|a| !a.trim().is_empty()) {
        let a = Agent::parse(a)?;
        if !out.contains(&a) {
            out.push(a);
        }
    }
    if out.is_empty() {
        return Err("--agents: none given".into());
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tunables::{Axis, variants};

    #[test]
    fn seeds_parse_like_rust_ranges() {
        assert_eq!(parse_seeds("1..4").expect("range"), [1, 2, 3]);
        assert_eq!(parse_seeds("1..=4").expect("incl"), [1, 2, 3, 4]);
        assert_eq!(parse_seeds("7").expect("one"), [7]);
        assert_eq!(
            parse_seeds("1..=3, 9,2,20..22").expect("mix"),
            [1, 2, 3, 9, 20, 21]
        );
        assert_eq!(parse_seeds("1..=200").expect("200").len(), 200);
        for bad in ["", "x", "5..5", "3..1", "1..x", ","] {
            assert!(parse_seeds(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn agents_parse() {
        assert_eq!(
            parse_agents("cautious, reckless,waypoint_pilot,cautious").expect("three"),
            [Agent::Cautious, Agent::Reckless, Agent::WaypointPilot]
        );
        assert!(parse_agents("cautious,nobody").is_err());
        assert_eq!(parse_agents("navigator").expect("one"), [Agent::Navigator]);
        assert!(Agent::Navigator.is_fair() && !Agent::Navigator.flies_route());
        assert!(parse_agents("").is_err());
        assert!(Agent::Completionist.plays(SectorKind::Generated));
        assert!(Agent::Cautious.plays(SectorKind::Generated));
        assert!(Agent::Cautious.plays(SectorKind::Test));
        assert_eq!(SectorKind::parse("generated"), Ok(SectorKind::Generated));
        assert_eq!(SectorKind::parse("generated:0"), Ok(SectorKind::Generated));
        assert_eq!(
            SectorKind::parse("generated:2"),
            Ok(SectorKind::GeneratedAt(2))
        );
        assert!(SectorKind::parse("generated:x").is_err());
        assert_eq!(
            SectorKind::GeneratedAt(2).dive_override(5).as_deref(),
            Some("(sector: Generated(campaign: Some(5), index: 2, retries: 16))")
        );
        assert!(SectorKind::parse("random").is_err());
    }

    #[test]
    fn matrix_expansion() {
        let base = |_: &str| Ok("(sound_speed_mps: 90.0, courant: 0.8)".to_string());
        let vars =
            variants(&[Axis::parse("speed=60,90,120").expect("axis")], &base).expect("variants");
        let agents = [Agent::Cautious, Agent::Reckless, Agent::Completionist];
        let (runs, skipped) = expand(&agents, &vars, &[1, 2], SectorKind::Test);
        assert_eq!(runs.len(), 3 * 3 * 2);
        assert!(skipped.is_empty());
        assert_eq!(runs[0].id(), "cautious_speed60_s0001");
        assert_eq!(runs[1].id(), "cautious_speed60_s0002");
        assert_eq!(runs[2].id(), "cautious_speed90_s0001");
        assert_eq!(runs[17].id(), "completionist_speed120_s0002");
        let ids: std::collections::BTreeSet<String> = runs.iter().map(RunSpec::id).collect();
        assert_eq!(ids.len(), runs.len(), "ids are unique");
        assert!(runs[0].tunables()["wave"].contains("sound_speed_mps: 60.0"));
        assert!(!runs[0].tunables().contains_key("dive"));

        let (runs, skipped) = expand(&agents, &vars, &[5], SectorKind::Generated);
        assert!(skipped.is_empty());
        assert_eq!(runs.len(), 9);
        assert_eq!(runs[0].id(), "cautious_speed60_gen_s0005");
        assert_eq!(
            runs[0].tunables()["dive"],
            "(sector: Generated(campaign: Some(5), index: 0, retries: 16))"
        );
    }
}
