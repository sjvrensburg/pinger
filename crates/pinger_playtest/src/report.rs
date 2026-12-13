//! The Markdown report of a playtest matrix: the GDD section 12 proxies per
//! agent and tunable variant with 95 % confidence intervals (Wilson for
//! rates, a seeded bootstrap for means and medians), the variant
//! comparisons, causes of death, ping use, resource margins, and the worst
//! replays to watch.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use crate::matrix::Agent;
use crate::metrics::C2Verdict;
use crate::run::RunRecord;
use crate::stats::{Estimate, Rate, Stat, bootstrap};

/// Worst replays listed per agent.
pub const WORST_PER_AGENT: usize = 5;

/// Video speed in the replay commands (game seconds per video second).
pub const VIDEO_SPEED: u32 = 16;

/// What the report says about how the matrix was run.
#[derive(Debug, Clone, Default)]
pub struct ReportMeta {
    /// Title line suffix (e.g. the date).
    pub title: String,
    /// The command line that made the runs.
    pub command: String,
    /// The output directory, as the replay commands should name it.
    pub out_dir: String,
    /// The sector kind.
    pub sector: String,
    /// Variant labels in matrix order (others follow, sorted).
    pub variants: Vec<String>,
    /// Agents asked for that cannot play the sector, with the reason.
    pub skipped: Vec<(String, String)>,
    /// Timing, if known.
    pub timing: Option<Timing>,
}

/// Wall-clock timing of the runs (not part of any run record).
#[derive(Debug, Clone, Default)]
pub struct Timing {
    /// Games at once.
    pub jobs: usize,
    /// Wall-clock seconds of the whole batch.
    pub batch_wall_s: f64,
    /// Runs played in the batch.
    pub batch_runs: usize,
    /// Wall-clock seconds per run id (bot run + summary).
    pub run_wall_s: BTreeMap<String, f64>,
}

/// Natural order of variant labels: numbers compare as numbers.
fn natural_key(s: &str) -> Vec<(String, f64)> {
    let mut out = Vec::new();
    let mut text = String::new();
    let mut num = String::new();
    for c in s.chars() {
        if c.is_ascii_digit() || (c == '.' && !num.is_empty()) {
            num.push(c);
        } else {
            if !num.is_empty() {
                out.push((std::mem::take(&mut text), num.parse().unwrap_or(0.0)));
                num.clear();
            }
            text.push(c);
        }
    }
    out.push((text, num.parse().unwrap_or(-1.0)));
    out
}

fn pct(x: f64) -> String {
    format!("{:.0} %", x * 100.0)
}

fn rate_cell(r: &Rate) -> String {
    if r.n == 0 {
        return "–".into();
    }
    format!(
        "{} ({}/{}) [{}–{}]",
        pct(r.p()),
        r.k,
        r.n,
        (r.lo * 100.0).round(),
        (r.hi * 100.0).round()
    )
}

fn est_cell(e: Option<Estimate>, decimals: usize, unit: &str) -> String {
    match e {
        None => "–".into(),
        Some(e) => format!(
            "{:.d$}{unit} [{:.d$}–{:.d$}] (n {})",
            e.value,
            e.lo,
            e.hi,
            e.n,
            d = decimals
        ),
    }
}

/// The runs of one agent and variant.
struct Group<'a> {
    agent: String,
    variant: String,
    runs: Vec<&'a RunRecord>,
}

impl Group<'_> {
    fn label(&self, what: &str) -> String {
        format!("{}/{}/{what}", self.agent, self.variant)
    }

    fn rate(&self, f: impl Fn(&RunRecord) -> Option<bool>) -> Rate {
        let xs: Vec<bool> = self.runs.iter().filter_map(|r| f(r)).collect();
        Rate::new(xs.iter().filter(|b| **b).count(), xs.len())
    }

    fn values(&self, f: impl Fn(&RunRecord) -> Option<f64>) -> Vec<f64> {
        self.runs.iter().filter_map(|r| f(r)).collect()
    }

    fn est(
        &self,
        what: &str,
        stat: Stat,
        f: impl Fn(&RunRecord) -> Option<f64>,
    ) -> Option<Estimate> {
        bootstrap(&self.values(f), stat, &self.label(what))
    }

    fn with_metrics(&self) -> usize {
        self.runs.iter().filter(|r| r.metrics.is_some()).count()
    }
}

/// The proxies a group is compared on: (name, rate or estimate).
enum Measure {
    Rate(Rate),
    Est(Option<Estimate>),
}

impl Measure {
    fn cell(&self) -> String {
        match self {
            Self::Rate(r) => rate_cell(r),
            Self::Est(e) => est_cell(*e, 1, ""),
        }
    }

    fn separated(&self, other: &Measure) -> bool {
        match (self, other) {
            (Self::Rate(a), Self::Rate(b)) => a.separated(b),
            (Self::Est(Some(a)), Self::Est(Some(b))) => a.separated(b),
            _ => false,
        }
    }
}

