//! The AI debug overlay (P3-08): what the creatures are, think and heard,
//! drawn on the CRT scope. Developer tooling: compiled only with the `dev`
//! feature (and in tests), added by [`DevPlugin`](crate::dev::DevPlugin) in
//! windowed mode, shown while it is the active F3 overlay
//! ([`AI_OVERLAY_NAME`] in `DebugOverlays`).
//!
//! # What it draws
//! Every shape is anchored in the world and goes through the scope's own
//! mapping ([`CrtLayout::world_to_screen`]: PPI, curvature, rotation), so it
//! lines up with the phosphor; whatever falls outside the PPI is left out.
//!
//! * **Each creature** ([`Creature`]): an orange diamond, and a label with
//!   species, FSM state and interest (`LATCHER hunt 0.62`), with its depth
//!   offset from the active slice on a second line. A thin line runs to its
//!   current waypoint (the brain's last [`Intent`](pinger_fauna::Intent)).
//! * **Its heard estimate**: the fused track (`Memory::track`, what the
//!   brain steers by), or the last single estimate (`Memory::last_heard`)
//!   when there is no track yet: a yellow cross at the estimated origin, a
//!   circle of radius σ round it, and its age and σ.
//! * **Hearing rings**: one dashed circle per species round the sub, the
//!   distance at which that species would hear the sub's loudest running
//!   source now ([`hearing_reach`]). This is the ledger's **open-water**
//!   reach (spreading and absorption only, [`Ledger::reach_m`]) down to the
//!   species' required level (`max(threshold, ambient + snr_min)` of its
//!   `HearingSpec`, or the ledger's default listener), among the kinds it
//!   hears, capped at its perception range. Rock and thermoclines only
//!   lower a level, so the true range is never larger. The legend says so.
//! * **The Listener's true footprint** ([`ListenerBody::footprint`]): a crimson-pink
//!   ellipse, labelled with its depth offset from the active slice
//!   (`LISTENER #1 -27 m`: negative is above, positive below).
//!
//! # Rules
//! It reads true state (it is a debug tool) but only in `Update`, through
//! `&` queries and `Res`; it writes nothing but its own [`AiOverlayData`],
//! gizmos and UI text. It never enters perception, observations or the
//! checksum (tested: `the_overlay_leaves_the_checksum_alone`).

use bevy::prelude::*;
use bevy::text::FontSize;
use pinger_acoustics::ledger::{HearingSpec, Ledger, LedgerTuning, Listener};
use pinger_core::units::CELL_SIZE_M;
use pinger_core::{Emission, EmissionKind, TrenchPos};
use pinger_fauna::{FaunaTuning, PerceptionTuning};
use pinger_vessel::MotionTuning;

use crate::acoustics::{InFlightTuning, SoundsInFlight};
use crate::ai::{Creature, Footprint, ListenerBody, Species, species_tuning};
use crate::crt::CrtLayout;
use crate::hud::HUD_FONT;
use crate::sim::SimTick;
use crate::trench::SliceStream;
use crate::tuning::Tuned;
use crate::vessel::Vessel;

/// The overlay's name in the F3 cycle (`DebugOverlays`).
pub const AI_OVERLAY_NAME: &str = "ai";

/// Creature marker and label. The overlay's colours stay clear of every
/// colour in the console's palette (`crate::palette`, Q270), so a frame
/// tells the oracle drawing from the CRT's own.
pub const CREATURE_COLOUR: Color = Color::srgb(1.0, 0.45, 0.05);
/// Last heard estimate: cross, σ circle, label.
pub const HEARD_COLOUR: Color = Color::srgb(1.0, 0.95, 0.30);
/// Line to the waypoint.
pub const WAYPOINT_COLOUR: Color = Color::srgba(1.0, 0.45, 0.05, 0.45);
/// The Listener's footprint.
pub const FOOTPRINT_COLOUR: Color = Color::srgb(0.85, 0.20, 0.55);
/// The legend.
pub const LEGEND_COLOUR: Color = Color::srgb(0.85, 0.85, 0.85);

/// Hearing ring colour per species.
pub fn ring_colour(species: Species) -> Color {
    match species {
        Species::Latcher => Color::srgb(0.30, 0.85, 1.0),
        Species::Listener => Color::srgb(1.0, 0.35, 0.90),
        Species::Siltback => Color::srgb(0.85, 0.75, 0.35),
    }
}

