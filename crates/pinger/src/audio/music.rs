//! The music (Q345): one loop on the title and its menus, one on the
//! briefing. **Dives have none**, nor have the pause menu, the debrief and
//! the endings: there the hull and the water are the score.
//!
//! * [`track_for`] says which track a screen has. The menus over the title
//!   (settings, controls, credits) keep the title's.
//! * Changing screens crossfades. Beginning the descent **sinks** the music
//!   instead: its low-pass closes and it fades away under the first seconds
//!   of the dive ([`MusicTuning::sink_s`]).
//! * It ducks while Moss speaks ([`MossComms::speaking`]).
//! * It plays on its own bus, [`MusicBus`](super::MusicBus), with its own
//!   volume, `audio.music`.
//!
//! The loops are `assets/audio/music/<track>.ogg`, seamless as they are
//! (`scripts/music/make-loops.py`). They are decoded with `lewton`
//! (MIT or Apache-2.0) a little each frame, [`PACKETS_PER_FRAME`], so that a
//! browser, which has one thread for everything, does not stop for them; the
//! title's comes first. A missing file is silence.
//!
//! Presentation only, like the rest of the audio: it follows the screen that
//! observations name, nothing reads it back, and [`MusicTuning`] is not in
//! the checksum.

use std::collections::{BTreeMap, VecDeque};
use std::io::Cursor;
use std::num::{NonZeroU32, NonZeroUsize};
use std::ops::Range;
use std::path::{Path, PathBuf};

use bevy::prelude::*;
use bevy::time::Real;
use bevy_seedling::context::{StreamRestartEvent, StreamStartEvent};
use bevy_seedling::firewheel::sample_resource::{SampleResource, SampleResourceInfo};
use bevy_seedling::prelude::{
    AudioSample, SampleEffects, SamplePlayer, Volume, VolumeNode, sample_effects,
};
use firewheel::nodes::svf::SvfNode;
use lewton::inside_ogg::OggStreamReader;
use serde::{Deserialize, Serialize};

use super::buses::{MusicPool, effect_mut, sample_volume};
use super::settings::MUTE_DB;
use crate::perception::MossComms;
use crate::state::AppState;
use crate::tuning::Tuned;

/// The loops, under `assets/`.
pub const MUSIC_DIR: &str = "audio/music";

/// Vorbis packets decoded each frame while loading (about 0.7 s of music).
pub const PACKETS_PER_FRAME: usize = 32;

/// Longest time step a fade takes at once, seconds: a hitch does not skip it.
const MAX_STEP_S: f32 = 0.1;

/// How the music comes, goes and sinks (`assets/tuning/music.ron`).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MusicTuning {
    /// Level of both tracks, dB over the files.
    pub level_db: f32,
    /// A track comes in over this long, seconds.
    pub fade_in_s: f32,
    /// A track gives way to another screen over this long, seconds.
    pub fade_out_s: f32,
    /// On the descent it is gone after this long, seconds.
    pub sink_s: f32,
    /// The low-pass at rest, Hz.
    pub open_hz: f32,
    /// The low-pass at the end of the sinking, Hz.
    pub sink_floor_hz: f32,
    /// How far it goes down while Moss speaks, dB.
    pub duck_db: f32,
    /// How long going down and coming back up takes, seconds.
    pub duck_s: f32,
}

impl Default for MusicTuning {
    fn default() -> Self {
        Self {
            level_db: -4.0,
            fade_in_s: 3.0,
            fade_out_s: 2.5,
            sink_s: 7.0,
            open_hz: 18_000.0,
            sink_floor_hz: 110.0,
            duck_db: -9.0,
            duck_s: 0.4,
        }
    }
}

impl MusicTuning {
    /// Values that make sense.
    pub fn validate(&self) -> Result<(), String> {
        let times = [self.fade_in_s, self.fade_out_s, self.sink_s, self.duck_s];
        if !times.iter().all(|t| t.is_finite() && *t > 0.0) {
            return Err("music: the times must be positive".into());
        }
        if !(self.level_db.is_finite() && (MUTE_DB..=6.0).contains(&self.level_db)) {
            return Err("music: level_db must be -60 to 6".into());
        }
        if !(self.duck_db.is_finite() && (MUTE_DB..=0.0).contains(&self.duck_db)) {
            return Err("music: duck_db must be -60 to 0".into());
        }
        if !(self.sink_floor_hz >= 20.0
            && self.open_hz > self.sink_floor_hz
            && self.open_hz <= 20_000.0)
        {
            return Err("music: 20 <= sink_floor_hz < open_hz <= 20000".into());
        }
        Ok(())
    }
}