fn goal(r: &RunRecord) -> Option<bool> {
    Some(r.goal_met())
}

fn died(r: &RunRecord) -> Option<bool> {
    r.metrics.as_ref().map(|m| m.death_cause.is_some())
}

fn lost_over(r: &RunRecord) -> Option<bool> {
    r.metrics.as_ref().map(|m| m.lost_over_share)
}

fn lost_share(r: &RunRecord) -> Option<f64> {
    r.metrics
        .as_ref()
        .filter(|m| m.chambers_visited > 0)
        .map(|m| m.lost_share * 100.0)
}

fn off_latency(r: &RunRecord) -> Option<f64> {
    r.metrics.as_ref().and_then(|m| m.threat.systems_off_s)
}

/// The protocol's C2 verdict was `v` (dives with a threat cue).
fn c2_is(r: &RunRecord, v: C2Verdict) -> Option<bool> {
    r.metrics
        .as_ref()
        .and_then(|m| m.threat.verdict)
        .map(|x| x == v)
}

fn pings_per_min(r: &RunRecord) -> Option<f64> {
    r.metrics.as_ref().map(|m| m.pings_per_min())
}

fn dive_s(r: &RunRecord) -> Option<f64> {
    r.metrics.as_ref().map(|m| m.dive_s)
}

fn prey_time_share(r: &RunRecord) -> Option<f64> {
    r.metrics.as_ref().and_then(|m| m.hunts.prey_time_share())
}

/// Every hunt of the group's Listeners, and those on prey (P6-12).
fn prey_hunts(g: &Group) -> Rate {
    let (k, n) = g
        .runs
        .iter()
        .filter_map(|r| r.metrics.as_ref())
        .fold((0, 0), |(k, n), m| {
            (k + m.hunts.prey_hunts as usize, n + m.hunts.hunts as usize)
        });
    Rate::new(k, n)
}

fn measures(g: &Group) -> Vec<(&'static str, Measure)> {
    let drops_n: usize = g
        .runs
        .iter()
        .filter_map(|r| r.metrics.as_ref())
        .map(|m| m.drops_under_threat())
        .sum();
    let drops_k: usize = g
        .runs
        .iter()
        .filter_map(|r| r.metrics.as_ref())
        .map(|m| m.drops_shook())
        .sum();
    vec![
        ("goal met", Measure::Rate(g.rate(goal))),
        ("died", Measure::Rate(g.rate(died))),
        ("lost in > 20 % of rooms", Measure::Rate(g.rate(lost_over))),
        (
            "rooms lost, % (mean)",
            Measure::Est(g.est("lost_share", Stat::Mean, lost_share)),
        ),
        (
            "threat cue → systems-off, s (median)",
            Measure::Est(g.est("off_latency", Stat::Median, off_latency)),
        ),
        (
            "C2 met (quiet within 5 s, no ping; all off within 15 s)",
            Measure::Rate(g.rate(|r| c2_is(r, C2Verdict::Meets))),
        ),
        (
            "drops under threat that shook the Listener",
            Measure::Rate(Rate::new(drops_k, drops_n)),
        ),
        (
            "pings per minute (mean)",
            Measure::Est(g.est("pings_per_min", Stat::Mean, pings_per_min)),
        ),
        (
            "dive length, s (mean)",
            Measure::Est(g.est("dive_s", Stat::Mean, dive_s)),
        ),
        (
            "Listener engaged time on prey, % (mean)",
            Measure::Est(g.est("prey_time", Stat::Mean, |r| {
                prey_time_share(r).map(|x| 100.0 * x)
            })),
        ),
        (
            "Listener hunts on prey (pooled)",
            Measure::Rate(prey_hunts(g)),
        ),
        (
            "lowest battery, % (mean)",
            Measure::Est(g.est("battery_min", Stat::Mean, |r| {
                r.metrics
                    .as_ref()
                    .and_then(|m| m.resources)
                    .map(|x| f64::from(x.battery_min_pct))
            })),
        ),
        (
            "lowest hull, % (mean)",
            Measure::Est(g.est("hull_min", Stat::Mean, |r| {
                r.metrics
                    .as_ref()
                    .and_then(|m| m.resources)
                    .map(|x| f64::from(x.hull_min_pct))
            })),
        ),
    ]
}

