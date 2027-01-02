//! The briefing's map of the sector (Q324): what the support ship has
//! charted, for the pilot to study before the descent and on the pause screen.
//!
//! [`BriefingMap`] holds the rooms, the main passages, a low-poly wireframe
//! of their walls ([`Wireframe`]), which rooms hold recorders, the start with
//! its heading and the thermal layers. It is made on the briefing
//! from the [`PreparedSector`] the dive will take over, and is gone once the
//! briefing is left. Pausing the dive brings the same map back (Q357,
//! [`unfold_on_pause`]), and resuming puts it away: while the clock runs the
//! pilot has only memory and Moss.
//!
//! # What it keeps back
//! * The blind side passages (spurs, Q315) and the clefts (Q353) are not in
//!   the [`Survey`](pinger_trench::Survey), and
//!   where one opens into a room or passage the wireframe's wall is closed
//!   over it.
//! * A recorder is known by its room, not its spot.
//! * Nothing about the creatures.
//! * On the pause screen, where the sub is and which recorders are aboard: it
//!   is the chart as it was drawn before the descent.
//! * Where the exit is: nobody knows it before the recorders are read (Q326,
//!   [`RecorderTuning::exit_in_recorders`]; replays from before it show the
//!   buoy).
//!
//! In the windowed game the sector is generated while the briefing is read,
//! so the map appears when that is done ([`crate::trench::sector`]). No rule
//! reads it and it follows from the sector, so it is not hashed. The menu
//! card draws it (`hud::briefing_map`); agents get it as
//! `Observation.briefing_map`, rounded to what an eye can read off the
//! drawing ([`PLACE_QUANTUM_M`], [`DEPTH_QUANTUM_M`],
//! [`HEADING_QUANTUM_DEG`]).

use bevy::prelude::*;
use pinger_agent_protocol::{BriefingMapFrame, MapPassage, MapPoint, MapRoom};
use pinger_core::TrenchPos;
use pinger_trench::{Survey, WireDetail, Wireframe};
use serde::{Deserialize, Serialize};

use crate::flow::menu::{Menu, MenuOverlay};
use crate::recorders::{RecorderTuning, sector_sites};
use crate::trench::{PreparedSector, SectorLayout};
use crate::tuning::Tuned;
use crate::vessel::DiveTuning;

/// Places are given to agents to the nearest of this, metres.
pub const PLACE_QUANTUM_M: f32 = 10.0;
/// Depths and radii are given to agents to the nearest of this, metres.
pub const DEPTH_QUANTUM_M: f32 = 5.0;
/// The start heading is given to agents to the nearest of this, degrees.
pub const HEADING_QUANTUM_DEG: f32 = 5.0;

/// How the map is drawn (`assets/tuning/briefing_map.ron`). Presentation
/// only: nothing here reaches the observation.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BriefingMapTuning {
    /// Corners of a room's rings.
    pub room_corners: usize,
    /// Corners of a passage's rings.
    pub passage_corners: usize,
    /// Distance between a passage's rings, metres.
    pub passage_step_m: f32,
    /// A ray that meets no rock within this many radii went down an opening.
    pub reach: f32,
    /// How far the view looks down on the map, degrees (0: from the side,
    /// 90: from straight above).
    pub tilt_deg: f32,
    /// Depths are stretched by this against the ground.
    pub depth_scale: f32,
    /// Seconds per turn while nobody turns it.
    pub turn_s: f32,
    /// How fast the keys turn it, degrees per second.
    pub hand_deg_per_s: f32,
    /// Seconds the level plane takes from top to bottom and back.
    pub sweep_s: f32,
}

impl Default for BriefingMapTuning {
    fn default() -> Self {
        let wire = WireDetail::default();
        Self {
            room_corners: wire.room_corners,
            passage_corners: wire.passage_corners,
            passage_step_m: wire.passage_step_m,
            reach: wire.reach,
            tilt_deg: 32.0,
            depth_scale: 1.0,
            turn_s: 60.0,
            hand_deg_per_s: 80.0,
            sweep_s: 18.0,
        }
    }
}

