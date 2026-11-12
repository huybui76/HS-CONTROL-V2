//! Checks that a project is internally consistent. All problems are collected, not just
//! the first, because the UI shows them as a list.

use std::collections::{HashMap, HashSet};
use std::fmt;

use hs_osc::resolume::{parse_connect, ConnectTarget};
use hs_osc::validate_address;
use hs_timecode::ShowTime;

use crate::ids::{AssetId, ClipId, CueId, FolderUid, LaneId, PlacementId};
use crate::model::{
    AudioClip, Chase, CueDef, CueMode, CuePlacement, CueTarget, Folder, LaneKind, Project,
    AUDIO_EXTENSIONS, SCHEMA_VERSION,
};

/// Most cues and clips in one folder. A guard against a corrupt or hostile file, far above
/// any real show.
pub const MAX_ITEMS_PER_FOLDER: usize = 200_000;
pub const MAX_NAME_LEN: usize = 200;

#[derive(Debug, Clone, PartialEq)]
pub enum Problem {
    SchemaVersion {
        found: u32,
    },
    NextIdTooLow {
        next_id: u64,
        max_used: u64,
    },
    DuplicateId(u64),
    EmptyName(&'static str),
    NameTooLong(&'static str),
    DuplicateFolderId(String),
    BadFolderId(String),
    BadColor {
        owner: String,
        color: String,
    },
    NegativeOffset(FolderUid),
    TooManyItems(FolderUid),
    DuplicateOutputId(String),
    BadOutput {
        id: String,
        why: &'static str,
    },
    UnknownOutput {
        cue: CueId,
        output: String,
    },
    EmptyTarget(CueId),
    UnknownLane {
        owner: String,
        lane: LaneId,
    },
    WrongLaneKind {
        owner: String,
        lane: LaneId,
        expected: &'static str,
    },
    NegativeStart(PlacementId),
    NegativeDuration(PlacementId),
    EndOverflow(PlacementId),
    /// A placement names a cue definition that is not in the project.
    UnknownCueDef {
        placement: PlacementId,
        cue: CueId,
    },
    BadAddress {
        cue: CueId,
        why: String,
    },
    EmptyCurve(CueId),
    BadKeyframe {
        cue: CueId,
        why: &'static str,
    },
    ChaseNeedsClipConnect(CueId),
    ChaseDuration(CueId),
    BadMidi {
        cue: CueId,
        why: &'static str,
    },
    UnknownAsset {
        clip: ClipId,
        asset: AssetId,
    },
    BadAssetId(AssetId),
    DuplicateAsset(AssetId),
    BadAssetExt {
        asset: AssetId,
        ext: String,
    },
    BadClip {
        clip: ClipId,
        why: &'static str,
    },
    BadSetting {
        what: &'static str,
        why: &'static str,
    },
}

impl fmt::Display for Problem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Problem::SchemaVersion { found } => {
                write!(f, "file format version {found} is newer than this app understands ({SCHEMA_VERSION})")
            }
            Problem::NextIdTooLow { next_id, max_used } => {
                write!(
                    f,
                    "next id {next_id} is not above the highest used id {max_used}"
                )
            }
            Problem::DuplicateId(id) => write!(f, "id {id} is used twice"),
            Problem::EmptyName(what) => write!(f, "{what} has an empty name"),
            Problem::NameTooLong(what) => {
                write!(f, "{what} has a name longer than {MAX_NAME_LEN} characters")
            }
            Problem::DuplicateFolderId(id) => write!(f, "two folders share the id {id:?}"),
            Problem::BadFolderId(id) => write!(
                f,
                "folder id {id:?} must be 1 to 64 letters, digits, '_' or '-'"
            ),
            Problem::BadColor { owner, color } => write!(f, "{owner} has a bad color {color:?}"),
            Problem::NegativeOffset(uid) => write!(f, "folder {} has a negative offset", uid.0),
            Problem::TooManyItems(uid) => write!(f, "folder {} has too many items", uid.0),
            Problem::DuplicateOutputId(id) => write!(f, "two outputs share the id {id:?}"),
            Problem::BadOutput { id, why } => write!(f, "output {id:?}: {why}"),
            Problem::UnknownOutput { cue, output } => {
                write!(
                    f,
                    "cue {} targets output {output:?}, which does not exist",
                    cue.0
                )
            }
            Problem::EmptyTarget(cue) => write!(f, "cue {} targets no output", cue.0),
            Problem::UnknownLane { owner, lane } => {
                write!(f, "{owner} is on lane {}, which does not exist", lane.0)
            }
            Problem::WrongLaneKind {
                owner,
                lane,
                expected,
            } => {
                write!(
                    f,
                    "{owner} is on lane {}, which is not a {expected} lane",
                    lane.0
                )
            }
            Problem::NegativeStart(at) => write!(f, "cue placement {} starts before 0", at.0),
            Problem::NegativeDuration(at) => {
                write!(f, "cue placement {} has a negative duration", at.0)
            }
            Problem::EndOverflow(at) => {
                write!(
                    f,
                    "cue placement {} ends beyond the representable range",
                    at.0
                )
            }
            Problem::UnknownCueDef { placement, cue } => write!(
                f,
                "cue placement {} uses the cue {}, which is not in this song",
                placement.0, cue.0
            ),
            Problem::BadAddress { cue, why } => {
                write!(f, "cue {} has a bad OSC address: {why}", cue.0)
            }
            Problem::EmptyCurve(cue) => write!(f, "cue {} is a Float with no keyframes", cue.0),
            Problem::BadKeyframe { cue, why } => {
                write!(f, "cue {} has a bad keyframe: {why}", cue.0)
            }
            Problem::ChaseNeedsClipConnect(cue) => {
                write!(
                    f,
                    "cue {} uses SMPTE chase but its address is not a clip connect address",
                    cue.0
                )
            }
            Problem::ChaseDuration(cue) => write!(
                f,
                "cue {} has a chase video length that is not positive",
                cue.0
            ),
            Problem::BadMidi { cue, why } => {
                write!(f, "cue {} has a bad MIDI binding: {why}", cue.0)
            }
            Problem::UnknownAsset { clip, asset } => {
                write!(
                    f,
                    "audio clip {} uses asset {asset}, which is not in the project",
                    clip.0
                )
            }
            Problem::BadAssetId(a) => write!(f, "asset id {a} is not a SHA-256 hex digest"),
            Problem::DuplicateAsset(a) => write!(f, "asset {a} is listed twice"),
            Problem::BadAssetExt { asset, ext } => {
                write!(f, "asset {asset} has the unsupported type {ext:?}")
            }
            Problem::BadClip { clip, why } => write!(f, "audio clip {} {why}", clip.0),
            Problem::BadSetting { what, why } => write!(f, "setting {what}: {why}"),
        }
    }
}