/// Why a run is worth watching, and its rank key (smaller: worse).
fn badness(r: &RunRecord) -> ((bool, bool, bool, i64, i64, i64), String) {
    let m = r.metrics.as_ref();
    let hull = m
        .and_then(|m| m.resources)
        .map_or(f64::from(r.bot.hull_pct), |x| f64::from(x.hull_min_pct));
    let share = m.map_or(0.0, |m| m.lost_share);
    let key = (
        r.goal_met(),
        !r.died(),
        !m.is_some_and(|m| m.lost_over_share),
        (-share * 1000.0) as i64,
        (hull * 10.0) as i64,
        // Then the shortest dive: the earliest death.
        m.map_or(0, |m| (m.dive_s * 10.0) as i64),
    );
    let mut why = Vec::new();
    match (r.death_cause(), m) {
        (Some(c), Some(m)) => why.push(format!("lost: {c} at {:.0} s", m.dive_s)),
        _ if !r.goal_met() => why.push(format!("{} ({:.0} s)", r.bot.kind, r.bot.game_s)),
        _ => {}
    }
    if let Some(m) = m {
        if m.rooms_lost > 0 {
            why.push(format!(
                "{}/{} rooms lost",
                m.rooms_lost, m.chambers_visited
            ));
        }
        if m.impacts > 0 {
            why.push(format!("{} impacts", m.impacts));
        }
    }
    why.push(format!("hull min {hull:.0} %"));
    (key, why.join("; "))
}

