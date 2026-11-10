//! The application state the UI talks to.
//!
//! This is the seam between the Svelte frontend and the core. It owns the document, the
//! transport, the live inputs and the media cache, and it produces the snapshot the UI
//! renders. `types.ts` is the other half of the contract; the field names here are asserted
//! by the tests so a rename cannot pass unnoticed.
//!
//! # Why the document is the source of truth
//!
//! Every cue edit goes through `hs_project::Command`, so undo, validation and the "a
//! rejected edit leaves the project untouched" rule all apply to the UI too. The snapshot is
//! a projection of the document and is never edited directly: an optimistic UI change that
//! the core rejects must snap back, and it does, because the next snapshot is built from the
//! document.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use hs_clock::{
    Clock, Command as TransportCommand, FolderId, InternalClock, MonoTime, PlayState, Transport,
};
use hs_midi::{LearnOutcome, LearnTarget};
use hs_model::{
    AssetId, AudioClip, ClipId, Cue, CueId, CueMode, CueTarget, FolderUid, Interp, Keyframe,
    LaneId, LaneKind, MidiBinding, MidiKind, Project,
};
use hs_osc::{Arg, Message as OscMessage, OscOutputPool, OutputConfig, Target};
use hs_project::{bundle, Autosaver, Command as Edit, Document};
use hs_timecode::{Fps, ShowTime};
use serde::{Deserialize, Serialize};

use crate::media::{self, Media};
use crate::runtime::{AudioRuntime, LtcRuntime, MidiRuntime, OscRuntime};
use crate::view::{
    folder_view, ltc_state_name, ns, output_view, Anchor, AssetView, AudioStatus, AutomationView,
    FolderSummary, LearnTargetView, LearnedView, MidiPanel, NextCue, OscPanel, OutputView, Panel,
    PeaksPayload, RemoteView, ResolumeStatus, Snapshot, StatusView, TransportView,
};
use crate::Shared;

/// Autosave every this often while there are unsaved changes.
const AUTOSAVE: Duration = Duration::from_secs(30);

/// Keep this many autosaves.
const AUTOSAVE_KEEP: usize = 5;

/// How far LTC may be from the transport before it takes over. One frame at 25 fps is 40 ms;
/// half that keeps the picture from being dragged around by decode jitter.
const LTC_TAKEOVER: ShowTime = ShowTime::from_millis(20);

/// Commands from the UI. `kind` selects the variant, matching `Command` in `types.ts`.
#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Command {
    Play,
    Pause,
    Stop,
    Seek {
        position: String,
    },
    Nudge {
        frames: i64,
    },
    SelectFolder {
        uid: u64,
    },
    SetCue {
        // Boxed because the cue is by far the largest variant: without this every command
        // would carry the whole cue on the stack.
        cue: Box<IncomingCue>,
    },

    DeleteCues {
        ids: Vec<u64>,
    },
    DuplicateCues {
        ids: Vec<u64>,
    },
    AddCue {
        lane: u64,
        start: String,
        dur: String,
    },
    SplitCues {
        ids: Vec<u64>,
        at: String,
    },
    /// Trigger a cue now, wherever the playhead is. The web remote's cue buttons use this.
    FireCue {
        cue: u64,
    },
    /// Move the playhead to the start of the next cue.
    NextCue,
    /// Change the show LAN settings.
    SetLan {
        enabled: bool,
        role: Option<String>,
        name: Option<String>,
        group: Option<String>,
        priority: Option<u8>,
        takeover_ms: Option<u32>,
        follow_main: Option<bool>,
    },
    /// Take the show back from the other machine, deliberately.
    ClaimShow,
    MoveCueInList {
        id: u64,
        before: Option<u64>,
    },
    SetAutoTrigger {
        on: bool,
    },
    SetLtc {
        on: bool,
    },
    SetLtcDevice {
        device: Option<String>,
    },
    SetLtcChannel {
        channel: u8,
    },
    SetFps {
        fps: String,
    },
    SetFolderOffset {
        uid: u64,
        offset: String,
    },
    LearnStart {
        #[serde(rename = "cueId")]
        cue_id: Option<u64>,
        transport: Option<String>,
    },
    LearnCancel,
    PickLearned {
        #[serde(rename = "cueId")]
        cue_id: u64,
        address: String,
        args: Vec<serde_json::Value>,
    },
    Undo,
    Redo,
    Save {
        path: Option<String>,
    },
    Open {
        path: String,
    },
    Recover,
    NewProject,
    StartRec,
    StopRec,
    ImportAudio {
        path: String,
    },
    RemoveAsset {
        id: String,
    },
    AddClip {
        asset: String,
        lane: u64,
        start: String,
    },
    SetOutput {
        id: String,
        host: Option<String>,
        port: Option<u16>,
        enabled: Option<bool>,
    },
    AddOutput,
    RemoveOutput {
        id: String,
    },
    RetryOsc,
    SetOscPort {
        port: u16,
    },
    SetMidiInput {
        name: Option<String>,
    },
    SetRemote {
        enabled: bool,
        port: Option<u16>,
        #[serde(default)]
        pin: Option<Option<String>>,
    },
    SetProjectName {
        name: String,
    },
    ClearMidi {
        #[serde(rename = "cueId")]
        cue_id: u64,
    },
    /// Add a lane of a kind to the selected folder. The id is allocated here so the UI
    /// never has to guess one.
    AddLane {
        #[serde(rename = "laneKind")]
        lane_kind: String,
    },
    RemoveLane {
        lane: u64,
    },
    SetLaneLock {
        lane: u64,
        locked: bool,
    },
    /// Add an empty song after the last one.
    AddFolder {
        name: Option<String>,
    },
    RemoveFolder {
        uid: u64,
    },
    /// Send one OSC message now, so an operator can confirm a destination without waiting
    /// for a cue. Never moves the transport.
    SendOsc {
        address: String,
        #[serde(default)]
        args: Vec<serde_json::Value>,
    },
}

/// A cue as the UI sends it back. Everything the inspector can change is here, so one
/// command covers a rename, a drag, a curve edit and a MIDI binding.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IncomingCue {
    pub id: u64,
    pub lane: u64,
    pub name: String,
    pub start: String,
    pub dur: String,
    pub muted: bool,
    pub address: String,
    pub mode: String,
    pub color: String,
    pub note: String,
    #[serde(default)]
    pub args: Option<Vec<serde_json::Value>>,
    pub chase: Option<String>,
    #[serde(default)]
    pub keys: Option<Vec<IncomingKey>>,
    #[serde(default)]
    pub interp: Option<String>,
    #[serde(default)]
    pub midi: Option<IncomingMidi>,
    #[serde(default)]
    pub target: Option<serde_json::Value>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IncomingKey {
    pub at: String,
    pub value: f32,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IncomingMidi {
    pub channel: u8,
    pub kind: String,
    pub number: u8,
}

/// What a command reports back. An edit that the document rejects must say why: the UI
/// shows it instead of silently keeping a value the core threw away.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CommandResult {
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// The saved/opened path, when the command touched the filesystem.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// A short confirmation for something that worked but left no path behind, e.g. a test
    /// OSC message that reached three outputs.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
}

impl CommandResult {
    pub fn ok() -> Self {
        Self {
            ok: true,
            error: None,
            path: None,
            message: None,
        }
    }

    pub fn with_path(path: impl Into<String>) -> Self {
        Self {
            ok: true,
            error: None,
            path: Some(path.into()),
            message: None,
        }
    }

    pub fn ok_message(message: impl Into<String>) -> Self {
        Self {
            ok: true,
            error: None,
            path: None,
            message: Some(message.into()),
        }
    }

    pub fn failed(why: impl Into<String>) -> Self {
        Self {
            ok: false,
            error: Some(why.into()),
            path: None,
            message: None,
        }
    }
}

/// Everything the UI can see.
#[derive(Debug)]
pub struct AppState {
    doc: Document,
    media: Media,
    transport: Transport,
    clock: InternalClock,
    folder: Option<FolderUid>,
    osc: OscRuntime,
    midi: MidiRuntime,
    ltc: LtcRuntime,
    audio: AudioRuntime,
    outputs: Arc<OscOutputPool>,
    osc_learn: bool,
    auto_trigger: bool,
    recorder: hs_midi::Recorder,
    recording: bool,
    path: Option<PathBuf>,
    autosaver: Option<Autosaver>,
    last_autosave: Instant,
    /// Cached panel text, rebuilt only when the project revision changes: wording a
    /// hundred problems at 30 Hz would be wasteful and the answer never changes in between.
    problems: Vec<String>,
    problems_revision: u64,
    /// When the MIDI port list was last re-read.
    last_ports: MonoTime,
    /// When the audio devices were last re-read.
    last_audio: MonoTime,
    /// The serialised folder and folder list, with the key they were built for. A show with
    /// thousands of cues takes tens of milliseconds to walk, and the JSON is identical until
    /// the document changes, so this is what keeps the 30 Hz thread cheap.
    view_cache: Option<FolderCache>,
    /// The last snapshot handed to the window. Deltas are computed against this rather than
    /// against the tick's own previous snapshot, so a command and the tick cannot both send
    /// the same megabyte of cues.
    last_emitted: Option<Snapshot>,
    /// The web remote: the server, its mDNS advertisement and what the panel shows.
    pub remote: crate::webremote::Remote,
    /// The show LAN: the backup/takeover node.
    pub lan: crate::lan::Lan,
    /// Whether the previous tick was sending OSC. A takeover needs to know the transition, so
    /// the show continues rather than standing still.
    was_sending: bool,
    /// A counter that moves whenever the state a remote renders moves. It is cheaper than
    /// serialising the state to find out, which is what the remote would otherwise do ten
    /// times a second.
    remote_revision: u64,
    /// The last hash given to the LAN layer.
    project_hash: String,
    project_hash_revision: u64,
    /// Set by the last command that failed, so the UI can show it until the next one.
    last_error: Option<String>,
    /// Whether the demo project is still the one loaded, so the first Save can pick a name.
    demo: bool,
}

impl AppState {
    /// A demo project with real audio, so the waveform, the transport and the OSC panel all
    /// have something to show on a fresh machine.
    pub fn demo() -> Self {
        let mut project = Project::new("Demo show", Fps::F25);
        project.outputs.push(hs_model::Output::new(
            "resolume",
            "Resolume",
            "127.0.0.1",
            7001,
        ));
        let mut media_cache = Media::new();
        let mut folder = hs_model::Folder::new(FolderUid(1), "SONG_1", "Demo song");
        folder.color = "#5ea1ff".into();
        let v1 = LaneId(2);
        let v2 = LaneId(3);
        let v3 = LaneId(4);
        let a1 = LaneId(5);
        let rec = LaneId(6);
        folder.lanes = vec![
            hs_model::Lane::new(v1, "V1", LaneKind::Video),
            hs_model::Lane::new(v2, "V2", LaneKind::Video),
            hs_model::Lane::new(v3, "V3", LaneKind::Video),
            hs_model::Lane::new(a1, "A1", LaneKind::Audio),
            hs_model::Lane::new(rec, "R", LaneKind::Rec),
        ];
        let mut id = 10u64;
        let mut push =
            |lane: LaneId, start_ms: i64, dur_ms: i64, name: &str, addr: &str, mode: CueMode| {
                folder.cues.push(Cue {
                    id: CueId(id),
                    lane,
                    name: name.into(),
                    start: ShowTime::from_millis(start_ms),
                    dur: ShowTime::from_millis(dur_ms),
                    muted: false,
                    address: addr.into(),
                    target: CueTarget::All,
                    mode,
                    color: "#5ea1ff".into(),
                    note: String::new(),
                    midi: None,
                });
                id += 1;
            };
        let trigger = || CueMode::Trigger {
            args: vec![Arg::Int(1)],
            chase: None,
        };
        push(
            v1,
            1_000,
            500,
            "Intro clip",
            "/composition/layers/1/clips/1/connect",
            trigger(),
        );
        push(
            v1,
            3_000,
            2_000,
            "Verse",
            "/composition/layers/1/clips/2/connect",
            trigger(),
        );
        push(
            v1,
            7_500,
            1_500,
            "Chorus",
            "/composition/layers/1/clips/3/connect",
            trigger(),
        );
        push(
            v2,
            2_000,
            4_000,
            "Opacity fade",
            "/composition/layers/2/video/opacity",
            CueMode::Float {
                keys: vec![
                    Keyframe {
                        at: ShowTime::ZERO,
                        value: 0.0,
                    },
                    Keyframe {
                        at: ShowTime::from_millis(4_000),
                        value: 1.0,
                    },
                ],
                interp: Interp::Ease,
            },
        );
        push(
            v2,
            8_000,
            1_000,
            "Strobe",
            "/composition/layers/2/clips/1/connect",
            CueMode::Piano {
                on: vec![Arg::Int(1)],
                off: vec![Arg::Int(0)],
            },
        );

        // A real audio asset, generated: three seconds of a chord with a fade, so the
        // waveform in the timeline is data and not a placeholder.
        let samples = demo_tone(3.0);
        let wav = media::wav_from_f32(&samples, 1, media::RATE);
        if let Ok(asset) = media_cache.import("demo-tone.wav", wav) {
            folder.audio_clips.push(AudioClip {
                // Ids are unique across lanes, cues and clips in a project, so the clip takes
                // a number past the lanes instead of reusing lane 5's.
                id: ClipId(20),
                lane: a1,
                asset: asset.id.clone(),
                start: ShowTime::ZERO,
                trim_in: ShowTime::ZERO,
                trim_out: None,
                gain_db: 0.0,
                fade_in: ShowTime::from_millis(20),
                fade_out: ShowTime::from_millis(200),
            });
            project.assets.push(asset);
        }
        project.folders.push(folder);
        project.next_id = project.max_id().max(10) + 1;

        let uid = project.folders[0].uid;
        let autosaver =
            hs_project::autosave::default_dir().and_then(|dir| {
                match Autosaver::start(dir, AUTOSAVE_KEEP) {
                    Ok((saver, _recovery)) => Some(saver),
                    Err(e) => {
                        tracing::warn!(%e, "autosave is off");
                        None
                    }
                }
            });
        let mut state = Self {
            doc: Document::new(project),
            media: media_cache,
            transport: Transport::new(),
            clock: InternalClock::new(),
            folder: Some(uid),
            osc: OscRuntime::start(([0, 0, 0, 0], hs_osc::DEFAULT_PORT).into()),
            midi: MidiRuntime::new(),
            ltc: LtcRuntime::default(),
            audio: {
                let mut audio = AudioRuntime::default();
                audio.refresh();
                audio
            },
            outputs: Arc::new(OscOutputPool::new()),
            osc_learn: false,
            auto_trigger: true,
            recorder: hs_midi::Recorder::new(),
            recording: false,
            path: None,
            autosaver,
            last_autosave: Instant::now(),
            problems: Vec::new(),
            problems_revision: 0,
            last_ports: MonoTime::ZERO,
            last_audio: MonoTime::ZERO,
            view_cache: None,
            last_emitted: None,
            remote: crate::webremote::Remote::new(),
            lan: crate::lan::Lan::new(),
            was_sending: true,
            remote_revision: 0,
            project_hash: String::new(),
            project_hash_revision: 0,
            last_error: None,
            demo: true,
        };
        // The pool starts with whatever the project says, so the very first snapshot already
        // reports the real output state instead of "not open".
        state.project_changed();
        state
    }

