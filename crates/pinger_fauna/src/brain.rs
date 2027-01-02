//! Creature brains (P3-04): a small state machine over shared [`Memory`],
//! driven by [`Heard`] events, time and the creature's own state, and
//! nothing else.
//!
//! # Contract
//! A brain is pure: [`Brain::tick`] takes [`BrainInputs`], the tick length
//! and a seeded RNG, and returns an [`Intent`] (where to go, how fast, at
//! what depth, and one-shot actions). The game crate does the steering and
//! the physics, and decides contact. [`BrainInputs`] has **no field for the
//! sub's position or any other ground truth**: a creature knows where the
//! sub is only through the estimates in the sounds it hears
//! (`tests/brain.rs` destructures it exhaustively, so a new field cannot
//! slip in unreviewed).
//!
//! # States and stimuli
//! ```text
//!                 Noticed(o)                  Alarmed(o) / interest ≥ hunt
//!   Idle ─────────────────────► Investigate(o) ──────────────────► Hunt(o)
//!   Patrol(leg) ──────────────►   │  ▲ Noticed(o): o refreshed       │ Noticed/Alarmed(o): o refreshed
//!     ▲  Arrived: leg + 1         │  │                                │
//!     │                           │ Silence (T s without a counted sound)
//!     │ Settled (linger over)     ▼                                  ▼
//!   LoseInterest ◄───────────────────────────────────────────────────┘
//!     ▲                      Contact (from Idle/Patrol/Investigate/Hunt)
//!     │ Released / Silence        ▼
//!     └──────────────────────── Attack (strike or attach)
//! ```
//! [`transition`] is the whole table (every state × every stimulus; the
//! tests check each row). Stimuli come from, per tick and in this order:
//! 1. **Hearing**: each counted [`Heard`] (in the order given) updates
//!    [`Memory`]; then `Alarmed(track)` if interest ≥ `hunt_interest`, else
//!    `Noticed(track)` if interest ≥ `investigate_interest` **or** the creature
//!    is already investigating or hunting (every new sound refreshes the
//!    target), else nothing.
//! 2. **Touch** (the game's contact test): [`Touch::Contact`] → `Contact`,
//!    [`Touch::Dislodged`] → `Released`.
//! 3. **Attack hold**: `Released` once `attack_hold_s` has passed in Attack: a
//!    strike is over, or an attached creature has had enough (Q356).
//! 4. **Silence** (`T` = `lose_interest_after_s`):
//!    * Hunt: `T` seconds without a counted sound, wherever the creature is.
//!      A hunt lives on fresh sounds; a sub that goes quiet is lost.
//!    * Investigate: `T` seconds without a counted sound **and** `T` seconds
//!      holding at the target (or holding because it is unreachable, or
//!      **stalled** short of it: see below). An investigation goes and looks,
//!      then listens; it is not abandoned on the way, however far the sound
//!      came from.
//!    * Attack: `release_after_s` without a counted sound (the Latcher lets
//!      go of a sub that has gone quiet).
//! 5. **Settled**: the linger in LoseInterest is over. The stationary version
//!    uses `linger_s · (1 ± linger_jitter)`, drawn on entry; the optional
//!    aftermath includes its own pause, probe and final listening period.
//! 6. **Arrived**: within `arrive_radius_m` of the current goal (a patrol
//!    node, the home point, or the target).
//!
//! **Stalled** (open question Q64): a creature that wants to move but whose
//! body moved less than `stall_speed_mps · dt` since its last tick is
//! holding too. The brain knows only the nav graph, not the rock: a target
//! estimated inside rock (a sound heard through a chimney wall) is one its
//! body can only press against, short of the arrive radius, so without this
//! the investigation never ended. The brain measures this itself, from its
//! own position tick to tick; nothing about the world comes in.
//!
//! **Feed** (P6-12): `Caught` (the game's touch: it caught the prey it
//! was after) from any state but Attack enters Feed, which ignores every
//! stimulus but `Settled` (after `targets.feed_s`) and then settles like
//! LoseInterest. Catching forgets the prey channel (see below).
//!
//! With [`BrainTuning::aftermath`], losing the sub replaces the stationary linger
//! with a seeded pause, a bounded slow probe near its last heard estimate,
//! then a final listening pause.
//! No hidden hull position enters this search. Movement makes the usual sound;
//! silence alone is not an all-clear. The probe expires even against rock.
//!
//! LoseInterest re-engages like Idle on `Noticed` / `Alarmed`, ignores
//! `Contact` (the creature recoils after an attack; otherwise a striker
//! still touching the hull would strike every few seconds), and settles back
//! to Patrol (the patrol node nearest it) or, with no patrol, to Idle (it
//! returns home).
//!
//! **Wary** (strike mode, open question Q238): a striker is territorial, not
//! feeding on the sub. Its strike is an exploratory bite; when the strike
//! ends it is wary of the sub (a *warning*): the sub's sounds still move its
//! track (it knows where the intruder is) but raise no interest and start no
//! investigation or hunt, and touching the hull is no Contact. Prey are
//! hunted all the while, and so are `lures` (a decoy's clicks, Q316). With `ping_ends_warning`, an active ping it hears
//! ends the warning at once: the intruder answered back (except within
//! `ping_grace_s` of its start, Q318: a ping already sent, or sent before
//! the knock was heard, is no answer). Otherwise it lasts
//! `post_strike_warning_s`, and with `warning_release_m` (Q316) longer: until
//! its estimate of the sub is farther than that (the intruder left), or
//! `warning_max_s` in all. After it, what it still hears of the sub counts as
//! before, and it strikes again to drive the sub out. A sub that left is
//! owed a fresh warning before the next strike; one that stayed is not.
//!
//! **No two alike** (Q317): with `warning_jitter`, each warning draws its
//! least time, longest time and release distance, and each approach its
//! knocking distance, within `± warning_jitter` of the written values; with
//! `impatient_chance`, a warning may end at its least time with the sub
//! still close. All from the creature's seeded stream.
//!
//! **Heard, never met** (Q322): with `keeps_distance` the sub's sounds
//! never draw it and its hull is never struck. Hearing the sub it warns
//! from where it is, at most once per `warning_memory_s`. No Listener is
//! shipped so since Q325; recordings from before it have the first sector's.
//!
//! **Warn first** (Q316): with `warn_before_strike_m`, a striker that has not
//! warned the sub within `warning_memory_s` (counted from the end of the
//! warning, for it knocks all through it) *owes* it a warning. Engaged on
//! the sub and owing one, it warns instead of closing in once its estimate
//! of a sub it still hears (one whose hull is not rock to it) is within
//! that distance: the same warning as after a strike,
//! with no bite. While a warning is owed its body does not strike
//! ([`CreatureBrain::will_strike`]), so no bite ever comes unwarned.
//!
//! **Silent is rock** (open question Q244): with
//! `contact_needs_sound_within_s`, a touch is `Contact` only if the sub was
//! heard within that many seconds. A sub that went dark in time is nosed
//! past, not bitten, however close the creature comes; the investigation
//! ends by silence as always.
//!
//! # Configurations, not rewrites
//! [`CreatureBrain`] runs this machine for any species; [`BrainTuning`] is
//! what differs (speeds, interest mapping, timers, [`ContactMode`]), and
//! perception (`crate::perception::PerceptionTuning`) decides what reaches
//! it. The Latcher (P3-05) is "no patrol, hears only hull vibration within
//! 60 m, attaches"; the Listener (P3-06) is "patrols, hears everything,
//! strikes". A species needing more implements [`Brain`] itself out of the
//! same parts ([`transition`], [`Memory`], [`Navigator`]).
//!
//! # Intent per state
//! | State | Goal | Speed |
//! |---|---|---|
//! | Idle | home (hold once there) | patrol |
//! | Patrol(leg) | patrol node `leg` | patrol |
//! | Investigate(o) | `o` (hold once there, listening) | investigate |
//! | Hunt(o) | `o` (hold once there, listening) | hunt |
//! | Attack | strike: the track; attach: hold (the game holds it on the hull) | hunt |
//! | LoseInterest | hold; optional remembered-sound probe | 0 / probe speed |
//! | Feed | hold | 0 |
//!
//! # Target choice (P6-12, open question Q211)
//! [`Memory`] keeps one channel per [`Quarry`](crate::memory::Quarry):
//! prey (`targets.prey_kinds`) and the sub (everything else), and attends to
//! one. After each counted sound, and once more after all of a tick's
//! sounds (a quarry falls silent without a sound), the brain asks
//! [`Memory::choose`] whether the other quarry now scores higher; if it
//! switched, or the sound was of the attended quarry, the hearing rule
//! above runs on the attended channel's interest and track. So a hunt on a
//! swarm turns into a hunt on the sub (and back) without passing through
//! LoseInterest, and Silence is the attended quarry's silence. With an empty
//! prey list nothing changes (the Latcher).
//!
//! Actions: entering Attack sets `strike` or `attach` (once); leaving Attack
//! in attach mode sets `release`.

