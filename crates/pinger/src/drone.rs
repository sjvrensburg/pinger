//! The air drone (Q326): the one spare bottle of oxygen, brought by a slow,
//! loud drone.
//!
//! User decision (2026-12-23, after the lead's fourth dive): the sub has one
//! life, and Moss has one bottle of air for the whole campaign. The pilot
//! calls it over the link from wherever the sub is ([`PilotAction::CallAir`]).
//!
//! * **The call** is taken with a bottle left, the link up and the O2 gauge
//!   under `below_pct` (75 %: a nearly full sub cannot waste it).
//! * **The way.** `launch_s` later the drone goes in where the dive started
//!   and runs along the charted passages ([`route`]) at `speed_mps` (faster
//!   on a long way: it takes `longest_s` at most) towards where the sub was
//!   **when it called**. It stops `stop_short_m` before
//!   that, by its own way: near, not on top of the sub.
//! * **The noise.** Its motor ([`EmissionKind::AirDrone`], `motor`) is heard
//!   from wherever it is, by the sub's hydrophone and by the Listener, which
//!   comes to look. So the pilot chooses where the noise goes, and may leave
//!   and come back for the bottle.
//! * **The bottle.** Once there the drone waits with a faint idle
//!   (`waiting`), and Moss's legs lead to it ([`crate::perception::guidance`]).
//!   The arm takes it like a recorder ([`crate::recorders`]): `air_pct` (50 %
//!   of the supply, ten minutes) is aboard, and the drone is spent. It feeds
//!   the cabin over a minute (`resources.ron` `o2_refill_pct_per_min`, Q355).
//!
//! The drone is not a creature's prey and nothing can break it. It is part of
//! [`RecorderState`](crate::recorders::RecorderState), which steps and hashes
//! it. `CampaignRun::bottle_used` is set by the call.
//!
//! [`PilotAction::CallAir`]: pinger_agent_protocol::PilotAction::CallAir

use pinger_core::units::FIXED_TICK_HZ;
use pinger_core::{Band, Emission, EmissionKind, StableHasher, TrenchPos};
use pinger_fauna::nav::NavGraph;
use serde::{Deserialize, Serialize};

use crate::perception::guidance::way;
use crate::recorders::{distance, secs_to_ticks};

/// The drone (`recorders.ron` `drone`). See the [module docs](self).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DroneTuning {
    /// The bottle puts this much of the O2 supply back, percent `(0, 100]`.
    pub air_pct: f32,
    /// It can be called with the O2 gauge under this, percent `(0, 100]`.
    pub below_pct: f32,
    /// Seconds from the call until the drone is in the water (>= 0).
    pub launch_s: f32,
    /// Its speed, m/s (> 0).
    pub speed_mps: f32,
    /// The longest it takes from the call, seconds (above `launch_s`): on a
    /// way too long for `speed_mps` it runs faster. Ways in the generated
    /// sectors run from under 100 m to over 1000 m (half of them over 440 m),
    /// and Moss offers the bottle with six minutes of air left: at one speed
    /// slow enough to be heard coming, taking his offer could kill.
    pub longest_s: f32,
    /// It stops this far short of where the sub called, along its way,
    /// metres (>= 0).
    pub stop_short_m: f32,
    /// Its motor on the way.
    pub motor: HumSpec,
    /// Its idle while it waits.
    pub waiting: HumSpec,
}

/// A steady sound's level and band.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct HumSpec {
    /// Source level, dB at 1 m.
    pub level_db: f32,
    /// Band.
    pub band: Band,
}

impl Default for DroneTuning {
    fn default() -> Self {
        Self {
            air_pct: 50.0,
            below_pct: 75.0,
            launch_s: 15.0,
            speed_mps: 3.0,
            longest_s: 150.0,
            stop_short_m: 25.0,
            motor: HumSpec {
                level_db: 130.0,
                band: Band::Low,
            },
            waiting: HumSpec {
                level_db: 94.0,
                band: Band::High,
            },
        }
    }
}

