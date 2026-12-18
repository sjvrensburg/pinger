//! Moss speaking on the comms screen (2026-12-18): short voiced lines with a
//! talking-head clip, said when something the pilot can perceive happens.
//!
//! The lines and their triggers are text (`assets/text/moss_lines.ron`,
//! [`MossLines`]); [`MossComms`] is the state of who is saying what, stepped
//! once a fixed tick by [`derive_moss`] from perception data only:
//!
//! | Trigger | From |
//! |---|---|
//! | [`MossTrigger::DiveStart`] | `after_s` seconds into the dive |
//! | [`MossTrigger::RecorderAboard`] | the cargo count rising (`RecorderState::aboard`, on the cargo panel) |
//! | [`MossTrigger::LinkBack`] | the comms link returning ([`CommsDropout`] ending) |
//! | [`MossTrigger::ListenerWarning`] | a heard `listener.warning` cue that is not from above |
//! | [`MossTrigger::Strike`] | a damaging impact within `strike_after_warning_s` of a heard warning |
//! | [`MossTrigger::Latcher`] | a heard `latcher.scrape` cue (a Latcher scrapes only while attached) |
//!
//! Moss is heard only while the link is up: a line in progress is cut when
//! the link drops, and lines that come up meanwhile are dropped (except
//! [`MossTrigger::LinkBack`], which is the link coming back). One line at a
//! time: a higher `priority` cuts in, a lower or equal one waits up to
//! `pending_max_s`.
//!
//! # Agent parity (ADR 0008)
//! The words are perception data: each line that starts is a `moss_said`
//! game event with its id and text (`agent::events`), the same words the
//! subtitle shows. The voice and the clip only present it (`audio::comms`,
//! `console`). Not hashed: it follows from hashed state and the text files.

use bevy::prelude::*;
use pinger_core::units::FIXED_TICK_HZ;
use serde::Deserialize;

use super::hearing::{Elevation, HearingState};
use super::impact::{ImpactObservation, ImpactSeverity};
use super::thermocline::CommsDropout;
use crate::flow::GameText;
use crate::recorders::RecorderState;
use crate::sim::SimTick;

/// What makes Moss say a line.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub enum MossTrigger {
    /// The dive started (`after_s` later).
    DiveStart,
    /// A recorder came aboard.
    RecorderAboard,
    /// The comms link came back after a thermocline crossing.
    LinkBack,
    /// The Listener's warning call was heard (not from above).
    ListenerWarning,
    /// A hit that hurt soon after a heard warning.
    Strike,
    /// A Latcher's scrape was heard.
    Latcher,
}

/// One line. See `assets/text/moss_lines.ron`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct MossLine {
    /// Its id: the voice file `audio/comms/<id>.wav`, the clip
    /// `art/comms/clips/<id>.png` and the `moss_said` event's `line`.
    pub id: String,
    /// When.
    pub trigger: MossTrigger,
    /// For [`MossTrigger::DiveStart`]: seconds into the dive.
    #[serde(default)]
    pub after_s: u32,
    /// What he says (the subtitle and the transcript).
    pub text: String,
    /// The take's length, milliseconds (how long the line holds the link).
    pub ms: u32,
    /// Frames in the clip, 0 for none.
    #[serde(default)]
    pub frames: u32,
    /// Higher cuts in on lower.
    #[serde(default)]
    pub priority: u8,
    /// At most once a dive.
    #[serde(default)]
    pub once_per_dive: bool,
    /// Least seconds before the same line again.
    #[serde(default)]
    pub cooldown_s: u32,
}

/// All of Moss's voiced lines (`moss_lines.ron`).
#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
pub struct MossLines {
    /// How long after a heard warning a damaging hit counts as a strike, s.
    pub strike_after_warning_s: u32,
    /// How long a line may wait behind another, s.
    pub pending_max_s: u32,
    /// Level of the voice on the hull bus, dB (presentation only).
    #[serde(default)]
    pub voice_db: i32,
    /// The lines.
    pub lines: Vec<MossLine>,
}

