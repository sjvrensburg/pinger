//! The agent's think-aloud notes as subtitles (pure): which notes show at a
//! tick.
//!
//! A note appears at the tick it was written and lingers
//! [`note_linger_ticks`]: at least [`NOTE_MIN_GAME_S`] game seconds, and at
//! least [`NOTE_MIN_WALL_S`] wall seconds at the playback speed (so a note is
//! still readable at 16x), capped at [`NOTE_MAX_GAME_S`].

use pinger_agent_protocol::Note;
use pinger_core::units::FIXED_TICK_HZ;

use super::pacing::Speed;

/// Shortest linger, game seconds.
pub const NOTE_MIN_GAME_S: f64 = 4.0;
/// Shortest linger, wall seconds at the playback speed.
pub const NOTE_MIN_WALL_S: f64 = 3.0;
/// Longest linger, game seconds (and the linger at [`Speed::Max`]).
pub const NOTE_MAX_GAME_S: f64 = 40.0;
/// Most notes shown at once (the newest).
pub const MAX_SUBTITLES: usize = 3;
/// Longest subtitle, characters (longer notes are cut with `...`).
pub const MAX_SUBTITLE_CHARS: usize = 150;

/// How long a note stays up at `speed`, in fixed ticks.
pub fn note_linger_ticks(speed: Speed) -> u64 {
    let game_s = match speed.factor() {
        Some(f) => (NOTE_MIN_WALL_S * f).max(NOTE_MIN_GAME_S),
        None => NOTE_MAX_GAME_S,
    }
    .min(NOTE_MAX_GAME_S);
    (game_s * FIXED_TICK_HZ).round() as u64
}

/// The notes showing at `tick`: written at or before it, less than
/// `linger_ticks` ago; the newest [`MAX_SUBTITLES`], oldest first (in the
/// order they were written when ticks tie).
pub fn active_notes(notes: &[Note], tick: u64, linger_ticks: u64) -> Vec<&Note> {
    let mut active: Vec<&Note> = notes
        .iter()
        .filter(|n| n.tick <= tick && tick < n.tick.saturating_add(linger_ticks))
        .collect();
    // Stable: equal ticks keep their written order.
    active.sort_by_key(|n| n.tick);
    let skip = active.len().saturating_sub(MAX_SUBTITLES);
    active.split_off(skip)
}

/// A note as one subtitle line: `[  12.3 s] text`, cut to
/// [`MAX_SUBTITLE_CHARS`] characters.
pub fn subtitle(note: &Note) -> String {
    let text: String = note.text.split_whitespace().collect::<Vec<_>>().join(" ");
    let text = if text.chars().count() > MAX_SUBTITLE_CHARS {
        let cut: String = text.chars().take(MAX_SUBTITLE_CHARS - 3).collect();
        format!("{cut}...")
    } else {
        text
    };
    format!("[{:6.1} s] {text}", note.tick as f64 / FIXED_TICK_HZ)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn note(tick: u64, text: &str) -> Note {
        Note {
            tick,
            text: text.into(),
        }
    }

    #[test]
    fn linger_grows_with_speed() {
        assert_eq!(note_linger_ticks(Speed::Quarter), 240);
        assert_eq!(note_linger_ticks(Speed::X1), 240);
        assert_eq!(note_linger_ticks(Speed::X2), 360);
        assert_eq!(note_linger_ticks(Speed::X8), 1440);
        assert_eq!(note_linger_ticks(Speed::X16), 2400);
        assert_eq!(note_linger_ticks(Speed::Max), 2400);
    }

    #[test]
    fn notes_appear_at_their_tick_and_linger() {
        let notes = [
            note(100, "a"),
            note(150, "b"),
            note(150, "c"),
            note(400, "d"),
            note(410, "e"),
        ];
        let texts = |t: u64, linger: u64| -> Vec<String> {
            active_notes(&notes, t, linger)
                .into_iter()
                .map(|n| n.text.clone())
                .collect()
        };
        assert!(texts(99, 240).is_empty(), "not before its tick");
        assert_eq!(texts(100, 240), ["a"]);
        assert_eq!(texts(339, 240), ["a", "b", "c"]);
        assert_eq!(texts(340, 240), ["b", "c"], "a is gone after 240 ticks");
        assert_eq!(texts(410, 240), ["d", "e"], "b and c expired at 390");
        assert_eq!(texts(410, 400), ["c", "d", "e"], "the newest three");
        assert_eq!(texts(1000, 240), Vec::<String>::new());
        assert_eq!(texts(150, 1), ["b", "c"]);
        // Out-of-order input still shows oldest first.
        let shuffled = [note(20, "late"), note(10, "early")];
        let got: Vec<_> = active_notes(&shuffled, 25, 100)
            .into_iter()
            .map(|n| n.text.as_str())
            .collect();
        assert_eq!(got, ["early", "late"]);
    }

    #[test]
    fn subtitles_are_one_short_line() {
        assert_eq!(
            subtitle(&note(750, "arrived in\n  B")),
            "[  12.5 s] arrived in B"
        );
        let long = subtitle(&note(0, &"x".repeat(400)));
        assert!(long.ends_with("..."));
        assert_eq!(
            long.chars().count(),
            "[   0.0 s] ".len() + MAX_SUBTITLE_CHARS
        );
    }
}
