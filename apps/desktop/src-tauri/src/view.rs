//! The snapshot the UI renders, and the conversions into it.
//!
//! Every type here is serialised as JSON and read by `src/lib/types.ts`. Field names are
//! camelCase and positions are nanosecond strings, so JavaScript keeps full precision.
//! Nothing in this file touches the document: it is all read-only projection, which is what
//! makes a 30 Hz snapshot cheap.

use hs_ltc::LtcState;
use hs_model::{Cue, CueMode, CueTarget, Folder, LaneKind, Project};
use hs_osc::{OutputState, OutputStatus};
use hs_timecode::ShowTime;
use serde::Serialize;

use crate::runtime::binding_kind;

/// A position in nanoseconds, as a string so JavaScript keeps full precision.
pub fn ns(v: ShowTime) -> String {
    v.as_nanos().to_string()
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LaneView {
    pub id: u64,
    pub name: String,
    pub kind: &'static str,
    pub locked: bool,
    pub height: u32,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct KeyView {
    pub at: String,
    pub value: f32,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MidiView {
    pub channel: u8,
    pub kind: &'static str,
    pub number: u8,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CueView {
    pub id: u64,
    pub lane: u64,
    pub name: String,
    pub start: String,
    pub dur: String,
    pub muted: bool,
    pub address: String,
    pub target: serde_json::Value,
    pub mode: &'static str,
    /// The argument the cue sends. Exposed so the inspector can show and edit "THAM SỐ"
    /// without a second round trip.
    pub args: Vec<serde_json::Value>,
    pub color: String,
    pub note: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub keys: Option<Vec<KeyView>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub chase: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub midi: Option<MidiView>,
    /// Interpolation of a Float curve.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub interp: Option<&'static str>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ClipView {
    pub id: u64,
    pub lane: u64,
    pub asset: String,
    pub name: String,
    pub start: String,
    pub trim_in: String,
    pub trim_out: Option<String>,
    pub gain_db: f32,
    pub fade_in: String,
    pub fade_out: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FolderView {
    pub uid: u64,
    pub id: String,
    pub name: String,
    pub offset: String,
    pub color: String,
    pub lanes: Vec<LaneView>,
    pub cues: Vec<CueView>,
    pub clips: Vec<ClipView>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FolderSummary {
    pub uid: u64,
    pub id: String,
    pub name: String,
    pub color: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Anchor {
    pub mono: String,
    pub show: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TransportView {
    pub state: &'static str,
    pub seq: u64,
    pub anchor: Anchor,
    pub folder_uid: Option<u64>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AudioStatus {
    pub device: String,
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StatusView {
    pub resolume: ResolumeStatus,
    pub ltc: &'static str,
    pub audio: AudioStatus,
    pub backup: &'static str,
    pub dirty: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct ResolumeStatus {
    pub alive: usize,
    pub known: usize,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NextCue {
    pub id: u64,
    pub name: String,
    pub start: String,
}

/// One OSC destination and what it is doing.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OutputView {
    pub id: String,
    pub name: String,
    pub host: String,
    pub port: u16,
    pub enabled: bool,
    /// `ready`, `disabled` or `unavailable`.
    pub state: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    pub sent: u64,
    pub errors: u64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MidiPanel {
    pub inputs: Vec<String>,
    pub outputs: Vec<String>,
    pub input: Option<String>,
    pub open: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// What is being learned right now, if anything.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub learning: Option<LearnTargetView>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct LearnTargetView {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cue_id: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub transport: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LearnedView {
    pub address: String,
    /// How many messages arrived on it, highest first.
    pub hits: u32,
    /// The arguments of the last message, as a short label for the list.
    pub args: String,
    /// The same arguments in a form the picker can send back, so choosing an address also
    /// chooses the values it arrived with.
    pub values: Vec<hs_osc::Arg>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OscPanel {
    pub bind: String,
    pub running: bool,
    pub learning: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    pub received: u64,
    pub learned: Vec<LearnedView>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AssetView {
    pub id: String,
    pub name: String,
    pub ext: String,
    pub duration: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteView {
    pub enabled: bool,
    pub port: u16,
    /// The address a phone on the same network should open. Empty when unknown.
    pub url: String,
    /// Whether the server is actually listening, as opposed to configured to.
    pub running: bool,
    /// Open sockets: the answer to "is the iPad connected?".
    pub clients: u64,
    /// The mDNS name, when the advertisement is up.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mdns: Option<String>,
    /// Why it is not running, when it should be.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// A PIN that is not 4 to 6 digits is ignored, and this says so.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub warning: Option<String>,
    /// Whether controls need a PIN at all.
    pub pin_required: bool,
}

/// A node on the show LAN, as the panel shows it.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LanPeerView {
    pub node: String,
    pub name: String,
    /// `main` or `backup`.
    pub role: String,
    pub priority: u8,
    pub term: u64,
    /// Milliseconds since its last beacon.
    pub silence_ms: u64,
    pub playing: bool,
}

/// The backup/takeover state.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LanView {
    pub enabled: bool,
    /// `main` or `backup`, from the project.
    pub role: &'static str,
    /// Whether the node is listening and broadcasting.
    pub running: bool,
    /// Whether this machine may send OSC right now.
    pub may_send: bool,
    /// `active`, `following`, `taken_over` or `standby:<name>`.
    pub decision: String,
    /// The takeover generation this node announces.
    pub term: u64,
    /// The machine currently driving, when it is not us.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub holder: Option<String>,
    pub taken_over: bool,
    pub project_differs: bool,
    pub peers: Vec<LanPeerView>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AutomationView {
    pub auto_trigger: bool,
    pub ltc_enabled: bool,
    /// Offset added to the folder start, for a show running behind picture.
    pub ltc_offset: String,
    pub ltc_device: Option<String>,
    pub ltc_channel: u8,
    /// Whether the capture device is open, as opposed to configured but failing.
    pub ltc_open: bool,
    pub ltc_frames: u64,
    /// Whether MIDI REC is taking events.
    pub recording: bool,
}

/// Everything that is not the show itself or the transport: the panels on the right and the
/// lists the inspector needs.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Panel {
    pub outputs: Vec<OutputView>,
    pub midi: MidiPanel,
    pub osc: OscPanel,
    pub automation: AutomationView,
    pub remote: RemoteView,
    pub lan: LanView,
    pub assets: Vec<AssetView>,
    /// Configuration problems, already worded for the operator. Refreshed only when the
    /// project changes.
    pub problems: Vec<String>,
    /// `clean`, `active`, `conflict` or `off`.
    pub backup: &'static str,
    pub autosaves: Vec<String>,
}

/// A snapshot with the unchanged parts left out.
///
/// The P9 contract is "event `snapshot` at 30 Hz, diffs only". A 5 000 cue folder is about a
/// megabyte of JSON, and serialising it thirty times a second costs more than the entire
/// render; the folder only changes when the document does, so it is sent on the tick after
/// an edit and omitted otherwise. `folderChanged` is separate from `folder` because "no
/// folder" is a real state, and a missing field must not be confused with it.
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Delta {
    pub revision: u64,
    pub folder_changed: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub folder: Option<std::sync::Arc<FolderView>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub folders: Option<std::sync::Arc<Vec<FolderSummary>>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub project_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fps: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub transport: Option<TransportView>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status: Option<StatusView>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub folder_end: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_cue: Option<Option<NextCue>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub panel: Option<Panel>,
}

impl Delta {
    /// Everything: what a webview that just reloaded needs.
    pub fn full(snapshot: &Snapshot) -> Self {
        Self {
            revision: snapshot.revision,
            folder_changed: true,
            folder: snapshot.folder.clone(),
            folders: Some(snapshot.folders.clone()),
            project_name: Some(snapshot.project_name.clone()),
            fps: Some(snapshot.fps.clone()),
            transport: Some(snapshot.transport.clone()),
            status: Some(snapshot.status.clone()),
            folder_end: Some(snapshot.folder_end.clone()),
            next_cue: Some(snapshot.next_cue.clone()),
            panel: Some(snapshot.panel.clone()),
        }
    }

    /// What changed from `previous`, or `None` when nothing did.
    pub fn between(previous: &Snapshot, next: &Snapshot) -> Option<Self> {
        let mut delta = Self {
            revision: next.revision,
            ..Self::default()
        };
        let mut any = false;
        if previous.revision != next.revision {
            delta.folder_changed = true;
            delta.folder = next.folder.clone();
            delta.folders = Some(next.folders.clone());
            any = true;
        }
        if previous.project_name != next.project_name {
            delta.project_name = Some(next.project_name.clone());
            any = true;
        }
        if previous.fps != next.fps {
            delta.fps = Some(next.fps.clone());
            any = true;
        }
        if !same_transport(&previous.transport, &next.transport) {
            delta.transport = Some(next.transport.clone());
            any = true;
        }
        if !same_json(&previous.status, &next.status) {
            delta.status = Some(next.status.clone());
            any = true;
        }
        if previous.folder_end != next.folder_end {
            delta.folder_end = Some(next.folder_end.clone());
            any = true;
        }
        if !same_json(&previous.next_cue, &next.next_cue) {
            delta.next_cue = Some(next.next_cue.clone());
            any = true;
        }
        if !same_json(&previous.panel, &next.panel) {
            delta.panel = Some(next.panel.clone());
            any = true;
        }
        any.then_some(delta)
    }
}

fn same_transport(a: &TransportView, b: &TransportView) -> bool {
    a.state == b.state
        && a.seq == b.seq
        && a.folder_uid == b.folder_uid
        && a.anchor.mono == b.anchor.mono
        && a.anchor.show == b.anchor.show
}

/// Compare two small serialisable parts by their JSON. They are a few kilobytes at most, so
/// this is cheaper to write than field-by-field equality for each, and the shapes are the
/// ones the UI sees.
fn same_json<T: Serialize>(a: &T, b: &T) -> bool {
    match (serde_json::to_value(a), serde_json::to_value(b)) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    pub revision: u64,
    pub project_name: String,
    pub fps: String,
    /// The folder, as built. It is rebuilt only when the document changes; the `Arc` makes
    /// the per-tick snapshot cheap, because a 5 000 cue folder is about a megabyte and
    /// cloning it thirty times a second would cost more than the whole render.
    pub folder: Option<std::sync::Arc<FolderView>>,
    pub folders: std::sync::Arc<Vec<FolderSummary>>,
    pub transport: TransportView,
    pub status: StatusView,
    pub folder_end: String,
    pub next_cue: Option<NextCue>,
    pub panel: Panel,
}

pub fn lane_kind(kind: LaneKind) -> &'static str {
    match kind {
        LaneKind::Video => "video",
        LaneKind::Audio => "audio",
        LaneKind::Rec => "rec",
        LaneKind::Note => "note",
    }
}

pub fn ltc_state_name(state: LtcState) -> &'static str {
    match state {
        LtcState::NoSignal => "no_signal",
        LtcState::Freewheel => "freewheel",
        LtcState::Locked => "locked",
    }
}

pub fn output_state_name(state: &OutputState) -> &'static str {
    match state {
        OutputState::Ready => "ready",
        OutputState::Disabled => "disabled",
        OutputState::Unavailable(_) => "unavailable",
    }
}

pub fn output_view(output: &hs_model::Output, status: Option<&OutputStatus>) -> OutputView {
    let (state, error, sent, errors) = match status {
        Some(s) => (
            output_state_name(&s.state),
            match &s.state {
                OutputState::Unavailable(why) => Some(why.clone()),
                _ => s.last_error.clone(),
            },
            s.sent,
            s.errors,
        ),
        None if output.enabled => ("unavailable", Some("not open".into()), 0, 0),
        None => ("disabled", None, 0, 0),
    };
    OutputView {
        id: output.id.clone(),
        name: output.name.clone(),
        host: output.host.clone(),
        port: output.port,
        enabled: output.enabled,
        state,
        error,
        sent,
        errors,
    }
}

/// The arguments a cue sends, whichever mode it is in. The inspector shows these as
/// "THAM SỐ"; a Float cue has none because its value comes from the curve.
fn cue_args(c: &Cue) -> &[hs_osc::Arg] {
    match &c.mode {
        CueMode::Trigger { args, .. } => args,
        CueMode::Piano { on, .. } => on,
        CueMode::Float { .. } => &[],
    }
}

/// One OSC argument as loose JSON, so the UI can round-trip it through the same
/// `send_osc`/`set_cue` shape the core already parses back.
fn arg_json(arg: &hs_osc::Arg) -> serde_json::Value {
    use hs_osc::Arg;
    match arg {
        Arg::Int(v) => serde_json::json!(v),
        Arg::Long(v) => serde_json::json!(v),
        Arg::Float(v) => serde_json::json!(v),
        Arg::Double(v) => serde_json::json!(v),
        Arg::Str(s) => serde_json::json!(s),
        Arg::Bool(b) => serde_json::json!(b),
        Arg::Nil => serde_json::Value::Null,
        other => serde_json::json!(format!("{other:?}")),
    }
}

pub fn cue_view(c: &Cue) -> CueView {
    let (mode, keys, chase, interp) = match &c.mode {
        CueMode::Trigger { chase, .. } => {
            ("trigger", None, chase.map(|ch| ns(ch.video_duration)), None)
        }
        CueMode::Piano { .. } => ("piano", None, None, None),
        CueMode::Float { keys, interp } => (
            "float",
            Some(
                keys.iter()
                    .map(|k| KeyView {
                        at: ns(k.at),
                        value: k.value,
                    })
                    .collect(),
            ),
            None,
            Some(match interp {
                hs_model::Interp::Linear => "linear",
                hs_model::Interp::Hold => "hold",
                hs_model::Interp::Ease => "ease",
            }),
        ),
    };
    CueView {
        id: c.id.0,
        lane: c.lane.0,
        name: c.name.clone(),
        start: ns(c.start),
        dur: ns(c.dur),
        muted: c.muted,
        address: c.address.clone(),
        target: match &c.target {
            CueTarget::All => serde_json::json!("all"),
            CueTarget::Only(ids) => serde_json::json!({ "only": ids }),
        },
        mode,
        args: cue_args(c).iter().map(arg_json).collect(),
        color: c.color.clone(),
        note: c.note.clone(),
        keys,
        chase,
        interp,
        midi: c.midi.map(|m| MidiView {
            channel: m.channel,
            kind: binding_kind(m),
            number: m.number,
        }),
    }
}

pub fn folder_view(folder: &Folder, project: &Project) -> FolderView {
    let name_of = |asset: &hs_model::AssetId| {
        project.assets.iter().find(|a| &a.id == asset).map_or_else(
            || asset.0.chars().take(8).collect::<String>(),
            |a| a.name.clone(),
        )
    };
    FolderView {
        uid: folder.uid.0,
        id: folder.id.clone(),
        name: folder.name.clone(),
        offset: ns(folder.offset),
        color: folder.color.clone(),
        lanes: folder
            .lanes
            .iter()
            .map(|l| LaneView {
                id: l.id.0,
                name: l.name.clone(),
                kind: lane_kind(l.kind),
                locked: l.locked,
                height: l.height,
            })
            .collect(),
        // Sorted by start: the timeline finds the visible range by binary search, and a cue
        // list that is not ordered would make that search skip cues.
        cues: {
            let mut cues: Vec<&Cue> = folder.cues.iter().collect();
            cues.sort_by_key(|c| (c.start, c.id.0));
            cues.into_iter().map(cue_view).collect()
        },
        clips: {
            let mut clips: Vec<&hs_model::AudioClip> = folder.audio_clips.iter().collect();
            clips.sort_by_key(|c| (c.start, c.id.0));
            clips
                .into_iter()
                .map(|c| ClipView {
                    id: c.id.0,
                    lane: c.lane.0,
                    asset: c.asset.0.clone(),
                    name: name_of(&c.asset),
                    start: ns(c.start),
                    trim_in: ns(c.trim_in),
                    trim_out: c.trim_out.map(ns),
                    gain_db: c.gain_db,
                    fade_in: ns(c.fade_in),
                    fade_out: ns(c.fade_out),
                })
                .collect()
        },
    }
}

/// The waveform payload, kept out of the snapshot: a long song is megabytes of peaks.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PeaksPayload {
    pub asset: String,
    pub rate: u32,
    pub frames: u64,
    pub duration: String,
    pub levels: Vec<PeaksLevel>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PeaksLevel {
    pub bucket_frames: u64,
    pub min: Vec<f32>,
    pub max: Vec<f32>,
}

impl PeaksPayload {
    pub fn from(view: &crate::media::PeaksView, asset: &str) -> Self {
        Self {
            asset: asset.to_owned(),
            rate: view.rate,
            frames: view.frames,
            duration: view.duration.clone(),
            levels: view
                .levels
                .iter()
                .map(|l| PeaksLevel {
                    bucket_frames: l.bucket_frames,
                    min: l.min.clone(),
                    max: l.max.clone(),
                })
                .collect(),
        }
    }
}