/// Render the report of `records` (any order).
pub fn render(records: &[RunRecord], meta: &ReportMeta) -> String {
    let mut variants: Vec<String> = meta.variants.clone();
    let mut extra: Vec<String> = records
        .iter()
        .map(|r| r.variant.clone())
        .filter(|v| !variants.contains(v))
        .collect();
    extra.sort_by(|a, b| {
        natural_key(a)
            .partial_cmp(&natural_key(b))
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    extra.dedup();
    variants.extend(extra);
    let mut agents: Vec<String> = Agent::ALL
        .iter()
        .map(|a| a.name().to_string())
        .filter(|a| records.iter().any(|r| &r.agent == a))
        .collect();
    for r in records {
        if !agents.contains(&r.agent) {
            agents.push(r.agent.clone());
        }
    }
    let mut groups: Vec<Group> = Vec::new();
    for a in &agents {
        for v in &variants {
            let mut runs: Vec<&RunRecord> = records
                .iter()
                .filter(|r| &r.agent == a && &r.variant == v)
                .collect();
            if runs.is_empty() {
                continue;
            }
            runs.sort_by_key(|r| r.seed);
            groups.push(Group {
                agent: a.clone(),
                variant: v.clone(),
                runs,
            });
        }
    }

    let mut o = String::new();
    let seeds: std::collections::BTreeSet<u64> = records.iter().map(|r| r.seed).collect();
    let _ = writeln!(o, "# Automated playtest report{}\n", meta.title);
    let _ = writeln!(
        o,
        "Made by `pinger-playtest` (P6-10). **Bots, not people**: these are proxies for the GDD \
         section 12 criteria, to compare tunable variants and to find replays worth watching. \
         Fear and tension are judged by human playtesters only (P6-08)."
    );
    let _ = writeln!(o);
    if !meta.command.is_empty() {
        let _ = writeln!(o, "```text\n{}\n```\n", meta.command);
    }
    let _ = writeln!(
        o,
        "* **Runs:** {} ({} agents × {} variants × {} seeds), sector `{}`.",
        records.len(),
        agents.len(),
        variants.len(),
        seeds.len(),
        meta.sector
    );
    let _ = writeln!(
        o,
        "* **Agents:** {}.",
        agents
            .iter()
            .map(|a| {
                let oracle = records
                    .iter()
                    .any(|r| &r.agent == a && r.channel == "oracle");
                if oracle {
                    format!("`{a}` (oracle: a playability reference, not a fair player)")
                } else {
                    format!("`{a}`")
                }
            })
            .collect::<Vec<_>>()
            .join(", ")
    );
    for (a, why) in &meta.skipped {
        let _ = writeln!(o, "* **Skipped:** `{a}`: {why}");
    }
    let errors = records.iter().filter(|r| !r.errors.is_empty()).count();
    let diverged = records
        .iter()
        .filter(|r| r.replay_ok == Some(false))
        .count();
    let _ = writeln!(
        o,
        "* **Data:** {} runs with a summary; {errors} with errors; {diverged} replays diverged \
         when summarised.",
        records.iter().filter(|r| r.metrics.is_some()).count()
    );
    let _ = writeln!(
        o,
        "* Intervals are 95 %: Wilson for rates, a seeded percentile bootstrap (2000 resamples) \
         for means and medians. `–`: no data.\n"
    );

    // Headline.
    let _ = writeln!(o, "## Headline\n");
    let _ = writeln!(
        o,
        "| agent | variant | runs | goal met | died | lost in > 20 % of rooms | cue → systems-off (median s) | C2 met | drops that shook the Listener |"
    );
    let _ = writeln!(o, "|---|---|---|---|---|---|---|---|---|");
    for g in &groups {
        let m = measures(g);
        let _ = writeln!(
            o,
            "| {} | {} | {} | {} | {} | {} | {} | {} | {} |",
            g.agent,
            g.variant,
            g.runs.len(),
            m[0].1.cell(),
            m[1].1.cell(),
            m[2].1.cell(),
            m[4].1.cell(),
            m[5].1.cell(),
            m[6].1.cell()
        );
    }
    let _ = writeln!(o);

    // Criterion 1.
    let _ = writeln!(
        o,
        "## GDD 12, criterion 1: navigating without getting lost\n\n\
         A chamber is lost when it was re-entered 3 times in a row without progress, or held more \
         than 3× the median chamber time (P6-05, Q172). A dive is flagged when more than 20 % of \
         its visited chambers are lost.\n"
    );
    let _ = writeln!(
        o,
        "| agent | variant | dives | flagged (> 20 % lost) | rooms lost, % (mean) | chambers visited (mean) | impacts (mean) |"
    );
    let _ = writeln!(o, "|---|---|---|---|---|---|---|");
    for g in &groups {
        let visited = g.est("visited", Stat::Mean, |r| {
            r.metrics.as_ref().map(|m| f64::from(m.chambers_visited))
        });
        let impacts = g.est("impacts", Stat::Mean, |r| {
            r.metrics.as_ref().map(|m| f64::from(m.impacts))
        });
        let _ = writeln!(
            o,
            "| {} | {} | {} | {} | {} | {} | {} |",
            g.agent,
            g.variant,
            g.with_metrics(),
            rate_cell(&g.rate(lost_over)),
            est_cell(g.est("lost_share", Stat::Mean, lost_share), 1, ""),
            est_cell(visited, 1, ""),
            est_cell(impacts, 1, "")
        );
    }
    let _ = writeln!(o);

    // Criterion 2.
    let _ = writeln!(
        o,
        "## GDD 12, criterion 2: going dark on an unfamiliar signature\n\n\
         The first threat cue is the onset of the first `latcher.scrape` or `listener.presence` \
         heard; systems-off is the first tick from then on with the thrusters idle and the \
         scrubber off. **C2 met** as in the human protocol (P6-06, section 5.5): within 5 s no \
         ping and a quieting change, within 15 s systems-off (already quiet: stays quiet, no \
         ping for 10 s); partly: some quieting within 15 s; misses: none (Q181).\n"
    );
    let _ = writeln!(
        o,
        "| agent | variant | dives with a cue | first cue at, s (median) | cue → systems-off, s (median) | meets | partly | misses | never off | pings within 5 s (mean) | first cue (most common) |"
    );
    let _ = writeln!(o, "|---|---|---|---|---|---|---|---|---|---|---|");
    for g in &groups {
        let with_cue: Vec<&&RunRecord> = g
            .runs
            .iter()
            .filter(|r| {
                r.metrics
                    .as_ref()
                    .is_some_and(|m| m.threat.first_cue_s.is_some())
            })
            .collect();
        let never = with_cue
            .iter()
            .filter(|r| {
                r.metrics
                    .as_ref()
                    .is_some_and(|m| m.threat.systems_off_s.is_none())
            })
            .count();
        let mut sigs: BTreeMap<&str, usize> = BTreeMap::new();
        for r in &with_cue {
            if let Some(s) = r
                .metrics
                .as_ref()
                .and_then(|m| m.threat.signature.as_deref())
            {
                *sigs.entry(s).or_default() += 1;
            }
        }
        let top = sigs
            .iter()
            .max_by_key(|(s, n)| (**n, std::cmp::Reverse(**s)))
            .map_or("–".to_string(), |(s, n)| format!("`{s}` ({n})"));
        let _ = writeln!(
            o,
            "| {} | {} | {} | {} | {} | {} | {} | {} | {} | {} | {} |",
            g.agent,
            g.variant,
            with_cue.len(),
            est_cell(
                g.est("first_cue", Stat::Median, |r| r
                    .metrics
                    .as_ref()
                    .and_then(|m| m.threat.first_cue_s)),
                0,
                ""
            ),
            est_cell(g.est("off_latency", Stat::Median, off_latency), 1, ""),
            rate_cell(&g.rate(|r| c2_is(r, C2Verdict::Meets))),
            rate_cell(&g.rate(|r| c2_is(r, C2Verdict::Partly))),
            rate_cell(&g.rate(|r| c2_is(r, C2Verdict::Misses))),
            never,
            est_cell(
                g.est("pings_after", Stat::Mean, |r| r
                    .metrics
                    .as_ref()
                    .filter(|m| m.threat.first_cue_s.is_some())
                    .map(|m| f64::from(m.threat.pings_after_cue))),
                1,
                ""
            ),
            top
        );
    }
    let _ = writeln!(o);

    // Criterion 3.
    let _ = writeln!(
        o,
        "## GDD 12, criterion 3: the thermocline drop\n\n\
         As in the human protocol (P6-06): a drop is a downward thermocline crossing with a \
         flood or negative trim in the 30 s before it, made while a Listener investigates or \
         hunts the sub, not prey (or within 30 s of a `listener.presence` cue): \"under \
         threat\". It shook the Listener when, within 60 s, the Listener gave up or turned to \
         prey, with no attack, and the dive went on. \"Silent\": thrusters idle at the \
         crossing (Q182).\n"
    );
    let _ = writeln!(
        o,
        "| agent | variant | dives with a drop under threat | flooded crossings | under threat | silent (of those) | shook the Listener (of those under threat) |"
    );
    let _ = writeln!(o, "|---|---|---|---|---|---|---|");
    for g in &groups {
        let ms: Vec<_> = g.runs.iter().filter_map(|r| r.metrics.as_ref()).collect();
        let with = ms.iter().filter(|m| m.drops_under_threat() > 0).count();
        let drops: usize = ms.iter().map(|m| m.drops.len()).sum();
        let under: usize = ms.iter().map(|m| m.drops_under_threat()).sum();
        let silent: usize = ms
            .iter()
            .flat_map(|m| &m.drops)
            .filter(|d| d.under_threat && d.silent)
            .count();
        let shook: usize = ms.iter().map(|m| m.drops_shook()).sum();
        let _ = writeln!(
            o,
            "| {} | {} | {} | {} | {} | {} | {} |",
            g.agent,
            g.variant,
            rate_cell(&Rate::new(with, ms.len())),
            drops,
            under,
            silent,
            rate_cell(&Rate::new(shook, under))
        );
    }
    let _ = writeln!(o);
    let _ = writeln!(
        o,
        "## GDD 12, criterion 4: sonar described in visual and auditory terms\n\n\
         Not measurable by bots: human playtests only (P6-06, P6-08).\n"
    );

    // Completion and death.
    let mut causes: Vec<String> = records
        .iter()
        .filter_map(|r| r.death_cause().map(str::to_owned))
        .collect();
    causes.sort();
    causes.dedup();
    let mut verdicts: Vec<String> = records
        .iter()
        .filter(|r| !r.goal_met())
        .map(|r| r.bot.kind.clone())
        .collect();
    verdicts.sort();
    verdicts.dedup();
    let _ = writeln!(
        o,
        "## Completion and causes of death\n\n\
         Goal: the route flown alive (fair bots), every recorder recovered and extracted \
         (completionist). Bot verdicts of the runs that missed it are the runner's (a stall or \
         timeout is the bot's failure, not the game's).\n"
    );
    let mut header = "| agent | variant | goal met | extracted |".to_string();
    let mut rule = "|---|---|---|---|".to_string();
    for c in &causes {
        let _ = write!(header, " death: {c} |");
        rule.push_str("---|");
    }
    for v in &verdicts {
        let _ = write!(header, " bot: {v} |");
        rule.push_str("---|");
    }
    let _ = writeln!(o, "{header}\n{rule}");
    for g in &groups {
        let mut row = format!(
            "| {} | {} | {} | {} |",
            g.agent,
            g.variant,
            rate_cell(&g.rate(goal)),
            rate_cell(&g.rate(|r| r.metrics.as_ref().map(|m| m.extracted)))
        );
        for c in &causes {
            let n = g.runs.iter().filter(|r| r.death_cause() == Some(c)).count();
            let _ = write!(row, " {n} |");
        }
        for v in &verdicts {
            let n = g
                .runs
                .iter()
                .filter(|r| !r.goal_met() && &r.bot.kind == v)
                .count();
            let _ = write!(row, " {n} |");
        }
        let _ = writeln!(o, "{row}");
    }
    let _ = writeln!(o);

    // Pings.
    let _ = writeln!(
        o,
        "## Ping usage by kind\n\nPer dive (means); pings that reached the water.\n"
    );
    let _ = writeln!(
        o,
        "| agent | variant | tick | sweep | pulse | refused (dry clicks) | per minute |"
    );
    let _ = writeln!(o, "|---|---|---|---|---|---|---|");
    for g in &groups {
        let per = |what: &str, f: fn(&crate::metrics::PingUse) -> u32| {
            est_cell(
                g.est(what, Stat::Mean, |r| {
                    r.metrics.as_ref().map(|m| f64::from(f(&m.pings)))
                }),
                1,
                "",
            )
        };
        let _ = writeln!(
            o,
            "| {} | {} | {} | {} | {} | {} | {} |",
            g.agent,
            g.variant,
            per("tick", |p| p.tick),
            per("sweep", |p| p.sweep),
            per("pulse", |p| p.pulse),
            per("dry", |p| p.dry_clicks),
            est_cell(g.est("pings_per_min", Stat::Mean, pings_per_min), 2, "")
        );
    }
    let _ = writeln!(o);

    // The Listener's quarry (P6-12).
    let _ = writeln!(
        o,
        "## The Listener's quarry\n\nWhat the Listeners went after (P6-12): time investigating or \
         hunting per dive and the share of it on prey (means), hunts on prey (pooled over the \
         group's dives), prey caught per dive (mean), and the dive length (mean, the survival \
         time of the dives that died).\n"
    );
    let _ = writeln!(
        o,
        "| agent | variant | engaged, s | on prey, % | hunts on prey | prey caught | dive length, s |"
    );
    let _ = writeln!(o, "|---|---|---|---|---|---|---|");
    for g in &groups {
        let hunts = |what: &str, f: fn(&crate::metrics::HuntTrace) -> f64| {
            g.est(what, Stat::Mean, |r| {
                r.metrics.as_ref().map(|m| f(&m.hunts))
            })
        };
        let _ = writeln!(
            o,
            "| {} | {} | {} | {} | {} | {} | {} |",
            g.agent,
            g.variant,
            est_cell(hunts("engaged_s", |h| h.engaged_s), 0, ""),
            est_cell(
                g.est("prey_time", Stat::Mean, |r| prey_time_share(r)
                    .map(|x| 100.0 * x)),
                0,
                ""
            ),
            rate_cell(&prey_hunts(g)),
            est_cell(hunts("catches", |h| f64::from(h.catches)), 1, ""),
            est_cell(g.est("dive_s", Stat::Mean, dive_s), 0, ""),
        );
    }
    let _ = writeln!(o);

    // Resources.
    let _ = writeln!(
        o,
        "## Resource margins\n\nThe worst level each consumable reached in the dive (means, %), and the dive length.\n"
    );
    let _ = writeln!(
        o,
        "| agent | variant | battery (lowest) | O2 (lowest) | CO2 (highest) | hull (lowest) | dive length, s |"
    );
    let _ = writeln!(o, "|---|---|---|---|---|---|---|");
    for g in &groups {
        let res =
            |what: &str,
             d: usize,
             f: fn(&pinger_agent_protocol::telemetry::ResourceTrace) -> f32| {
                est_cell(
                    g.est(what, Stat::Mean, |r| {
                        r.metrics
                            .as_ref()
                            .and_then(|m| m.resources)
                            .map(|x| f64::from(f(&x)))
                    }),
                    d,
                    "",
                )
            };
        let _ = writeln!(
            o,
            "| {} | {} | {} | {} | {} | {} | {} |",
            g.agent,
            g.variant,
            res("battery_min", 1, |x| x.battery_min_pct),
            res("o2_min", 1, |x| x.o2_min_pct),
            res("co2_max", 2, |x| x.co2_max_pct),
            res("hull_min", 0, |x| x.hull_min_pct),
            est_cell(
                g.est("dive_s", Stat::Mean, |r| r
                    .metrics
                    .as_ref()
                    .map(|m| m.dive_s)),
                0,
                ""
            )
        );
    }
    let _ = writeln!(o);

    // Variant comparisons.
    let _ = writeln!(
        o,
        "## Variant comparisons\n\nPer agent, the measures whose intervals do not overlap between \
         two variants (a difference worth a look, not a significance test).\n"
    );
    let mut any = false;
    for a in &agents {
        let mine: Vec<&Group> = groups.iter().filter(|g| &g.agent == a).collect();
        if mine.len() < 2 {
            continue;
        }
        let ms: Vec<Vec<(&str, Measure)>> = mine.iter().map(|g| measures(g)).collect();
        let pairs: Vec<(usize, usize)> = (0..mine.len())
            .flat_map(|i| (i + 1..mine.len()).map(move |j| (i, j)))
            .collect();
        for (k, (name, _)) in ms[0].iter().enumerate() {
            for &(i, j) in &pairs {
                let (x, y) = (&ms[i][k].1, &ms[j][k].1);
                if x.separated(y) {
                    any = true;
                    let _ = writeln!(
                        o,
                        "* `{a}`, {name}: {} {} vs {} {}",
                        mine[i].variant,
                        x.cell(),
                        mine[j].variant,
                        y.cell()
                    );
                }
            }
        }
    }
    if !any {
        let _ = writeln!(o, "No measure separates two variants at this sample size.");
    }
    let _ = writeln!(o);

    // Worst replays.
    let _ = writeln!(
        o,
        "## Worst replays to watch\n\nPer agent, up to {WORST_PER_AGENT}: missed goal first, then \
         deaths, lost rooms, lowest hull. Render one with the command beside it (needs a GPU and \
         ffmpeg), or open it with `pinger --replay FILE`.\n"
    );
    for a in &agents {
        let mut mine: Vec<(_, String, &RunRecord)> = records
            .iter()
            .filter(|r| &r.agent == a && r.replay.is_some())
            .map(|r| {
                let (k, why) = badness(r);
                (k, why, r)
            })
            .collect();
        mine.sort_by(|x, y| x.0.cmp(&y.0).then_with(|| x.2.id.cmp(&y.2.id)));
        let _ = writeln!(o, "### {a}\n");
        if mine.is_empty() {
            let _ = writeln!(o, "No replays.\n");
            continue;
        }
        let _ = writeln!(o, "| run | variant | seed | why | render |");
        let _ = writeln!(o, "|---|---|---|---|---|");
        for (_, why, r) in mine.into_iter().take(WORST_PER_AGENT) {
            let replay = r.replay.as_deref().unwrap_or_default();
            let path = if meta.out_dir.is_empty() || std::path::Path::new(replay).is_absolute() {
                replay.to_string()
            } else {
                format!("{}/{replay}", meta.out_dir.trim_end_matches('/'))
            };
            let _ = writeln!(
                o,
                "| `{}` | {} | {} | {} | `scripts/replay-video.sh {path} {}.mp4 {VIDEO_SPEED}` |",
                r.id, r.variant, r.seed, why, r.id
            );
        }
        let _ = writeln!(o);
    }

    // Problems.
    if errors > 0 {
        let _ = writeln!(o, "## Runs with errors\n");
        for r in records.iter().filter(|r| !r.errors.is_empty()) {
            let _ = writeln!(o, "* `{}`: {}", r.id, r.errors.join("; "));
        }
        let _ = writeln!(o);
    }

    // Timing.
    if let Some(t) = &meta.timing {
        let _ = writeln!(o, "## Timing\n");
        let walls: Vec<f64> = records
            .iter()
            .filter_map(|r| t.run_wall_s.get(&r.id).copied())
            .collect();
        let total: f64 = walls.iter().sum();
        if t.batch_runs > 0 {
            let _ = writeln!(
                o,
                "* This batch: {} runs in {:.1} min wall-clock with {} games at once.",
                t.batch_runs,
                t.batch_wall_s / 60.0,
                t.jobs
            );
        }
        if !walls.is_empty() {
            let _ = writeln!(
                o,
                "* Per run (bot dive + summary re-run): mean {:.0} s, total {:.1} CPU-ish min over {} runs.",
                total / walls.len() as f64,
                total / 60.0,
                walls.len()
            );
            for a in &agents {
                let w: Vec<f64> = records
                    .iter()
                    .filter(|r| &r.agent == a)
                    .filter_map(|r| t.run_wall_s.get(&r.id).copied())
                    .collect();
                if let Some(m) = crate::stats::mean(&w) {
                    let _ = writeln!(o, "  * `{a}`: mean {m:.0} s per run ({} runs)", w.len());
                }
            }
            let per_run = total / walls.len() as f64;
            let jobs = t.jobs.max(1) as f64;
            let full = 450.0 * per_run / jobs;
            let _ = writeln!(
                o,
                "* Estimate for the acceptance matrix (3 agents × 3 speeds × 50 seeds = 450 runs) at \
                 {} games at once and this machine's load: about {:.1} h.",
                t.jobs,
                full / 3600.0
            );
        }
        let _ = writeln!(o);
    }
    o
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::metrics::{DiveMetrics, DropEvent, PingUse, ThreatResponse};
    use crate::run::{BotOutcome, RUN_FORMAT, RUN_VERSION};
    use pinger_agent_protocol::telemetry::{DiveTelemetryOutcome, ResourceTrace};

    fn record(agent: &str, variant: &str, seed: u64, goal: bool, death: Option<&str>) -> RunRecord {
        let id = format!("{agent}_{}_s{seed:04}", variant.replace('=', ""));
        RunRecord {
            format: RUN_FORMAT.into(),
            version: RUN_VERSION,
            id: id.clone(),
            agent: agent.into(),
            seed,
            variant: variant.into(),
            settings: vec![],
            sector: "test".into(),
            channel: if agent == "completionist" {
                "oracle"
            } else {
                "fair"
            }
            .into(),
            bot: BotOutcome {
                kind: if goal { "completed" } else { "policy_failed" }.into(),
                detail: String::new(),
                goal_met: goal,
                game_s: 400.0,
                requests: 100,
                pings_requested: [10, 2, 0],
                pings_refused: 0,
                impacts: 1,
                hull_pct: if death.is_some() { 0.0 } else { 90.0 },
                progress: 1.0,
                stats: serde_json::Value::Null,
            },
            replay: Some(format!("replays/{id}.pingrec")),
            summary: Some(format!("summaries/{id}.json")),
            replay_ok: Some(true),
            checksum: None,
            metrics: Some(DiveMetrics {
                outcome: if death.is_some() {
                    DiveTelemetryOutcome::Lost
                } else {
                    DiveTelemetryOutcome::Unfinished
                },
                death_cause: death.map(str::to_owned),
                dive_s: 400.0 + seed as f64,
                chambers_visited: 4,
                rooms_lost: u32::from(seed.is_multiple_of(3)),
                lost_share: if seed.is_multiple_of(3) { 0.25 } else { 0.0 },
                lost_over_share: seed.is_multiple_of(3),
                pings: PingUse {
                    tick: 10,
                    sweep: 2,
                    pulse: 0,
                    dry_clicks: 0,
                },
                impacts: 1,
                threat: ThreatResponse {
                    first_cue_s: Some(100.0),
                    signature: Some("listener.presence".into()),
                    systems_off_s: (agent == "cautious").then_some(2.0 + seed as f64 * 0.1),
                    first_quieting_s: (agent == "cautious").then_some(1.0),
                    quiet_at_cue: false,
                    pings_after_cue: 0,
                    verdict: Some(if agent == "cautious" {
                        C2Verdict::Meets
                    } else {
                        C2Verdict::Misses
                    }),
                },
                drops: if agent == "cautious" {
                    vec![DropEvent {
                        at_s: 150.0,
                        thermocline_m: 3100.0,
                        under_threat: true,
                        shook: seed.is_multiple_of(2),
                        silent: true,
                    }]
                } else {
                    vec![]
                },
                resources: Some(ResourceTrace::new(80.0, 90.0, 1.0, 90.0)),
                recorders_recovered: 0,
                recorders_total: 3,
                extracted: false,
                hunts: Default::default(),
            }),
            errors: vec![],
        }
    }

    fn synthetic() -> Vec<RunRecord> {
        let mut v = Vec::new();
        for seed in 1..=10 {
            v.push(record("cautious", "speed=60", seed, true, None));
            v.push(record(
                "cautious",
                "speed=120",
                seed,
                seed > 8,
                (seed <= 8).then_some("listener"),
            ));
            v.push(record(
                "reckless",
                "speed=60",
                seed,
                false,
                Some("hull_breached"),
            ));
            v.push(record(
                "reckless",
                "speed=120",
                seed,
                seed == 1,
                (seed != 1).then_some("listener"),
            ));
        }
        v
    }

    #[test]
    fn report_renders_every_section() {
        let mut timing = Timing {
            jobs: 4,
            batch_wall_s: 600.0,
            batch_runs: 40,
            ..Timing::default()
        };
        for r in synthetic() {
            timing.run_wall_s.insert(r.id.clone(), 60.0);
        }
        let meta = ReportMeta {
            title: " (test)".into(),
            command: "pinger-playtest --agents cautious,reckless".into(),
            out_dir: "playtest_logs/x".into(),
            sector: "test".into(),
            variants: vec![],
            skipped: vec![("waypoint_pilot".into(), "no briefing".into())],
            timing: Some(timing),
        };
        let text = render(&synthetic(), &meta);
        for needle in [
            "# Automated playtest report (test)",
            "## Headline",
            "criterion 1",
            "criterion 2",
            "criterion 3",
            "criterion 4",
            "## Completion and causes of death",
            "## Ping usage by kind",
            "## The Listener's quarry",
            "## Resource margins",
            "## Variant comparisons",
            "## Worst replays to watch",
            "### cautious",
            "### reckless",
            "## Timing",
            "**Skipped:** `waypoint_pilot`",
            "death: listener",
            "death: hull_breached",
            "scripts/replay-video.sh playtest_logs/x/replays/",
            "Runs:** 40 (2 agents × 2 variants × 10 seeds)",
        ] {
            assert!(text.contains(needle), "missing {needle:?}:\n{text}");
        }
        // Natural variant order: 60 before 120.
        let a = text.find("| cautious | speed=60 |").expect("60 row");
        let b = text.find("| cautious | speed=120 |").expect("120 row");
        assert!(a < b);
        // Goal met 100 % vs 20 %: the comparison flags it.
        assert!(
            text.contains("* `cautious`, goal met: speed=60 100 % (10/10)"),
            "{text}"
        );
        // Wilson cells.
        assert!(text.contains("100 % (10/10) [72–100]"), "{text}");
        // The cautious drops: 5 of 10 shook.
        assert!(text.contains("50 % (5/10)"), "{text}");
        // The worst cautious run is a death at speed=120 (not a goal).
        let worst = text.find("### cautious").expect("cautious");
        let row = &text[worst..];
        let first_row = row.lines().nth(4).expect("first row");
        assert!(
            first_row.contains("speed=120") && first_row.contains("lost: listener"),
            "{first_row}"
        );
        assert_eq!(
            row.lines()
                .skip(4)
                .take_while(|l| l.starts_with('|'))
                .count(),
            WORST_PER_AGENT
        );
        // Deterministic.
        assert_eq!(text, render(&synthetic(), &meta));
    }

    #[test]
    fn report_handles_no_data() {
        let mut r = record("cautious", "default", 1, false, None);
        r.metrics = None;
        r.replay = None;
        r.errors = vec!["starting pinger: not found".into()];
        let text = render(&[r], &ReportMeta::default());
        assert!(text.contains("## Runs with errors"));
        assert!(text.contains("No replays."));
        assert!(text.contains("| cautious | default | 1 |"));
    }
}