use pinger_core::{EmissionKind, StableHasher, TrenchPos};
use rand_chacha::ChaCha8Rng;
use rand_chacha::rand_core::Rng;
use serde::{Deserialize, Serialize};

use crate::memory::{Memory, Quarry, Territory};
use crate::nav::{NavGraph, Navigator, NodeId, distance};
use crate::perception::Heard;

mod aftermath;
use aftermath::Aftermath;
pub use aftermath::AftermathTuning;

/// The FSM state.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum BrainState {
    /// Resting at home (no patrol).
    Idle,
    /// Walking the patrol loop; `leg` indexes `Territory::patrol`.
    Patrol {
        /// The patrol node it is heading for.
        leg: u32,
    },
    /// Going to look at where a sound came from.
    Investigate {
        /// The estimated origin.
        target: TrenchPos,
    },
    /// Closing in; every new sound refreshes the target.
    Hunt {
        /// The latest fused origin estimate.
        target: TrenchPos,
    },
    /// In contact: striking, or attached.
    Attack,
    /// Giving up: lingers, then goes back to patrol or home.
    LoseInterest,
    /// Feeding on prey it caught (P6-12, open question Q212): holds still
    /// for `targets.feed_s`, deaf to everything (it remembers what it hears,
    /// but nothing moves it), then goes back to patrol or home.
    Feed,
}

impl BrainState {
    /// Short label for logs and overlays.
    pub fn label(&self) -> &'static str {
        match self {
            Self::Idle => "idle",
            Self::Patrol { .. } => "patrol",
            Self::Investigate { .. } => "investigate",
            Self::Hunt { .. } => "hunt",
            Self::Attack => "attack",
            Self::LoseInterest => "lose_interest",
            Self::Feed => "feed",
        }
    }

    /// Investigating or hunting.
    pub fn engaged(&self) -> bool {
        matches!(self, Self::Investigate { .. } | Self::Hunt { .. })
    }

    /// The same variant (ignoring targets and legs).
    pub fn same_kind(&self, other: &Self) -> bool {
        std::mem::discriminant(self) == std::mem::discriminant(other)
    }

    /// Feed into a checksum.
    pub fn hash_into(&self, h: &mut StableHasher) {
        match *self {
            Self::Idle => h.write(&[0]),
            Self::Patrol { leg } => h.write(&[1]).write_u64(u64::from(leg)),
            Self::Investigate { target } => {
                h.write(&[2]).write_f32s(&[target.x, target.y, target.z])
            }
            Self::Hunt { target } => h.write(&[3]).write_f32s(&[target.x, target.y, target.z]),
            Self::Attack => h.write(&[4]),
            Self::LoseInterest => h.write(&[5]),
            Self::Feed => h.write(&[6]),
        };
    }
}

/// What moves the FSM. See the [module docs](self) for where each comes from.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Stimulus {
    /// A sound worth a look, from (estimated) `origin`.
    Noticed(TrenchPos),
    /// Interest reached the hunt threshold; the latest estimate.
    Alarmed(TrenchPos),
    /// Reached the current goal.
    Arrived,
    /// No counted sound for the state's time limit.
    Silence,
    /// Touching the sub's hull.
    Contact,
    /// Knocked off, let go, or the strike is over.
    Released,
    /// The linger after losing interest (or the feeding) is over.
    Settled,
    /// Caught the prey it was after (P6-12).
    Caught,
}