/// Every species, in ring order.
pub const SPECIES: [Species; 3] = [Species::Latcher, Species::Listener, Species::Siltback];

/// Shown? Set by the dev tooling from the F3 cycle (or directly, in tests).
#[derive(Resource, Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct AiOverlay {
    /// Draw it.
    pub visible: bool,
}

/// A creature, as the overlay draws it.
#[derive(Debug, Clone, PartialEq)]
pub struct CreatureMark {
    /// What it is.
    pub species: Species,
    /// Where it is.
    pub pos: TrenchPos,
    /// [`creature_label`].
    pub label: String,
    /// Where it is heading (its last intent's waypoint).
    pub waypoint: Option<TrenchPos>,
    /// Its last heard estimate.
    pub heard: Option<HeardMark>,
}

/// A creature's last heard origin estimate.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HeardMark {
    /// The estimated origin.
    pub estimate: TrenchPos,
    /// Its σ, metres.
    pub sigma_m: f32,
    /// Seconds since it heard anything that counted.
    pub age_s: f32,
}

/// One species' hearing ring round the sub.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HearingRing {
    /// Whose ears.
    pub species: Species,
    /// The reach, metres (0: it hears none of the sub's running sources).
    pub reach: Reach,
}

/// How far a listener hears the loudest of a set of sources ([`hearing_reach`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Reach {
    /// Metres (0: nothing it hears).
    pub radius_m: f32,
    /// The source that reaches farthest.
    pub kind: Option<EmissionKind>,
    /// Cut to the species' perception range.
    pub capped: bool,
}

/// The Listener's footprint.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FootprintMark {
    /// Body id.
    pub id: u32,
    /// The ellipse.
    pub footprint: Footprint,
    /// Body depth minus the active slice's, metres (positive: below).
    pub dz_m: f32,
}

/// What the overlay shows this frame (rebuilt every frame while visible).
#[derive(Resource, Debug, Clone, Default, PartialEq)]
pub struct AiOverlayData {
    /// The fixed tick it was built at.
    pub tick: u64,
    /// The active slice's depth, metres.
    pub slice_m: Option<f32>,
    /// The sub's position.
    pub sub: Option<TrenchPos>,
    /// One ring per species (with a sub).
    pub rings: Vec<HearingRing>,
    /// Creatures, in id order.
    pub creatures: Vec<CreatureMark>,
    /// Listener bodies, in id order.
    pub footprints: Vec<FootprintMark>,
}

/// The overlay. Needs `DefaultPlugins` (gizmos, UI) and the CRT
/// ([`CrtLayout`]); shows nothing until [`AiOverlay::visible`].
pub struct AiOverlayPlugin;

impl Plugin for AiOverlayPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<AiOverlay>()
            .init_resource::<AiOverlayData>()
            .init_resource::<OverlayLabels>()
            .add_systems(
                Update,
                (
                    collect_ai_overlay.run_if(|o: Res<AiOverlay>| o.visible),
                    draw_ai_overlay.run_if(|o: Res<AiOverlay>| o.visible),
                    sync_labels,
                )
                    .chain(),
            );
    }
}

// ---------------------------------------------------------------------------
// Pure helpers
// ---------------------------------------------------------------------------

/// `LATCHER hunt 0.62`: species, FSM state, interest.
pub fn creature_label(species: Species, state: &str, interest: f32) -> String {
    format!("{} {state} {interest:.2}", species.label().to_uppercase())
}

/// A depth offset in whole metres with its sign: `-27 m` (above), `+4 m`
/// (below), `0 m`.
pub fn depth_offset_label(dz_m: f32) -> String {
    let r = dz_m.round() as i32;
    if r == 0 {
        "0 m".to_string()
    } else {
        format!("{r:+} m")
    }
}

/// The sub's own running (continuous) sources recorded on `tick`: not
/// foreign (a creature's), starting within `hull_length_m` of the sub (the
/// hydrophone's own-sound rule), with a finite level.
pub fn sub_running_sources(
    sounds: &SoundsInFlight,
    tick: u64,
    sub: TrenchPos,
    hull_length_m: f32,
) -> Vec<Emission> {
    sounds
        .emitted_on(tick)
        .map(|s| s.emission)
        .filter(|e| {
            e.kind.is_continuous()
                && !e.kind.is_foreign()
                && e.source_level_db.is_finite()
                && distance(e.pos, sub) <= hull_length_m
        })
        .collect()
}