    /// A state wrapping `project`, for the tests and the benchmark. Media and inputs are
    /// empty: those tests are about the document and the snapshot, not the live rig.
    #[cfg(test)]
    pub fn for_test(project: Project) -> Self {
        let folder = project.folders.first().map(|f| f.uid);
        let mut state = Self::demo();
        state.media = Media::new();
        state.doc = Document::new(project);
        state.doc.mark_saved();
        state.folder = folder;
        state.autosaver = None;
        state.demo = false;
        state
    }

    /// An empty project, for "New".
    pub fn blank() -> Self {
        let mut state = Self::demo();
        state.doc = Document::new(Project::new("Untitled", Fps::F25));
        state.media = Media::new();
        state.folder = None;
        state.demo = false;
        state
    }

    pub fn document(&self) -> &Document {
        &self.doc
    }

    pub fn project(&self) -> &Project {
        self.doc.project()
    }

    pub fn position(&self, now: MonoTime) -> ShowTime {
        self.transport.position(now)
    }

    fn now(&self) -> MonoTime {
        self.clock.now()
    }

    /// The document changed: configure whatever depends on it and drop cached panel text.
    fn project_changed(&mut self) {
        self.configure_outputs();
        self.problems_revision = 0;
    }

    fn configure_outputs(&mut self) {
        let configs: Vec<OutputConfig> = self
            .doc
            .project()
            .outputs
            .iter()
            .map(|o| OutputConfig {
                id: hs_osc::OutputId::new(o.id.clone()),
                name: o.name.clone(),
                host: o.host.clone(),
                port: o.port,
                enabled: o.enabled,
            })
            .collect();
        if let Err(e) = self.outputs.configure(configs) {
            self.last_error = Some(e.to_string());
        }
    }

    /// Apply an edit, reporting a rejection instead of hiding it.
    fn edit(&mut self, label: &str, command: Edit) -> CommandResult {
        match self.doc.edit(label, command) {
            Ok(()) => {
                self.project_changed();
                CommandResult::ok()
            }
            Err(e) => {
                let why = e.to_string();
                self.last_error = Some(why.clone());
                CommandResult::failed(why)
            }
        }
    }

    fn folder_uid_of_cue(&self, id: CueId) -> Option<FolderUid> {
        self.doc.project().find_cue(id).map(|(f, _)| f.uid)
    }

    /// Apply a command from the UI.
    pub fn apply(&mut self, command: Command) -> CommandResult {
        self.last_error = None;
        let now = self.now();
        let here = self.transport.position(now);
        match command {
            Command::Play => {
                self.transport.apply(now, TransportCommand::Play);
            }
            Command::Pause => {
                self.transport.apply(now, TransportCommand::Pause);
            }
            Command::Stop => {
                self.transport.apply(now, TransportCommand::Stop);
                self.recorder.stop();
                self.recording = false;
            }
            Command::Seek { position } => {
                if let Ok(at) = position.parse::<i64>() {
                    self.transport
                        .apply(now, TransportCommand::Seek(ShowTime::from_nanos(at)));
                }
            }
            Command::Nudge { frames } => {
                let delta = self.doc.project().fps.frame_to_time(frames);
                self.transport.apply(now, TransportCommand::Nudge(delta));
            }
            Command::SelectFolder { uid } => {
                let uid = FolderUid(uid);
                if let Some(folder) = self.doc.project().folder(uid) {
                    self.folder = Some(uid);
                    self.transport.apply(
                        now,
                        TransportCommand::Jump {
                            folder: FolderId::new(folder.id.clone()),
                            position: ShowTime::ZERO,
                        },
                    );
                }
            }
            Command::SetCue { cue } => return self.set_cue(*cue),
            Command::DeleteCues { ids } => {
                let list = Edit::batch(
                    ids.iter()
                        .filter(|id| self.doc.project().cue(CueId(**id)).is_some())
                        .map(|id| Edit::RemoveCue { cue: CueId(*id) })
                        .collect(),
                );
                return self.edit("delete cues", list);
            }
            Command::DuplicateCues { ids } => return self.duplicate(ids),
            Command::AddCue { lane, start, dur } => return self.add_cue(lane, &start, &dur),
            Command::SplitCues { ids, at } => return self.split(ids, &at),
            Command::SetLan {
                enabled,
                role,
                name,
                group,
                priority,
                takeover_ms,
                follow_main,
            } => {
                let mut settings = self.doc.project().settings();
                settings.lan.enabled = enabled;
                if let Some(role) = role {
                    settings.lan.role = if role == "backup" {
                        hs_model::LanRole::Backup
                    } else {
                        hs_model::LanRole::Main
                    };
                }
                if let Some(name) = name {
                    settings.lan.name = name;
                }
                if let Some(group) = group {
                    settings.lan.group = group;
                }
                if let Some(priority) = priority {
                    settings.lan.priority = priority;
                }
                if let Some(takeover_ms) = takeover_ms {
                    settings.lan.takeover_ms = takeover_ms.clamp(100, 60_000);
                }
                if let Some(follow_main) = follow_main {
                    settings.lan.follow_main = follow_main;
                }
                return self.edit("set LAN", Edit::SetSettings { settings });
            }
            Command::ClaimShow => {
                let term = self.lan.claim();
                tracing::info!(term, "the show was claimed by hand");
                return CommandResult::ok();
            }
            Command::NextCue => {
                let next = match self.folder.and_then(|uid| self.doc.project().folder(uid)) {
                    Some(folder) => folder
                        .cues
                        .iter()
                        .filter(|c| c.start > here && !c.muted)
                        .min_by_key(|c| c.start)
                        .map(|c| c.start),
                    None => None,
                };
                match next {
                    Some(start) => {
                        self.transport.apply(now, TransportCommand::Seek(start));
                    }
                    // Past the last cue: back to the top, which is what an operator expects
                    // from a "next" button with nothing next.
                    None => {
                        self.transport
                            .apply(now, TransportCommand::Seek(ShowTime::ZERO));
                    }
                }
                return CommandResult::ok();
            }
            Command::FireCue { cue } => {
                let Some(cue) = self.doc.project().cue(CueId(cue)).cloned() else {
                    return CommandResult::failed("no such cue");
                };
                self.fire(&cue);
                return CommandResult::ok();
            }
            Command::MoveCueInList { id, before } => return self.reorder(id, before),
            Command::SetAutoTrigger { on } => self.auto_trigger = on,
            Command::SetLtc { on } => return self.set_ltc(on),
            Command::SetLtcDevice { device } => {
                let mut config = self.doc.project().ltc.clone();
                config.device = device;
                return self.set_ltc_config(config);
            }
            Command::SetLtcChannel { channel } => {
                let mut config = self.doc.project().ltc.clone();
                config.channel = channel;
                return self.set_ltc_config(config);
            }
            Command::SetFps { fps } => {
                if let Ok(parsed) = fps.parse::<Fps>() {
                    let mut settings = self.doc.project().settings();
                    settings.fps = parsed;
                    let result = self.edit("set fps", Edit::SetSettings { settings });
                    if result.ok {
                        self.restart_ltc();
                    }
                    return result;
                }
                return CommandResult::failed(format!("{fps} is not a frame rate"));
            }
            Command::SetFolderOffset { uid, offset } => {
                let uid = FolderUid(uid);
                let Some(folder) = self.doc.project().folder(uid) else {
                    return CommandResult::failed("no such folder");
                };
                let Ok(value) = offset.parse::<i64>() else {
                    return CommandResult::failed("the offset is not a number of nanoseconds");
                };
                let mut meta = folder.meta();
                meta.offset = ShowTime::from_nanos(value).max(ShowTime::ZERO);
                return self.edit("set folder offset", Edit::SetFolderMeta { uid, meta });
            }
            Command::LearnStart { cue_id, transport } => {
                return self.learn_start(cue_id, transport);
            }
            Command::LearnCancel => {
                self.midi.disarm_learn();
                self.osc.cancel_learn();
                self.osc_learn = false;
            }
            Command::PickLearned {
                cue_id,
                address,
                args,
            } => return self.pick_learned(cue_id, address, args),
            Command::Undo => {
                return match self.doc.undo() {
                    Ok(label) => {
                        self.project_changed();
                        tracing::info!(%label, "undone");
                        CommandResult::ok()
                    }
                    Err(e) => CommandResult::failed(e.to_string()),
                };
            }
            Command::Redo => {
                return match self.doc.redo() {
                    Ok(label) => {
                        self.project_changed();
                        tracing::info!(%label, "redone");
                        CommandResult::ok()
                    }
                    Err(e) => CommandResult::failed(e.to_string()),
                };
            }
            Command::Save { path } => return self.save(path),
            Command::Open { path } => return self.open(Path::new(&path)),
            Command::Recover => return self.recover(),
            Command::NewProject => {
                *self = Self::blank();
                return CommandResult::ok();
            }
            Command::StartRec => {
                self.recording = true;
                self.recorder.start();
                self.transport.apply(now, TransportCommand::Play);
            }
            Command::StopRec => {
                self.recording = false;
                self.recorder.stop();
                self.finish_recording(here);
            }
            Command::ImportAudio { path } => return self.import_audio(Path::new(&path)),
            Command::RemoveAsset { id } => {
                let asset = AssetId(id);
                let used = self
                    .doc
                    .project()
                    .folders
                    .iter()
                    .any(|f| f.audio_clips.iter().any(|c| c.asset == asset));
                if used {
                    return CommandResult::failed("the file is used by a clip");
                }
                return self.edit("remove asset", Edit::RemoveAsset { asset });
            }
            Command::AddClip { asset, lane, start } => {
                return self.add_clip(&asset, lane, &start);
            }
            Command::SetOutput {
                id,
                host,
                port,
                enabled,
            } => return self.set_output(&id, host, port, enabled),
            Command::AddOutput => {
                let mut settings = self.doc.project().settings();
                let n = settings.outputs.len() + 1;
                settings.outputs.push(hs_model::Output::new(
                    format!("osc{n}"),
                    format!("OSC {n}"),
                    "127.0.0.1",
                    7000,
                ));
                return self.edit("add output", Edit::SetSettings { settings });
            }
            Command::RemoveOutput { id } => {
                let mut settings = self.doc.project().settings();
                let before = settings.outputs.len();
                settings.outputs.retain(|o| o.id != id);
                if settings.outputs.len() == before {
                    return CommandResult::failed("no such output");
                }
                return self.edit("remove output", Edit::SetSettings { settings });
            }
            Command::RetryOsc => {
                self.osc.retry();
                if let Some(e) = &self.osc.error {
                    self.last_error = Some(e.clone());
                }
            }
            Command::SetOscPort { port } => {
                self.osc = OscRuntime::start(([0, 0, 0, 0], port).into());
                if let Some(e) = &self.osc.error {
                    self.last_error = Some(e.clone());
                }
            }
            Command::SetMidiInput { name } => {
                let mut config = self.doc.project().midi.clone();
                config.input = name.clone();
                let settings = {
                    let mut s = self.doc.project().settings();
                    s.midi = config;
                    s
                };
                let result = self.edit("set MIDI input", Edit::SetSettings { settings });
                if result.ok {
                    self.midi.open(name.as_deref());
                }
                return result;
            }
            Command::SetRemote { enabled, port, pin } => {
                let mut settings = self.doc.project().settings();
                settings.remote.enabled = enabled;
                if let Some(port) = port {
                    if port == 0 {
                        return CommandResult::failed("port 0 is not a destination");
                    }
                    settings.remote.port = port;
                }
                // `Some(None)` clears the PIN, `None` leaves it alone; the extra layer is what
                // lets the UI keep the PIN out of every unrelated settings edit.
                if let Some(pin) = pin {
                    settings.remote.pin = pin
                        .filter(|p| !p.trim().is_empty())
                        .map(|p| p.trim().to_owned());
                }
                return self.edit("set remote", Edit::SetSettings { settings });
            }
            Command::SetProjectName { name } => {
                let mut settings = self.doc.project().settings();
                settings.name = name;
                return self.edit("rename project", Edit::SetSettings { settings });
            }
            Command::ClearMidi { cue_id } => {
                let Some(mut cue) = self.doc.project().cue(CueId(cue_id)).cloned() else {
                    return CommandResult::failed("no such cue");
                };
                cue.midi = None;
                return self.edit("clear MIDI binding", Edit::SetCue { cue });
            }
            Command::AddLane { lane_kind } => return self.add_lane(&lane_kind),
            Command::RemoveLane { lane } => return self.remove_lane(lane),
            Command::SetLaneLock { lane, locked } => return self.set_lane_lock(lane, locked),
            Command::AddFolder { name } => return self.add_folder(name.as_deref()),
            Command::RemoveFolder { uid } => return self.remove_folder(uid),
            Command::SendOsc { address, args } => return self.send_osc(&address, args),
        }
        CommandResult::ok()
    }