impl BriefingMapTuning {
    /// Reject values that draw nothing or take for ever.
    pub fn validate(&self) -> Result<(), String> {
        for (name, n) in [
            ("room_corners", self.room_corners),
            ("passage_corners", self.passage_corners),
        ] {
            if !(3..=64).contains(&n) {
                return Err(format!("{name} {n} must be 3 to 64"));
            }
        }
        for (name, v, min, max) in [
            ("passage_step_m", self.passage_step_m, 2.0, 200.0),
            ("reach", self.reach, 1.0, 4.0),
            ("tilt_deg", self.tilt_deg, 0.0, 90.0),
            ("depth_scale", self.depth_scale, 0.1, 10.0),
            ("turn_s", self.turn_s, 1.0, 3600.0),
            ("hand_deg_per_s", self.hand_deg_per_s, 0.0, 720.0),
            ("sweep_s", self.sweep_s, 1.0, 3600.0),
        ] {
            if !(min..=max).contains(&v) {
                return Err(format!("{name} {v} must be {min} to {max}"));
            }
        }
        Ok(())
    }

    /// The wireframe's part.
    pub fn detail(&self) -> WireDetail {
        WireDetail {
            room_corners: self.room_corners,
            passage_corners: self.passage_corners,
            passage_step_m: self.passage_step_m,
            reach: self.reach,
        }
    }
}

/// The map on the briefing and the pause screen. See the [module docs](self).
#[derive(Resource, Debug, Clone, PartialEq)]
pub struct BriefingMap {
    /// The charted rooms and passages.
    pub survey: Survey,
    /// Their walls.
    pub walls: Wireframe,
    /// A circle over the ground that holds them: its middle and radius,
    /// metres.
    pub girth: (Vec2, f32),
    /// Recorders in each room of the survey.
    pub recorders: Vec<u32>,
    /// Where the dive starts.
    pub start: TrenchPos,
    /// The sub's heading there, compass radians.
    pub heading: f32,
    /// The extraction buoy, under the rules before Q326.
    pub buoy: Option<TrenchPos>,
    /// Depths of the thermal layers, metres, shallowest first.
    pub layers_m: Vec<f32>,
}

impl BriefingMap {
    /// The map of `layout` for a dive that starts and is stocked as `dive`
    /// and `recorders` say.
    pub fn new(
        layout: &SectorLayout,
        dive: &DiveTuning,
        recorders: &RecorderTuning,
        detail: &WireDetail,
    ) -> Self {
        let survey = layout.survey.clone();
        let sites = sector_sites(layout, recorders);
        let mut in_room = vec![0; survey.rooms.len()];
        for &r in &sites.recorders {
            if let Some(i) = survey.room_at(r) {
                in_room[i] += 1;
            }
        }
        let (start, heading) = dive.pose(layout.spawn, layout.spawn_heading);
        let walls = Wireframe::measure(&survey, layout.volume.as_ref(), detail);
        Self {
            girth: walls.girth().unwrap_or((Vec2::ZERO, 1.0)),
            walls,
            recorders: in_room,
            start,
            heading,
            buoy: sites.buoy.filter(|_| !recorders.exit_in_recorders),
            layers_m: layout
                .volume
                .thermoclines()
                .iter()
                .map(|t| t.depth_m)
                .collect(),
            survey,
        }
    }

    /// The map as agents get it.
    pub fn frame(&self) -> BriefingMapFrame {
        let round = |v: f32, q: f32| ((v / q).round() * q) as i32;
        let depth = |z: f32| round(z, DEPTH_QUANTUM_M);
        let radius = |r: f32| depth(r).max(DEPTH_QUANTUM_M as i32) as u32;
        let place = |p: TrenchPos| MapPoint {
            east_m: round(p.x - self.start.x, PLACE_QUANTUM_M),
            north_m: round(p.y - self.start.y, PLACE_QUANTUM_M),
            depth_m: depth(p.z),
        };
        let rooms = self
            .survey
            .rooms
            .iter()
            .zip(&self.recorders)
            .enumerate()
            .map(|(i, (r, &recorders))| MapRoom {
                id: i as u32,
                at: place(r.centre),
                radius_m: radius(r.radius_m),
                top_m: depth(r.top_m),
                bottom_m: depth(r.bottom_m),
                recorders,
            })
            .collect();
        let passages = self
            .survey
            .passages
            .iter()
            .map(|p| MapPassage {
                from: p.from as u32,
                to: p.to as u32,
                radius_m: radius(p.radius_m),
                path: p.path.iter().map(|&q| place(q)).collect(),
            })
            .collect();
        BriefingMapFrame {
            start_room: self.survey.room_at(self.start).unwrap_or(0) as u32,
            start_depth_m: depth(self.start.z),
            start_heading_deg: round(self.heading.to_degrees(), HEADING_QUANTUM_DEG).rem_euclid(360)
                as u16,
            buoy: self.buoy.map(place),
            layers_m: self.layers_m.iter().map(|&z| depth(z)).collect(),
            rooms,
            passages,
        }
    }
}