impl DroneTuning {
    /// Reject values the rules cannot run with.
    pub fn validate(&self) -> Result<(), String> {
        for (name, v) in [("air_pct", self.air_pct), ("below_pct", self.below_pct)] {
            if !(v.is_finite() && v > 0.0 && v <= 100.0) {
                return Err(format!("drone.{name} {v} outside (0, 100]"));
            }
        }
        for (name, v, least) in [
            ("launch_s", self.launch_s, 0.0),
            ("speed_mps", self.speed_mps, 0.1),
            ("stop_short_m", self.stop_short_m, 0.0),
        ] {
            if !(v.is_finite() && (least..=600.0).contains(&v)) {
                return Err(format!("drone.{name} {v} outside [{least}, 600]"));
            }
        }
        if !(self.longest_s.is_finite() && self.longest_s >= self.launch_s + 1.0) {
            return Err(format!(
                "drone.longest_s {} must be over launch_s",
                self.longest_s
            ));
        }
        for (name, hum) in [("motor", self.motor), ("waiting", self.waiting)] {
            if !hum.level_db.is_finite() {
                return Err(format!("drone.{name}.level_db must be finite"));
            }
        }
        Ok(())
    }
}

/// The bottle and its drone.
#[derive(Debug, Clone, PartialEq, Default)]
pub enum Drone {
    /// There is no such thing (the rules before Q326).
    #[default]
    Off,
    /// On the surface, waiting for the call.
    Ready,
    /// Called: on its way.
    Coming {
        /// Its way, from where it goes in to where it stops.
        path: Vec<TrenchPos>,
        /// Ticks since the call.
        ticks: u64,
    },
    /// There, waiting for the arm.
    Waiting {
        /// Where.
        at: TrenchPos,
    },
    /// The bottle is used: there is no other.
    Spent,
}

impl Drone {
    /// Its speed along `path`, m/s: enough to be there in time.
    fn speed_mps(path: &[TrenchPos], tuning: &DroneTuning) -> f32 {
        tuning
            .speed_mps
            .max(length_m(path) / (tuning.longest_s - tuning.launch_s))
    }

    /// Metres run along `path` since it went in, `ticks` after the call.
    fn run_m(path: &[TrenchPos], ticks: u64, tuning: &DroneTuning) -> f32 {
        let run = ticks.saturating_sub(secs_to_ticks(tuning.launch_s));
        (run as f64 / FIXED_TICK_HZ * f64::from(Self::speed_mps(path, tuning))) as f32
    }

    /// Where it is in the water; `None` while it is not.
    pub fn pos(&self, tuning: &DroneTuning) -> Option<TrenchPos> {
        match self {
            Self::Coming { path, ticks } if *ticks >= secs_to_ticks(tuning.launch_s) => {
                point_along(path, Self::run_m(path, *ticks, tuning))
            }
            Self::Waiting { at } => Some(*at),
            _ => None,
        }
    }

    /// Where it waits, for the arm and for Moss's legs.
    pub fn waiting_at(&self) -> Option<TrenchPos> {
        match self {
            Self::Waiting { at } => Some(*at),
            _ => None,
        }
    }

    /// Seconds until it is there; `None` when it is not on its way.
    pub fn eta_s(&self, tuning: &DroneTuning) -> Option<f32> {
        let Self::Coming { path, ticks } = self else {
            return None;
        };
        let all = tuning.launch_s + length_m(path) / Self::speed_mps(path, tuning);
        Some((all - *ticks as f32 / FIXED_TICK_HZ as f32).max(0.0))
    }

    /// One tick. Returns `true` on the tick it arrives.
    pub fn step(&mut self, tuning: &DroneTuning) -> bool {
        let Self::Coming { path, ticks } = self else {
            return false;
        };
        *ticks += 1;
        if *ticks < secs_to_ticks(tuning.launch_s)
            || Self::run_m(path, *ticks, tuning) < length_m(path)
        {
            return false;
        }
        *self = path.last().map_or(Self::Spent, |&at| Self::Waiting { at });
        true
    }

    /// Its sound on `tick` (1-based): one tick of a continuous source.
    pub fn sound(&self, tick: u64, tuning: &DroneTuning) -> Option<Emission> {
        let spec = match self {
            Self::Coming { .. } => &tuning.motor,
            _ => &tuning.waiting,
        };
        Some(Emission {
            kind: EmissionKind::AirDrone,
            pos: self.pos(tuning)?,
            t: tick.saturating_sub(1) as f64 / FIXED_TICK_HZ,
            source_level_db: spec.level_db,
            band: spec.band,
            duration_s: (1.0 / FIXED_TICK_HZ) as f32,
            directivity: None,
        })
    }