/// The transition table: the state after `stimulus` in `state`, for a
/// creature with `patrol_len` patrol nodes. Pure; see the
/// [module docs](self).
pub fn transition(state: BrainState, stimulus: Stimulus, patrol_len: usize) -> BrainState {
    use BrainState as S;
    use Stimulus as E;
    match (state, stimulus) {
        // Feeding: nothing moves it until it is done.
        (S::Feed, E::Settled) if patrol_len > 0 => S::Patrol { leg: 0 },
        (S::Feed, E::Settled) => S::Idle,
        (S::Feed, _) => S::Feed,
        (S::Attack, E::Caught) => S::Attack,
        (_, E::Caught) => S::Feed,
        // Hearing.
        (S::Idle | S::Patrol { .. } | S::Investigate { .. } | S::LoseInterest, E::Noticed(o)) => {
            S::Investigate { target: o }
        }
        (S::Hunt { .. }, E::Noticed(o)) => S::Hunt { target: o },
        (S::Attack, E::Noticed(_) | E::Alarmed(_)) => S::Attack,
        (_, E::Alarmed(o)) => S::Hunt { target: o },
        // Getting there.
        (S::Patrol { leg }, E::Arrived) => S::Patrol {
            leg: if patrol_len == 0 {
                0
            } else {
                (leg + 1) % patrol_len as u32
            },
        },
        (s, E::Arrived) => s,
        // Giving up.
        (S::Investigate { .. } | S::Hunt { .. } | S::Attack, E::Silence) => S::LoseInterest,
        (s, E::Silence) => s,
        // Contact.
        (S::LoseInterest, E::Contact) => S::LoseInterest,
        (_, E::Contact) => S::Attack,
        (S::Attack, E::Released) => S::LoseInterest,
        (s, E::Released) => s,
        // Back to routine.
        (S::LoseInterest, E::Settled) if patrol_len > 0 => S::Patrol { leg: 0 },
        (S::LoseInterest, E::Settled) => S::Idle,
        (s, E::Settled) => s,
    }
}

/// Whom a hunter goes after among what it hears (P6-12, open question
/// Q211), and what a catch does (Q212). The defaults hunt nothing as prey.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TargetTuning {
    /// Sounds heard as prey (their own channel); everything else is the sub.
    pub prey_kinds: Vec<pinger_core::EmissionKind>,
    /// Score bonus of prey over the sub (interest units, may be negative).
    pub prey_bias: f32,
    /// Score lost per second of silence (interest units per second, >= 0).
    pub stale_per_s: f32,
    /// The other quarry must outscore the attended one by this (>= 0).
    pub switch_margin: f32,
    /// Seconds it feeds after a catch (>= 0).
    pub feed_s: f32,
}

impl Default for TargetTuning {
    fn default() -> Self {
        Self {
            prey_kinds: Vec::new(),
            prey_bias: 0.0,
            stale_per_s: 0.05,
            switch_margin: 0.1,
            feed_s: 0.0,
        }
    }
}

/// What a creature does on contact with the sub.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ContactMode {
    /// One hit (the Listener, P3-06), then recoil.
    Strike,
    /// Hold on (the Latcher, P3-05) until dislodged or the sub goes quiet.
    Attach,
}

/// The behaviour constants of one species (`assets/tuning/fauna.ron`). See
/// the [module docs](self) and `crate::memory` for how they are used.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BrainTuning {
    /// A sound counts only at or above this SNR, dB.
    pub min_snr_db: f32,
    /// Interest a counted sound adds at `min_snr_db` (per second for continuous sources).
    pub interest_base: f32,
    /// Extra interest per dB of SNR above `min_snr_db`.
    pub interest_per_db: f32,
    /// Most interest one sound (or one second of a continuous one) adds.
    pub max_gain_per_heard: f32,
    /// Interest lost per second (linear, never below 0).
    pub interest_decay_per_s: f32,
    /// Interest at which a sound is investigated, `[0, 1]`.
    pub investigate_interest: f32,
    /// Interest at which the creature hunts, `[investigate_interest, 1]`.
    pub hunt_interest: f32,
    /// `T`: seconds without a counted sound before an investigation or hunt is given up.
    pub lose_interest_after_s: f32,
    /// Seconds without a counted sound before letting go in Attack.
    pub release_after_s: f32,
    /// Seconds in Attack before the strike is over, or before an attached
    /// creature lets go however loud the hull (`None`: only touch or silence
    /// ends it).
    pub attack_hold_s: Option<f32>,
    /// What contact does.
    pub contact: ContactMode,
    /// Strike mode: the interest the struck quarry (always the sub) is reset
    /// to when the strike ends and the brain leaves Attack for LoseInterest
    /// (Q225), so a struck sub gets a window to go dark before fresh noise
    /// re-engages the hunter. `[0, 1]`, default 0.
    pub post_strike_interest: f32,
    /// Strike mode: seconds after a strike ends during which the creature is
    /// wary of the sub (see the [module docs](self)): the sub's sounds raise
    /// no interest and its hull is not struck. `>= 0`; 0: none.
    pub post_strike_warning_s: f32,
    /// Strike mode: hearing one of the sub's active pings while wary ends
    /// the warning at once (and counts as any heard sound).
    pub ping_ends_warning: bool,
    /// Strike mode, with `ping_ends_warning` (Q318): for this many seconds
    /// from a warning's start, a ping does not end it: a ping already on
    /// its way, or sent before the pilot can have heard the knock, is not
    /// answering back. `>= 0`; 0: none.
    pub ping_grace_s: f32,
    /// Strike mode (Q316): with this, a warning outlasts
    /// `post_strike_warning_s` until the creature's estimate of the sub is
    /// farther than this many metres (or `warning_max_s` has passed), so a
    /// sub that is still beside it is not struck the moment a timer runs
    /// out. `None`: the warning ends after `post_strike_warning_s`.
    pub warning_release_m: Option<f32>,
    /// Strike mode, with `warning_release_m`: the longest a warning lasts,
    /// seconds (`>= post_strike_warning_s`).
    pub warning_max_s: f32,
    /// Strike mode (Q316): with this, the creature warns before it strikes.
    /// Engaged on the sub, owing a warning (none within `warning_memory_s`),
    /// it warns once its estimate of the sub is within this many metres.
    /// `None`: it strikes unwarned.
    pub warn_before_strike_m: Option<f32>,
    /// Strike mode, with `warn_before_strike_m`: seconds a warning counts as
    /// given, from its **end** (it knocks all through it, so from its last
    /// knock, Q346); after that the next strike needs a fresh one.
    pub warning_memory_s: f32,
    /// Sounds of the sub's that still draw it while it is wary (Q316): a
    /// decoy's clicks, so a charge thrown after a knock leads it off. It
    /// may chase one, but it still strikes nothing while wary.
    pub lures: Vec<EmissionKind>,
    /// Strike mode (Q317): no two warnings alike. Each warning draws its
    /// least time, its longest time and its release distance, and each
    /// approach its knocking distance, as `value · (1 ± j)` from the
    /// creature's seeded stream. `[0, 1)`; 0: the values as written.
    pub warning_jitter: f32,
    /// Strike mode (Q317): the chance that a warning is impatient and ends
    /// at its least time even with the sub still close. `[0, 1]`.
    pub impatient_chance: f32,
    /// Strike mode (Q322): heard, never met. The sub's sounds never draw
    /// it and its hull is never struck; hearing the sub, it warns from
    /// where it is instead, at most once per `warning_memory_s` (a
    /// `post_strike_warning_s` > 0 is needed for the call).
    pub keeps_distance: bool,
    /// A touch counts as `Contact` only if the sub was heard within this
    /// many seconds (Q244): what has made no sound for longer is rock to
    /// the creature, and it noses past. `None`: every touch counts.
    pub contact_needs_sound_within_s: Option<f32>,
    /// Seconds spent lingering after losing interest, unless aftermath applies.
    pub linger_s: f32,
    /// Random spread of the linger, a fraction `[0, 1)`: `linger_s · (1 ± j)`.
    pub linger_jitter: f32,
    /// A pause, slow local probe, then another pause after losing the sub.
    /// `None` preserves the simple stationary linger (e.g. the Latcher).
    pub aftermath: Option<AftermathTuning>,
    /// Estimates older than this start a new track instead of fusing, seconds.
    pub fuse_window_s: f32,
    /// How fast the track's variance grows with time, m²/s (the source may
    /// move; a random walk, so tick-rate independent).
    pub track_diffusion_m2_per_s: f32,
    /// An estimate more than this many combined σ from the track replaces it.
    pub track_gate_sigmas: f32,
    /// A goal (node, home, target) within this is reached, metres.
    pub arrive_radius_m: f32,
    /// Cruising speed on patrol and going home, m/s.
    pub patrol_speed_mps: f32,
    /// Speed when investigating, m/s.
    pub investigate_speed_mps: f32,
    /// Speed when hunting and striking, m/s.
    pub hunt_speed_mps: f32,
    /// Moving slower than this while it has somewhere to go counts as
    /// holding (stalled short of an unreachable goal, Q64), m/s; below
    /// `investigate_speed_mps`.
    pub stall_speed_mps: f32,
    /// Prey and the choice between quarries (P6-12).
    pub targets: TargetTuning,
}

