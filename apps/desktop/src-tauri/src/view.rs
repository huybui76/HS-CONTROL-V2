//! The snapshot the UI renders, and the conversions into it.
//!
//! Every type here is serialised as JSON and read by `src/lib/types.ts`. Field names are
//! camelCase and positions are nanosecond strings, so JavaScript keeps full precision.
//! Nothing in this file touches the document: it is all read-only projection, which is what
//! makes a 30 Hz snapshot cheap.

use hs_ltc::LtcState;
use hs_model::{CueDef, CueMode, CuePlacement, CueTarget, Folder, LaneKind, Project};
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

/// One cue on the wire: a definition and one of its placements, merged.
///
/// The UI thinks in rows on a timeline, and a row is a placement. Its address, arguments and
/// colour come from the definition; its lane, time, duration and mute come from the placement.
/// `id` is the *placement's* id — that is what the UI selects, drags and deletes. `cue` carries
/// the definition's id, so the UI can tell that two rows are the same cue placed twice, and
/// `uses` says how many rows that definition has in this song.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CueView {
    pub id: u64,
    /// The definition this row places. Two rows may share it.
    pub cue: u64,
    /// How many placements of `cue` this song has, counting this one.
    pub uses: u32,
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

/// A cue definition on the wire, without any placement.
///
/// The sidebar lists these: one row per cue the song owns, whatever the timeline does with it.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CueDefView {
    pub id: u64,
    pub name: String,
    /// How many times this cue is placed on the song's timeline.
    pub uses: u32,
    pub address: String,
    pub target: serde_json::Value,
    pub mode: &'static str,
    pub args: Vec<serde_json::Value>,
    pub color: String,
    pub note: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub keys: Option<Vec<KeyView>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub chase: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub midi: Option<MidiView>,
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
    /// One row per placement: what the timeline draws.
    pub cues: Vec<CueView>,
    /// The song's cue definitions, each once, with how many rows place it. The sidebar lists
    /// these, so a cue that is not placed anywhere still appears.
    pub cue_defs: Vec<CueDefView>,
    pub clips: Vec<ClipView>,
}

/// One song as the sidebar's song list shows it: enough to draw a card without the folder
/// itself being selected.
///
/// The cue definitions come along because the sidebar lists every song's cues at once, so the
/// operator can see what is in a song and drag from it without first switching to it. They are
/// sent in the snapshot's `folders` list, which is rebuilt only when the document changes, so
/// this does not cost anything per tick.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FolderSummary {
    pub uid: u64,
    pub id: String,
    pub name: String,
    pub color: String,
    /// The song's timecode offset, so its card can show the OFFSET field even when it is not
    /// the selected song.
    pub offset: String,
    /// How many rows this song has on its timeline.
    pub rows: u32,
    /// The cues this song owns, each with how many rows place it.
    pub cue_defs: Vec<CueDefView>,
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