    /// Add a lane to the selected folder. The kind decides the name prefix, so two video
    /// lanes are V1 and V2 rather than both "Lane".
    fn add_lane(&mut self, kind: &str) -> CommandResult {
        use hs_model::Lane;
        let Some(uid) = self.folder else {
            return CommandResult::failed("select a song first");
        };
        let Some(folder) = self.doc.project().folder(uid) else {
            return CommandResult::failed("the song is gone");
        };
        let kind = match kind {
            "video" => LaneKind::Video,
            "audio" => LaneKind::Audio,
            "rec" => LaneKind::Rec,
            "note" => LaneKind::Note,
            _ => return CommandResult::failed(format!("unknown lane kind {kind:?}")),
        };
        let prefix = match kind {
            LaneKind::Video => "V",
            LaneKind::Audio => "A",
            LaneKind::Rec => "R",
            LaneKind::Note => "N",
        };
        // Number within the same kind, so deleting V2 then adding one gives V2 again. The
        // recorder's first lane is the bare name "R" rather than "R1", so that name counts as
        // number one; otherwise a second recorder lane would be called "R1" and read as coming
        // before "R".
        let taken: Vec<&str> = folder
            .lanes
            .iter()
            .filter(|l| l.kind == kind)
            .map(|l| l.name.as_str())
            .collect();
        let mut n = 1u32;
        while taken
            .iter()
            .any(|name| *name == format!("{prefix}{n}") || (n == 1 && *name == prefix))
        {
            n += 1;
        }
        let lane = Lane::new(
            LaneId(self.doc.project().next_id),
            format!("{prefix}{n}"),
            kind,
        );
        // Keep the lane kinds in reading order: video on top, audio in the middle, the
        // recorder at the bottom. Inserting before the first lane of a later kind puts the
        // new lane at the end of its own block, so a second video lane lands under the first
        // rather than above it.
        let rank = |kind: LaneKind| match kind {
            LaneKind::Video => 0,
            LaneKind::Audio => 1,
            LaneKind::Rec => 2,
            LaneKind::Note => 3,
        };
        let at = folder
            .lanes
            .iter()
            .position(|l| rank(l.kind) > rank(kind))
            .unwrap_or(folder.lanes.len());
        self.edit(
            "add lane",
            Edit::InsertLane {
                folder: uid,
                at,
                lane,
            },
        )
    }

    fn remove_lane(&mut self, lane: u64) -> CommandResult {
        let Some(uid) = self.folder else {
            return CommandResult::failed("select a song first");
        };
        let Some(folder) = self.doc.project().folder(uid) else {
            return CommandResult::failed("the song is gone");
        };
        // The last lane has to stay: a folder with no lanes cannot hold a cue and the editor
        // would have nowhere to put the next one.
        if folder.lanes.len() <= 1 {
            return CommandResult::failed("a song needs at least one lane");
        }
        self.edit(
            "remove lane",
            Edit::RemoveLane {
                folder: uid,
                lane: LaneId(lane),
            },
        )
    }

    fn set_lane_lock(&mut self, lane: u64, locked: bool) -> CommandResult {
        let Some(uid) = self.folder else {
            return CommandResult::failed("select a song first");
        };
        let Some(existing) = self
            .doc
            .project()
            .folder(uid)
            .and_then(|f| f.lane(LaneId(lane)))
            .cloned()
        else {
            return CommandResult::failed("no such lane");
        };
        let mut next = existing;
        next.locked = locked;
        self.edit(
            "lock lane",
            Edit::SetLane {
                folder: uid,
                lane: next,
            },
        )
    }

    fn add_folder(&mut self, name: Option<&str>) -> CommandResult {
        let project = self.doc.project();
        let uid = project.next_id;
        // Folder ids are what `/hs/jump` and the web remote use, so they are derived from the
        // count and kept unique rather than taken from whatever the user typed.
        let n = project.folders.len() + 1;
        let id = unique_folder_id(project, &format!("SONG_{n}"));
        let mut folder = hs_model::Folder::new(
            FolderUid(uid),
            id,
            name.map_or_else(|| format!("Bài {n}"), str::to_owned),
        );
        // A new song opens on the lanes an operator actually records to: three video lanes
        // for clips, one audio lane for the backing track, and one for the recorder. Ids come
        // from the project counter so they cannot collide with anything already in the show.
        let lanes = [
            ("V1", LaneKind::Video),
            ("V2", LaneKind::Video),
            ("V3", LaneKind::Video),
            ("A1", LaneKind::Audio),
            ("R", LaneKind::Rec),
        ];
        for (offset, (name, kind)) in lanes.into_iter().enumerate() {
            let id = LaneId(project.next_id + 1 + offset as u64);
            folder.lanes.push(hs_model::Lane::new(id, name, kind));
        }
        let at = project.folders.len();
        let result = self.edit("add song", Edit::InsertFolder { at, folder });
        if result.ok {
            self.folder = Some(FolderUid(uid));
        }
        result
    }

    fn remove_folder(&mut self, uid: u64) -> CommandResult {
        let project = self.doc.project();
        if project.folders.len() <= 1 {
            return CommandResult::failed("a show needs at least one song");
        }
        if project.folder(FolderUid(uid)).is_none() {
            return CommandResult::failed("no such song");
        }
        let result = self.edit(
            "remove song",
            Edit::RemoveFolder {
                uid: FolderUid(uid),
            },
        );
        if result.ok && self.folder == Some(FolderUid(uid)) {
            self.folder = self.doc.project().folders.first().map(|f| f.uid);
        }
        result
    }

    /// Send one message to every enabled output. The values are loose JSON because the UI's
    /// test-send field is a text box: an integer is an int, a decimal is a float, anything
    /// else is a string.
    fn send_osc(&mut self, address: &str, args: Vec<serde_json::Value>) -> CommandResult {
        if let Err(e) = hs_osc::validate_address(address) {
            return CommandResult::failed(e.to_string());
        }
        let values: Vec<Arg> = args.into_iter().map(json_arg).collect();
        match self
            .outputs
            .send_message(&Target::All, &OscMessage::new(address.to_owned(), values))
        {
            Ok(report) if report.sent > 0 => {
                CommandResult::ok_message(format!("sent to {} output(s)", report.sent))
            }
            Ok(report) if report.disabled > 0 => CommandResult::failed("every output is disabled"),
            Ok(_) => CommandResult::failed("no output accepted the message"),
            Err(e) => CommandResult::failed(e.to_string()),
        }
    }

    /// Build a `RecordedCue` into the project: a Trigger by default, with the address the
    /// feedback supplied. A cue with no address is still created, so the take is not lost.
    fn set_cue(&mut self, incoming: IncomingCue) -> CommandResult {
        let id = CueId(incoming.id);
        let Some(existing) = self.doc.project().cue(id).cloned() else {
            return CommandResult::failed(format!("cue {} does not exist", incoming.id));
        };
        let uid = self.folder_uid_of_cue(id).unwrap_or(FolderUid(1));
        let Some(folder) = self.doc.project().folder(uid) else {
            return CommandResult::failed("the cue's folder is gone");
        };
        let dur = incoming.dur.parse::<i64>().unwrap_or(0).max(0);
        let mut cue = existing.clone();
        if folder.lanes.iter().any(|l| l.id.0 == incoming.lane) {
            cue.lane = LaneId(incoming.lane);
        }
        cue.name = incoming.name;
        cue.start = ShowTime::from_nanos(incoming.start.parse::<i64>().unwrap_or(0).max(0));
        cue.dur = ShowTime::from_nanos(dur);
        cue.muted = incoming.muted;
        cue.address = incoming.address;
        cue.color = incoming.color;
        cue.note = incoming.note;
        // Only the argument-taking modes can hold values; a Float cue's value is its curve.
        let incoming_args = incoming
            .args
            .map(|values| values.into_iter().map(json_arg).collect::<Vec<_>>());
        cue.target = match incoming.target {
            Some(serde_json::Value::String(s)) if s == "all" => CueTarget::All,
            Some(value) => match serde_json::from_value::<OnlyTarget>(value) {
                Ok(only) if !only.only.is_empty() => CueTarget::Only(only.only),
                Ok(_) => CueTarget::All,
                Err(_) => cue.target.clone(),
            },
            None => cue.target.clone(),
        };
        if let Some(midi) = incoming.midi {
            cue.midi = Some(MidiBinding {
                channel: midi.channel,
                kind: if midi.kind == "cc" {
                    MidiKind::Cc
                } else {
                    MidiKind::Note
                },
                number: midi.number,
            });
        }
        cue.mode = match incoming.mode.as_str() {
            "piano" => {
                let (on, off) = match &existing.mode {
                    CueMode::Piano { on, off } => (on.clone(), off.clone()),
                    _ => (vec![Arg::Int(1)], vec![Arg::Int(0)]),
                };
                CueMode::Piano { on, off }
            }
            "float" => {
                let keys = match (incoming.keys, &existing.mode) {
                    (Some(keys), _) if !keys.is_empty() => keys
                        .into_iter()
                        .map(|k| Keyframe {
                            at: ShowTime::from_nanos(k.at.parse::<i64>().unwrap_or(0)),
                            value: k.value.clamp(0.0, 1.0),
                        })
                        .collect(),
                    (_, CueMode::Float { keys, .. }) if !keys.is_empty() => keys.clone(),
                    _ => vec![
                        Keyframe {
                            at: ShowTime::ZERO,
                            value: 0.0,
                        },
                        Keyframe {
                            at: ShowTime::from_nanos(dur),
                            value: 1.0,
                        },
                    ],
                };
                CueMode::Float {
                    keys,
                    interp: match incoming.interp.as_deref() {
                        Some("hold") => Interp::Hold,
                        Some("ease") => Interp::Ease,
                        _ => Interp::Linear,
                    },
                }
            }
            _ => {
                let args = incoming_args.unwrap_or_else(|| match &existing.mode {
                    CueMode::Trigger { args, .. } => args.clone(),
                    _ => vec![Arg::Int(1)],
                });
                CueMode::Trigger {
                    args,
                    chase: incoming.chase.as_ref().and_then(|c| {
                        c.parse::<i64>()
                            .ok()
                            .filter(|ns| *ns > 0)
                            .map(|ns| hs_model::Chase {
                                video_duration: ShowTime::from_nanos(ns),
                            })
                    }),
                }
            }
        };
        self.edit("edit cue", Edit::SetCue { cue })
    }

    fn duplicate(&mut self, ids: Vec<u64>) -> CommandResult {
        let offset = self.doc.project().fps.frame_to_time(25);
        let mut list = Vec::new();
        let mut next = self.doc.project().next_id;
        for folder in &self.doc.project().folders {
            for cue in folder.cues.iter().filter(|c| ids.contains(&c.id.0)) {
                let mut copy = cue.clone();
                copy.id = CueId(next);
                next += 1;
                copy.start = (cue.start + offset).max(ShowTime::ZERO);
                let at = folder.cues.len();
                list.push(Edit::InsertCue {
                    folder: folder.uid,
                    at,
                    cue: copy,
                });
            }
        }
        if list.is_empty() {
            return CommandResult::failed("nothing to duplicate");
        }
        self.edit("duplicate cues", Edit::batch(list))
    }

    fn add_cue(&mut self, lane: u64, start: &str, dur: &str) -> CommandResult {
        let Some(uid) = self.folder else {
            return CommandResult::failed("select a folder first");
        };
        let Some(folder) = self.doc.project().folder(uid) else {
            return CommandResult::failed("the folder is gone");
        };
        if !folder.lanes.iter().any(|l| l.id.0 == lane) {
            return CommandResult::failed("no such lane");
        }
        let id = CueId(self.doc.project().next_id);
        let cue = Cue {
            id,
            lane: LaneId(lane),
            name: format!("Cue {}", folder.cues.len() + 1),
            start: ShowTime::from_nanos(start.parse::<i64>().unwrap_or(0).max(0)),
            dur: ShowTime::from_nanos(dur.parse::<i64>().unwrap_or(500_000_000).max(1)),
            muted: false,
            address: "/composition/layers/1/clips/1/connect".into(),
            target: CueTarget::All,
            mode: CueMode::Trigger {
                args: vec![Arg::Int(1)],
                chase: None,
            },
            color: folder.color.clone(),
            note: String::new(),
            midi: None,
        };
        let at = folder.cues.len();
        self.edit(
            "add cue",
            Edit::InsertCue {
                folder: uid,
                at,
                cue,
            },
        )
    }