impl Default for BrainTuning {
    fn default() -> Self {
        Self {
            min_snr_db: 6.0,
            interest_base: 0.25,
            interest_per_db: 0.005,
            max_gain_per_heard: 0.45,
            interest_decay_per_s: 0.02,
            investigate_interest: 0.2,
            hunt_interest: 0.6,
            lose_interest_after_s: 20.0,
            release_after_s: 8.0,
            attack_hold_s: Some(2.0),
            contact: ContactMode::Strike,
            post_strike_interest: 0.0,
            post_strike_warning_s: 0.0,
            ping_ends_warning: false,
            ping_grace_s: 0.0,
            warning_release_m: None,
            warning_max_s: 0.0,
            warn_before_strike_m: None,
            warning_memory_s: 0.0,
            lures: Vec::new(),
            warning_jitter: 0.0,
            impatient_chance: 0.0,
            keeps_distance: false,
            contact_needs_sound_within_s: None,
            linger_s: 6.0,
            linger_jitter: 0.25,
            aftermath: None,
            fuse_window_s: 5.0,
            track_diffusion_m2_per_s: 4.0,
            track_gate_sigmas: 3.0,
            arrive_radius_m: 4.0,
            patrol_speed_mps: 1.0,
            investigate_speed_mps: 2.0,
            hunt_speed_mps: 3.0,
            stall_speed_mps: 0.1,
            targets: TargetTuning::default(),
        }
    }
}

impl BrainTuning {
    /// Reject values the brain cannot run with.
    pub fn validate(&self) -> Result<(), String> {
        if let Some(aftermath) = self.aftermath {
            aftermath.validate()?;
        }
        let mut values = vec![
            ("min_snr_db", self.min_snr_db),
            ("interest_base", self.interest_base),
            ("interest_per_db", self.interest_per_db),
            ("max_gain_per_heard", self.max_gain_per_heard),
            ("interest_decay_per_s", self.interest_decay_per_s),
            ("investigate_interest", self.investigate_interest),
            ("hunt_interest", self.hunt_interest),
            ("lose_interest_after_s", self.lose_interest_after_s),
            ("release_after_s", self.release_after_s),
            ("linger_s", self.linger_s),
            ("linger_jitter", self.linger_jitter),
            ("fuse_window_s", self.fuse_window_s),
            ("track_diffusion_m2_per_s", self.track_diffusion_m2_per_s),
            ("track_gate_sigmas", self.track_gate_sigmas),
            ("arrive_radius_m", self.arrive_radius_m),
            ("patrol_speed_mps", self.patrol_speed_mps),
            ("investigate_speed_mps", self.investigate_speed_mps),
            ("hunt_speed_mps", self.hunt_speed_mps),
            ("stall_speed_mps", self.stall_speed_mps),
        ];
        if let Some(hold) = self.attack_hold_s {
            values.push(("attack_hold_s", hold));
        }
        values.push(("targets.stale_per_s", self.targets.stale_per_s));
        values.push(("targets.switch_margin", self.targets.switch_margin));
        values.push(("targets.feed_s", self.targets.feed_s));
        if !self.targets.prey_bias.is_finite() {
            return Err(format!(
                "targets.prey_bias {} must be finite",
                self.targets.prey_bias
            ));
        }
        for (name, v) in &values {
            if !v.is_finite() {
                return Err(format!("{name} {v} must be finite"));
            }
            if *name != "min_snr_db" && *v < 0.0 {
                return Err(format!("{name} {v} must be >= 0"));
            }
        }
        if !(self.investigate_interest <= self.hunt_interest && self.hunt_interest <= 1.0) {
            return Err(format!(
                "need investigate_interest ({}) <= hunt_interest ({}) <= 1",
                self.investigate_interest, self.hunt_interest
            ));
        }
        if !(0.0..=1.0).contains(&self.post_strike_interest) {
            return Err(format!(
                "post_strike_interest {} must be in 0..=1",
                self.post_strike_interest
            ));
        }
        if !(self.post_strike_warning_s >= 0.0 && self.post_strike_warning_s.is_finite()) {
            return Err(format!(
                "post_strike_warning_s {} must be >= 0 and finite",
                self.post_strike_warning_s
            ));
        }
        if !(self.ping_grace_s >= 0.0 && self.ping_grace_s.is_finite()) {
            return Err(format!(
                "ping_grace_s {} must be >= 0 and finite",
                self.ping_grace_s
            ));
        }
        for (name, v) in [
            ("warning_release_m", self.warning_release_m),
            ("warn_before_strike_m", self.warn_before_strike_m),
        ] {
            if v.is_some_and(|m| !(m > 0.0 && m.is_finite())) {
                return Err(format!("{name} {v:?} must be > 0 and finite, or None"));
            }
        }
        if self.warning_release_m.is_some()
            && !(self.warning_max_s >= self.post_strike_warning_s && self.warning_max_s.is_finite())
        {
            return Err(format!(
                "warning_max_s {} must be finite and >= post_strike_warning_s {}",
                self.warning_max_s, self.post_strike_warning_s
            ));
        }
        if !(0.0..1.0).contains(&self.warning_jitter) {
            return Err(format!(
                "warning_jitter {} must be in [0, 1)",
                self.warning_jitter
            ));
        }
        if !(0.0..=1.0).contains(&self.impatient_chance) {
            return Err(format!(
                "impatient_chance {} must be in [0, 1]",
                self.impatient_chance
            ));
        }
        if self.warn_before_strike_m.is_some()
            && !(self.warning_memory_s > 0.0 && self.warning_memory_s.is_finite())
        {
            return Err(format!(
                "warning_memory_s {} must be > 0 and finite",
                self.warning_memory_s
            ));
        }
        if self
            .contact_needs_sound_within_s
            .is_some_and(|s| !(s > 0.0 && s.is_finite()))
        {
            return Err(format!(
                "contact_needs_sound_within_s {:?} must be > 0 and finite, or None",
                self.contact_needs_sound_within_s
            ));
        }
        if self.linger_jitter >= 1.0 {
            return Err(format!("linger_jitter {} must be < 1", self.linger_jitter));
        }
        if self.arrive_radius_m <= 0.0 || self.lose_interest_after_s <= 0.0 {
            return Err("arrive_radius_m and lose_interest_after_s must be > 0".into());
        }
        if self.stall_speed_mps >= self.investigate_speed_mps {
            return Err(format!(
                "stall_speed_mps ({}) must be below investigate_speed_mps ({})",
                self.stall_speed_mps, self.investigate_speed_mps
            ));
        }
        if self.track_gate_sigmas <= 0.0 {
            return Err("track_gate_sigmas must be > 0".into());
        }
        Ok(())
    }
}