impl std::error::Error for Problem {}

/// All problems found, in a stable order.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Report(pub Vec<Problem>);

impl Report {
    pub fn is_ok(&self) -> bool {
        self.0.is_empty()
    }

    pub fn contains(&self, p: &Problem) -> bool {
        self.0.contains(p)
    }
}

impl fmt::Display for Report {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (i, p) in self.0.iter().enumerate() {
            if i > 0 {
                writeln!(f)?;
            }
            write!(f, "{p}")?;
        }
        Ok(())
    }
}

/// `#rrggbb`, lowercase or uppercase.
pub fn is_valid_color(color: &str) -> bool {
    color.len() == 7 && color.starts_with('#') && color[1..].bytes().all(|b| b.is_ascii_hexdigit())
}

fn valid_folder_id(id: &str) -> bool {
    (1..=64).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

fn name_ok(report: &mut Report, what: &'static str, name: &str, required: bool) {
    if required && name.trim().is_empty() {
        report.0.push(Problem::EmptyName(what));
    }
    if name.chars().count() > MAX_NAME_LEN {
        report.0.push(Problem::NameTooLong(what));
    }
}

/// Check a whole project.
pub fn validate(project: &Project) -> Report {
    let mut r = Report::default();
    if project.schema_version > SCHEMA_VERSION {
        r.0.push(Problem::SchemaVersion {
            found: project.schema_version,
        });
    }
    name_ok(&mut r, "project", &project.name, false);

    check_settings(project, &mut r);

    let mut ids = HashSet::new();
    let mut dup = |r: &mut Report, id: u64| {
        if !ids.insert(id) {
            r.0.push(Problem::DuplicateId(id));
        }
    };

    // Assets.
    let mut asset_ids = HashSet::new();
    for a in &project.assets {
        if !a.id.is_well_formed() {
            r.0.push(Problem::BadAssetId(a.id.clone()));
        }
        if !asset_ids.insert(a.id.clone()) {
            r.0.push(Problem::DuplicateAsset(a.id.clone()));
        }
        if !AUDIO_EXTENSIONS.contains(&a.ext.as_str()) {
            r.0.push(Problem::BadAssetExt {
                asset: a.id.clone(),
                ext: a.ext.clone(),
            });
        }
    }

    // Outputs.
    let mut output_ids = HashSet::new();
    for o in &project.outputs {
        if !output_ids.insert(o.id.as_str()) {
            r.0.push(Problem::DuplicateOutputId(o.id.clone()));
        }
        if o.id.is_empty() {
            r.0.push(Problem::BadOutput {
                id: o.id.clone(),
                why: "id is empty",
            });
        }
        if o.host.trim().is_empty() {
            r.0.push(Problem::BadOutput {
                id: o.id.clone(),
                why: "host is empty",
            });
        }
        if o.port == 0 {
            r.0.push(Problem::BadOutput {
                id: o.id.clone(),
                why: "port is 0",
            });
        }
        if !(-1000..=1000).contains(&o.latency_offset_ms) {
            r.0.push(Problem::BadOutput {
                id: o.id.clone(),
                why: "latency offset must be within 1000 ms",
            });
        }
    }

    // Folders.
    let mut folder_ids = HashSet::new();
    for f in &project.folders {
        dup(&mut r, f.uid.0);
        check_folder(f, &output_ids, &asset_ids, &mut r, &mut dup);
        if !valid_folder_id(&f.id) {
            r.0.push(Problem::BadFolderId(f.id.clone()));
        }
        if !folder_ids.insert(f.id.as_str()) {
            r.0.push(Problem::DuplicateFolderId(f.id.clone()));
        }
    }

    let max_used = project.max_id();
    if project.next_id <= max_used {
        r.0.push(Problem::NextIdTooLow {
            next_id: project.next_id,
            max_used,
        });
    }
    r
}

fn check_settings(p: &Project, r: &mut Report) {
    let s = &p.sched;
    let bad = |r: &mut Report, what: &'static str, why: &'static str| {
        r.0.push(Problem::BadSetting { what, why })
    };
    if !(1..=1000).contains(&s.float_hz) {
        bad(r, "float_hz", "must be between 1 and 1000");
    }
    if !s.float_epsilon.is_finite() || s.float_epsilon < 0.0 {
        bad(r, "float_epsilon", "must be finite and not negative");
    }
    for (what, ms) in [
        ("prefire_ms", s.prefire_ms),
        ("catch_up_ms", s.catch_up_ms),
        ("max_late_ms", s.max_late_ms),
        ("strict_tol_ms", s.strict_tol_ms),
        ("lookahead_ms", s.lookahead_ms),
    ] {
        if ms > 10_000 {
            bad(r, what, "must be at most 10000 ms");
        }
    }
    if s.lookahead_ms == 0 {
        bad(r, "lookahead_ms", "must be above 0");
    }
    if hs_osc::resolume::position_address(&s.position_template, 1, 1).is_none() {
        bad(
            r,
            "position_template",
            "needs {layer} and {clip} and must build a valid address",
        );
    }
    if let Some(pin) = &p.remote.pin {
        if !(4..=6).contains(&pin.len()) || !pin.bytes().all(|b| b.is_ascii_digit()) {
            bad(r, "remote.pin", "must be 4 to 6 digits");
        }
    }
    if p.remote.port == 0 {
        bad(r, "remote.port", "must be above 0");
    }
    if p.lan.takeover_ms < 100 || p.lan.takeover_ms > 10_000 {
        bad(r, "lan.takeover_ms", "must be between 100 and 10000");
    }
    if p.ltc.freewheel_frames > 600 {
        bad(r, "ltc.freewheel_frames", "must be at most 600");
    }
}

fn check_folder(
    f: &Folder,
    outputs: &HashSet<&str>,
    assets: &HashSet<AssetId>,
    r: &mut Report,
    dup: &mut impl FnMut(&mut Report, u64),
) {
    name_ok(r, "folder", &f.name, true);
    if !is_valid_color(&f.color) {
        r.0.push(Problem::BadColor {
            owner: format!("folder {}", f.uid.0),
            color: f.color.clone(),
        });
    }
    if f.offset < ShowTime::ZERO {
        r.0.push(Problem::NegativeOffset(f.uid));
    }
    if f.cue_defs.len() > MAX_ITEMS_PER_FOLDER
        || f.placements.len() > MAX_ITEMS_PER_FOLDER
        || f.audio_clips.len() > MAX_ITEMS_PER_FOLDER
    {
        r.0.push(Problem::TooManyItems(f.uid));
        return;
    }

    for lane in &f.lanes {
        dup(r, lane.id.0);
        name_ok(r, "lane", &lane.name, true);
    }
    for m in &f.markers {
        dup(r, m.id.0);
        name_ok(r, "marker", &m.name, false);
    }

    for clip in &f.audio_clips {
        dup(r, clip.id.0);
        check_audio_clip(f, clip, assets, r);
    }

    for def in &f.cue_defs {
        dup(r, def.id.0);
        check_cue_def(def, outputs, r);
    }

    // Indexed, because `check_placement` needs each row's definition and `Folder::cue_def` is
    // a linear scan: a folder with thousands of cues would otherwise be checked in quadratic
    // time, which showed up as a slow 30 Hz tick on a 5 000 cue show.
    let defs: HashMap<CueId, &CueDef> = f.cue_defs.iter().map(|d| (d.id, d)).collect();
    for at in &f.placements {
        dup(r, at.id.0);
        check_placement(f, defs.get(&at.cue).copied(), at, r);
    }
}

fn check_audio_clip(f: &Folder, clip: &AudioClip, assets: &HashSet<AssetId>, r: &mut Report) {
    match f.lane(clip.lane) {
        None => r.0.push(Problem::UnknownLane {
            owner: format!("audio clip {}", clip.id.0),
            lane: clip.lane,
        }),
        Some(l) if l.kind != LaneKind::Audio => r.0.push(Problem::WrongLaneKind {
            owner: format!("audio clip {}", clip.id.0),
            lane: clip.lane,
            expected: "audio",
        }),
        Some(_) => {}
    }
    if !assets.contains(&clip.asset) {
        r.0.push(Problem::UnknownAsset {
            clip: clip.id,
            asset: clip.asset.clone(),
        });
    }
    let bad = |r: &mut Report, why: &'static str| r.0.push(Problem::BadClip { clip: clip.id, why });
    if clip.start < ShowTime::ZERO {
        bad(r, "starts before 0");
    }
    if clip.trim_in < ShowTime::ZERO {
        bad(r, "trims in before the start of the file");
    }
    if let Some(out) = clip.trim_out {
        if out <= clip.trim_in {
            bad(r, "trims out at or before where it trims in");
        }
    }
    if !clip.gain_db.is_finite() || !(-120.0..=24.0).contains(&clip.gain_db) {
        bad(r, "has a gain outside -120 to +24 dB");
    }
    if clip.fade_in < ShowTime::ZERO || clip.fade_out < ShowTime::ZERO {
        bad(r, "has a negative fade");
    }
}

/// Checks that belong to the definition: what it sends, where it sends it.
///
/// Nothing here depends on where the cue is placed, so one check serves every placement.
fn check_cue_def(def: &CueDef, outputs: &HashSet<&str>, r: &mut Report) {
    let id = def.id;
    name_ok(r, "cue", &def.name, false);
    if !is_valid_color(&def.color) {
        r.0.push(Problem::BadColor {
            owner: format!("cue {}", id.0),
            color: def.color.clone(),
        });
    }
    if let Err(e) = validate_address(&def.address) {
        r.0.push(Problem::BadAddress {
            cue: id,
            why: e.to_string(),
        });
    }

    match &def.target {
        CueTarget::All => {}
        CueTarget::Only(list) if list.is_empty() => r.0.push(Problem::EmptyTarget(id)),
        CueTarget::Only(list) => {
            for o in list {
                if !outputs.contains(o.as_str()) {
                    r.0.push(Problem::UnknownOutput {
                        cue: id,
                        output: o.clone(),
                    });
                }
            }
        }
    }

    match &def.mode {
        CueMode::Trigger { chase, .. } => {
            if let Some(Chase { video_duration }) = chase {
                if *video_duration <= ShowTime::ZERO {
                    r.0.push(Problem::ChaseDuration(id));
                }
                if !matches!(
                    parse_connect(&def.address),
                    Some(ConnectTarget::Clip { .. })
                ) {
                    r.0.push(Problem::ChaseNeedsClipConnect(id));
                }
            }
        }
        CueMode::Piano { .. } => {}
        CueMode::Float { keys, .. } => {
            if keys.is_empty() {
                r.0.push(Problem::EmptyCurve(id));
            }
            for k in keys {
                if !k.value.is_finite() {
                    r.0.push(Problem::BadKeyframe {
                        cue: id,
                        why: "value is not a finite number",
                    });
                } else if k.at < ShowTime::ZERO {
                    r.0.push(Problem::BadKeyframe {
                        cue: id,
                        why: "time is before the start of the placement",
                    });
                }
            }
        }
    }

    if let Some(m) = &def.midi {
        if m.channel > 15 {
            r.0.push(Problem::BadMidi {
                cue: id,
                why: "channel must be 0 to 15",
            });
        }
        if m.number > 127 {
            r.0.push(Problem::BadMidi {
                cue: id,
                why: "number must be 0 to 127",
            });
        }
    }
}

/// Checks that belong to one placement: where it sits, how long it lasts, and whether the
/// definition it names exists in this song.
///
/// A Float curve is measured against the placement's duration, so the keyframe check happens
/// here, once per placement, rather than on the definition.
fn check_placement(f: &Folder, def: Option<&CueDef>, at: &CuePlacement, r: &mut Report) {
    let id = at.id;
    match def {
        None => r.0.push(Problem::UnknownCueDef {
            placement: id,
            cue: at.cue,
        }),
        Some(def) => {
            if let CueMode::Float { keys, .. } = &def.mode {
                for k in keys {
                    if k.value.is_finite() && k.at > at.dur {
                        r.0.push(Problem::BadKeyframe {
                            cue: def.id,
                            why: "time is outside the placement",
                        });
                    }
                }
            }
        }
    }

    match f.lane(at.lane) {
        None => r.0.push(Problem::UnknownLane {
            owner: format!("cue placement {}", id.0),
            lane: at.lane,
        }),
        Some(l) if l.kind == LaneKind::Audio => r.0.push(Problem::WrongLaneKind {
            owner: format!("cue placement {}", id.0),
            lane: at.lane,
            expected: "non-audio",
        }),
        Some(_) => {}
    }
    if at.start < ShowTime::ZERO {
        r.0.push(Problem::NegativeStart(id));
    }
    if at.dur < ShowTime::ZERO {
        r.0.push(Problem::NegativeDuration(id));
    } else if at.start.saturating_add(at.dur) == ShowTime::MAX {
        r.0.push(Problem::EndOverflow(id));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colors() {
        assert!(is_valid_color("#5ea1ff"));
        assert!(is_valid_color("#5EA1FF"));
        for bad in [
            "", "#fff", "5ea1ff", "#5ea1fg", "#5ea1ff0", "red", " #5ea1ff",
        ] {
            assert!(!is_valid_color(bad), "{bad:?}");
        }
    }

    #[test]
    fn folder_ids() {
        assert!(valid_folder_id("PZH_Z19M"));
        assert!(valid_folder_id("a-b_1"));
        assert!(!valid_folder_id(""));
        assert!(!valid_folder_id("has space"));
        assert!(!valid_folder_id("a/b"));
        assert!(!valid_folder_id(&"x".repeat(65)));
        assert!(!valid_folder_id("\u{e9}"));
    }
}