/// A line being said.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Speaking {
    /// Index into [`MossLines::lines`].
    pub line: usize,
    /// The line's id.
    pub id: String,
    /// Its text.
    pub text: String,
    /// The tick it started.
    pub start_tick: u64,
    /// The first tick after it.
    pub end_tick: u64,
    /// Frames in its clip.
    pub frames: u32,
}

impl Speaking {
    /// Seconds into the line at `tick`.
    pub fn elapsed_s(&self, tick: u64) -> f32 {
        tick.saturating_sub(self.start_tick) as f32 / FIXED_TICK_HZ as f32
    }
}

/// What the triggers see on one tick (all perceived).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct MossInputs {
    /// The comms link is up.
    pub link: bool,
    /// Recorders aboard.
    pub aboard: u32,
    /// A `listener.warning` cue not from above started this tick.
    pub warning_heard: bool,
    /// A damaging impact was felt this tick.
    pub damaging_hit: bool,
    /// A `latcher.scrape` cue started this tick.
    pub scrape_heard: bool,
}

/// Who is saying what. See the [module docs](self).
#[derive(Resource, Debug, Clone, PartialEq, Default)]
pub struct MossComms {
    /// The line being said, if any.
    pub speaking: Option<Speaking>,
    /// Lines said this dive, oldest first: (tick, line index).
    pub said: Vec<(u64, usize)>,
    /// The dive's first tick.
    dive_tick: Option<u64>,
    /// A line waiting for the current one to end: (line, tick it came up).
    pending: Option<(usize, u64)>,
    /// The tick the last warning was heard.
    last_warning: Option<u64>,
    /// Last tick's link and cargo count.
    last_link: Option<bool>,
    last_aboard: Option<u32>,
}

impl MossComms {
    /// A fresh state for a dive starting at `tick`.
    pub fn new(tick: u64) -> Self {
        Self {
            dive_tick: Some(tick),
            ..Self::default()
        }
    }

    /// The line that started on `tick`, if one did.
    pub fn started_on(&self, tick: u64) -> Option<&Speaking> {
        self.speaking.as_ref().filter(|s| s.start_tick == tick)
    }

    fn said_last(&self, line: usize) -> Option<u64> {
        self.said
            .iter()
            .rev()
            .find(|(_, l)| *l == line)
            .map(|(t, _)| *t)
    }

    fn allowed(&self, line: usize, l: &MossLine, tick: u64) -> bool {
        match self.said_last(line) {
            None => true,
            Some(_) if l.once_per_dive => false,
            Some(t) => tick.saturating_sub(t) >= secs(l.cooldown_s),
        }
    }

    /// One fixed tick. Returns the line that started, if any.
    pub fn step(&mut self, tick: u64, inp: MossInputs, lines: &MossLines) -> Option<&Speaking> {
        let dive_tick = *self.dive_tick.get_or_insert(tick);
        // What fired this tick.
        let link_back = self.last_link == Some(false) && inp.link;
        let more_aboard = self.last_aboard.is_some_and(|a| inp.aboard > a);
        if inp.warning_heard {
            self.last_warning = Some(tick);
        }
        let strike = inp.damaging_hit
            && self
                .last_warning
                .is_some_and(|w| tick.saturating_sub(w) <= secs(lines.strike_after_warning_s));
        self.last_link = Some(inp.link);
        self.last_aboard = Some(inp.aboard);

        // The line ends, or the link cuts it.
        if self
            .speaking
            .as_ref()
            .is_some_and(|s| tick >= s.end_tick || !inp.link)
        {
            self.speaking = None;
        }
        if !inp.link {
            self.pending = None;
            return None;
        }

        let fired = |t: MossTrigger, l: &MossLine| match t {
            MossTrigger::DiveStart => tick == dive_tick + secs(l.after_s),
            MossTrigger::RecorderAboard => more_aboard,
            MossTrigger::LinkBack => link_back,
            MossTrigger::ListenerWarning => inp.warning_heard,
            MossTrigger::Strike => strike,
            MossTrigger::Latcher => inp.scrape_heard,
        };
        // The highest-priority line that fired and may be said (first wins ties).
        let mut best: Option<usize> = None;
        for (i, l) in lines.lines.iter().enumerate() {
            if fired(l.trigger, l)
                && self.allowed(i, l, tick)
                && best.is_none_or(|b| l.priority > lines.lines[b].priority)
            {
                best = Some(i);
            }
        }
        if let Some(b) = best {
            let cuts_in = self
                .speaking
                .as_ref()
                .is_none_or(|s| lines.lines[b].priority > lines.lines[s.line].priority);
            if cuts_in {
                self.start(b, tick, lines);
                return self.speaking.as_ref();
            }
            let better = self
                .pending
                .is_none_or(|(p, _)| lines.lines[b].priority > lines.lines[p].priority);
            if better {
                self.pending = Some((b, tick));
            }
        }
        // A waiting line, once the link is free.
        if self.speaking.is_none()
            && let Some((p, since)) = self.pending.take()
            && tick.saturating_sub(since) <= secs(lines.pending_max_s)
            && self.allowed(p, &lines.lines[p], tick)
        {
            self.start(p, tick, lines);
            return self.speaking.as_ref();
        }
        None
    }