    /// Into the checksum. Nothing under the rules before Q326, whose
    /// recordings then keep theirs.
    pub fn hash_into(&self, h: &mut StableHasher) {
        let point = |h: &mut StableHasher, p: &TrenchPos| {
            h.write_f32(p.x).write_f32(p.y).write_f32(p.z);
        };
        match self {
            Self::Off => {}
            Self::Ready => {
                h.write(&[1]);
            }
            Self::Coming { path, ticks } => {
                h.write(&[2]).write_u64(*ticks).write_u64(path.len() as u64);
                for p in path {
                    point(h, p);
                }
            }
            Self::Waiting { at } => {
                h.write(&[3]);
                point(h, at);
            }
            Self::Spent => {
                h.write(&[4]);
            }
        }
    }
}

/// The drone's way from `from`, where it goes in, towards a sub at `sub`:
/// straight if nothing is between them, else through the sector's passages
/// `nav`, and `stop_short_m` short of the sub. `clear` is
/// [`clear_way`](crate::perception::guidance::clear_way) with
/// room for the drone (`true`) or without. Never empty.
pub fn route(
    nav: &NavGraph,
    from: TrenchPos,
    sub: TrenchPos,
    stop_short_m: f32,
    clear: &dyn Fn(TrenchPos, TrenchPos, bool) -> bool,
) -> Vec<TrenchPos> {
    let mut path = vec![from];
    if clear(from, sub, true) {
        path.push(sub);
    } else {
        path.extend(way(nav, from, sub, clear).0);
    }
    path.dedup();
    shorten(&path, length_m(&path) - stop_short_m)
}

/// The first `keep_m` of `path` (its first point alone for none).
fn shorten(path: &[TrenchPos], keep_m: f32) -> Vec<TrenchPos> {
    let mut out: Vec<TrenchPos> = path.first().copied().into_iter().collect();
    let mut left = keep_m;
    for leg in path.windows(2) {
        let d = distance(leg[0], leg[1]);
        if left <= 0.0 {
            break;
        }
        out.push(if d <= left {
            leg[1]
        } else {
            lerp(leg[0], leg[1], left / d)
        });
        left -= d;
    }
    out
}

fn length_m(path: &[TrenchPos]) -> f32 {
    path.windows(2).map(|l| distance(l[0], l[1])).sum()
}

/// The point `run_m` along `path` (its last beyond the end).
fn point_along(path: &[TrenchPos], run_m: f32) -> Option<TrenchPos> {
    let mut left = run_m;
    for leg in path.windows(2) {
        let d = distance(leg[0], leg[1]);
        if left < d {
            return Some(lerp(leg[0], leg[1], left / d));
        }
        left -= d;
    }
    path.last().copied()
}

fn lerp(a: TrenchPos, b: TrenchPos, t: f32) -> TrenchPos {
    TrenchPos::new(
        a.x + (b.x - a.x) * t,
        a.y + (b.y - a.y) * t,
        a.z + (b.z - a.z) * t,
    )
}

#[cfg(test)]
mod tests {
    use pinger_fauna::nav::{DepthBand, EdgeKind, NodeKind};

    use super::*;

    fn p(x: f32, y: f32) -> TrenchPos {
        TrenchPos::new(x, y, 3000.0)
    }

    #[test]
    fn it_runs_its_way_at_its_speed_and_waits_there() {
        let t = DroneTuning {
            speed_mps: 2.0,
            ..Default::default()
        };
        let mut d = Drone::Coming {
            path: vec![p(0.0, 0.0), p(0.0, 60.0), p(40.0, 60.0)],
            ticks: 0,
        };
        assert_eq!(d.eta_s(&t), Some(15.0 + 50.0));
        assert_eq!(d.pos(&t), None, "not in the water yet");
        assert_eq!(d.sound(0, &t), None);
        for _ in 0..(15 + 40) * 60 {
            assert!(!d.step(&t));
        }
        // 80 m in 40 s: 20 m along the second leg.
        let at = d.pos(&t).expect("under way");
        assert!(distance(at, p(20.0, 60.0)) < 0.1, "{at:?}");
        assert!((d.eta_s(&t).expect("eta") - 10.0).abs() < 0.1);
        let e = d.sound(60, &t).expect("its motor");
        assert_eq!((e.kind, e.pos), (EmissionKind::AirDrone, at));
        assert_eq!(e.source_level_db, t.motor.level_db);
        let mut ticks = 0;
        while !d.step(&t) {
            ticks += 1;
            assert!(ticks < 700, "it arrives");
        }
        assert_eq!(d.waiting_at(), Some(p(40.0, 60.0)));
        assert_eq!(d.eta_s(&t), None);
        let e = d.sound(120, &t).expect("it idles");
        assert_eq!(e.source_level_db, t.waiting.level_db);
        assert!(!d.step(&t), "it stays");
        for quiet in [Drone::Off, Drone::Ready, Drone::Spent] {
            assert_eq!(quiet.sound(0, &t), None);
            assert_eq!(quiet.pos(&t), None);
        }
    }