    /// Cut every selected cue at `at`, keeping the part before it and adding the part after.
    fn split(&mut self, ids: Vec<u64>, at: &str) -> CommandResult {
        let Ok(cut) = at.parse::<i64>() else {
            return CommandResult::failed("the cut point is not a number");
        };
        let cut = ShowTime::from_nanos(cut);
        let mut list = Vec::new();
        let mut next = self.doc.project().next_id;
        for folder in &self.doc.project().folders {
            for cue in folder.cues.iter().filter(|c| ids.contains(&c.id.0)) {
                if cut <= cue.start || cut >= cue.end() {
                    continue;
                }
                let mut before = cue.clone();
                before.dur = cut - cue.start;
                let mut after = cue.clone();
                after.id = CueId(next);
                next += 1;
                after.start = cut;
                after.dur = cue.end() - cut;
                // A curve is relative to the cue start, so the second half needs the part
                // of the curve that falls after the cut, rebased.
                if let CueMode::Float { keys, interp } = &cue.mode {
                    let shift = cut - cue.start;
                    let tail: Vec<Keyframe> = keys
                        .iter()
                        .filter(|k| k.at >= shift)
                        .map(|k| Keyframe {
                            at: k.at - shift,
                            value: k.value,
                        })
                        .collect();
                    after.mode = CueMode::Float {
                        keys: tail,
                        interp: *interp,
                    };
                    let head: Vec<Keyframe> =
                        keys.iter().filter(|k| k.at <= shift).cloned().collect();
                    before.mode = CueMode::Float {
                        keys: head,
                        interp: *interp,
                    };
                }
                list.push(Edit::SetCue { cue: before });
                list.push(Edit::InsertCue {
                    folder: folder.uid,
                    at: folder.cues.len(),
                    cue: after,
                });
            }
        }
        if list.is_empty() {
            return CommandResult::failed("the cut point is not inside the selected cues");
        }
        self.edit("split cues", Edit::batch(list))
    }

    /// Move a cue in the sidebar list. The list is ordered by start time, so a reorder moves
    /// the cue to sit just before the one it was dropped on.
    fn reorder(&mut self, id: u64, before: Option<u64>) -> CommandResult {
        let Some(uid) = self.folder else {
            return CommandResult::failed("select a folder first");
        };
        let Some(folder) = self.doc.project().folder(uid) else {
            return CommandResult::failed("the folder is gone");
        };
        let Some(mut cue) = folder.cues.iter().find(|c| c.id.0 == id).cloned() else {
            return CommandResult::failed("no such cue");
        };
        let mut sorted: Vec<&Cue> = folder.cues.iter().collect();
        sorted.sort_by_key(|c| c.start);
        let target = before
            .and_then(|b| sorted.iter().position(|c| c.id.0 == b))
            .unwrap_or(sorted.len());
        let before_start = sorted.get(target.wrapping_sub(1)).map(|c| c.start);
        let after_start = sorted.get(target).map(|c| c.start);
        cue.start = match (before_start, after_start) {
            (Some(a), Some(b)) => a + ShowTime::from_nanos((b - a).as_nanos() / 2),
            (None, Some(b)) => b
                .saturating_sub(ShowTime::from_millis(500))
                .max(ShowTime::ZERO),
            (Some(a), None) => a + ShowTime::from_millis(500),
            (None, None) => cue.start,
        };
        self.edit("reorder cue", Edit::SetCue { cue })
    }

    fn set_ltc(&mut self, on: bool) -> CommandResult {
        let mut config = self.doc.project().ltc.clone();
        config.enabled = on;
        self.set_ltc_config(config)
    }

    fn set_ltc_config(&mut self, config: hs_model::LtcConfig) -> CommandResult {
        let mut settings = self.doc.project().settings();
        settings.ltc = config.clone();
        let result = self.edit("set LTC", Edit::SetSettings { settings });
        if result.ok {
            let fps = self.doc.project().fps;
            self.ltc.start(config, fps);
        }
        result
    }

    fn restart_ltc(&mut self) {
        let config = self.doc.project().ltc.clone();
        let fps = self.doc.project().fps;
        self.ltc.start(config, fps);
    }

    fn learn_start(&mut self, cue_id: Option<u64>, transport: Option<String>) -> CommandResult {
        self.osc.begin_learn();
        self.osc_learn = true;
        let target = match (cue_id, transport) {
            (Some(id), _) => LearnTarget::Cue(id),
            (None, Some(name)) => LearnTarget::Transport(name),
            (None, None) => {
                self.midi.disarm_learn();
                return CommandResult::failed("nothing was chosen to learn");
            }
        };
        self.midi.arm_learn(target);
        CommandResult::ok()
    }

    /// Bind the address picked from the OSC list to a cue. This is "chọn từ OSC": the
    /// operator wiggles the control in Resolume, the address appears, and one click assigns
    /// it together with the values that came with it.
    fn pick_learned(
        &mut self,
        cue_id: u64,
        address: String,
        args: Vec<serde_json::Value>,
    ) -> CommandResult {
        if let Err(e) = hs_osc::validate_address(&address) {
            return CommandResult::failed(e.to_string());
        }
        let Some(mut cue) = self.doc.project().cue(CueId(cue_id)).cloned() else {
            return CommandResult::failed("no such cue");
        };
        let values: Vec<Arg> = args
            .into_iter()
            .filter_map(|v| serde_json::from_value::<Arg>(v).ok())
            .collect();
        cue.address = address;
        if !values.is_empty() {
            if values.iter().all(|a| a.is_float()) {
                let first = values.first().and_then(Arg::as_f32).unwrap_or(0.0);
                cue.mode = CueMode::Float {
                    keys: vec![
                        Keyframe {
                            at: ShowTime::ZERO,
                            value: first,
                        },
                        Keyframe {
                            at: cue.dur,
                            value: first,
                        },
                    ],
                    interp: Interp::Linear,
                };
            } else {
                cue.mode = CueMode::Trigger {
                    args: values,
                    chase: None,
                };
            }
        }
        self.osc.cancel_learn();
        self.osc_learn = false;
        self.edit("pick OSC address", Edit::SetCue { cue })
    }