    fn start(&mut self, line: usize, tick: u64, lines: &MossLines) {
        let l = &lines.lines[line];
        let ticks = (u64::from(l.ms) * FIXED_TICK_HZ as u64)
            .div_ceil(1000)
            .max(1);
        self.speaking = Some(Speaking {
            line,
            id: l.id.clone(),
            text: l.text.clone(),
            start_tick: tick,
            end_tick: tick + ticks,
            frames: l.frames,
        });
        self.said.push((tick, line));
    }
}

fn secs(s: u32) -> u64 {
    u64::from(s) * FIXED_TICK_HZ as u64
}

/// `OnEnter(Dive)`: a fresh state.
pub(super) fn reset_moss(tick: Res<SimTick>, mut moss: ResMut<MossComms>) {
    *moss = MossComms::new(tick.0);
}

/// `OnExit(Dive)`: nothing said.
pub(super) fn clear_moss(mut moss: ResMut<MossComms>) {
    *moss = MossComms::default();
}

/// `FixedUpdate`, in a dive, after the guidance (this tick's cues, impacts,
/// cargo and dropout): see the [module docs](self).
#[allow(clippy::too_many_arguments)]
pub(super) fn derive_moss(
    tick: Res<SimTick>,
    mut moss: ResMut<MossComms>,
    text: Option<Res<GameText>>,
    dropout: Res<CommsDropout>,
    impacts: Res<ImpactObservation>,
    hearing: Option<Res<HearingState>>,
    recorders: Option<Res<RecorderState>>,
) {
    let t = tick.0;
    let started = |sig: &str, not_above: bool| {
        hearing.as_deref().is_some_and(|h| {
            h.started_on(t).any(|c| {
                !c.is_self
                    && c.signature_id == sig
                    && !(not_above && c.elevation == Elevation::Above)
            })
        })
    };
    let inp = MossInputs {
        link: !dropout.active(t),
        aboard: recorders.as_deref().map_or(0, RecorderState::aboard),
        warning_heard: started("listener.warning", true),
        damaging_hit: impacts
            .last
            .is_some_and(|f| f.tick == t && f.severity == ImpactSeverity::Damaging),
        scrape_heard: started("latcher.scrape", false),
    };
    let fallback;
    let lines = match text.as_deref() {
        Some(g) => &g.moss,
        None => {
            fallback = GameText::default().moss;
            &fallback
        }
    };
    moss.step(t, inp, lines);
}

#[cfg(test)]
mod tests {
    use super::*;

    const HZ: u64 = FIXED_TICK_HZ as u64;

    fn lines() -> MossLines {
        GameText::default().moss
    }

    fn up() -> MossInputs {
        MossInputs {
            link: true,
            ..MossInputs::default()
        }
    }

    fn id(m: &MossComms) -> Option<&str> {
        m.speaking.as_ref().map(|s| s.id.as_str())
    }