/// How far a listener with `spec` and `perception` hears the loudest of
/// `sources` in open water: the largest [`Ledger::reach_m`] (spherical, at
/// most `cap_m`) down to its required level, among the kinds it hears, cut
/// to its perception range. See the [module docs](self).
pub fn hearing_reach(
    ledger: &Ledger,
    sources: &[Emission],
    spec: &HearingSpec,
    perception: &PerceptionTuning,
    cap_m: f32,
) -> Reach {
    let ears = Listener::new(TrenchPos::default(), spec);
    let mut best = Reach {
        radius_m: 0.0,
        kind: None,
        capped: false,
    };
    for e in sources.iter().filter(|e| perception.hears_kind(e.kind)) {
        let r = ledger.reach_m(
            e.source_level_db,
            e.band,
            ears.required_db(e.band),
            false,
            cap_m,
        );
        if r > best.radius_m {
            best.radius_m = r;
            best.kind = Some(e.kind);
        }
    }
    if let Some(max) = perception.max_range_m
        && best.radius_m > max
    {
        best.radius_m = max;
        best.capped = true;
    }
    best
}

/// `n` points round the ellipse `fp` (world metres), starting at the front
/// of its major axis and going round towards its left side.
pub fn ellipse_outline(fp: &Footprint, n: usize) -> Vec<Vec2> {
    let across = fp.axis.perp();
    (0..n)
        .map(|i| {
            let t = std::f32::consts::TAU * i as f32 / n as f32;
            let (s, c) = t.sin_cos();
            fp.centre + fp.axis * (fp.semi_major * c) + across * (fp.semi_minor * s)
        })
        .collect()
}

/// `n` points round the circle at `centre` of `radius` (world metres).
pub fn circle_outline(centre: Vec2, radius: f32, n: usize) -> Vec<Vec2> {
    ellipse_outline(
        &Footprint {
            centre,
            axis: Vec2::Y,
            semi_major: radius,
            semi_minor: radius,
        },
        n,
    )
}

/// Points for a world circle or ellipse of this size: about one per
/// `step_m` metres of outline, between 24 and 720.
pub fn outline_points(radius_m: f32, step_m: f32) -> usize {
    let n = (std::f32::consts::TAU * radius_m / step_m.max(0.1)).ceil();
    if n.is_finite() {
        (n as usize).clamp(24, 720)
    } else {
        24
    }
}

/// The closed outline `points` (world metres) as screen segments, through
/// `to_screen`; a segment with an end off the scope is left out. With
/// `dash: Some(phase)`, every other segment, starting with segment `phase`
/// (0 or 1; rings of the same size dash in turn and both show).
pub fn outline_segments(
    points: &[Vec2],
    dash: Option<usize>,
    to_screen: impl Fn(Vec2) -> Option<Vec2>,
) -> Vec<(Vec2, Vec2)> {
    let screen: Vec<Option<Vec2>> = points.iter().map(|&p| to_screen(p)).collect();
    let n = screen.len();
    (0..n)
        .filter(|i| dash.is_none_or(|phase| i % 2 == phase % 2))
        .filter_map(|i| Some((screen[i]?, screen[(i + 1) % n]?)))
        .collect()
}

fn distance(a: TrenchPos, b: TrenchPos) -> f32 {
    let (dx, dy, dz) = (b.x - a.x, b.y - a.y, b.z - a.z);
    (dx * dx + dy * dy + dz * dz).sqrt()
}

fn xy(p: TrenchPos) -> Vec2 {
    Vec2::new(p.x, p.y)
}

// ---------------------------------------------------------------------------
// Systems
// ---------------------------------------------------------------------------