    fn save(&mut self, path: Option<String>) -> CommandResult {
        let path = path
            .map(PathBuf::from)
            .or_else(|| self.path.clone())
            .or_else(|| {
                let name = self
                    .doc
                    .project()
                    .name
                    .chars()
                    .map(|c| if c.is_alphanumeric() { c } else { '-' })
                    .collect::<String>();
                Some(std::env::temp_dir().join(format!("{name}.hsshow")))
            });
        let Some(path) = path else {
            return CommandResult::failed("no file name");
        };
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                if let Err(e) = std::fs::create_dir_all(parent) {
                    return CommandResult::failed(format!(
                        "cannot create {}: {e}",
                        parent.display()
                    ));
                }
            }
        }
        let assets = self.media.bytes().clone();
        match bundle::save(&path, self.doc.project(), &assets) {
            Ok(()) => {
                self.path = Some(path.clone());
                self.doc.mark_saved();
                self.demo = false;
                CommandResult::with_path(path.display().to_string())
            }
            Err(e) => CommandResult::failed(e.to_string()),
        }
    }

    fn open(&mut self, path: &Path) -> CommandResult {
        match read_show(path) {
            Ok(opened) => self.install_show(opened),
            Err(e) => CommandResult::failed(e),
        }
    }

    /// Install a show that was read and decoded off the UI thread.
    ///
    /// Everything expensive — unzipping, hashing, decoding every song, computing peaks —
    /// already happened in [`read_show`]. This only swaps the document and rebuilds the
    /// views, so the window keeps painting while a big show loads.
    pub fn install_show(&mut self, opened: Opened) -> CommandResult {
        let Opened {
            project,
            media,
            path,
        } = opened;
        let folder = project.folders.first().map(|f| f.uid);
        let fps = project.fps;
        let ltc = project.ltc.clone();
        self.doc = Document::new(project);
        self.doc.mark_saved();
        self.media = media;
        self.folder = folder;
        self.path = Some(path.clone());
        self.demo = false;
        self.transport = Transport::new();
        if let Some(folder) = folder {
            if let Some(meta) = self.doc.project().folder(folder) {
                self.transport.apply(
                    self.now(),
                    TransportCommand::Jump {
                        folder: FolderId::new(meta.id.clone()),
                        position: ShowTime::ZERO,
                    },
                );
            }
        }
        self.project_changed();
        self.ltc.start(ltc, fps);
        CommandResult::with_path(path.display().to_string())
    }

    fn recover(&mut self) -> CommandResult {
        let Some(dir) = hs_project::autosave::default_dir() else {
            return CommandResult::failed("there is no autosave directory on this system");
        };
        let snaps = hs_project::autosave::list_snapshots(&dir);
        let Some(newest) = snaps.first() else {
            return CommandResult::failed("there is no autosave to recover");
        };
        let path = newest.path.clone();
        self.open(&path)
    }

    /// Register an already-decoded file and put it in the project.
    ///
    /// The decode happened off the UI thread; this only takes the lock long enough to record
    /// the asset. An asset the project already has is a no-op, so importing the same song
    /// twice does not create a second entry.
    pub fn import_prepared(&mut self, prepared: crate::media::Prepared) -> CommandResult {
        let name = prepared.asset.name.clone();
        let asset = self.media.insert_prepared(prepared);
        let already = self.doc.project().assets.iter().any(|a| a.id == asset.id);
        if already {
            return CommandResult::with_path(name);
        }
        let result = self.edit("import audio", Edit::AddAsset { asset });
        if result.ok {
            CommandResult::with_path(name)
        } else {
            result
        }
    }

    /// The synchronous import, for callers that already have the state locked (tests, and any
    /// path that is not the window's `command`). The window goes through `prepare` off-thread
    /// and then [`AppState::import_prepared`], so a song never blocks the UI.
    fn import_audio(&mut self, path: &Path) -> CommandResult {
        match crate::media::prepare_file(path) {
            Ok(prepared) => self.import_prepared(prepared),
            Err(e) => CommandResult::failed(e),
        }
    }

    fn add_clip(&mut self, asset: &str, lane: u64, start: &str) -> CommandResult {
        let Some(uid) = self.folder else {
            return CommandResult::failed("select a folder first");
        };
        let asset = AssetId(asset.to_owned());
        if !self.doc.project().assets.iter().any(|a| a.id == asset) {
            return CommandResult::failed("no such audio file");
        }
        let Some(folder) = self.doc.project().folder(uid) else {
            return CommandResult::failed("the folder is gone");
        };
        if !folder
            .lanes
            .iter()
            .any(|l| l.id.0 == lane && l.kind == LaneKind::Audio)
        {
            return CommandResult::failed("clips go on an audio lane");
        }
        let duration = self
            .media
            .duration(&asset)
            .map_or(ShowTime::from_secs(1), ShowTime::from_nanos);
        let clip = AudioClip {
            id: ClipId(self.doc.project().next_id),
            lane: LaneId(lane),
            asset,
            start: ShowTime::from_nanos(start.parse::<i64>().unwrap_or(0).max(0)),
            trim_in: ShowTime::ZERO,
            trim_out: Some(duration),
            gain_db: 0.0,
            fade_in: ShowTime::ZERO,
            fade_out: ShowTime::ZERO,
        };
        let at = folder.audio_clips.len();
        self.edit(
            "add clip",
            Edit::InsertClip {
                folder: uid,
                at,
                clip,
            },
        )
    }

    fn set_output(
        &mut self,
        id: &str,
        host: Option<String>,
        port: Option<u16>,
        enabled: Option<bool>,
    ) -> CommandResult {
        let mut settings = self.doc.project().settings();
        let Some(output) = settings.outputs.iter_mut().find(|o| o.id == id) else {
            return CommandResult::failed("no such output");
        };
        if let Some(host) = host {
            output.host = host;
        }
        if let Some(port) = port {
            if port == 0 {
                return CommandResult::failed("port 0 is not a destination");
            }
            output.port = port;
        }
        if let Some(enabled) = enabled {
            output.enabled = enabled;
        }
        self.edit("set output", Edit::SetSettings { settings })
    }

    /// Called by the snapshot thread: take the live inputs and keep the transport honest.
    pub fn tick(&mut self) {
        let now = self.now();
        // Enumerating audio devices is a syscall storm; a device changing mid-show is rare
        // and the badge is not worth 30 enumerations a second.
        if now.elapsed_since(self.last_audio) > ShowTime::from_secs(3) {
            self.last_audio = now;
            self.audio.refresh();
        }
        // Ports come and go while the app runs; re-reading them is cheap and makes the
        // picker correct without a restart.
        if now.elapsed_since(self.last_ports) > ShowTime::from_secs(2) {
            self.last_ports = now;
            self.midi.refresh_ports();
        }
        self.osc.retry_if_idle();
        self.ltc.poll(self.doc.project().fps);
        self.follow_ltc(now);
        self.drain_midi(now);
        self.configure_midi();
        if self.recording {
            let here = self.transport.position(now);
            let cues = self.recorder.tick(here);
            self.record_cues(cues, here);
        }
        self.maybe_autosave(now);
    }

    fn follow_ltc(&mut self, now: MonoTime) {
        let Some(ltc) = self.ltc.position() else {
            return;
        };
        let here = self.transport.position(now);
        let drift = if ltc > here { ltc - here } else { here - ltc };
        if drift < LTC_TAKEOVER {
            return;
        }
        self.transport.apply(now, TransportCommand::Seek(ltc));
        if self.transport.state() != PlayState::Playing {
            self.transport.apply(now, TransportCommand::Play);
        }
    }

    fn configure_midi(&mut self) {
        let wanted = self.doc.project().midi.input.clone();
        self.midi.ensure_open(wanted.as_deref());
    }

    fn drain_midi(&mut self, now: MonoTime) {
        let (messages, _lost) = self.midi.drain();
        if messages.is_empty() {
            return;
        }
        let bindings = self.all_bindings();
        for message in messages {
            if let Some(outcome) = self.handle_midi(message, &bindings, now) {
                tracing::info!(?outcome, "learned a MIDI key");
            }
        }
    }

    /// Every binding in the project, so a key cannot silently take over another cue's.
    fn all_bindings(&self) -> Vec<(MidiBinding, LearnTarget)> {
        let mut out = Vec::new();
        for folder in &self.doc.project().folders {
            for cue in &folder.cues {
                if let Some(binding) = cue.midi {
                    out.push((binding, LearnTarget::Cue(cue.id.0)));
                }
            }
        }
        out
    }

    fn handle_midi(
        &mut self,
        message: hs_midi::Message,
        bindings: &[(MidiBinding, LearnTarget)],
        now: MonoTime,
    ) -> Option<LearnOutcome> {
        if self.midi.learn_target().is_some() {
            let outcome = self.midi.offer_to_learner(message, bindings);
            if let LearnOutcome::Learned { target, binding } = &outcome {
                match target.clone() {
                    LearnTarget::Cue(id) => self.bind_cue(id, *binding),
                    LearnTarget::Transport(name) => {
                        tracing::info!(%name, "transport is bound; the engine applies it");
                    }
                }
                self.midi.disarm_learn();
                self.osc.cancel_learn();
                self.osc_learn = false;
            }
            return Some(outcome);
        }
        if self.recording {
            let here = self.transport.position(now);
            let finished = self.recorder.on_midi(message, here);
            self.record_cues(finished, here);
            return None;
        }
        // A bound key triggers its cue, whatever the transport is doing.
        let (binding, target) = bindings
            .iter()
            .find(|(binding, _)| hs_midi::matches(*binding, message))?;
        match target {
            LearnTarget::Cue(id) => {
                if let Some(cue) = self.doc.project().cue(CueId(*id)).cloned() {
                    self.fire(&cue);
                }
            }
            LearnTarget::Transport(name) => {
                let command = match name.as_str() {
                    "play" => TransportCommand::Play,
                    "pause" => TransportCommand::Pause,
                    "stop" => TransportCommand::Stop,
                    _ => return None,
                };
                self.transport.apply(now, command);
            }
        }
        let _ = binding;
        None
    }

    fn bind_cue(&mut self, cue_id: u64, binding: MidiBinding) {
        let Some(mut cue) = self.doc.project().cue(CueId(cue_id)).cloned() else {
            return;
        };
        cue.midi = Some(binding);
        let _ = self.edit("bind MIDI", Edit::SetCue { cue });
    }

    /// Send a cue now, and move the transport to it when auto trigger is on.
    fn fire(&mut self, cue: &Cue) {
        let values = match &cue.mode {
            CueMode::Trigger { args, .. } => args.clone(),
            CueMode::Piano { on, .. } => on.clone(),
            CueMode::Float { keys, .. } => vec![Arg::Float(keys.first().map_or(0.0, |k| k.value))],
        };
        let target = match &cue.target {
            CueTarget::All => Target::All,
            CueTarget::Only(ids) => Target::Only(
                ids.iter()
                    .map(|id| hs_osc::OutputId::new(id.clone()))
                    .collect(),
            ),
        };
        match self
            .outputs
            .send_message(&target, &OscMessage::new(cue.address.clone(), values))
        {
            Ok(report) if report.failed > 0 => {
                self.last_error = Some(format!("{} output(s) refused the message", report.failed));
            }
            Err(e) => self.last_error = Some(e.to_string()),
            Ok(_) => {}
        }
        if self.auto_trigger {
            let now = self.now();
            self.transport.apply(now, TransportCommand::Seek(cue.start));
            if self.transport.state() != PlayState::Playing {
                self.transport.apply(now, TransportCommand::Play);
            }
        }
    }

    fn record_cues(&mut self, cues: Vec<hs_midi::RecordedCue>, now: ShowTime) {
        if cues.is_empty() {
            return;
        }
        let Some(uid) = self.folder else { return };
        let Some(folder) = self.doc.project().folder(uid) else {
            return;
        };
        // A take belongs on the REC lane; without one, any lane beats losing the take.
        let lane = folder
            .lanes
            .iter()
            .find(|l| l.kind == LaneKind::Rec)
            .map(|l| l.id)
            .or_else(|| {
                folder
                    .lanes
                    .iter()
                    .find(|l| l.kind == LaneKind::Video)
                    .map(|l| l.id)
            })
            .or_else(|| folder.lanes.first().map(|l| l.id));
        let Some(lane) = lane else { return };
        let mut list = Vec::new();
        let next = self.doc.project().next_id;
        let count = folder.cues.len();
        for (offset, recorded) in cues.into_iter().enumerate() {
            let id = CueId(next + u64::try_from(offset).unwrap_or(0));
            let address = recorded.address.clone().unwrap_or_default();
            let (mode, dur) = match recorded.mode {
                hs_midi::RecordedMode::Trigger => (
                    CueMode::Trigger {
                        args: vec![Arg::Int(1)],
                        chase: None,
                    },
                    ShowTime::from_millis(200),
                ),
                hs_midi::RecordedMode::Piano => (
                    CueMode::Piano {
                        on: vec![Arg::Int(1)],
                        off: vec![Arg::Int(0)],
                    },
                    recorded
                        .release
                        .map_or(ShowTime::from_millis(200), |r| r - recorded.start),
                ),
                hs_midi::RecordedMode::Float => (
                    CueMode::Float {
                        keys: vec![
                            Keyframe {
                                at: ShowTime::ZERO,
                                value: recorded.value,
                            },
                            Keyframe {
                                at: ShowTime::from_millis(500),
                                value: recorded.value,
                            },
                        ],
                        interp: Interp::Linear,
                    },
                    ShowTime::from_millis(500),
                ),
            };
            list.push(Edit::InsertCue {
                folder: uid,
                at: count + offset,
                cue: Cue {
                    id,
                    lane,
                    name: format!("REC {}", if address.is_empty() { "?" } else { &address }),
                    start: recorded.start.max(ShowTime::ZERO),
                    dur,
                    muted: false,
                    address,
                    target: CueTarget::All,
                    mode,
                    color: "#facc15".into(),
                    note: recorded
                        .missing
                        .map(|m| m.advice().to_owned())
                        .unwrap_or_default(),
                    midi: Some(MidiBinding {
                        channel: recorded.key.channel,
                        kind: if recorded.key.note {
                            MidiKind::Note
                        } else {
                            MidiKind::Cc
                        },
                        number: recorded.key.number,
                    }),
                },
            });
        }
        let result = self.edit("record cues", Edit::batch(list));
        if !result.ok {
            tracing::warn!(error = ?result.error, "a recording could not be added");
        }
        let _ = now;
    }

    fn finish_recording(&mut self, now: ShowTime) {
        let cues = self.recorder.finish(now);
        self.record_cues(cues, now);
    }

    fn maybe_autosave(&mut self, now: MonoTime) {
        let Some(saver) = &mut self.autosaver else {
            return;
        };
        if !self.doc.is_dirty() {
            return;
        }
        let last = MonoTime::from_nanos(
            u64::try_from(self.last_autosave.elapsed().as_nanos()).unwrap_or(u64::MAX),
        );
        let _ = now;
        if last.elapsed_since(MonoTime::ZERO)
            < ShowTime::from_nanos(i64::try_from(AUTOSAVE.as_nanos()).unwrap_or(i64::MAX))
        {
            return;
        }
        self.last_autosave = Instant::now();
        let assets = self.media.bytes().clone();
        if let Err(e) = saver.save(self.doc.project(), &assets) {
            tracing::warn!(%e, "autosave failed");
        }
    }

    /// The transport state as the views spell it.
    pub fn transport_state(&self) -> &'static str {
        match self.transport.state() {
            PlayState::Stopped => "stopped",
            PlayState::Playing => "playing",
            PlayState::Paused => "paused",
        }
    }

    /// The monotonic reading the page's clock is anchored to, in nanoseconds since the app
    /// started. The remote uses it to convert its own clock into ours.
    pub fn server_time(&self) -> String {
        self.now().as_nanos().to_string()
    }

    /// A counter that moves whenever anything a remote renders moves.
    ///
    /// The document revision alone is not enough: the remote also shows the transport, the
    /// next cue and the panel, and the playhead crossing a cue changes what it shows without
    /// editing the document.
    pub fn snapshot_revision(&self) -> u64 {
        self.remote_revision
    }

    /// A fingerprint of the project, for the LAN sync to compare. Cheap enough to compute at
    /// the LAN beacon rate because it is cached by revision.
    pub fn project_hash(&mut self) -> String {
        // Only the show LAN needs a fingerprint, and it is a hash over the whole project: on a
        // 5 000 cue show that is milliseconds per edit. A machine running alone should not pay
        // for a feature it has switched off.
        if !self.doc.project().lan.enabled {
            return String::new();
        }
        if self.project_hash_revision != self.doc.revision() {
            self.project_hash_revision = self.doc.revision();
            self.project_hash = hs_project::bundle::project_hash(self.doc.project());
        }
        self.project_hash.clone()
    }

    /// The transport as the LAN beacon announces it.
    pub fn lan_transport(&self) -> hs_lan::TransportState {
        let position = self.transport.position(self.now());
        let folder = self
            .folder
            .and_then(|uid| self.doc.project().folder(uid))
            .map_or(0, |f| f.uid.0);
        hs_lan::TransportState {
            folder,
            position,
            playing: self.transport.state() == PlayState::Playing,
        }
    }

    /// Where this node's playhead is now.
    pub fn lan_position(&self) -> ShowTime {
        self.transport.position(self.now())
    }

    /// Whether this node was sending OSC on the previous tick.
    pub fn lan_was_sending(&self) -> bool {
        self.was_sending
    }

    /// Follow the main: put the playhead where it says the show is.
    pub fn lan_follow(&mut self, at: ShowTime) {
        self.transport.apply(self.now(), TransportCommand::Seek(at));
    }

    /// Take the show over: continue from the predicted position, and start playing so the
    /// picture does not freeze while the operator reads the warning.
    pub fn lan_take_over(&mut self, at: ShowTime) {
        let now = self.now();
        self.transport.apply(now, TransportCommand::Seek(at));
        if self.transport.state() != PlayState::Playing {
            self.transport.apply(now, TransportCommand::Play);
        }
    }

    /// Load a bundle downloaded from the main. The caller has already checked that the
    /// transport is stopped.
    pub fn adopt_bundle(&mut self, bytes: &[u8]) -> Result<(), String> {
        let loaded = hs_project::bundle::from_bytes(bytes).map_err(|e| e.to_string())?;
        let Some(project) = loaded.project else {
            return Err("the bundle has no project".into());
        };
        let folder = project.folders.first().map(|f| f.uid);
        let fps = project.fps;
        let mut media = Media::new();
        for asset in &project.assets {
            let Some(bytes) = loaded.assets.get(&asset.id) else {
                continue;
            };
            if media.import(&asset.name, bytes.clone()).is_err() {
                media.insert_bytes(asset.id.clone(), bytes.clone());
            }
        }
        self.doc = Document::new(project);
        self.doc.mark_saved();
        self.media = media;
        self.folder = folder;
        self.project_changed();
        if let Some(folder) = folder {
            if let Some(meta) = self.doc.project().folder(folder) {
                self.transport.apply(
                    self.now(),
                    TransportCommand::Jump {
                        folder: FolderId::new(meta.id.clone()),
                        position: ShowTime::ZERO,
                    },
                );
            }
        }
        let _ = fps;
        Ok(())
    }

    /// Take the show back from the other machine.
    pub fn lan_claim(&mut self) {
        self.lan.claim();
    }

    /// Drive the LAN node: start it if the settings changed, feed it the transport, act on its
    /// decision, and pull the project when it differs.
    pub fn sync_lan(&mut self, shared: Arc<Shared>) {
        let config = self.doc.project().lan.clone();
        let project = self.project_hash();
        let port = self
            .remote
            .status()
            .port
            .max(self.doc.project().remote.port);
        let _ = shared;
        let transport = self.lan_transport();
        let stopped = self.transport_state() != "playing";
        let sending = self.was_sending;
        let position = self.lan_position();
        let target = self.lan.sync(
            &config,
            crate::lan::LanFeed {
                project,
                transport,
                stopped,
                sending,
                position,
                http_port: port,
            },
        );
        if let Some(at) = target {
            if self.lan.may_send() {
                self.lan_take_over(at);
            } else {
                self.lan_follow(at);
            }
        }
        let playing = self.transport_state() == "playing";
        if let Some(download) = self.lan.project_to_sync(&config, playing) {
            let outcome = download.and_then(|bytes| self.adopt_bundle(&bytes));
            self.lan.note_sync(&outcome);
        }
        self.was_sending = self.lan.may_send();
    }

    /// Match the server to the project's settings, and refresh what the panel shows.
    ///
    /// Called from the tick and after every command, so it must be free when nothing changed:
    /// `Remote::sync` compares the settings and returns immediately on a match.
    pub fn sync_remote(&mut self, shared: Arc<Shared>) {
        let config = self.doc.project().remote.clone();
        let name = self.doc.project().name.clone();
        self.remote.sync(&config, &name, shared);
    }

    /// The delta the window needs to reach `snapshot`, or `None` when it is already there.
    ///
    /// The first call always emits in full: a webview that just loaded has nothing.
    pub fn take_delta(&mut self, snapshot: Snapshot) -> Option<crate::view::Delta> {
        let delta = match &self.last_emitted {
            Some(previous) => crate::view::Delta::between(previous, &snapshot),
            None => Some(crate::view::Delta::full(&snapshot)),
        };
        if delta.is_some() {
            self.last_emitted = Some(snapshot);
        }
        delta
    }

    /// Forget what the window has, as a reload does.
    pub fn forget_emitted(&mut self) {
        self.last_emitted = None;
    }

    /// Peaks for one asset, computing them if needed. Called from the `asset_peaks` command.
    pub fn peaks(&mut self, asset: &str) -> Option<PeaksPayload> {
        let id = AssetId(asset.to_owned());
        let ext = self
            .doc
            .project()
            .assets
            .iter()
            .find(|a| a.id == id)
            .map_or_else(|| "wav".to_owned(), |a| a.ext.clone());
        let view = self.media.ensure_peaks(&id, &ext)?;
        Some(PeaksPayload::from(&view, asset))
    }

    /// Build the snapshot the UI renders.
    pub fn snapshot(&mut self, now: MonoTime) -> Snapshot {
        let project = self.doc.project();
        let uid = self.folder;
        let folder = uid.and_then(|uid| project.folder(uid));
        let position = self.transport.position(now);
        let folder_end = folder.map_or(ShowTime::ZERO, |f| {
            f.cues
                .iter()
                .map(Cue::end)
                .chain(
                    f.audio_clips
                        .iter()
                        .map(|c| c.start + c.trim_out.unwrap_or_default() - c.trim_in),
                )
                .max()
                .unwrap_or(ShowTime::ZERO)
        });
        let next_cue = folder.and_then(|f| {
            f.cues
                .iter()
                .filter(|c| c.start > position && !c.muted)
                .min_by_key(|c| c.start)
                .map(|c| NextCue {
                    id: c.id.0,
                    name: c.name.clone(),
                    start: ns(c.start),
                })
        });
        let (alive, known) = self.osc.liveness();
        let ltc = self.ltc.state();
        let outputs = self.outputs.status();
        let output_views: Vec<OutputView> = project
            .outputs
            .iter()
            .map(|o| output_view(o, outputs.iter().find(|s| s.id.as_str() == o.id)))
            .collect();
        // The MIDI port list is refreshed every couple of seconds by `tick`; the strings are
        // cloned here, so it is copied once rather than per field.
        let midi_inputs = self.midi.inputs();
        let midi_outputs = self.midi.outputs();
        let revision = self.doc.revision();
        if self.problems_revision != revision {
            self.problems = hs_model::validate(project)
                .0
                .iter()
                .map(ToString::to_string)
                .collect();
            self.problems_revision = revision;
        }
        let learned: Vec<LearnedView> = self
            .osc
            .learn_snapshot()
            .into_iter()
            .map(|l| LearnedView {
                address: l.address,
                hits: u32::try_from(l.count).unwrap_or(u32::MAX),
                args: describe_args(&l.last_args),
                values: l.last_args.clone(),
            })
            .collect();
        let autosaves = self
            .autosaver
            .as_ref()
            .and_then(|s| {
                hs_project::autosave::list_snapshots(s.dir())
                    .first()
                    .cloned()
            })
            .map(|s| vec![s.path.display().to_string()])
            .unwrap_or_default();
        // The remote polls this to decide whether to push; bumping on every snapshot would
        // push thirty times a second, so it is derived from the parts that actually change.
        self.remote_revision = revision
            .wrapping_mul(1_000_003)
            .wrapping_add(self.transport.seq())
            .wrapping_add(u64::from(
                folder.map_or(0, |f| u32::try_from(f.cues.len()).unwrap_or(0)),
            ))
            .wrapping_add(position.as_nanos().unsigned_abs() / 40_000_000);
        let cache_stale = self
            .view_cache
            .as_ref()
            .is_none_or(|c| c.revision != revision || c.uid != uid);
        if cache_stale {
            self.view_cache = Some(FolderCache {
                revision,
                uid,
                folder: folder.map(|f| Arc::new(folder_view(f, project))),
                folders: Arc::new(
                    project
                        .folders
                        .iter()
                        .map(|f| FolderSummary {
                            uid: f.uid.0,
                            id: f.id.clone(),
                            name: f.name.clone(),
                            color: f.color.clone(),
                        })
                        .collect(),
                ),
            });
        }
        let cache = self.view_cache.as_ref();
        Snapshot {
            revision,
            project_name: project.name.clone(),
            fps: project.fps.to_string(),
            folder: cache.and_then(|c| c.folder.clone()),
            folders: cache.map(|c| Arc::clone(&c.folders)).unwrap_or_default(),
            transport: TransportView {
                state: match self.transport.state() {
                    PlayState::Stopped => "stopped",
                    PlayState::Playing => "playing",
                    PlayState::Paused => "paused",
                },
                seq: self.transport.seq(),
                anchor: {
                    let anchor = self.transport.anchor();
                    Anchor {
                        mono: anchor.mono.as_nanos().to_string(),
                        show: ns(anchor.show),
                    }
                },
                folder_uid: uid.map(|u| u.0),
            },
            status: StatusView {
                resolume: ResolumeStatus { alive, known },
                ltc: if project.ltc.enabled {
                    ltc_state_name(ltc)
                } else {
                    "none"
                },
                audio: AudioStatus {
                    device: self.audio.device.clone(),
                    ok: self.audio.ok,
                    error: self.audio.error.clone(),
                },
                backup: if self.autosaver.is_some() {
                    "active"
                } else {
                    "off"
                },
                dirty: self.doc.is_dirty(),
            },
            folder_end: ns(folder_end),
            next_cue,
            panel: Panel {
                outputs: output_views,
                midi: MidiPanel {
                    inputs: midi_inputs,
                    outputs: midi_outputs,
                    input: project.midi.input.clone(),
                    open: self.midi.is_open(),
                    error: self
                        .midi
                        .open_error
                        .clone()
                        .or_else(|| self.midi.port_error().map(str::to_owned)),
                    learning: self.midi.learn_target().map(|t| match t {
                        LearnTarget::Cue(id) => LearnTargetView {
                            cue_id: Some(*id),
                            transport: None,
                        },
                        LearnTarget::Transport(name) => LearnTargetView {
                            cue_id: None,
                            transport: Some(name.clone()),
                        },
                    }),
                },
                osc: OscPanel {
                    bind: self.osc.bind.to_string(),
                    running: self.osc.running(),
                    learning: self.osc_learn,
                    error: self.osc.error.clone().or_else(|| self.last_error.clone()),
                    received: self.osc.received(),
                    learned,
                },
                automation: AutomationView {
                    auto_trigger: self.auto_trigger,
                    ltc_enabled: project.ltc.enabled,
                    ltc_offset: ns(project.ltc.offset),
                    ltc_device: project.ltc.device.clone(),
                    ltc_channel: project.ltc.channel,
                    ltc_open: self.ltc.running(),
                    ltc_frames: self.ltc.frames(),
                    recording: self.recording,
                },
                lan: self.lan.view(&project.lan),
                remote: {
                    let status = self.remote.status();
                    RemoteView {
                        enabled: project.remote.enabled,
                        port: if status.running {
                            status.port
                        } else {
                            project.remote.port
                        },
                        url: status.url,
                        running: status.running,
                        clients: status.clients,
                        mdns: status.mdns,
                        error: status.error,
                        warning: status.warning,
                        pin_required: project.remote.pin.is_some(),
                    }
                },
                assets: project
                    .assets
                    .iter()
                    .map(|a| AssetView {
                        id: a.id.0.clone(),
                        name: a.name.clone(),
                        ext: a.ext.clone(),
                        duration: self
                            .media
                            .duration(&a.id)
                            .map_or_else(|| "0".to_owned(), |d| ns(ShowTime::from_nanos(d))),
                    })
                    .collect(),
                problems: self.problems.clone(),
                backup: if self.autosaver.is_some() {
                    "active"
                } else {
                    "off"
                },
                autosaves,
            },
        }
    }
}