    #[test]
    fn it_goes_through_the_passages_and_stops_short() {
        let mut nav = NavGraph::new(&[]);
        let band = DepthBand::new(2990.0, 3010.0);
        let a = nav.add_node("a", p(0.0, 0.0), band, NodeKind::Chamber);
        let b = nav.add_node("b", p(0.0, 100.0), band, NodeKind::Chamber);
        let c = nav.add_node("c", p(100.0, 100.0), band, NodeKind::Chamber);
        nav.add_edge(a, b, EdgeKind::Tunnel).expect("a-b");
        nav.add_edge(b, c, EdgeKind::Tunnel).expect("b-c");
        // Rock off the two arms: only level or upright lines are clear.
        let clear = |a: TrenchPos, b: TrenchPos, _: bool| {
            (a.x - b.x).abs() < 1.0 || ((a.y - b.y).abs() < 1.0 && a.y > 99.0)
        };
        let way = route(&nav, p(0.0, 5.0), p(110.0, 100.0), 25.0, &clear);
        let end = *way.last().expect("a way");
        assert_eq!(way[0], p(0.0, 5.0));
        assert!(way.contains(&p(0.0, 100.0)), "round the corner: {way:?}");
        assert!(distance(end, p(85.0, 100.0)) < 0.01, "{way:?}");
        // In sight of the start: straight.
        let way = route(&nav, p(0.0, 5.0), p(0.0, 80.0), 25.0, &clear);
        assert_eq!(way, [p(0.0, 5.0), p(0.0, 55.0)]);
        // Called beside the start: it waits where it goes in.
        let near = route(&nav, p(0.0, 5.0), p(0.0, 20.0), 25.0, &clear);
        assert_eq!(near, [p(0.0, 5.0)]);
        let mut d = Drone::Coming {
            path: near,
            ticks: 0,
        };
        let t = DroneTuning::default();
        let steps = (1..2000).find(|_| d.step(&t));
        assert_eq!(steps, Some(15 * 60), "after the launch");
    }

    /// Moss offers the bottle at the oxygen warning. A pilot who takes his
    /// offer has it waiting before the critical alarm, however long the way,
    /// and one who calls only at the critical alarm still has some air left.
    #[test]
    fn it_comes_in_time_however_long_the_way() {
        let t = DroneTuning::default();
        let res = pinger_vessel::resources::ResourceTuning::default();
        let left_s = |pct: f32| pct / res.o2_use_pct_per_min * 60.0;
        for long_m in [10.0, 100.0, 400.0, 440.0, 1100.0, 2000.0] {
            let mut d = Drone::Coming {
                path: vec![p(0.0, 0.0), p(0.0, long_m)],
                ticks: 0,
            };
            let eta = d.eta_s(&t).expect("on its way");
            let slow = t.launch_s + long_m / t.speed_mps;
            assert!(
                (eta - slow.min(t.longest_s)).abs() < 0.1,
                "{long_m} m: {eta}"
            );
            let ticks = (1..20_000).find(|_| d.step(&t)).expect("it arrives");
            assert!((ticks as f32 / 60.0 - eta).abs() < 0.1, "{ticks} ticks");
            let a = &res.oxygen_alarms;
            assert!(eta < left_s(a.warning - a.critical), "{long_m} m: {eta}");
            assert!(eta + 25.0 < left_s(a.critical), "{long_m} m: {eta}");
        }
    }

    #[test]
    fn bad_values_are_refused() {
        let t = DroneTuning::default();
        assert_eq!(t.validate(), Ok(()));
        for bad in [
            DroneTuning { air_pct: 0.0, ..t },
            DroneTuning {
                below_pct: 101.0,
                ..t
            },
            DroneTuning {
                speed_mps: 0.0,
                ..t
            },
            DroneTuning {
                launch_s: f32::NAN,
                ..t
            },
            DroneTuning {
                stop_short_m: -1.0,
                ..t
            },
        ] {
            assert!(bad.validate().is_err(), "{bad:?}");
        }
    }
}