/// What the creature feels through its body this tick (the game's contact test).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Touch {
    /// Nothing.
    #[default]
    None,
    /// Touching the sub's hull.
    Contact,
    /// Knocked off (hull scraped rock, deterrent fired, P3-05).
    Dislodged,
    /// Caught the prey it was after (P6-12; the game decides the catch).
    Caught,
}

/// The creature's own state.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct OwnState {
    /// Where it is, metres.
    pub pos: TrenchPos,
}

/// Everything a brain may know this tick. **No field for the sub or any
/// other ground truth**: only what the creature heard, felt, and its own state.
#[derive(Debug, Clone, Copy)]
pub struct BrainInputs<'a> {
    /// Simulation time now, seconds.
    pub time_s: f64,
    /// The creature itself.
    pub own: OwnState,
    /// Sounds that reached it this tick, in a stable order (the game sorts them).
    pub heard: &'a [Heard],
    /// Its contact sense.
    pub touch: Touch,
    /// The sector's navigation graph (public map data).
    pub nav: &'a NavGraph,
    /// The species' constants in force this tick (read every tick: hot reload).
    pub tuning: &'a BrainTuning,
}

/// One-shot actions for the game crate to carry out.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Actions {
    /// Deliver a strike (damage; the game makes the impact sound).
    pub strike: bool,
    /// Attach to the hull.
    pub attach: bool,
    /// Let go of the hull.
    pub release: bool,
}

/// What a brain wants this tick; the game crate steers.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Intent {
    /// Steer for this point (a nav node or the final target); `None` = hold position.
    pub waypoint: Option<TrenchPos>,
    /// Desired speed toward `waypoint`, m/s (0 when holding).
    pub speed_mps: f32,
    /// Desired depth, metres (the waypoint's; `None` when holding).
    pub depth_target_m: Option<f32>,
    /// One-shot actions.
    pub actions: Actions,
}

impl Intent {
    /// Hold position.
    pub const HOLD: Intent = Intent {
        waypoint: None,
        speed_mps: 0.0,
        depth_target_m: None,
        actions: Actions {
            strike: false,
            attach: false,
            release: false,
        },
    };

    /// Feed into a checksum.
    pub fn hash_into(&self, h: &mut StableHasher) {
        match self.waypoint {
            Some(p) => h.write_bool(true).write_f32s(&[p.x, p.y, p.z]),
            None => h.write_bool(false),
        };
        h.write_f32(self.speed_mps);
        match self.depth_target_m {
            Some(z) => h.write_bool(true).write_f32(z),
            None => h.write_bool(false),
        };
        h.write(&[
            u8::from(self.actions.strike),
            u8::from(self.actions.attach),
            u8::from(self.actions.release),
        ]);
    }
}

/// A creature brain. See the [module docs](self) for the contract.
pub trait Brain {
    /// Advance by `dt` seconds and say what to do. `rng` is this creature's
    /// seeded stream for this tick (`crate::creature_rng`).
    fn tick(&mut self, inputs: &BrainInputs, dt: f32, rng: &mut ChaCha8Rng) -> Intent;

    /// The current FSM state.
    fn state(&self) -> BrainState;

    /// Feed the whole brain state into a checksum (floats by bit pattern).
    fn hash_into(&self, h: &mut StableHasher);
}

/// The shared FSM brain, configured per species by [`BrainTuning`]. See the
/// [module docs](self).
#[derive(Debug, Clone, PartialEq)]
pub struct CreatureBrain {
    state: BrainState,
    memory: Memory,
    nav: Navigator,
    /// Seconds in the current state (variant).
    state_time_s: f32,
    /// How long this LoseInterest lingers (drawn on entry).
    linger_for_s: f32,
    /// Seconds holding position in the current state (at the goal, unable
    /// to reach it, or stalled short of it).
    at_goal_s: f32,
    /// Where it was on its last tick (`None` before the first): how far it
    /// moved tells a stall.
    last_pos: Option<TrenchPos>,
    /// Seconds into its current warning of the sub (`None`: not wary).
    warning_s: Option<f32>,
    /// Seconds since its last warning ended, 0 while one runs (`None`: it
    /// never warned, or the sub left).
    since_warned_s: Option<f32>,
    /// The current warning's values (Q317), drawn when it began.
    warning_draw: WarningDraw,
    /// How close it lets the sub come before it knocks (Q317), drawn
    /// before each approach (`None`: not drawn yet).
    knock_m: Option<f32>,
    /// Planned from a heard estimate on entry; never follows an unheard sub.
    aftermath: Option<Aftermath>,
}