/// A show read and decoded from disk, ready to be installed.
///
/// The expensive half of opening a project: the archive is unzipped, every audio file is
/// hashed and decoded, and each waveform is computed. None of that borrows the application
/// state, so it happens on a worker thread and the operator can keep working (or at least
/// watch the window paint) while a big show loads.
#[derive(Debug)]
pub struct Opened {
    pub project: Project,
    pub media: Media,
    pub path: PathBuf,
}

/// Read a `.hsshow` and decode every asset, without touching the application state.
pub fn read_show(path: &Path) -> Result<Opened, String> {
    let loaded = bundle::open(path).map_err(|e| e.to_string())?;
    let Some(project) = loaded.project else {
        return Err("the file has no project".into());
    };
    let mut media = Media::new();
    for asset in &project.assets {
        let Some(bytes) = loaded.assets.get(&asset.id) else {
            continue;
        };
        if media.import(&asset.name, bytes.clone()).is_ok() {
            continue;
        }
        // A file we cannot decode is still stored: the project keeps its audio and the
        // operator can fix the codec elsewhere.
        media.insert_bytes(asset.id.clone(), bytes.clone());
    }
    Ok(Opened {
        project,
        media,
        path: path.to_path_buf(),
    })
}

/// A short human label for the arguments of a learned message: "1", "0.75", "text".
fn describe_args(args: &[Arg]) -> String {
    args.iter()
        .map(|a| match a {
            Arg::Int(v) => v.to_string(),
            Arg::Long(v) => v.to_string(),
            Arg::Float(v) => format!("{v:.3}"),
            Arg::Double(v) => format!("{v:.3}"),
            Arg::Str(s) => format!("{s:?}"),
            Arg::Bool(b) => b.to_string(),
            Arg::Blob(b) => format!("<{} bytes>", b.len()),
            Arg::Nil => "nil".to_owned(),
            Arg::Unsupported => "?".to_owned(),
        })
        .collect::<Vec<_>>()
        .join(" ")
}

#[derive(Debug, Clone, Deserialize)]
struct OnlyTarget {
    only: Vec<String>,
}

/// A JSON value from the test-send field, as an OSC argument.
///
/// The field is a text box, so a value arrives as a string when it does not look like a
/// number. Turning "1" into an Int and "1.5" into a Float is what makes the button useful:
/// Resolume's clip connect wants an int and its opacity wants a float.
fn json_arg(value: serde_json::Value) -> Arg {
    match value {
        serde_json::Value::Bool(v) => Arg::Bool(v),
        serde_json::Value::Number(v) => {
            if let Some(i) = v.as_i64() {
                i32::try_from(i).map_or(Arg::Long(i), Arg::Int)
            } else {
                #[allow(clippy::cast_possible_truncation)]
                Arg::Float(v.as_f64().unwrap_or(0.0) as f32)
            }
        }
        serde_json::Value::String(s) => match s.trim().parse::<f64>() {
            Ok(n) if s.contains('.') =>
            {
                #[allow(clippy::cast_possible_truncation)]
                Arg::Float(n as f32)
            }
            Ok(n) if n.fract() == 0.0 && n.abs() < f64::from(i32::MAX) =>
            {
                #[allow(clippy::cast_possible_truncation)]
                Arg::Int(n as i32)
            }
            _ => Arg::Str(s),
        },
        serde_json::Value::Null => Arg::Nil,
        other => Arg::Str(other.to_string()),
    }
}

/// A folder id that is not already taken. `SONG_1` twice would break `/hs/jump`, so a
/// collision gets a suffix rather than an error.
fn unique_folder_id(project: &Project, wanted: &str) -> String {
    if !project.folders.iter().any(|f| f.id == wanted) {
        return wanted.to_owned();
    }
    for n in 2..1000 {
        let candidate = format!("{wanted}_{n}");
        if !project.folders.iter().any(|f| f.id == candidate) {
            return candidate;
        }
    }
    format!("{wanted}_{}", project.folders.len() + 1)
}

/// A serialised folder, and what it was built from.
#[derive(Debug)]
struct FolderCache {
    revision: u64,
    uid: Option<FolderUid>,
    folder: Option<Arc<crate::view::FolderView>>,
    folders: Arc<Vec<FolderSummary>>,
}