/// `FixedUpdate` (briefing): make the map once the coming dive's sector is
/// ready, and again if it is replaced.
pub fn chart_sector(
    mut commands: Commands,
    prepared: Res<PreparedSector>,
    dive: Res<Tuned<DiveTuning>>,
    recorders: Res<Tuned<RecorderTuning>>,
    tuning: Res<Tuned<BriefingMapTuning>>,
    map: Option<Res<BriefingMap>>,
) {
    let stale =
        prepared.is_changed() || dive.is_changed() || recorders.is_changed() || tuning.is_changed();
    if map.is_some() && !stale {
        return;
    }
    commands.insert_resource(BriefingMap::new(
        &prepared.layout,
        &dive,
        &recorders,
        &tuning.detail(),
    ));
}

/// `OnExit(Briefing)`: the pilot puts the map away.
pub fn put_map_away(mut commands: Commands) {
    commands.remove_resource::<BriefingMap>();
}

/// `PreUpdate` (dive), after the menus: the map is there from pausing until
/// the clock runs again (Q357), also behind the settings. No tick runs in
/// that time, so no rule can ever meet it.
pub fn unfold_on_pause(
    mut commands: Commands,
    overlay: Res<MenuOverlay>,
    layout: Res<SectorLayout>,
    dive: Res<Tuned<DiveTuning>>,
    recorders: Res<Tuned<RecorderTuning>>,
    tuning: Res<Tuned<BriefingMapTuning>>,
    map: Option<Res<BriefingMap>>,
) {
    let paused = overlay.stack().contains(&Menu::Paused);
    if paused && map.is_none() {
        commands.insert_resource(BriefingMap::new(
            &layout,
            &dive,
            &recorders,
            &tuning.detail(),
        ));
    } else if !paused && map.is_some() {
        commands.remove_resource::<BriefingMap>();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_map() -> BriefingMap {
        BriefingMap::new(
            &SectorLayout::test(),
            &DiveTuning::default(),
            &RecorderTuning::default(),
            &WireDetail::default(),
        )
    }

    #[test]
    fn shipped_briefing_map_matches_defaults() {
        let shipped: BriefingMapTuning =
            ron::from_str(include_str!("../../../../assets/tuning/briefing_map.ron"))
                .expect("briefing_map.ron");
        assert_eq!(shipped, BriefingMapTuning::default());
        shipped.validate().expect("valid");
    }

    #[test]
    fn the_tunables_are_checked() {
        let ok = BriefingMapTuning::default();
        for bad in [
            BriefingMapTuning {
                room_corners: 2,
                ..ok
            },
            BriefingMapTuning { turn_s: 0.0, ..ok },
            BriefingMapTuning {
                sweep_s: f32::NAN,
                ..ok
            },
        ] {
            assert!(bad.validate().is_err(), "{bad:?}");
        }
    }

    #[test]
    fn the_test_sectors_map_marks_rooms_start_buoy_and_layer() {
        let map = test_map();
        let f = map.frame();
        assert_eq!((f.rooms.len(), f.passages.len()), (4, 4));
        let recorders = RecorderTuning::default().test_sector.recorders.len() as u32;
        assert_eq!(f.rooms.iter().map(|r| r.recorders).sum::<u32>(), recorders);
        assert_eq!(f.start_room, 0);
        assert_eq!(f.buoy, None, "the way out is in the recorders (Q326)");
        assert_eq!(f.layers_m.len(), 1);
        // Places are relative to the start, so nothing says where that is.
        let home = &f.rooms[f.start_room as usize].at;
        assert!(
            home.east_m.abs() <= 20 && home.north_m.abs() <= 20,
            "{home:?}"
        );
        for r in &f.rooms {
            assert!(r.top_m < r.at.depth_m && r.at.depth_m < r.bottom_m, "{r:?}");
        }
    }

    #[test]
    fn agents_get_what_an_eye_can_read_off_the_drawing() {
        let f = test_map().frame();
        let mut points: Vec<MapPoint> = f.rooms.iter().map(|r| r.at).collect();
        points.extend(f.passages.iter().flat_map(|p| p.path.iter().copied()));
        points.extend(f.buoy);
        for p in points {
            assert_eq!((p.east_m % 10, p.north_m % 10, p.depth_m % 5), (0, 0, 0));
        }
        assert_eq!(f.start_heading_deg % 5, 0);
        assert!(f.start_heading_deg < 360);
    }
}
