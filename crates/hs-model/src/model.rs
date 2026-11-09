//! The data that makes a show. Everything here is plain data with `serde`; behaviour lives
//! in `validate`, `convert` and the `hs-project` crate.

use hs_osc::Arg;
use hs_timecode::{Fps, ShowTime};
use serde::{Deserialize, Serialize};

use crate::ids::{AssetId, ClipId, CueId, FolderUid, LaneId, MarkerId};

/// Version of the project format written by this build. Bump it, and add a migration step in
/// `hs-project`, whenever a change would stop an older build from reading the file.
pub const SCHEMA_VERSION: u32 = 1;

pub const DEFAULT_COLOR: &str = "#5ea1ff";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Project {
    pub schema_version: u32,
    pub name: String,
    pub fps: Fps,
    #[serde(default)]
    pub folders: Vec<Folder>,
    #[serde(default)]
    pub assets: Vec<Asset>,
    #[serde(default)]
    pub outputs: Vec<Output>,
    #[serde(default)]
    pub midi: MidiConfig,
    #[serde(default)]
    pub ltc: LtcConfig,
    #[serde(default)]
    pub sched: SchedSettings,
    #[serde(default)]
    pub remote: RemoteConfig,
    #[serde(default)]
    pub lan: LanConfig,
    /// Next unused id. Always greater than every id in the project.
    pub next_id: u64,
}

impl Project {
    pub fn new(name: impl Into<String>, fps: Fps) -> Self {
        Self {
            schema_version: SCHEMA_VERSION,
            name: name.into(),
            fps,
            folders: Vec::new(),
            assets: Vec::new(),
            outputs: Vec::new(),
            midi: MidiConfig::default(),
            ltc: LtcConfig::default(),
            sched: SchedSettings::default(),
            remote: RemoteConfig::default(),
            lan: LanConfig::default(),
            next_id: 1,
        }
    }

    /// Take a new unique id.
    pub fn alloc_id(&mut self) -> u64 {
        let id = self.next_id;
        self.next_id = self.next_id.saturating_add(1);
        id
    }

    pub fn folder(&self, uid: FolderUid) -> Option<&Folder> {
        self.folders.iter().find(|f| f.uid == uid)
    }

    pub fn folder_mut(&mut self, uid: FolderUid) -> Option<&mut Folder> {
        self.folders.iter_mut().find(|f| f.uid == uid)
    }

    /// The folder holding a cue, and the cue's index in that folder.
    pub fn find_cue(&self, id: CueId) -> Option<(&Folder, usize)> {
        self.folders
            .iter()
            .find_map(|f| f.cues.iter().position(|c| c.id == id).map(|i| (f, i)))
    }

    pub fn cue(&self, id: CueId) -> Option<&Cue> {
        self.find_cue(id).map(|(f, i)| &f.cues[i])
    }

    pub fn cue_count(&self) -> usize {
        self.folders.iter().map(|f| f.cues.len()).sum()
    }

    /// The largest id used anywhere in the project (0 for an empty one).
    pub fn max_id(&self) -> u64 {
        let mut max = 0u64;
        for f in &self.folders {
            max = max.max(f.uid.0);
            max = max.max(f.lanes.iter().map(|l| l.id.0).max().unwrap_or(0));
            max = max.max(f.cues.iter().map(|c| c.id.0).max().unwrap_or(0));
            max = max.max(f.audio_clips.iter().map(|c| c.id.0).max().unwrap_or(0));
            max = max.max(f.markers.iter().map(|m| m.id.0).max().unwrap_or(0));
        }
        max
    }

    /// The part of the project that is configuration rather than show content.
    pub fn settings(&self) -> Settings {
        Settings {
            name: self.name.clone(),
            fps: self.fps,
            outputs: self.outputs.clone(),
            midi: self.midi.clone(),
            ltc: self.ltc.clone(),
            sched: self.sched.clone(),
            remote: self.remote.clone(),
            lan: self.lan.clone(),
        }
    }

    pub fn set_settings(&mut self, s: Settings) {
        self.name = s.name;
        self.fps = s.fps;
        self.outputs = s.outputs;
        self.midi = s.midi;
        self.ltc = s.ltc;
        self.sched = s.sched;
        self.remote = s.remote;
        self.lan = s.lan;
    }
}