/// A chord with a fade, so the demo waveform has a visible shape.
fn demo_tone(seconds: f32) -> Vec<f32> {
    let rate = media::RATE as f32;
    let frames = (rate * seconds) as usize;
    let mut out = Vec::with_capacity(frames);
    for i in 0..frames {
        let t = i as f32 / rate;
        let sample = (t * 220.0 * std::f32::consts::TAU).sin() * 0.30
            + (t * 277.18 * std::f32::consts::TAU).sin() * 0.22
            + (t * 329.63 * std::f32::consts::TAU).sin() * 0.18;
        // A slow amplitude envelope makes the peaks legible at any zoom.
        let envelope = (1.0 - (t / seconds)).clamp(0.05, 1.0);
        out.push(sample * envelope);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state() -> AppState {
        AppState::demo()
    }

    /// A short WAV, for the tests that need a real file to import.
    fn tone_wav(seconds: f32) -> Vec<u8> {
        let frames = (crate::media::RATE as f32 * seconds) as usize;
        let samples: Vec<f32> = (0..frames)
            .map(|i| {
                (i as f32 / crate::media::RATE as f32 * 440.0 * std::f32::consts::TAU).sin() * 0.5
            })
            .collect();
        crate::media::wav_from_f32(&samples, 1, crate::media::RATE)
    }

    /// Importing goes through `prepare` off the thread and `insert_prepared` on it, so both
    /// halves are exercised: the asset must arrive in the project *and* in the media cache,
    /// because the timeline asks for its waveform straight afterwards.
    #[test]
    fn a_prepared_file_is_registered_by_the_second_half_of_the_import() {
        // `blank` rather than `demo`: these tests decode audio of their own, and building the
        // demo show decodes a tone as well. The snapshot timing test runs in parallel and is
        // measured on the wall clock, so the cheaper the neighbours the more honest it is.
        let mut s = AppState::blank();
        let before = s.snapshot(at(&s, 0)).panel.assets.len();
        let prepared =
            crate::media::Media::prepare("prepared.wav", tone_wav(0.02)).expect("prepare");
        let result = s.import_prepared(prepared);
        assert!(result.ok, "{:?}", result.error);
        let snap = s.snapshot(at(&s, 0));
        assert_eq!(snap.panel.assets.len(), before + 1);
        let asset = &snap.panel.assets[snap.panel.assets.len() - 1];
        assert_eq!(asset.name, "prepared.wav");
        assert_ne!(asset.duration, "0", "the duration came from the decode");
        assert!(s.peaks(&asset.id).is_some(), "peaks were registered too");
    }

    /// The same content imported twice is one asset: an operator dragging a song in again
    /// should not get a duplicate row.
    #[test]
    fn preparing_the_same_content_twice_yields_one_asset() {
        let mut s = AppState::blank();
        let wav = tone_wav(0.02);
        let first = crate::media::Media::prepare("one.wav", wav.clone()).expect("prepare");
        let second = crate::media::Media::prepare("two.wav", wav).expect("prepare");
        assert!(s.import_prepared(first).ok);
        let count = s.snapshot(at(&s, 0)).panel.assets.len();
        assert!(s.import_prepared(second).ok);
        assert_eq!(s.snapshot(at(&s, 0)).panel.assets.len(), count);
    }

    /// A file that cannot be decoded is refused before the state is touched.
    #[test]
    fn a_bad_file_is_refused_by_prepare() {
        assert!(crate::media::Media::prepare("notes.txt", b"hello".to_vec()).is_err());
        assert!(crate::media::Media::prepare("noext", b"hello".to_vec()).is_err());
        assert!(crate::media::Media::prepare("broken.wav", b"not a wav".to_vec()).is_err());
    }

    fn folder_view_of(snapshot: &Snapshot) -> crate::view::FolderView {
        (*snapshot.folder.clone().expect("a folder")).clone()
    }

    /// Every command the frontend can send, in the exact JSON shape `types.ts` produces.
    /// A field renamed on one side and not the other is otherwise a silent no-op.
    #[test]
    fn every_frontend_command_deserialises() {
        let cases = [
            r#"{"kind":"play"}"#,
            r#"{"kind":"pause"}"#,
            r#"{"kind":"stop"}"#,
            r#"{"kind":"seek","position":"0"}"#,
            r#"{"kind":"nudge","frames":-1}"#,
            r#"{"kind":"select_folder","uid":1}"#,
            r#"{"kind":"delete_cues","ids":[1,2]}"#,
            r#"{"kind":"duplicate_cues","ids":[1]}"#,
            r#"{"kind":"add_cue","lane":2,"start":"0","dur":"1000000000"}"#,
            r#"{"kind":"split_cues","ids":[1],"at":"500000000"}"#,
            r#"{"kind":"move_cue_in_list","id":1,"before":null}"#,
            r#"{"kind":"set_auto_trigger","on":true}"#,
            r#"{"kind":"set_ltc","on":true}"#,
            r#"{"kind":"set_ltc_device","device":null}"#,
            r#"{"kind":"set_ltc_channel","channel":1}"#,
            r#"{"kind":"set_fps","fps":"25"}"#,
            r#"{"kind":"set_folder_offset","uid":1,"offset":"0"}"#,
            r#"{"kind":"learn_start","cueId":1,"transport":null}"#,
            r#"{"kind":"learn_start","cueId":null,"transport":"play"}"#,
            r#"{"kind":"learn_cancel"}"#,
            r#"{"kind":"pick_learned","cueId":1,"address":"/a","args":[]}"#,
            r#"{"kind":"undo"}"#,
            r#"{"kind":"redo"}"#,
            r#"{"kind":"save"}"#,
            r#"{"kind":"save","path":"/tmp/x.hsshow"}"#,
            r#"{"kind":"open","path":"/tmp/x.hsshow"}"#,
            r#"{"kind":"recover"}"#,
            r#"{"kind":"new_project"}"#,
            r#"{"kind":"start_rec"}"#,
            r#"{"kind":"stop_rec"}"#,
            r#"{"kind":"import_audio","path":"/tmp/a.wav"}"#,
            r#"{"kind":"remove_asset","id":"abc"}"#,
            r#"{"kind":"add_clip","asset":"abc","lane":4,"start":"0"}"#,
            r#"{"kind":"set_output","id":"resolume","host":"10.0.0.2"}"#,
            r#"{"kind":"set_output","id":"resolume","port":7001,"enabled":false}"#,
            r#"{"kind":"add_output"}"#,
            r#"{"kind":"remove_output","id":"resolume"}"#,
            r#"{"kind":"retry_osc"}"#,
            r#"{"kind":"set_osc_port","port":7000}"#,
            r#"{"kind":"set_midi_input","name":null}"#,
            r#"{"kind":"set_remote","enabled":true,"port":4040}"#,
            r#"{"kind":"set_remote","enabled":true,"pin":"1234"}"#,
            r#"{"kind":"set_remote","enabled":true,"pin":null}"#,
            r#"{"kind":"next_cue"}"#,
            r#"{"kind":"fire_cue","cue":10}"#,
            r#"{"kind":"set_project_name","name":"Show"}"#,
            r#"{"kind":"clear_midi","cueId":1}"#,
            r#"{"kind":"set_lan","enabled":true}"#,
            r#"{"kind":"set_lan","enabled":true,"role":"backup","takeoverMs":800}"#,
            r#"{"kind":"claim_show"}"#,
            r#"{"kind":"add_lane","laneKind":"video"}"#,
            r#"{"kind":"add_lane","laneKind":"audio"}"#,
            r#"{"kind":"add_lane","laneKind":"rec"}"#,
            r#"{"kind":"remove_lane","lane":2}"#,
            r#"{"kind":"set_lane_lock","lane":2,"locked":true}"#,
            r#"{"kind":"add_folder","name":null}"#,
            r#"{"kind":"add_folder","name":"Encore"}"#,
            r#"{"kind":"remove_folder","uid":1}"#,
            r#"{"kind":"send_osc","address":"/hs/ping"}"#,
            r#"{"kind":"send_osc","address":"/hs/cue","args":[1,"a",0.5]}"#,
        ];
        for case in cases {
            let parsed: Command =
                serde_json::from_str(case).unwrap_or_else(|e| panic!("{case} did not parse: {e}"));
            // Every one of them must also survive being applied without panicking.
            let mut s = AppState::demo();
            let _ = s.apply(parsed);
        }
    }

    #[test]
    fn a_cue_from_the_inspector_deserialises_with_camel_case_fields() {
        // r## because the colour is "#fff", which would close an r#" string.
        let json = r##"{
            "kind": "set_cue",
            "cue": {
                "id": 10, "lane": 2, "name": "N", "start": "0", "dur": "1000",
                "muted": false, "address": "/a", "mode": "float", "color": "#fff",
                "note": "", "interp": "ease",
                "keys": [{ "at": "0", "value": 0.5 }],
                "midi": { "channel": 1, "kind": "cc", "number": 7 },
                "target": { "only": ["resolume"] }
            }
        }"##;
        let Command::SetCue { cue } = serde_json::from_str(json).unwrap() else {
            panic!("not a set_cue");
        };
        assert_eq!(cue.keys.as_ref().unwrap()[0].value, 0.5);
        assert_eq!(cue.midi.as_ref().unwrap().number, 7);
        assert_eq!(cue.interp.as_deref(), Some("ease"));
    }

    fn at(_s: &AppState, millis: u64) -> MonoTime {
        MonoTime::from_nanos(millis * 1_000_000)
    }

    /// The DoD asks the timeline to stay at 60 fps with 5 000 cues. The canvas work is
    /// measured in `render.test.ts`; this measures the other half of what the 30 Hz thread
    /// does on a big show: build the snapshot and work out the delta.
    #[test]
    fn a_snapshot_of_5000_cues_is_cheap_enough_for_30_hz() {
        let mut project = Project::new("Big", Fps::F25);
        let mut folder = hs_model::Folder::new(FolderUid(1), "SONG", "Big show");
        let lane = LaneId(2);
        folder.lanes = vec![
            hs_model::Lane::new(lane, "V1", LaneKind::Video),
            hs_model::Lane::new(LaneId(3), "V2", LaneKind::Video),
        ];
        for i in 0..5000u64 {
            folder.cues.push(Cue {
                id: CueId(100 + i),
                lane: if i % 2 == 0 { LaneId(2) } else { LaneId(3) },
                name: format!("Cue {i}"),
                start: ShowTime::from_millis(i64::try_from(i).unwrap() * 200),
                dur: ShowTime::from_millis(150),
                muted: false,
                address: "/composition/layers/1/clips/1/connect".into(),
                target: CueTarget::All,
                mode: if i % 7 == 0 {
                    CueMode::Float {
                        keys: vec![
                            Keyframe {
                                at: ShowTime::ZERO,
                                value: 0.0,
                            },
                            Keyframe {
                                at: ShowTime::from_millis(150),
                                value: 1.0,
                            },
                        ],
                        interp: Interp::Linear,
                    }
                } else {
                    CueMode::Trigger {
                        args: vec![Arg::Int(1)],
                        chase: None,
                    }
                },
                color: "#5ea1ff".into(),
                note: String::new(),
                midi: None,
            });
        }
        project.folders.push(folder);
        project.next_id = 10_000;
        let mut s = AppState::for_test(project);

        let now = at(&s, 0);
        // Warm the caches, as the first push after an edit would.
        let previous = s.snapshot(now);
        let full_bytes = serde_json::to_string(&crate::view::Delta::full(&previous))
            .unwrap()
            .len();
        s.last_emitted = Some(previous.clone());

        // The idle case: a playing show with nothing changing. This is what runs 30 times a
        // second for hours, and it must cost almost nothing.
        let runs = 100;
        let start = Instant::now();
        let mut bytes = 0usize;
        for _ in 0..runs {
            let next = s.snapshot(now);
            if let Some(delta) = s.take_delta(next) {
                bytes = serde_json::to_string(&delta).unwrap().len();
            }
        }
        let idle = start.elapsed() / runs;
        println!(
            "snapshot: 5000 cues, {idle:?} per idle tick, last delta {bytes} bytes \
             (full snapshot {full_bytes} bytes)"
        );
        assert_eq!(bytes, 0, "an idle show must send nothing");
        assert!(idle < Duration::from_millis(3), "{idle:?} per idle tick");

        // The worst case: an edit on every tick, which rebuilds the folder view and sends it.
        //
        // Every other test in this binary runs in parallel on the same cores, and this is
        // measured on the wall clock, so a single run can be preempted mid-measurement. The
        // best of several runs is the honest reading of how long the work takes: no scheduler
        // noise can make the work look *faster* than it is.
        let mut edited = s;
        let mut busy = Duration::MAX;
        for round in 0..3 {
            let start = Instant::now();
            for i in 0..20 {
                edited.apply(Command::SetProjectName {
                    name: format!("Big {round}-{i}"),
                });
                let after = edited.snapshot(now);
                assert!(edited.take_delta(after).is_some());
            }
            busy = busy.min(start.elapsed() / 20);
        }
        println!("snapshot: 5000 cues, {busy:?} per edited tick");
        // A 30 Hz thread has 33 ms. Even an edit every tick, which no operator does, must
        // leave most of that for the inputs and the audio.
        assert!(busy < Duration::from_millis(25), "{busy:?} per edited tick");
    }

    #[test]
    fn the_demo_project_has_cues_lanes_and_real_audio() {
        let mut s = state();
        let snap = s.snapshot(at(&s, 0));
        let folder = folder_view_of(&snap);
        assert_eq!(folder.lanes.len(), 5);
        assert_eq!(folder.cues.len(), 5);
        // Three video lanes, one audio lane and one for the recorder: the set the operator
        // asked a new song to open with, and the demo shows the same shape.
        let kinds: Vec<&str> = folder.lanes.iter().map(|l| l.kind).collect();
        assert_eq!(kinds, vec!["video", "video", "video", "audio", "rec"]);
        assert_eq!(folder.lanes.last().unwrap().name, "R");
        assert!(folder.lanes.iter().all(|l| l.name != "NOTE"));
        assert!(folder.cues.iter().any(|c| c.mode == "float"));
        assert_eq!(folder.clips.len(), 1, "the demo has an audio clip");
        assert_eq!(snap.panel.assets.len(), 1);
        let asset = snap.panel.assets[0].id.clone();
        let peaks = s.peaks(&asset).unwrap();
        assert!(peaks.frames > 0);
        assert!(peaks.levels.iter().any(|l| l.max.iter().any(|v| *v > 0.05)));
    }

    #[test]
    fn the_demo_transport_starts_stopped_at_zero() {
        let mut s = state();
        let snap = s.snapshot(at(&s, 0));
        assert_eq!(snap.transport.state, "stopped");
        assert_eq!(snap.transport.anchor.show, "0");
        assert_eq!(snap.fps, "25");
    }

    #[test]
    fn play_pause_and_stop_move_the_anchor_not_the_clock() {
        let mut s = state();
        s.apply(Command::Play);
        let playing = s.snapshot(at(&s, 2_000)).transport;
        assert_eq!(playing.state, "playing");
        s.apply(Command::Pause);
        let held = s.transport.position(at(&s, 5_000));
        assert_eq!(s.transport.position(at(&s, 9_000)), held);
        s.apply(Command::Stop);
        assert_eq!(s.transport.position(at(&s, 9_000)), ShowTime::ZERO);
    }

    #[test]
    fn seeking_and_nudging_clamp_at_zero() {
        let mut s = state();
        s.apply(Command::Seek {
            position: "1000000000".into(),
        });
        assert_eq!(s.transport.position(at(&s, 0)), ShowTime::from_secs(1));
        s.apply(Command::Nudge { frames: 25 });
        assert_eq!(s.transport.position(at(&s, 0)), ShowTime::from_secs(2));
        s.apply(Command::Nudge { frames: -1000 });
        assert_eq!(s.transport.position(at(&s, 0)), ShowTime::ZERO);
    }

    fn edit_first_cue(s: &mut AppState, f: impl FnOnce(&mut CueView)) {
        let mut cue = folder_view_of(&s.snapshot(at(s, 0))).cues[0].clone();
        f(&mut cue);
        let incoming = IncomingCue {
            id: cue.id,
            lane: cue.lane,
            name: cue.name.clone(),
            start: cue.start.clone(),
            dur: cue.dur.clone(),
            muted: cue.muted,
            address: cue.address.clone(),
            mode: cue.mode.to_string(),
            color: cue.color.clone(),
            note: cue.note.clone(),
            args: None,
            chase: cue.chase.clone(),
            keys: cue.keys.as_ref().map(|keys| {
                keys.iter()
                    .map(|k| IncomingKey {
                        at: k.at.clone(),
                        value: k.value,
                    })
                    .collect()
            }),
            interp: cue.interp.map(str::to_owned),
            midi: None,
            target: Some(cue.target.clone()),
        };
        let result = s.apply(Command::SetCue {
            cue: Box::new(incoming),
        });
        assert!(result.ok, "{:?}", result.error);
    }

    use crate::view::CueView;

    #[test]
    fn editing_a_cue_goes_through_undo() {
        let mut s = state();
        edit_first_cue(&mut s, |c| {
            c.name = "Renamed".into();
            c.muted = true;
            c.mode = "piano";
        });
        let after = folder_view_of(&s.snapshot(at(&s, 0))).cues[0].clone();
        assert_eq!(after.name, "Renamed");
        assert_eq!(after.mode, "piano");
        assert!(after.muted);
        assert!(s.doc.is_dirty());
        s.apply(Command::Undo);
        let back = folder_view_of(&s.snapshot(at(&s, 0))).cues[0].clone();
        assert_eq!(back.name, "Intro clip");
        assert!(!back.muted);
    }

    #[test]
    fn an_invalid_edit_is_rejected_with_a_reason_and_changes_nothing() {
        let mut s = state();
        let before = folder_view_of(&s.snapshot(at(&s, 0))).cues[0].clone();
        let result = s.apply(Command::SetCue {
            cue: Box::new(IncomingCue {
                id: before.id,
                lane: before.lane,
                name: before.name.clone(),
                start: before.start.clone(),
                dur: before.dur.clone(),
                muted: false,
                address: "not-an-address".into(),
                mode: "trigger".into(),
                color: before.color.clone(),
                note: String::new(),
                args: None,
                chase: None,
                keys: None,
                interp: None,
                midi: None,
                target: None,
            }),
        });
        assert!(!result.ok);
        assert!(result.error.unwrap().contains("address"));
        let after = folder_view_of(&s.snapshot(at(&s, 0))).cues[0].clone();
        assert_eq!(after.address, before.address);
    }

    #[test]
    fn deleting_and_duplicating_are_undoable() {
        let mut s = state();
        let ids: Vec<u64> = s
            .snapshot(at(&s, 0))
            .folder
            .unwrap()
            .cues
            .iter()
            .map(|c| c.id)
            .collect();
        s.apply(Command::DeleteCues { ids: vec![ids[0]] });
        assert_eq!(folder_view_of(&s.snapshot(at(&s, 0))).cues.len(), 4);
        s.apply(Command::Undo);
        assert_eq!(folder_view_of(&s.snapshot(at(&s, 0))).cues.len(), 5);
        s.apply(Command::DuplicateCues {
            ids: ids[1..3].to_vec(),
        });
        assert_eq!(folder_view_of(&s.snapshot(at(&s, 0))).cues.len(), 7);
    }

    #[test]
    fn splitting_a_cue_keeps_both_halves() {
        let mut s = state();
        let cue = folder_view_of(&s.snapshot(at(&s, 0))).cues[1].clone();
        let cut = cue.start.parse::<i128>().unwrap() + 1_000_000_000;
        s.apply(Command::SplitCues {
            ids: vec![cue.id],
            at: cut.to_string(),
        });
        let cues = folder_view_of(&s.snapshot(at(&s, 0))).cues;
        let halves: Vec<_> = cues.iter().filter(|c| c.name == cue.name).collect();
        assert_eq!(halves.len(), 2);
        let total: i128 = halves.iter().map(|c| c.dur.parse::<i128>().unwrap()).sum();
        assert_eq!(total, cue.dur.parse::<i128>().unwrap());
    }

    #[test]
    fn the_next_cue_is_the_first_after_the_playhead() {
        let mut s = state();
        let next = s.snapshot(at(&s, 0)).next_cue.unwrap();
        assert_eq!(next.start, "1000000000");
        s.apply(Command::Seek {
            position: "2000000000".into(),
        });
        let next = s.snapshot(at(&s, 0)).next_cue.unwrap();
        assert_eq!(next.start, "3000000000");
    }

    #[test]
    fn fps_changes_are_accepted_and_garbage_is_reported() {
        let mut s = state();
        assert!(
            s.apply(Command::SetFps {
                fps: "29.97df".into()
            })
            .ok
        );
        assert_eq!(s.snapshot(at(&s, 0)).fps, "29.97df");
        let bad = s.apply(Command::SetFps {
            fps: "nonsense".into(),
        });
        assert!(!bad.ok);
        assert_eq!(s.snapshot(at(&s, 0)).fps, "29.97df");
    }

    #[test]
    fn a_cue_can_move_to_another_lane_and_a_missing_lane_is_ignored() {
        let mut s = state();
        edit_first_cue(&mut s, |c| c.lane = 3);
        assert_eq!(folder_view_of(&s.snapshot(at(&s, 0))).cues[0].lane, 3);
        edit_first_cue(&mut s, |c| c.lane = 999);
        assert_eq!(folder_view_of(&s.snapshot(at(&s, 0))).cues[0].lane, 3);
    }

    #[test]
    fn a_new_song_opens_with_three_video_lanes_an_audio_lane_and_a_recorder_lane() {
        let mut s = state();
        let result = s.apply(Command::AddFolder { name: None });
        assert!(result.ok, "{:?}", result.error);
        let folder = folder_view_of(&s.snapshot(at(&s, 0)));
        assert_eq!(folder.name, "Bài 2");
        let names: Vec<&str> = folder.lanes.iter().map(|l| l.name.as_str()).collect();
        let kinds: Vec<&str> = folder.lanes.iter().map(|l| l.kind).collect();
        assert_eq!(names, vec!["V1", "V2", "V3", "A1", "R"]);
        assert_eq!(kinds, vec!["video", "video", "video", "audio", "rec"]);
        assert!(
            !folder.lanes.iter().any(|l| l.kind == "note"),
            "the NOTE lane is gone from a fresh song"
        );
        // The lanes must be usable straight away, and the ids must not collide with the
        // demo song's, or the first cue added would be rejected.
        let lane = folder.lanes[0].id;
        let added = s.apply(Command::AddCue {
            lane,
            start: "0".into(),
            dur: "500000000".into(),
        });
        assert!(added.ok, "{:?}", added.error);
    }

    #[test]
    fn a_new_lane_lands_in_its_own_kind_block() {
        // Adding +V must put the lane under the existing video lanes, not below the recorder,
        // so the operator's reading order (video, audio, recorder) survives every insert.
        let mut s = state();
        s.apply(Command::AddFolder { name: None });
        let order = |s: &mut AppState| -> Vec<String> {
            folder_view_of(&s.snapshot(at(s, 0)))
                .lanes
                .iter()
                .map(|l| l.name.clone())
                .collect()
        };
        assert_eq!(order(&mut s), vec!["V1", "V2", "V3", "A1", "R"]);

        let added = s.apply(Command::AddLane {
            lane_kind: "video".into(),
        });
        assert!(added.ok, "{:?}", added.error);
        assert_eq!(order(&mut s), vec!["V1", "V2", "V3", "V4", "A1", "R"]);

        // A second recorder lane goes after the first, still below everything else.
        let added = s.apply(Command::AddLane {
            lane_kind: "rec".into(),
        });
        assert!(added.ok, "{:?}", added.error);
        assert_eq!(order(&mut s), vec!["V1", "V2", "V3", "V4", "A1", "R", "R2"]);
    }

    #[test]
    fn adding_a_cue_lands_on_the_lane_and_can_be_undone() {
        let mut s = state();
        let result = s.apply(Command::AddCue {
            lane: 2,
            start: "12000000000".into(),
            dur: "500000000".into(),
        });
        assert!(result.ok, "{:?}", result.error);
        let cues = folder_view_of(&s.snapshot(at(&s, 0))).cues;
        assert_eq!(cues.len(), 6);
        assert_eq!(cues.last().unwrap().start, "12000000000");
        s.apply(Command::Undo);
        assert_eq!(folder_view_of(&s.snapshot(at(&s, 0))).cues.len(), 5);
    }

    #[test]
    fn pasting_an_osc_address_turns_a_trigger_into_a_float_when_the_value_is_float() {
        let mut s = state();
        let id = folder_view_of(&s.snapshot(at(&s, 0))).cues[0].id;
        let result = s.apply(Command::PickLearned {
            cue_id: id,
            address: "/composition/layers/1/video/opacity".into(),
            args: vec![serde_json::json!({ "type": "float", "value": 0.25 })],
        });
        assert!(result.ok, "{:?}", result.error);
        let cue = folder_view_of(&s.snapshot(at(&s, 0)))
            .cues
            .into_iter()
            .find(|c| c.id == id)
            .unwrap();
        assert_eq!(cue.mode, "float");
        assert_eq!(cue.keys.unwrap()[0].value, 0.25);
    }

    #[test]
    fn the_panel_lists_outputs_and_the_problems_of_the_demo() {
        let mut s = state();
        let snap = s.snapshot(at(&s, 0));
        assert_eq!(snap.panel.outputs.len(), 1);
        assert_eq!(snap.panel.outputs[0].port, 7001);
        assert!(snap.panel.problems.is_empty(), "{:?}", snap.panel.problems);
    }

    #[test]
    fn saving_and_reopening_round_trips_the_show_and_the_audio() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("show.hsshow");
        let mut s = state();
        let saved = s.apply(Command::Save {
            path: Some(path.display().to_string()),
        });
        assert!(saved.ok, "{:?}", saved.error);
        assert!(!s.doc.is_dirty());
        let asset = s.snapshot(at(&s, 0)).panel.assets[0].id.clone();

        let mut fresh = AppState::blank();
        let opened = fresh.apply(Command::Open {
            path: path.display().to_string(),
        });
        assert!(opened.ok, "{:?}", opened.error);
        let snap = fresh.snapshot(at(&fresh, 0));
        assert_eq!(folder_view_of(&snap).cues.len(), 5);
        assert_eq!(snap.panel.assets.len(), 1);
        assert!(fresh.peaks(&asset).is_some(), "peaks survive a round trip");
    }
}