impl CreatureBrain {
    /// A creature at rest in `territory`: Patrol if it has a patrol (heading
    /// for its first node), else Idle.
    pub fn new(territory: Territory) -> Self {
        let state = if territory.patrol.is_empty() {
            BrainState::Idle
        } else {
            BrainState::Patrol { leg: 0 }
        };
        Self {
            state,
            memory: Memory::new(territory),
            nav: Navigator::default(),
            state_time_s: 0.0,
            linger_for_s: 0.0,
            at_goal_s: 0.0,
            last_pos: None,
            warning_s: None,
            since_warned_s: None,
            warning_draw: WarningDraw::default(),
            knock_m: None,
            aftermath: None,
        }
    }

    /// Seconds into its current warning of the sub (`None`: not wary).
    pub fn warning_s(&self) -> Option<f32> {
        self.warning_s
    }

    /// Whether it is wary of the sub now (a warning is running).
    pub fn is_wary(&self) -> bool {
        self.warning_s.is_some()
    }

    /// Whether it owes the sub a warning before it may strike (Q316): it
    /// warns first, has none running, and gave none within
    /// `warning_memory_s`.
    pub fn owes_warning(&self, t: &BrainTuning) -> bool {
        t.contact == ContactMode::Strike
            && t.warn_before_strike_m.is_some()
            && t.post_strike_warning_s > 0.0
            && self.warning_s.is_none()
            && self.since_warned_s.is_none_or(|s| s > t.warning_memory_s)
    }

    /// Whether a touch of the sub's hull would be a strike now: engaged,
    /// not wary, owing no warning, and the hull not rock to it. The game's
    /// contact test asks before it hits.
    pub fn will_strike(&self, t: &BrainTuning) -> bool {
        !t.keeps_distance
            && self.state.engaged()
            && !self.is_wary()
            && !self.owes_warning(t)
            && !self.hull_is_rock(t)
    }

    /// Start a warning of the sub (after a strike, or instead of one):
    /// interest in it drops to `post_strike_interest`.
    fn begin_warning(&mut self, t: &BrainTuning, rng: &mut ChaCha8Rng) {
        self.memory
            .set_interest(Quarry::Sub, t.post_strike_interest);
        if t.post_strike_warning_s > 0.0 {
            self.warning_s = Some(0.0);
            self.since_warned_s = Some(0.0);
            self.warning_draw = WarningDraw::draw(t, rng);
            // The next approach draws its own knocking distance.
            self.knock_m = None;
        }
    }

    /// How the warning, `w` seconds in, ends this tick, if it does (pings
    /// aside).
    fn warning_end(&self, w: f32, inputs: &BrainInputs) -> Option<WarningEnd> {
        let d = self.warning_draw;
        if w < d.least_s {
            return None;
        }
        let Some(release) = d.release_m.filter(|_| !d.impatient) else {
            return Some(WarningEnd::Ran);
        };
        let left = self
            .memory
            .channel(Quarry::Sub)
            .track
            .is_none_or(|k| distance(inputs.own.pos, k.estimate) > release);
        if left {
            Some(WarningEnd::Left)
        } else if w >= d.max_s {
            Some(WarningEnd::Ran)
        } else {
            None
        }
    }

    /// Whether it attends to the sub and estimates it within `r` metres.
    fn sub_within(&self, inputs: &BrainInputs, r: f32) -> bool {
        self.memory.quarry == Quarry::Sub
            && self
                .memory
                .track
                .is_some_and(|k| distance(inputs.own.pos, k.estimate) <= r)
    }

    /// Whether the sub's hull is rock to it now (Q244): with
    /// `contact_needs_sound_within_s`, the sub has not been heard for
    /// longer than that. The game's contact test asks before it hits.
    pub fn hull_is_rock(&self, t: &BrainTuning) -> bool {
        t.contact_needs_sound_within_s
            .is_some_and(|fresh| self.memory.channel(Quarry::Sub).since_heard_s > fresh)
    }

    /// What it remembers.
    pub fn memory(&self) -> &Memory {
        &self.memory
    }

    /// Its route through the nav graph.
    pub fn navigator(&self) -> &Navigator {
        &self.nav
    }

    /// Seconds in the current state.
    pub fn state_time_s(&self) -> f32 {
        self.state_time_s
    }

    fn apply(
        &mut self,
        stimulus: Stimulus,
        inputs: &BrainInputs,
        rng: &mut ChaCha8Rng,
        actions: &mut Actions,
    ) {
        let patrol_len = self.memory.territory.patrol.len();
        let mut next = transition(self.state, stimulus, patrol_len);
        if next.same_kind(&self.state) {
            self.state = next;
            return;
        }
        let t = inputs.tuning;
        if self.state == BrainState::Attack && t.contact == ContactMode::Attach {
            actions.release = true;
        }
        // The strike is over (Q225): reset the struck quarry's interest.
        // A strike always hits the sub (a catch of prey is Feed, not
        // Attack), so this targets the sub's channel whatever the brain was
        // attending to, and leaves prey catches/feeding alone. Attach-mode
        // creatures (the Latcher) keep their own release rule.
        if self.state == BrainState::Attack
            && next == BrainState::LoseInterest
            && t.contact == ContactMode::Strike
        {
            self.begin_warning(t, rng);
        }
        self.aftermath = None;
        match next {
            BrainState::Attack => match t.contact {
                ContactMode::Strike => actions.strike = true,
                ContactMode::Attach => actions.attach = true,
            },
            BrainState::LoseInterest => {
                let u = (rng.next_u32() >> 8) as f32 / (1u32 << 24) as f32;
                self.linger_for_s = t.linger_s * (1.0 + t.linger_jitter * (2.0 * u - 1.0));
                if self.memory.quarry == Quarry::Sub
                    && let (Some(tuning), Some(track)) = (t.aftermath, self.memory.track)
                {
                    self.linger_for_s =
                        tuning.pause_s * (1.0 + tuning.pause_jitter * (2.0 * u - 1.0));
                    self.aftermath = Some(Aftermath::new(
                        inputs.own.pos,
                        track.estimate,
                        self.linger_for_s,
                        tuning,
                        rng,
                    ));
                    self.linger_for_s += tuning.probe_s + tuning.settle_s;
                }
            }
            BrainState::Feed => {
                // What it heard of the prey is over; the sub's channel stays.
                self.memory.forget(Quarry::Prey);
                self.memory.choose(t);
                self.linger_for_s = t.targets.feed_s;
            }
            BrainState::Patrol { .. } => {
                // Resume at the patrol node nearest it (lowest index on a tie).
                let pos = inputs.own.pos;
                let mut best: Option<(f32, u32)> = None;
                for (i, id) in self.memory.territory.patrol.iter().enumerate() {
                    if let Some(n) = inputs.nav.node(*id) {
                        let d = distance(pos, n.pos);
                        if best.is_none_or(|(bd, _)| d < bd) {
                            best = Some((d, i as u32));
                        }
                    }
                }
                next = BrainState::Patrol {
                    leg: best.map_or(0, |(_, i)| i),
                };
            }
            _ => {}
        }
        self.state = next;
        self.state_time_s = 0.0;
        self.at_goal_s = 0.0;
        self.nav.reset();
    }