/// `Update` (while visible): rebuild [`AiOverlayData`] from the world. Reads
/// only.
#[allow(clippy::too_many_arguments)]
pub fn collect_ai_overlay(
    tick: Res<SimTick>,
    sounds: Res<SoundsInFlight>,
    ledger_t: Res<Tuned<LedgerTuning>>,
    in_flight: Res<Tuned<InFlightTuning>>,
    fauna: Res<Tuned<FaunaTuning>>,
    motion: Res<Tuned<MotionTuning>>,
    stream: Option<Res<SliceStream>>,
    subs: Query<&Vessel>,
    creatures: Query<&Creature>,
    bodies: Query<&ListenerBody>,
    mut data: ResMut<AiOverlayData>,
) {
    let sub = subs.single().ok().map(|s| s.state.pos);
    let slice_m = stream.map(|s| s.depth()).or(sub.map(|p| p.z));
    let rings = match sub {
        Some(pos) => {
            let sources = sub_running_sources(&sounds, tick.0, pos, motion.hull_length_m);
            let ledger = Ledger::new(&ledger_t);
            SPECIES
                .iter()
                .map(|&species| {
                    let t = species_tuning(&fauna, species);
                    let spec = t.hearing.as_ref().unwrap_or(&ledger_t.default_listener);
                    HearingRing {
                        species,
                        reach: hearing_reach(
                            &ledger,
                            &sources,
                            spec,
                            &t.perception,
                            in_flight.max_range_m,
                        ),
                    }
                })
                .collect()
        }
        None => Vec::new(),
    };
    let mut all: Vec<&Creature> = creatures.iter().collect();
    all.sort_by_key(|c| c.id);
    let marks = all
        .into_iter()
        .map(|c| {
            let memory = c.brain.memory();
            CreatureMark {
                species: c.species,
                pos: c.body.pos,
                label: creature_label(c.species, c.state_label(), memory.interest),
                waypoint: c.intent.waypoint,
                // The fused track is what the brain steers by; a single
                // per-tick estimate of a continuous source can be very wide.
                heard: match (&memory.track, &memory.last_heard) {
                    (Some(t), _) => Some(HeardMark {
                        estimate: t.estimate,
                        sigma_m: t.sigma_m,
                        age_s: memory.since_heard_s,
                    }),
                    (None, Some(h)) => Some(HeardMark {
                        estimate: h.origin_estimate,
                        sigma_m: h.sigma_m,
                        age_s: memory.since_heard_s,
                    }),
                    (None, None) => None,
                },
            }
        })
        .collect();
    let mut listeners: Vec<&ListenerBody> = bodies.iter().collect();
    listeners.sort_by_key(|b| b.id);
    let footprints = listeners
        .into_iter()
        .map(|b| FootprintMark {
            id: b.id,
            footprint: b.footprint(),
            dz_m: slice_m.map_or(0.0, |s| b.pos.z - s),
        })
        .collect();
    let new = AiOverlayData {
        tick: tick.0,
        slice_m,
        sub,
        rings,
        creatures: marks,
        footprints,
    };
    if *data != new {
        *data = new;
    }
}

/// The scope's mapping in the presentation camera's logical pixels, and
/// logical pixel (top-left origin, `y` down) → its 2D world (gizmos).
#[derive(Debug, Clone, Copy)]
struct Screen {
    layout: CrtLayout,
}

impl Screen {
    fn px(&self, world: Vec2) -> Option<Vec2> {
        self.layout.world_to_screen(world)
    }

    fn gizmo(&self, px: Vec2) -> Vec2 {
        Vec2::new(
            px.x - 0.5 * self.layout.viewport.x,
            0.5 * self.layout.viewport.y - px.y,
        )
    }
}

fn screen(layout: &CrtLayout, cameras: &Query<&Camera, With<IsDefaultUiCamera>>) -> Option<Screen> {
    let size = cameras.iter().find_map(Camera::logical_target_size)?;
    Some(Screen {
        layout: layout.with_viewport(size),
    })
}

/// The closed outline `points` (world metres) on the scope.
fn outline(gizmos: &mut Gizmos, s: &Screen, points: &[Vec2], dash: Option<usize>, colour: Color) {
    for (a, b) in outline_segments(points, dash, |p| s.px(p)) {
        gizmos.line_2d(s.gizmo(a), s.gizmo(b), colour);
    }
}

/// Marker half-size, logical pixels.
const MARK_PX: f32 = 5.0;
/// Length of a hearing ring's dash, logical pixels.
const RING_DASH_PX: f32 = 6.0;
/// Outline resolution, metres of outline per segment.
const OUTLINE_STEP_M: f32 = 2.0;