/// The audition row under the music list.
///
/// Auditioning is not part of the show: this describes the monitor, never the transport, so
/// an operator can hear a file while the show runs.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AuditionView {
    /// The asset being auditioned, if any.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub asset: Option<String>,
    pub playing: bool,
    pub looping: bool,
    pub speed: f32,
    /// How far into the file, and how long it is.
    pub position: String,
    pub length: String,
    /// Why auditioning is unavailable or failed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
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
    /// Size of the stored file, for the library list. Bytes, not a formatted string: the UI
    /// formats it, so the unit follows the operator's language.
    pub bytes: u64,
    /// How many songs place a clip of this file. Zero means it is imported but unused, which
    /// is what the delete guard needs to know before it offers to remove it.
    pub songs: u32,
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
    /// The music audition row: what is being listened to, and how.
    pub audition: AuditionView,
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
fn cue_args(c: &CueDef) -> &[hs_osc::Arg] {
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

/// The parts of a cue that come from its definition.
///
/// Shared by [`cue_view`] and [`cue_def_view`] so the two can never drift: both describe the
/// same cue, one with a position and one without.
struct DefParts {
    name: String,
    address: String,
    target: serde_json::Value,
    mode: &'static str,
    args: Vec<serde_json::Value>,
    color: String,
    note: String,
    keys: Option<Vec<KeyView>>,
    chase: Option<String>,
    midi: Option<MidiView>,
    interp: Option<&'static str>,
}

fn def_parts(c: &CueDef) -> DefParts {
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
    DefParts {
        name: c.name.clone(),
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

/// One timeline row: a definition merged with the placement being drawn.
///
/// `uses` is how many placements of this definition the song has, which is the "×3" the
/// sidebar shows; computing it here saves the UI a second pass over the song.
pub fn cue_view(def: &CueDef, at: &CuePlacement, uses: u32) -> CueView {
    let p = def_parts(def);
    CueView {
        id: at.id.0,
        cue: def.id.0,
        uses,
        lane: at.lane.0,
        name: p.name,
        start: ns(at.start),
        dur: ns(at.dur),
        muted: at.muted,
        address: p.address,
        target: p.target,
        mode: p.mode,
        args: p.args,
        color: p.color,
        note: p.note,
        keys: p.keys,
        chase: p.chase,
        interp: p.interp,
        midi: p.midi,
    }
}

/// A cue definition as the sidebar lists it, with no position.
pub fn cue_def_view(def: &CueDef, uses: u32) -> CueDefView {
    let p = def_parts(def);
    CueDefView {
        id: def.id.0,
        name: p.name,
        uses,
        address: p.address,
        target: p.target,
        mode: p.mode,
        args: p.args,
        color: p.color,
        note: p.note,
        keys: p.keys,
        chase: p.chase,
        interp: p.interp,
        midi: p.midi,
    }
}

/// One song as a summary: its card in the sidebar's song list.
///
/// The definition views are built from the same [`cue_def_view`] the selected folder uses, so
/// a cue looks the same whether or not its song is the one open on the timeline.
pub fn folder_summary(folder: &Folder) -> FolderSummary {
    let mut uses: std::collections::HashMap<hs_model::CueId, u32> =
        std::collections::HashMap::with_capacity(folder.cue_defs.len());
    for at in &folder.placements {
        let slot = uses.entry(at.cue).or_insert(0);
        *slot = slot.saturating_add(1);
    }
    FolderSummary {
        uid: folder.uid.0,
        id: folder.id.clone(),
        name: folder.name.clone(),
        color: folder.color.clone(),
        offset: ns(folder.offset),
        rows: u32::try_from(folder.placements.len()).unwrap_or(u32::MAX),
        cue_defs: folder
            .cue_defs
            .iter()
            .map(|d| cue_def_view(d, uses.get(&d.id).copied().unwrap_or(0)))
            .collect(),
    }
}

pub fn folder_view(folder: &Folder, project: &Project) -> FolderView {
    let name_of = |asset: &hs_model::AssetId| {
        project.assets.iter().find(|a| &a.id == asset).map_or_else(
            || asset.0.chars().take(8).collect::<String>(),
            |a| a.name.clone(),
        )
    };
    // Both lists below need two things that `Folder` only answers by scanning: the definition
    // for a given id, and how many rows place a definition. Indexing them once keeps building a
    // snapshot linear. Asked per row instead, a 5 000 cue song went from 3.8 ms to 185 ms a
    // tick, because each lookup walked the whole list.
    let mut defs: std::collections::HashMap<hs_model::CueId, &CueDef> =
        std::collections::HashMap::with_capacity(folder.cue_defs.len());
    for def in &folder.cue_defs {
        defs.entry(def.id).or_insert(def);
    }
    let mut uses: std::collections::HashMap<hs_model::CueId, u32> =
        std::collections::HashMap::with_capacity(folder.cue_defs.len());
    for at in &folder.placements {
        let slot = uses.entry(at.cue).or_insert(0);
        *slot = slot.saturating_add(1);
    }
    let count = |id: hs_model::CueId| uses.get(&id).copied().unwrap_or(0);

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
        // One row per placement, sorted by start: the timeline finds the visible range by
        // binary search, and a list that is not ordered would make that search skip rows.
        // A placement whose definition is missing is left out; validate reports it.
        cues: {
            let mut rows: Vec<(&CueDef, &CuePlacement)> = folder
                .placements
                .iter()
                .filter_map(|at| Some((*defs.get(&at.cue)?, at)))
                .collect();
            rows.sort_by_key(|(_, at)| (at.start, at.id.0));
            rows.into_iter()
                .map(|(def, at)| cue_view(def, at, count(def.id)))
                .collect()
        },
        cue_defs: folder
            .cue_defs
            .iter()
            .map(|d| cue_def_view(d, count(d.id)))
            .collect(),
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