    /// The hearing rule on the attended quarry: `Alarmed` at
    /// `hunt_interest`, else `Noticed` at `investigate_interest` or while
    /// engaged, else nothing.
    fn react(&mut self, inputs: &BrainInputs, rng: &mut ChaCha8Rng, actions: &mut Actions) {
        let t = inputs.tuning;
        let Some(track) = self.memory.track else {
            return;
        };
        let interest = self.memory.interest;
        let stimulus = if interest >= t.hunt_interest {
            Some(Stimulus::Alarmed(track.estimate))
        } else if interest >= t.investigate_interest || self.state.engaged() {
            Some(Stimulus::Noticed(track.estimate))
        } else {
            None
        };
        if let Some(s) = stimulus {
            self.apply(s, inputs, rng, actions);
        }
    }

    /// The quarry it attends to (P6-12): the sub, until prey outscores it.
    pub fn quarry(&self) -> Quarry {
        self.memory.quarry
    }

    /// The point the current state heads for, if any.
    fn goal(&self, inputs: &BrainInputs) -> Option<TrenchPos> {
        match self.state {
            BrainState::Idle => Some(self.memory.territory.home),
            BrainState::Patrol { leg } => self
                .memory
                .territory
                .patrol
                .get(leg as usize)
                .and_then(|&id| inputs.nav.node(id))
                .map(|n| n.pos),
            BrainState::Investigate { target } | BrainState::Hunt { target } => Some(target),
            BrainState::Attack => match inputs.tuning.contact {
                ContactMode::Strike => self.memory.track.map(|t| t.estimate),
                ContactMode::Attach => None,
            },
            BrainState::LoseInterest => self.aftermath.and_then(|a| a.goal(self.state_time_s)),
            BrainState::Feed => None,
        }
    }

    fn speed(&self, t: &BrainTuning) -> f32 {
        match self.state {
            BrainState::Idle | BrainState::Patrol { .. } => t.patrol_speed_mps,
            BrainState::Investigate { .. } => t.investigate_speed_mps,
            BrainState::Hunt { .. } | BrainState::Attack => t.hunt_speed_mps,
            BrainState::LoseInterest => t.aftermath.map_or(0.0, |a| a.speed_mps),
            BrainState::Feed => 0.0,
        }
    }
}

/// A creature that has made no way for this long, s, plans its route again.
const REPLAN_AFTER_S: f32 = 2.0;

impl Brain for CreatureBrain {
    fn tick(&mut self, inputs: &BrainInputs, dt: f32, rng: &mut ChaCha8Rng) -> Intent {
        let t = inputs.tuning;
        let mut actions = Actions::default();
        self.state_time_s += dt.max(0.0);
        self.memory.pass(dt, t);
        if let Some(s) = &mut self.since_warned_s {
            // It knocks all through a warning.
            *s = if self.warning_s.is_some() {
                0.0
            } else {
                *s + dt.max(0.0)
            };
        }
        if let Some(w) = &mut self.warning_s {
            *w += dt.max(0.0);
        }
        if let Some(w) = self.warning_s
            && let Some(end) = self.warning_end(w, inputs)
        {
            self.warning_s = None;
            // The intruder did as it was told: the next time, it is warned
            // again first (Q316).
            if end == WarningEnd::Left {
                self.since_warned_s = None;
            }
        }
        let mut wary = self.warning_s.is_some();

        // 1. Hearing (and the choice of quarry, P6-12).
        for heard in inputs.heard {
            if !self.memory.hear(heard, t) {
                continue;
            }
            // Wary of the sub: its sounds move the track and nothing else.
            // A ping ends it, after the grace (Q318).
            if wary
                && t.ping_ends_warning
                && matches!(heard.emission_kind, EmissionKind::Ping(_))
                && self.warning_s.is_some_and(|w| w >= t.ping_grace_s)
            {
                self.warning_s = None;
                wary = false;
            }
            // Heard, never met (Q322): it warns from where it is, and the
            // sub's sounds go no further.
            let of_sub =
                Quarry::of(heard, t) == Quarry::Sub && !t.lures.contains(&heard.emission_kind);
            if of_sub
                && t.keeps_distance
                && !wary
                && self.since_warned_s.is_none_or(|s| s > t.warning_memory_s)
                && t.post_strike_warning_s > 0.0
            {
                self.begin_warning(t, rng);
                wary = true;
            }
            if of_sub && (wary || t.keeps_distance) {
                self.memory
                    .set_interest(Quarry::Sub, t.post_strike_interest);
                continue;
            }
            let attended = Quarry::of(heard, t) == self.memory.quarry;
            if self.memory.choose(t) || attended {
                self.react(inputs, rng, &mut actions);
            }
        }
        if self.memory.choose(t) {
            self.react(inputs, rng, &mut actions);
        }
        // 1b. Warn first (Q316): engaged on the sub, owing a warning, and
        // close by its estimate of a sub it still hears (not one that is
        // rock to it: no knock at an empty spot): it warns and backs off
        // instead of closing.
        if self.state.engaged() && self.owes_warning(t) && !self.hull_is_rock(t) {
            // Its knocking distance for this approach (Q317), drawn the
            // first time it is needed.
            if self.knock_m.is_none()
                && let Some(r) = t.warn_before_strike_m
            {
                self.knock_m = Some(r * spread(rng, t.warning_jitter));
            }
        }
        if self.state.engaged()
            && self.owes_warning(t)
            && !self.hull_is_rock(t)
            && self.knock_m.is_some_and(|r| self.sub_within(inputs, r))
        {
            self.begin_warning(t, rng);
            self.apply(Stimulus::Silence, inputs, rng, &mut actions);
            wary = true;
        }
        // 2. Touch.
        match inputs.touch {
            // Wary: it knows the hull is not food and gives it room.
            Touch::Contact if wary || t.keeps_distance => {}
            // A hull that has been silent this long is rock to it (Q244).
            Touch::Contact if self.hull_is_rock(t) => {}
            // Owing a warning (Q316): the game does not hit; nor does it.
            Touch::Contact if self.owes_warning(t) => {}
            Touch::Contact => self.apply(Stimulus::Contact, inputs, rng, &mut actions),
            Touch::Dislodged => self.apply(Stimulus::Released, inputs, rng, &mut actions),
            Touch::Caught => self.apply(Stimulus::Caught, inputs, rng, &mut actions),
            Touch::None => {}
        }
        // 3. Attack hold.
        if self.state == BrainState::Attack
            && t.attack_hold_s
                .is_some_and(|hold| self.state_time_s >= hold)
        {
            self.apply(Stimulus::Released, inputs, rng, &mut actions);
        }
        // 4. Silence.
        let quiet = self.memory.since_heard_s;
        let silent = match self.state {
            // An attached creature waits out the silence on the hull (Q309): one
            // that took hold of a sub already quiet for this long would let go
            // in the tick it attached.
            BrainState::Attack if t.contact == ContactMode::Attach => {
                quiet.min(self.state_time_s) >= t.release_after_s
            }
            BrainState::Attack => quiet >= t.release_after_s,
            BrainState::Hunt { .. } => quiet >= t.lose_interest_after_s,
            BrainState::Investigate { .. } => quiet.min(self.at_goal_s) >= t.lose_interest_after_s,
            _ => false,
        };
        if silent {
            self.apply(Stimulus::Silence, inputs, rng, &mut actions);
        }
        // 5. Settled.
        if matches!(self.state, BrainState::LoseInterest | BrainState::Feed)
            && self.state_time_s >= self.linger_for_s
        {
            self.apply(Stimulus::Settled, inputs, rng, &mut actions);
        }
        // 6. Navigate; Arrived. A patrol that reaches its node heads for the
        // next one in the same tick.
        let mut steer = None;
        for _ in 0..2 {
            let Some(goal) = self.goal(inputs) else {
                steer = None;
                break;
            };
            let s = self
                .nav
                .steer(inputs.nav, inputs.own.pos, goal, t.arrive_radius_m);
            steer = Some(s);
            if !s.arrived {
                break;
            }
            let before = self.state;
            self.apply(Stimulus::Arrived, inputs, rng, &mut actions);
            if self.state == before {
                break;
            }
        }
        // 7. Intent. Holding: no waypoint, or stalled (it moved less than
        // `stall_speed_mps` would take it since the last tick).
        let waypoint = steer.and_then(|s| s.waypoint);
        let dt_s = dt.max(0.0);
        let stalled = self
            .last_pos
            .is_some_and(|p| distance(p, inputs.own.pos) < t.stall_speed_mps * dt_s);
        self.last_pos = Some(inputs.own.pos);
        self.at_goal_s = if waypoint.is_none() || stalled {
            self.at_goal_s + dt_s
        } else {
            0.0
        };
        // Getting nowhere on the way to a node (pushed off its route, it may
        // have rock in between): plan again by another node, now and every
        // `REPLAN_AFTER_S` (Q354). The last leg is left alone: against rock at
        // its target it is as near as it gets.
        let replans = |s: f32| (s / REPLAN_AFTER_S).floor();
        if waypoint.is_some()
            && self.nav.on_the_way()
            && replans(self.at_goal_s) > replans(self.at_goal_s - dt_s).max(0.0)
        {
            self.nav.replan();
        }
        match waypoint {
            Some(w) => Intent {
                waypoint: Some(w),
                speed_mps: self.speed(t),
                depth_target_m: Some(w.z),
                actions,
            },
            None => Intent {
                actions,
                ..Intent::HOLD
            },
        }
    }