/// One loop.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Track {
    /// The title and its menus: bowed metal, wide and empty.
    Title,
    /// The briefing: closer, with a slow pulse.
    Briefing,
}

impl Track {
    /// Both, in loading order.
    pub const ALL: [Self; 2] = [Self::Title, Self::Briefing];

    /// Its file, without `.ogg`.
    pub fn name(self) -> &'static str {
        match self {
            Self::Title => "title",
            Self::Briefing => "briefing",
        }
    }
}

/// The track of a screen (`None`: no music).
pub fn track_for(state: AppState) -> Option<Track> {
    match state {
        AppState::Title => Some(Track::Title),
        AppState::Briefing => Some(Track::Briefing),
        _ => None,
    }
}

/// `<asset root>/assets/audio/music/<track>.ogg`.
pub fn music_file(track: Track) -> PathBuf {
    crate::files::base_path()
        .join("assets")
        .join(MUSIC_DIR)
        .join(format!("{}.ogg", track.name()))
}

/// A stereo loop at the stream's rate, 16-bit: half the memory of `f32`.
#[derive(Debug, Clone)]
pub struct StereoSample {
    /// Left and right.
    pub frames: Vec<[i16; 2]>,
    /// Their rate, Hz.
    pub sample_rate: NonZeroU32,
}

impl SampleResourceInfo for StereoSample {
    fn num_channels(&self) -> NonZeroUsize {
        const { NonZeroUsize::new(2).expect("two") }
    }

    fn len_frames(&self) -> u64 {
        self.frames.len() as u64
    }

    fn sample_rate(&self) -> Option<NonZeroU32> {
        Some(self.sample_rate)
    }
}

impl SampleResource for StereoSample {
    fn fill_buffers(
        &self,
        out_buffer: &mut [&mut [f32]],
        out_buffer_range: Range<usize>,
        start_frame: u64,
    ) -> usize {
        let start = usize::try_from(start_frame).unwrap_or(self.frames.len());
        let left = self.frames.get(start..).unwrap_or_default();
        let n = left.len().min(out_buffer_range.len());
        for (ch, out) in out_buffer.iter_mut().take(2).enumerate() {
            let out = &mut out[out_buffer_range.start..][..n];
            for (o, f) in out.iter_mut().zip(left) {
                *o = f32::from(f[ch]) / 32_768.0;
            }
        }
        n
    }
}