/// Project configuration, replaced as one unit by a single undo step.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Settings {
    pub name: String,
    pub fps: Fps,
    pub outputs: Vec<Output>,
    pub midi: MidiConfig,
    pub ltc: LtcConfig,
    pub sched: SchedSettings,
    pub remote: RemoteConfig,
    pub lan: LanConfig,
}

/// An audio file stored in the project bundle.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Asset {
    pub id: AssetId,
    /// File name as imported, for display.
    pub name: String,
    /// Lowercase extension without the dot, one of [`AUDIO_EXTENSIONS`].
    pub ext: String,
    pub bytes: u64,
}

pub const AUDIO_EXTENSIONS: &[&str] = &["wav", "aif", "aiff", "mp3", "flac", "m4a", "aac", "ogg"];

/// One song/show with its own timeline.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Folder {
    pub uid: FolderUid,
    /// The id shown to the user and used by `/hs/jump` and the web remote.
    pub id: String,
    pub name: String,
    /// Timecode of the start of this folder's timeline (the OFFSET field).
    #[serde(default)]
    pub offset: ShowTime,
    #[serde(default = "default_color")]
    pub color: String,
    #[serde(default)]
    pub lanes: Vec<Lane>,
    #[serde(default)]
    pub cues: Vec<Cue>,
    #[serde(default)]
    pub audio_clips: Vec<AudioClip>,
    #[serde(default)]
    pub markers: Vec<Marker>,
}

fn default_color() -> String {
    DEFAULT_COLOR.to_owned()
}

impl Folder {
    pub fn new(uid: FolderUid, id: impl Into<String>, name: impl Into<String>) -> Self {
        Self {
            uid,
            id: id.into(),
            name: name.into(),
            offset: ShowTime::ZERO,
            color: default_color(),
            lanes: Vec::new(),
            cues: Vec::new(),
            audio_clips: Vec::new(),
            markers: Vec::new(),
        }
    }

    pub fn lane(&self, id: LaneId) -> Option<&Lane> {
        self.lanes.iter().find(|l| l.id == id)
    }

    pub fn meta(&self) -> FolderMeta {
        FolderMeta {
            id: self.id.clone(),
            name: self.name.clone(),
            offset: self.offset,
            color: self.color.clone(),
        }
    }
}