/// `Update` (while visible): the shapes, as gizmos over the scope.
pub fn draw_ai_overlay(
    data: Res<AiOverlayData>,
    layout: Option<Res<CrtLayout>>,
    cameras: Query<&Camera, With<IsDefaultUiCamera>>,
    mut gizmos: Gizmos,
) {
    let Some(s) = layout.and_then(|l| screen(&l, &cameras)) else {
        return;
    };
    if let Some(sub) = data.sub {
        let dash_m = RING_DASH_PX * CELL_SIZE_M / s.layout.px_per_cell();
        for (k, ring) in data.rings.iter().enumerate() {
            let r = ring.reach.radius_m;
            if r <= 0.0 {
                continue;
            }
            let pts = circle_outline(xy(sub), r, outline_points(r, dash_m));
            outline(&mut gizmos, &s, &pts, Some(k), ring_colour(ring.species));
        }
    }
    for f in &data.footprints {
        let fp = &f.footprint;
        let pts = ellipse_outline(fp, outline_points(fp.semi_major, OUTLINE_STEP_M));
        outline(&mut gizmos, &s, &pts, None, FOOTPRINT_COLOUR);
    }
    for c in &data.creatures {
        if let Some(h) = c.heard {
            let pts = circle_outline(
                xy(h.estimate),
                h.sigma_m,
                outline_points(h.sigma_m, OUTLINE_STEP_M),
            );
            outline(&mut gizmos, &s, &pts, None, HEARD_COLOUR);
        }
    }

    for c in &data.creatures {
        let at = s.px(xy(c.pos));
        if let (Some(a), Some(w)) = (at, c.waypoint.and_then(|w| s.px(xy(w)))) {
            gizmos.line_2d(s.gizmo(a), s.gizmo(w), WAYPOINT_COLOUR);
        }
        if let Some(a) = at {
            let g = s.gizmo(a);
            let d = [
                Vec2::new(0.0, MARK_PX),
                Vec2::new(MARK_PX, 0.0),
                Vec2::new(0.0, -MARK_PX),
                Vec2::new(-MARK_PX, 0.0),
                Vec2::new(0.0, MARK_PX),
            ];
            gizmos.linestrip_2d(d.map(|o| g + o), CREATURE_COLOUR);
        }
        if let Some(e) = c.heard.and_then(|h| s.px(xy(h.estimate))) {
            let g = s.gizmo(e);
            for o in [Vec2::new(MARK_PX, MARK_PX), Vec2::new(MARK_PX, -MARK_PX)] {
                gizmos.line_2d(g - o, g + o, HEARD_COLOUR);
            }
        }
    }
}

/// One text label: what, where (logical pixels, top-left), colour.
#[derive(Debug, Clone, PartialEq)]
struct Label {
    text: String,
    at: Vec2,
    colour: Color,
}

/// The label entities (UI text, reused frame to frame).
#[derive(Resource, Debug, Default)]
struct OverlayLabels(Vec<Entity>);

/// Marks the overlay's UI text.
#[derive(Component, Debug)]
struct AiOverlayLabel;

/// Label font size, logical pixels.
const LABEL_PX: f32 = 15.0;

fn labels(data: &AiOverlayData, s: &Screen) -> Vec<Label> {
    let mut out = Vec::new();
    let off = Vec2::new(MARK_PX + 3.0, -LABEL_PX * 0.5);
    for c in &data.creatures {
        if let Some(a) = s.px(xy(c.pos)) {
            let dz = data
                .slice_m
                .map(|z| format!("\n{}", depth_offset_label(c.pos.z - z)))
                .unwrap_or_default();
            out.push(Label {
                text: format!("{}{dz}", c.label),
                at: a + off,
                colour: CREATURE_COLOUR,
            });
        }
        if let Some(h) = c.heard
            && let Some(e) = s.px(xy(h.estimate))
        {
            out.push(Label {
                text: format!("heard {:.0} s ago  sigma {:.0} m", h.age_s, h.sigma_m),
                at: e + off,
                colour: HEARD_COLOUR,
            });
        }
    }
    for f in &data.footprints {
        if let Some(a) = s.px(f.footprint.centre) {
            out.push(Label {
                text: format!("LISTENER #{} {}", f.id, depth_offset_label(f.dz_m)),
                at: a + off,
                colour: FOOTPRINT_COLOUR,
            });
        }
    }
    if let Some(sub) = data.sub {
        // Each ring's label on its north-east arc, the k-th 25° further
        // round, so rings of the same size keep apart.
        for (k, ring) in data.rings.iter().enumerate() {
            let r = ring.reach.radius_m;
            let bearing = (15.0 + 25.0 * k as f32).to_radians();
            let at = xy(sub) + Vec2::new(bearing.sin(), bearing.cos()) * r;
            if r <= 0.0 {
                continue;
            }
            if let Some(a) = s.px(at) {
                out.push(Label {
                    text: format!("{} {:.0} m", ring.species.label(), ring.reach.radius_m),
                    at: a + Vec2::new(4.0, -LABEL_PX),
                    colour: ring_colour(ring.species),
                });
            }
        }
    }
    let rect = s.layout.scope_rect();
    out.push(Label {
        text: legend(data),
        at: Vec2::new(rect.center().x - 260.0_f32.min(rect.width() * 0.3), 4.0),
        colour: LEGEND_COLOUR,
    });
    out
}