/// Why a loop was not used.
#[derive(Debug, thiserror::Error)]
pub enum MusicError {
    /// The file could not be read.
    #[error("{0}")]
    Read(#[from] std::io::Error),
    /// Not Ogg Vorbis.
    #[error("{0}")]
    Decode(#[from] lewton::VorbisError),
    /// Neither mono nor stereo.
    #[error("{0} channels (1 or 2)")]
    Channels(u8),
    /// Nothing in it.
    #[error("no music in it")]
    Empty,
}

/// A loop being decoded, a little at a time.
pub struct Decoding {
    reader: OggStreamReader<Cursor<Vec<u8>>>,
    frames: Vec<[i16; 2]>,
}

impl Decoding {
    /// Open `path`.
    pub fn open(path: &Path) -> Result<Self, MusicError> {
        let reader = OggStreamReader::new(Cursor::new(crate::files::read(path)?))?;
        match reader.ident_hdr.audio_channels {
            1 | 2 => Ok(Self {
                reader,
                frames: Vec::new(),
            }),
            n => Err(MusicError::Channels(n)),
        }
    }

    /// Decode up to `packets` more. `true`: that was all.
    pub fn step(&mut self, packets: usize) -> Result<bool, MusicError> {
        let channels = usize::from(self.reader.ident_hdr.audio_channels);
        for _ in 0..packets {
            let Some(samples) = self.reader.read_dec_packet_itl()? else {
                return Ok(true);
            };
            self.frames.extend(
                samples
                    .chunks_exact(channels)
                    .map(|c| [c[0], c[channels - 1]]),
            );
        }
        Ok(false)
    }

    /// The loop at `rate`.
    pub fn finish(self, rate: NonZeroU32) -> Result<StereoSample, MusicError> {
        if self.frames.is_empty() {
            return Err(MusicError::Empty);
        }
        let from = self.reader.ident_hdr.audio_sample_rate;
        Ok(StereoSample {
            frames: resample_loop(self.frames, from, rate.get()),
            sample_rate: rate,
        })
    }
}

/// Linear resampling of a loop: past its end comes its beginning.
fn resample_loop(frames: Vec<[i16; 2]>, from: u32, to: u32) -> Vec<[i16; 2]> {
    if from == to || from == 0 {
        return frames;
    }
    let ratio = f64::from(from) / f64::from(to);
    let n = (frames.len() as f64 / ratio).round().max(1.0) as usize;
    (0..n)
        .map(|i| {
            let x = i as f64 * ratio;
            let k = x as usize;
            let frac = (x - k as f64) as f32;
            let (a, b) = (frames[k % frames.len()], frames[(k + 1) % frames.len()]);
            [0, 1].map(|c| {
                let (a, b) = (f32::from(a[c]), f32::from(b[c]));
                (a + (b - a) * frac).round() as i16
            })
        })
        .collect()
}

/// The loops ready to play, and those still being decoded. Absent until the
/// stream starts.
#[derive(Resource)]
pub struct MusicBank {
    ready: BTreeMap<Track, Handle<AudioSample>>,
    waiting: VecDeque<Track>,
    decoding: Option<(Track, Decoding)>,
    rate: NonZeroU32,
}

impl MusicBank {
    fn new(rate: NonZeroU32) -> Self {
        Self {
            ready: BTreeMap::new(),
            waiting: Track::ALL.into(),
            decoding: None,
            rate,
        }
    }

    /// The loop of `track`, once decoded.
    pub fn get(&self, track: Track) -> Option<&Handle<AudioSample>> {
        self.ready.get(&track)
    }

    /// Nothing left to decode.
    pub fn loaded(&self) -> bool {
        self.waiting.is_empty() && self.decoding.is_none()
    }

    /// One frame's work.
    fn step(&mut self, assets: &mut Assets<AudioSample>) {
        let (track, mut decoding) = match self.decoding.take() {
            Some(d) => d,
            None => {
                let Some(track) = self.waiting.pop_front() else {
                    return;
                };
                match Decoding::open(&music_file(track)) {
                    Ok(d) => (track, d),
                    Err(e) => return warn!("music {}: {e}; none is played", track.name()),
                }
            }
        };
        let done = match decoding.step(PACKETS_PER_FRAME) {
            Ok(false) => {
                self.decoding = Some((track, decoding));
                return;
            }
            Ok(true) => decoding.finish(self.rate),
            Err(e) => Err(e),
        };
        match done {
            Ok(sample) => {
                let sample = assets.add(AudioSample::new(sample, self.rate));
                self.ready.insert(track, sample);
            }
            Err(e) => warn!("music {}: {e}; none is played", track.name()),
        }
    }
}

pub(crate) fn on_stream_start(start: On<StreamStartEvent>, mut commands: Commands) {
    commands.insert_resource(MusicBank::new(start.sample_rate));
}

/// Another rate: decode again, and start over with what is playing.
pub(crate) fn on_stream_restart(
    restart: On<StreamRestartEvent>,
    voices: Query<Entity, With<MusicVoice>>,
    mut commands: Commands,
) {
    if restart.previous_rate != restart.current_rate {
        commands.insert_resource(MusicBank::new(restart.current_rate));
        for v in &voices {
            commands.entity(v).despawn();
        }
    }
}

/// `Update`: decode a little more.
pub(crate) fn load_music(bank: Option<ResMut<MusicBank>>, mut assets: ResMut<Assets<AudioSample>>) {
    if let Some(mut bank) = bank
        && !bank.loaded()
    {
        bank.step(&mut assets);
    }
}

/// A loop playing.
#[derive(Component, Debug, Clone, Copy, PartialEq)]
pub struct MusicVoice {
    /// Which.
    pub track: Track,
    /// How far it has come in, 0 to 1.
    pub fade: f32,
    /// How far it has sunk, 0 to 1.
    pub sunk: f32,
}

impl MusicVoice {
    /// Its level now, dB, `ducked` 0 to 1 under Moss's voice.
    pub fn level_db(&self, t: &MusicTuning, ducked: f32) -> f32 {
        // It is dull before it is gone: the level leaves in the last two thirds.
        let sinking = ((self.sunk - 1.0 / 3.0) * 1.5).clamp(0.0, 1.0);
        let half_pi = std::f32::consts::FRAC_PI_2;
        let gain = (self.fade * half_pi).sin() * (sinking * half_pi).cos();
        (t.level_db + t.duck_db * ducked + 20.0 * gain.max(1e-6).log10()).max(MUTE_DB)
    }

    /// Its low-pass now, Hz.
    pub fn cutoff_hz(&self, t: &MusicTuning) -> f32 {
        t.open_hz * (t.sink_floor_hz / t.open_hz).powf(self.sunk)
    }
}

/// `Update` (menus hold the fixed clock): start, fade and sink the music.
#[expect(clippy::too_many_arguments, reason = "a Bevy system")]
pub(crate) fn play_music(
    time: Res<Time<Real>>,
    state: Option<Res<State<AppState>>>,
    moss: Option<Res<MossComms>>,
    tuning: Option<Res<Tuned<MusicTuning>>>,
    bank: Option<Res<MusicBank>>,
    mut ducked: Local<f32>,
    mut voices: Query<(Entity, &mut MusicVoice, Option<&SampleEffects>)>,
    mut volumes: Query<&mut VolumeNode>,
    mut filters: Query<&mut SvfNode>,
    mut commands: Commands,
) {
    let (Some(state), Some(bank)) = (state, bank) else {
        return;
    };
    let t = tuning.map_or_else(MusicTuning::default, |t| t.0);
    let dt = time.delta_secs().min(MAX_STEP_S);
    let speaking = moss.is_some_and(|m| m.speaking.is_some());
    let duck = if speaking { dt } else { -dt } / t.duck_s;
    *ducked = (*ducked + duck).clamp(0.0, 1.0);

    let want = track_for(*state.get());
    let descending = *state.get() == AppState::Dive;
    let mut playing = false;
    for (entity, mut voice, effects) in &mut voices {
        let mut next = *voice;
        if want == Some(voice.track) {
            playing = true;
            next.fade = (voice.fade + dt / t.fade_in_s).min(1.0);
            next.sunk = (voice.sunk - dt / t.fade_in_s).max(0.0);
        } else if descending {
            next.sunk += dt / t.sink_s;
        } else {
            next.fade -= dt / t.fade_out_s;
        }
        if next.fade <= 0.0 || next.sunk >= 1.0 {
            commands.entity(entity).despawn();
            continue;
        }
        voice.set_if_neq(next);
        let Some(effects) = effects else { continue };
        let level = Volume::Decibels(next.level_db(&t, *ducked));
        if let Some(mut v) = effect_mut(&mut volumes, effects)
            && v.volume != level
        {
            v.volume = level;
        }
        let cutoff = next.cutoff_hz(&t);
        if let Some(mut f) = effect_mut(&mut filters, effects)
            && f.cutoff_hz != cutoff
        {
            f.cutoff_hz = cutoff;
        }
    }
    if let Some(track) = want
        && !playing
        && let Some(sample) = bank.get(track)
    {
        commands.spawn((
            MusicPool,
            MusicVoice {
                track,
                fade: 0.0,
                sunk: 0.0,
            },
            SamplePlayer::new(sample.clone()).looping(),
            sample_effects![sample_volume(MUTE_DB), music_filter(&t)],
        ));
    }
}

/// A voice's low-pass at rest: open.
pub fn music_filter(t: &MusicTuning) -> SvfNode {
    SvfNode::from_lowpass_x2(t.open_hz, std::f32::consts::FRAC_1_SQRT_2)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn load(track: Track, rate: u32) -> StereoSample {
        let mut d = Decoding::open(&music_file(track))
            .unwrap_or_else(|e| panic!("{}: {e} (git lfs pull?)", track.name()));
        while !d.step(1000).expect("decodes") {}
        d.finish(NonZeroU32::new(rate).expect("nonzero"))
            .expect("music")
    }

    /// Only the title and the briefing have music; above all, dives do not.
    #[test]
    fn dives_and_endings_have_no_music() {
        assert_eq!(track_for(AppState::Title), Some(Track::Title));
        assert_eq!(track_for(AppState::Briefing), Some(Track::Briefing));
        for s in [
            AppState::Boot,
            AppState::Surface,
            AppState::Dive,
            AppState::Extraction,
            AppState::Debrief,
            AppState::Sandbox,
        ] {
            assert_eq!(track_for(s), None, "{s:?}");
        }
    }

    /// The shipped loops decode to their full length and wrap without a click.
    #[test]
    fn the_shipped_loops_are_seamless() {
        for track in Track::ALL {
            let s = load(track, 48_000);
            let secs = s.frames.len() as f32 / 48_000.0;
            assert!((70.0..74.0).contains(&secs), "{}: {secs} s", track.name());
            for c in [0, 1] {
                let step = |a: [i16; 2], b: [i16; 2]| (i32::from(a[c]) - i32::from(b[c])).abs();
                let n = s.frames.len();
                let wrap = step(s.frames[0], s.frames[n - 1]);
                let near = s.frames[n - 4_800..]
                    .windows(2)
                    .chain(s.frames[..4_800].windows(2))
                    .map(|w| step(w[0], w[1]))
                    .max()
                    .expect("steps");
                assert!(wrap <= near * 2 + 8, "{}: {wrap} vs {near}", track.name());
            }
        }
    }

    #[test]
    fn another_stream_rate_keeps_the_length() {
        let s = load(Track::Title, 44_100);
        let secs = s.frames.len() as f32 / 44_100.0;
        assert!((secs - 71.92).abs() < 0.02, "{secs} s");
        assert_eq!(
            resample_loop(vec![[0, 0], [100, -100]], 1, 2),
            [[0, 0], [50, -50], [100, -100], [50, -50]]
        );
    }

    #[test]
    fn a_stereo_sample_fills_both_channels_from_the_start_frame() {
        let s = StereoSample {
            frames: (0..100).map(|i| [i * 100, -i * 100]).collect(),
            sample_rate: NonZeroU32::new(48_000).expect("nonzero"),
        };
        let (mut l, mut r) = (vec![9.0; 6], vec![9.0; 6]);
        assert_eq!(s.fill_buffers(&mut [&mut l, &mut r], 1..5, 97), 3);
        let v = |x: i16| f32::from(x) / 32_768.0;
        assert_eq!(l, [9.0, v(9_700), v(9_800), v(9_900), 9.0, 9.0]);
        assert_eq!(r, [9.0, v(-9_700), v(-9_800), v(-9_900), 9.0, 9.0]);
        assert_eq!(s.fill_buffers(&mut [&mut l, &mut r], 0..6, 100), 0);
    }

    #[test]
    fn sinking_goes_dull_before_it_goes_quiet() {
        let t = MusicTuning::default();
        let at = |sunk| MusicVoice {
            track: Track::Briefing,
            fade: 1.0,
            sunk,
        };
        assert_eq!(at(0.0).level_db(&t, 0.0), t.level_db);
        assert_eq!(at(0.0).cutoff_hz(&t), t.open_hz);
        assert_eq!(at(0.33).level_db(&t, 0.0), t.level_db);
        assert!(at(0.33).cutoff_hz(&t) < t.open_hz / 4.0);
        assert!(at(0.99).level_db(&t, 0.0) < -30.0);
        assert!((at(1.0).cutoff_hz(&t) - t.sink_floor_hz).abs() < 0.1);
        assert_eq!(at(0.0).level_db(&t, 1.0), t.level_db + t.duck_db);
    }

    #[test]
    fn shipped_music_ron_matches_defaults() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/tuning/music.ron");
        let text = std::fs::read_to_string(path).expect("assets/tuning/music.ron");
        let shipped: MusicTuning = ron::from_str(&text).expect("parses");
        assert_eq!(shipped, MusicTuning::default());
        assert_eq!(shipped.validate(), Ok(()));
    }
}