/// The renamable properties of a folder.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FolderMeta {
    pub id: String,
    pub name: String,
    pub offset: ShowTime,
    pub color: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LaneKind {
    /// Cues for video (Resolume clips, layers).
    Video,
    /// Audio clips.
    Audio,
    /// Cues recorded from MIDI.
    Rec,
    /// Free text and cues without video.
    Note,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Lane {
    pub id: LaneId,
    pub name: String,
    pub kind: LaneKind,
    #[serde(default)]
    pub locked: bool,
    /// Row height in pixels.
    #[serde(default = "default_lane_height")]
    pub height: u32,
}

fn default_lane_height() -> u32 {
    48
}

impl Lane {
    pub fn new(id: LaneId, name: impl Into<String>, kind: LaneKind) -> Self {
        Self {
            id,
            name: name.into(),
            kind,
            locked: false,
            height: default_lane_height(),
        }
    }
}

/// Which outputs a cue goes to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CueTarget {
    /// Every enabled output.
    All,
    /// Only these output ids.
    Only(Vec<String>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Interp {
    #[default]
    Linear,
    Hold,
    Ease,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Keyframe {
    /// Relative to the cue start.
    pub at: ShowTime,
    pub value: f32,
}

/// SMPTE chase for a Resolume clip: length of the video inside the clip.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Chase {
    pub video_duration: ShowTime,
}

/// What a cue sends. Each mode carries exactly the fields it needs, so an invalid mix (a
/// Piano with a curve, say) cannot be written down.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum CueMode {
    /// Send `args` once at the start. With `chase`, seeking into the cue also positions the clip.
    Trigger {
        args: Vec<Arg>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        chase: Option<Chase>,
    },
    /// Send `on` at the start and `off` at the end.
    Piano { on: Vec<Arg>, off: Vec<Arg> },
    /// Send a value that follows `keys` while the cue lasts.
    Float {
        keys: Vec<Keyframe>,
        #[serde(default)]
        interp: Interp,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MidiKind {
    Note,
    Cc,
}

/// A MIDI key that triggers the cue.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct MidiBinding {
    /// 0..=15
    pub channel: u8,
    pub kind: MidiKind,
    /// 0..=127
    pub number: u8,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Cue {
    pub id: CueId,
    pub lane: LaneId,
    pub name: String,
    pub start: ShowTime,
    pub dur: ShowTime,
    #[serde(default)]
    pub muted: bool,
    pub address: String,
    #[serde(default = "default_target")]
    pub target: CueTarget,
    pub mode: CueMode,
    #[serde(default = "default_color")]
    pub color: String,
    #[serde(default)]
    pub note: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub midi: Option<MidiBinding>,
}

fn default_target() -> CueTarget {
    CueTarget::All
}

impl Cue {
    /// A Trigger sending `1` to `address`.
    pub fn trigger(id: CueId, lane: LaneId, start: ShowTime, address: impl Into<String>) -> Self {
        Self {
            id,
            lane,
            name: String::new(),
            start,
            dur: ShowTime::from_secs(1),
            muted: false,
            address: address.into(),
            target: CueTarget::All,
            mode: CueMode::Trigger {
                args: vec![Arg::Int(1)],
                chase: None,
            },
            color: default_color(),
            note: String::new(),
            midi: None,
        }
    }

    pub fn end(&self) -> ShowTime {
        self.start.saturating_add(self.dur)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AudioClip {
    pub id: ClipId,
    pub lane: LaneId,
    pub asset: AssetId,
    pub start: ShowTime,
    /// Where in the file playback begins.
    #[serde(default)]
    pub trim_in: ShowTime,
    /// Where in the file playback ends. `None` plays to the end.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trim_out: Option<ShowTime>,
    #[serde(default)]
    pub gain_db: f32,
    #[serde(default)]
    pub fade_in: ShowTime,
    #[serde(default)]
    pub fade_out: ShowTime,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Marker {
    pub id: MarkerId,
    pub at: ShowTime,
    pub name: String,
}

/// An OSC destination.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Output {
    pub id: String,
    pub name: String,
    pub host: String,
    pub port: u16,
    #[serde(default = "yes")]
    pub enabled: bool,
    /// Send this many milliseconds earlier to make up for a slow destination. May be negative.
    #[serde(default)]
    pub latency_offset_ms: i32,
}

fn yes() -> bool {
    true
}

impl Output {
    pub fn new(
        id: impl Into<String>,
        name: impl Into<String>,
        host: impl Into<String>,
        port: u16,
    ) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            host: host.into(),
            port,
            enabled: true,
            latency_offset_ms: 0,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct MidiConfig {
    pub input: Option<String>,
    pub output: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LtcConfig {
    pub enabled: bool,
    pub device: Option<String>,
    pub channel: u8,
    /// Frames to keep running after the signal drops before giving up.
    pub freewheel_frames: u32,
    pub offset: ShowTime,
}

impl Default for LtcConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            device: None,
            channel: 0,
            freewheel_frames: 5,
            offset: ShowTime::ZERO,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RemoteConfig {
    pub enabled: bool,
    pub port: u16,
    /// 4 to 6 digits; `None` turns the control PIN off.
    pub pin: Option<String>,
}

impl Default for RemoteConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            port: 4040,
            pin: None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LanRole {
    #[default]
    Main,
    Backup,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct LanConfig {
    pub enabled: bool,
    pub role: LanRole,
    pub name: String,
    pub group: String,
    /// Lower wins when two machines are active at once.
    pub priority: u8,
    pub takeover_ms: u32,
    pub follow_main: bool,
}

impl Default for LanConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            role: LanRole::Main,
            name: String::new(),
            group: "hs".to_owned(),
            priority: 100,
            takeover_ms: 800,
            follow_main: true,
        }
    }
}

/// Scheduler settings as stored in the project (milliseconds, easy to read in the file).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SchedSettings {
    pub prefire_ms: u32,
    pub catch_up_ms: u32,
    pub max_late_ms: u32,
    pub strict_tol_ms: u32,
    pub lookahead_ms: u32,
    pub float_hz: u32,
    pub float_epsilon: f32,
    pub release_pianos_on_stop: bool,
    pub position_template: String,
}

impl Default for SchedSettings {
    fn default() -> Self {
        Self {
            prefire_ms: 0,
            catch_up_ms: 100,
            max_late_ms: 50,
            strict_tol_ms: 2,
            lookahead_ms: 5,
            float_hz: 60,
            float_epsilon: 1e-4,
            release_pianos_on_stop: true,
            position_template: hs_osc::resolume::DEFAULT_POSITION_TEMPLATE.to_owned(),
        }
    }
}