    fn state(&self) -> BrainState {
        self.state
    }

    fn hash_into(&self, h: &mut StableHasher) {
        self.state.hash_into(h);
        self.memory.hash_into(h);
        self.nav.hash_into(h);
        h.write_f32s(&[self.state_time_s, self.linger_for_s, self.at_goal_s]);
        let d = self.warning_draw;
        h.write_f32s(&[d.least_s, d.max_s]);
        h.write_bool(d.impatient);
        for v in [
            self.warning_s,
            self.since_warned_s,
            d.release_m,
            self.knock_m,
        ] {
            match v {
                Some(s) => h.write_bool(true).write_f32(s),
                None => h.write_bool(false),
            };
        }
        match self.last_pos {
            Some(p) => h.write_bool(true).write_f32s(&[p.x, p.y, p.z]),
            None => h.write_bool(false),
        };
        // Preserve the legacy hash when aftermath is disabled. Its optional
        // state must still distinguish equal visible states with different plans.
        if let Some(aftermath) = self.aftermath {
            aftermath.hash_into(h);
        }
    }
}

/// `1 ± j`, uniform, from `rng` (`1` when `j` is 0, drawing nothing).
fn spread(rng: &mut ChaCha8Rng, j: f32) -> f32 {
    if j <= 0.0 {
        return 1.0;
    }
    let u = (rng.next_u32() >> 8) as f32 / (1u32 << 24) as f32;
    1.0 + j * (2.0 * u - 1.0)
}

/// One warning's values (Q317), drawn when it begins.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
struct WarningDraw {
    /// It holds off at least this long, seconds.
    least_s: f32,
    /// ... and at most this long, seconds (with a release distance).
    max_s: f32,
    /// It lets the sub go once it places it farther than this, metres.
    release_m: Option<f32>,
    /// It ends at `least_s` whatever the sub does.
    impatient: bool,
}

impl WarningDraw {
    fn draw(t: &BrainTuning, rng: &mut ChaCha8Rng) -> Self {
        let j = t.warning_jitter;
        let least_s = t.post_strike_warning_s * spread(rng, j);
        let max_s = (t.warning_max_s * spread(rng, j)).max(least_s);
        let release_m = t.warning_release_m.map(|r| r * spread(rng, j));
        let impatient = t.impatient_chance > 0.0
            && ((rng.next_u32() >> 8) as f32 / (1u32 << 24) as f32) < t.impatient_chance;
        Self {
            least_s,
            max_s,
            release_m,
            impatient,
        }
    }
}

/// How a warning ended (Q316).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum WarningEnd {
    /// Its time ran out with the sub still close (or no release distance).
    Ran,
    /// The sub's estimate moved out past `warning_release_m`.
    Left,
}

/// Patrol nodes by name, for building a [`Territory`] from a nav graph.
/// Unknown names are skipped.
pub fn patrol_by_name(nav: &NavGraph, names: &[&str]) -> Vec<NodeId> {
    names.iter().filter_map(|n| nav.find(n)).collect()
}

#[cfg(test)]
mod tests;