    #[test]
    fn the_shipped_lines_parse_and_cover_every_trigger() {
        let l = lines();
        for t in [
            MossTrigger::DiveStart,
            MossTrigger::RecorderAboard,
            MossTrigger::LinkBack,
            MossTrigger::ListenerWarning,
            MossTrigger::Strike,
            MossTrigger::Latcher,
        ] {
            assert!(l.lines.iter().any(|x| x.trigger == t), "{t:?}");
        }
        for x in &l.lines {
            assert!(!x.text.is_empty() && x.ms > 0, "{}", x.id);
        }
    }

    #[test]
    fn moss_opens_the_dive_after_a_few_seconds_and_only_once() {
        let l = lines();
        let after = secs(l.lines[0].after_s);
        let mut m = MossComms::new(100);
        for t in 100..100 + after {
            assert!(m.step(t, up(), &l).is_none());
        }
        assert_eq!(
            m.step(100 + after, up(), &l).map(|s| s.id.clone()),
            Some("dive_start".into())
        );
        let end = m.speaking.as_ref().expect("speaking").end_tick;
        for t in 100 + after + 1..end + 5 * HZ {
            m.step(t, up(), &l);
        }
        assert_eq!(id(&m), None, "the line ends");
        assert_eq!(m.said.len(), 1);
    }

    #[test]
    fn a_strike_needs_a_warning_first_and_cuts_in() {
        let l = lines();
        let mut m = MossComms::new(0);
        let hit = MossInputs {
            damaging_hit: true,
            ..up()
        };
        m.step(10, hit, &l);
        assert_eq!(id(&m), None, "a hit with no warning is rock");
        m.step(
            20,
            MossInputs {
                warning_heard: true,
                ..up()
            },
            &l,
        );
        assert_eq!(id(&m), Some("listener_warning"));
        m.step(21, hit, &l);
        assert_eq!(id(&m), Some("strike"), "higher priority cuts in");
    }

    #[test]
    fn the_link_cuts_a_line_and_its_return_is_a_line() {
        let l = lines();
        let mut m = MossComms::new(0);
        m.step(5, MossInputs { aboard: 0, ..up() }, &l);
        m.step(6, MossInputs { aboard: 1, ..up() }, &l);
        assert_eq!(id(&m), Some("recorder_aboard"));
        m.step(
            7,
            MossInputs {
                aboard: 1,
                link: false,
                ..MossInputs::default()
            },
            &l,
        );
        assert_eq!(id(&m), None, "cut by the dropout");
        m.step(8, MossInputs { aboard: 1, ..up() }, &l);
        assert_eq!(id(&m), Some("link_back"));
    }

    #[test]
    fn a_lower_line_waits_then_is_said_or_dropped() {
        let l = lines();
        let mut m = MossComms::new(0);
        m.step(
            1,
            MossInputs {
                warning_heard: true,
                ..up()
            },
            &l,
        );
        assert_eq!(id(&m), Some("listener_warning"));
        // A recorder comes aboard meanwhile: it waits ...
        m.step(2, up(), &l);
        m.step(3, MossInputs { aboard: 1, ..up() }, &l);
        assert_eq!(id(&m), Some("listener_warning"));
        let end = m.speaking.as_ref().expect("speaking").end_tick;
        let mut t = 4;
        while t <= end {
            m.step(t, MossInputs { aboard: 1, ..up() }, &l);
            t += 1;
        }
        // ... and is said when the link is free, if it is not too old.
        let waited = end - 3;
        let said = id(&m) == Some("recorder_aboard");
        assert_eq!(
            said,
            waited <= secs(l.pending_max_s),
            "waited {waited} ticks"
        );
    }

    #[test]
    fn a_cooldown_holds_a_repeat() {
        let l = lines();
        let mut m = MossComms::new(0);
        let warn = MossInputs {
            warning_heard: true,
            ..up()
        };
        m.step(1, warn, &l);
        let end = m.speaking.as_ref().expect("speaking").end_tick;
        for t in 2..=end {
            m.step(t, up(), &l);
        }
        m.step(end + 1, warn, &l);
        assert_ne!(id(&m), Some("listener_warning"), "within the cooldown");
        let warnings = m
            .said
            .iter()
            .filter(|(_, i)| l.lines[*i].id == "listener_warning");
        assert_eq!(warnings.count(), 1);
    }
}