/// The legend: what the rings are, their sizes, the slice.
pub fn legend(data: &AiOverlayData) -> String {
    let rings: Vec<String> = data
        .rings
        .iter()
        .map(|r| match r.reach.kind {
            Some(kind) if r.reach.radius_m > 0.0 => format!(
                "{} {:.0} m ({kind:?}{})",
                r.species.label(),
                r.reach.radius_m,
                if r.reach.capped { ", range cap" } else { "" }
            ),
            _ => format!("{} -", r.species.label()),
        })
        .collect();
    let slice = data
        .slice_m
        .map_or_else(|| "-".to_string(), |z| format!("{z:.0} m"));
    format!(
        "AI OVERLAY (F3)  slice {slice}  depth offsets: + below, - above\n\
         rings: open-water reach of the sub's loudest running source \
         (spreading + absorption; ignores rock, thermoclines)\n{}",
        if rings.is_empty() {
            "no sub".to_string()
        } else {
            rings.join("   ")
        }
    )
}

/// `Update`: keep one UI text per label (none while hidden).
#[allow(clippy::too_many_arguments)]
fn sync_labels(
    mut commands: Commands,
    overlay: Res<AiOverlay>,
    data: Res<AiOverlayData>,
    layout: Option<Res<CrtLayout>>,
    cameras: Query<&Camera, With<IsDefaultUiCamera>>,
    assets: Res<AssetServer>,
    mut pool: ResMut<OverlayLabels>,
    mut texts: Query<(&mut Text, &mut Node, &mut TextColor), With<AiOverlayLabel>>,
) {
    let want = match (overlay.visible, layout) {
        (true, Some(l)) => screen(&l, &cameras).map_or_else(Vec::new, |s| labels(&data, &s)),
        _ => Vec::new(),
    };
    while pool.0.len() > want.len() {
        if let Some(e) = pool.0.pop() {
            commands.entity(e).despawn();
        }
    }
    let font: Handle<Font> = assets.load(HUD_FONT);
    for (i, label) in want.iter().enumerate() {
        let node = Node {
            position_type: PositionType::Absolute,
            left: px(label.at.x),
            top: px(label.at.y),
            ..default()
        };
        if let Some(&e) = pool.0.get(i)
            && let Ok((mut text, mut n, mut colour)) = texts.get_mut(e)
        {
            if text.0 != label.text {
                text.0.clone_from(&label.text);
            }
            if n.left != node.left || n.top != node.top {
                n.left = node.left;
                n.top = node.top;
            }
            if colour.0 != label.colour {
                colour.0 = label.colour;
            }
            continue;
        }
        let e = commands
            .spawn((
                Name::new("ai overlay label"),
                AiOverlayLabel,
                Text::new(label.text.clone()),
                TextFont {
                    font: font.clone().into(),
                    font_size: FontSize::Px(LABEL_PX),
                    ..default()
                },
                TextColor(label.colour),
                TextLayout::no_wrap(),
                node,
                GlobalZIndex(20),
            ))
            .id();
        if i < pool.0.len() {
            pool.0[i] = e;
        } else {
            pool.0.push(e);
        }
    }
}

#[cfg(test)]
mod tests;
