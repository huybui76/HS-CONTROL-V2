//! Edits: every change to a project is a [`Command`] that can be undone.
//!
//! Applying a command returns its inverse, which is itself a command. Undo applies the
//! inverse and redo applies the inverse of that, so one mechanism serves both. Commands
//! carry whole values (the removed cue, the previous settings), not diffs, so undoing is
//! exact and does not depend on what happened in between.
//!
//! A command is checked *before* anything changes: a rejected command leaves the project
//! untouched. Batches are all-or-nothing.

use hs_model::{
    validate, Asset, AssetId, AudioClip, ClipId, CueDef, CueId, CuePlacement, Folder, FolderMeta,
    FolderUid, Lane, LaneId, Marker, MarkerId, PlacementId, Project, Settings,
};
use hs_timecode::ShowTime;

use crate::error::ProjectError;

/// Where an item sits in its list, so undo can put it back exactly.
pub type Index = usize;

#[derive(Debug, Clone, PartialEq)]
pub enum Command {
    // Folders.
    InsertFolder {
        at: Index,
        folder: Folder,
    },
    RemoveFolder {
        uid: FolderUid,
    },
    SetFolderMeta {
        uid: FolderUid,
        meta: FolderMeta,
    },
    MoveFolder {
        uid: FolderUid,
        to: Index,
    },

    // Lanes.
    InsertLane {
        folder: FolderUid,
        at: Index,
        lane: Lane,
    },
    /// Removes the lane and every cue and audio clip on it. The inverse restores them all.
    RemoveLane {
        folder: FolderUid,
        lane: LaneId,
    },
    SetLane {
        folder: FolderUid,
        lane: Lane,
    },

    // Cue definitions.
    InsertCueDef {
        folder: FolderUid,
        at: Index,
        cue: CueDef,
    },
    /// Removes the definition *and every placement of it*, in every folder.
    RemoveCueDef {
        cue: CueId,
    },
    /// Replace a definition (keeping its id and folder). Every placement follows.
    SetCueDef {
        cue: CueDef,
    },

    // Cue placements: where a definition sits, how long it lasts.
    InsertPlacement {
        folder: FolderUid,
        at: Index,
        placement: CuePlacement,
    },
    RemovePlacement {
        placement: PlacementId,
    },
    SetPlacement {
        placement: CuePlacement,
    },

    // Audio clips and markers.
    InsertClip {
        folder: FolderUid,
        at: Index,
        clip: AudioClip,
    },
    RemoveClip {
        clip: ClipId,
    },
    SetClip {
        clip: AudioClip,
    },
    InsertMarker {
        folder: FolderUid,
        at: Index,
        marker: Marker,
    },
    RemoveMarker {
        marker: MarkerId,
    },
    SetMarker {
        marker: Marker,
    },

    // Settings and assets.
    SetSettings {
        settings: Settings,
    },
    AddAsset {
        asset: Asset,
    },
    RemoveAsset {
        asset: AssetId,
    },

    /// Several commands applied as one. If any is rejected none is applied.
    Batch(Vec<Command>),
    /// Does nothing. The inverse of an empty batch.
    Noop,
}

impl Command {
    /// Collapse a list into one command: nothing, the single command, or a batch.
    pub fn batch(mut list: Vec<Command>) -> Command {
        match list.len() {
            0 => Command::Noop,
            1 => list.remove(0),
            _ => Command::Batch(list),
        }
    }

    pub fn is_noop(&self) -> bool {
        matches!(self, Command::Noop)
            || matches!(self, Command::Batch(b) if b.iter().all(Command::is_noop))
    }
}

/// Apply `command`. On success returns the command that undoes it. On failure the project
/// is exactly as it was.
pub fn apply(project: &mut Project, command: Command) -> Result<Command, ProjectError> {
    // Inserts claim their ids before the new item is validated. If the command is then
    // rejected nothing is left in the project, so the counter goes back too: a rejected
    // edit must leave no trace at all.
    let saved_next_id = project.next_id;
    let result = match command {
        Command::Batch(list) => apply_batch(project, list),
        other => apply_one(project, other),
    };
    if result.is_err() {
        project.next_id = saved_next_id;
    }
    result
}

fn apply_batch(project: &mut Project, list: Vec<Command>) -> Result<Command, ProjectError> {
    let mut inverses = Vec::with_capacity(list.len());
    for command in list {
        match apply_one(project, command) {
            Ok(inverse) => inverses.push(inverse),
            Err(error) => {
                // Roll back what was applied, newest first. The inverses were just produced
                // by this code, so failing to apply one is a bug, not bad input.
                for inverse in inverses.into_iter().rev() {
                    if let Err(e) = apply_one(project, inverse) {
                        tracing::error!(%e, "could not roll back part of a batch");
                    }
                }
                return Err(error);
            }
        }
    }
    inverses.reverse();
    Ok(Command::Batch(inverses))
}

fn not_found(id: u64) -> ProjectError {
    ProjectError::NotFound(id)
}

fn rejected(why: impl Into<String>) -> ProjectError {
    ProjectError::Rejected(why.into())
}

fn folder_mut(p: &mut Project, uid: FolderUid) -> Result<&mut Folder, ProjectError> {
    p.folder_mut(uid).ok_or_else(|| not_found(uid.0))
}

fn id_in_use(p: &Project, id: u64) -> bool {
    p.folders.iter().any(|f| {
        f.uid.0 == id
            || f.lanes.iter().any(|l| l.id.0 == id)
            || f.cue_defs.iter().any(|c| c.id.0 == id)
            || f.placements.iter().any(|c| c.id.0 == id)
            || f.audio_clips.iter().any(|c| c.id.0 == id)
            || f.markers.iter().any(|m| m.id.0 == id)
    })
}

/// Make sure ids introduced by a command are free and keep `next_id` above them.
fn claim_id(p: &mut Project, id: u64) -> Result<(), ProjectError> {
    if id_in_use(p, id) {
        return Err(rejected(format!("id {id} is already in use")));
    }
    p.next_id = p.next_id.max(id.saturating_add(1));
    Ok(())
}

fn check_index(at: Index, len: usize) -> Result<(), ProjectError> {
    if at > len {
        Err(rejected(format!(
            "position {at} is past the end of a list of {len}"
        )))
    } else {
        Ok(())
    }
}

/// Check one item against the whole project by validating a trial copy of the folder.
/// Cheap enough for the sizes involved (a folder, not the audio) and keeps the rules in one place.
fn check_folder_valid(p: &Project, uid: FolderUid) -> Result<(), ProjectError> {
    let report = validate(p);
    let mine: Vec<_> = report
        .0
        .into_iter()
        .filter(|prob| problem_concerns(p, uid, prob))
        .collect();
    if mine.is_empty() {
        Ok(())
    } else {
        Err(ProjectError::Invalid(hs_model::Report(mine)))
    }
}

/// Whether a problem is about this folder or about project-wide data. A pre-existing problem
/// elsewhere must not block an unrelated edit.
fn problem_concerns(p: &Project, uid: FolderUid, problem: &hs_model::Problem) -> bool {
    use hs_model::Problem as P;
    let Some(folder) = p.folder(uid) else {
        return true;
    };
    let cue_here = |id: &CueId| folder.cue_defs.iter().any(|c| &c.id == id);
    let at_here = |id: &PlacementId| folder.placements.iter().any(|c| &c.id == id);
    let clip_here = |id: &ClipId| folder.audio_clips.iter().any(|c| &c.id == id);
    match problem {
        P::UnknownLane { lane, .. } | P::WrongLaneKind { lane, .. } => {
            folder.lane(*lane).is_some()
                || folder.placements.iter().any(|c| c.lane == *lane)
                || folder.audio_clips.iter().any(|c| c.lane == *lane)
        }
        P::NegativeStart(at) | P::NegativeDuration(at) | P::EndOverflow(at) => at_here(at),
        P::UnknownCueDef { placement, .. } => at_here(placement),
        P::EmptyCurve(c)
        | P::EmptyTarget(c)
        | P::ChaseNeedsClipConnect(c)
        | P::ChaseDuration(c) => cue_here(c),
        P::BadAddress { cue, .. }
        | P::BadKeyframe { cue, .. }
        | P::BadMidi { cue, .. }
        | P::UnknownOutput { cue, .. } => cue_here(cue),
        P::UnknownAsset { clip, .. } | P::BadClip { clip, .. } => clip_here(clip),
        P::BadColor { owner, .. } => {
            owner == &format!("folder {}", uid.0)
                || folder
                    .cue_defs
                    .iter()
                    .any(|c| owner == &format!("cue {}", c.id.0))
        }
        P::NegativeOffset(u) | P::TooManyItems(u) => *u == uid,
        P::EmptyName(_)
        | P::NameTooLong(_)
        | P::BadFolderId(_)
        | P::DuplicateFolderId(_)
        | P::DuplicateId(_) => true,
        _ => false,
    }
}

fn apply_one(p: &mut Project, command: Command) -> Result<Command, ProjectError> {
    match command {
        Command::Noop => Ok(Command::Noop),
        Command::Batch(list) => apply_batch(p, list),

        // ---------------------------------------------------------- folders
        Command::InsertFolder { at, folder } => {
            check_index(at, p.folders.len())?;
            if p.folders.iter().any(|f| f.id == folder.id) {
                return Err(rejected(format!(
                    "a folder with the id {:?} already exists",
                    folder.id
                )));
            }
            let uid = folder.uid;
            let ids = folder_ids(&folder);
            // Every id in the incoming folder must be free, and unique within it.
            for (i, id) in ids.iter().enumerate() {
                if ids[..i].contains(id) {
                    return Err(rejected(format!("id {id} appears twice in the folder")));
                }
                if id_in_use(p, *id) {
                    return Err(rejected(format!("id {id} is already in use")));
                }
            }
            p.next_id = p
                .next_id
                .max(ids.iter().copied().max().unwrap_or(0).saturating_add(1));
            p.folders.insert(at, folder);
            if let Err(e) = check_folder_valid(p, uid) {
                p.folders.remove(at);
                return Err(e);
            }
            Ok(Command::RemoveFolder { uid })
        }
        Command::RemoveFolder { uid } => {
            let at = p
                .folders
                .iter()
                .position(|f| f.uid == uid)
                .ok_or_else(|| not_found(uid.0))?;
            let folder = p.folders.remove(at);
            Ok(Command::InsertFolder { at, folder })
        }
        Command::SetFolderMeta { uid, meta } => {
            if p.folders.iter().any(|f| f.uid != uid && f.id == meta.id) {
                return Err(rejected(format!(
                    "a folder with the id {:?} already exists",
                    meta.id
                )));
            }
            let f = folder_mut(p, uid)?;
            let before = f.meta();
            let backup = f.clone();
            f.id = meta.id;
            f.name = meta.name;
            f.offset = meta.offset;
            f.color = meta.color;
            if let Err(e) = check_folder_valid(p, uid) {
                if let Some(slot) = p.folder_mut(uid) {
                    *slot = backup;
                }
                return Err(e);
            }
            Ok(Command::SetFolderMeta { uid, meta: before })
        }
        Command::MoveFolder { uid, to } => {
            let from = p
                .folders
                .iter()
                .position(|f| f.uid == uid)
                .ok_or_else(|| not_found(uid.0))?;
            if to >= p.folders.len() {
                return Err(rejected(format!("position {to} is out of range")));
            }
            let folder = p.folders.remove(from);
            p.folders.insert(to, folder);
            Ok(Command::MoveFolder { uid, to: from })
        }

        // ------------------------------------------------------------ lanes
        Command::InsertLane { folder, at, lane } => {
            let len = folder_mut(p, folder)?.lanes.len();
            check_index(at, len)?;
            claim_id(p, lane.id.0)?;
            let id = lane.id;
            folder_mut(p, folder)?.lanes.insert(at, lane);
            Ok(Command::RemoveLane { folder, lane: id })
        }
        Command::RemoveLane { folder, lane } => {
            let f = folder_mut(p, folder)?;
            let at = f
                .lanes
                .iter()
                .position(|l| l.id == lane)
                .ok_or_else(|| not_found(lane.0))?;
            let removed = f.lanes.remove(at);
            // Take the lane's contents with it. Each item is remembered with its index in
            // the ORIGINAL list. Undo re-inserts them in increasing original order, so by
            // the time item k goes back in, every item that sat before it is already there
            // and its original index is exactly right.
            let mut undo = vec![Command::InsertLane {
                folder,
                at,
                lane: removed,
            }];

            // The lane's placements go with it. The cue *definitions* stay: a definition is
            // owned by the song, not by a lane, and may still be placed elsewhere.
            let (taken_cues, kept_cues): (Vec<_>, Vec<_>) = std::mem::take(&mut f.placements)
                .into_iter()
                .enumerate()
                .partition(|(_, c)| c.lane == lane);
            f.placements = kept_cues.into_iter().map(|(_, c)| c).collect();
            for (at, placement) in taken_cues {
                undo.push(Command::InsertPlacement {
                    folder,
                    at,
                    placement,
                });
            }

            let (taken_clips, kept_clips): (Vec<_>, Vec<_>) = std::mem::take(&mut f.audio_clips)
                .into_iter()
                .enumerate()
                .partition(|(_, c)| c.lane == lane);
            f.audio_clips = kept_clips.into_iter().map(|(_, c)| c).collect();
            for (at, clip) in taken_clips {
                undo.push(Command::InsertClip { folder, at, clip });
            }
            Ok(Command::Batch(undo))
        }
        Command::SetLane { folder, lane } => {
            let f = folder_mut(p, folder)?;
            let slot = f
                .lanes
                .iter_mut()
                .find(|l| l.id == lane.id)
                .ok_or_else(|| not_found(lane.id.0))?;
            if slot.kind != lane.kind
                && (f.placements.iter().any(|c| c.lane == lane.id)
                    || f.audio_clips.iter().any(|c| c.lane == lane.id))
            {
                return Err(rejected("a lane that holds items cannot change its kind"));
            }
            let slot = f
                .lanes
                .iter_mut()
                .find(|l| l.id == lane.id)
                .ok_or_else(|| not_found(lane.id.0))?;
            let before = std::mem::replace(slot, lane);
            Ok(Command::SetLane {
                folder,
                lane: before,
            })
        }

        // -------------------------------------------------- cue definitions
        Command::InsertCueDef { folder, at, cue } => {
            let len = folder_mut(p, folder)?.cue_defs.len();
            check_index(at, len)?;
            claim_id(p, cue.id.0)?;
            let id = cue.id;
            folder_mut(p, folder)?.cue_defs.insert(at, cue);
            if let Err(e) = check_folder_valid(p, folder) {
                folder_mut(p, folder)?.cue_defs.remove(at);
                return Err(e);
            }
            Ok(Command::RemoveCueDef { cue: id })
        }
        Command::RemoveCueDef { cue } => {
            // A definition is removed together with every placement of it, in every folder:
            // a placement that named it would otherwise be left dangling. Both halves are
            // captured so undo restores the exact arrangement.
            let mut undo = Vec::new();
            for f in &mut p.folders {
                let (taken, kept): (Vec<_>, Vec<_>) = std::mem::take(&mut f.placements)
                    .into_iter()
                    .enumerate()
                    .partition(|(_, at)| at.cue == cue);
                let uid = f.uid;
                f.placements = kept.into_iter().map(|(_, at)| at).collect();
                for (at, placement) in taken {
                    undo.push(Command::InsertPlacement {
                        folder: uid,
                        at,
                        placement,
                    });
                }
            }
            for f in &mut p.folders {
                if let Some(at) = f.cue_defs.iter().position(|c| c.id == cue) {
                    let removed = f.cue_defs.remove(at);
                    let uid = f.uid;
                    // Insert this FIRST so undo puts the definition back before the
                    // placements that name it: a placement checked against a missing
                    // definition would be refused.
                    undo.insert(
                        0,
                        Command::InsertCueDef {
                            folder: uid,
                            at,
                            cue: removed,
                        },
                    );
                    return Ok(Command::batch(undo));
                }
            }
            Err(not_found(cue.0))
        }
        Command::SetCueDef { cue } => {
            let uid = p
                .find_cue(cue.id)
                .map(|(f, _)| f.uid)
                .ok_or_else(|| not_found(cue.id.0))?;
            let f = folder_mut(p, uid)?;
            let slot = f
                .cue_defs
                .iter_mut()
                .find(|c| c.id == cue.id)
                .ok_or_else(|| not_found(cue.id.0))?;
            let before = std::mem::replace(slot, cue);
            let id = before.id;
            if let Err(e) = check_folder_valid(p, uid) {
                if let Some(slot) = folder_mut(p, uid)?.cue_defs.iter_mut().find(|c| c.id == id) {
                    *slot = before;
                }
                return Err(e);
            }
            Ok(Command::SetCueDef { cue: before })
        }

        // ---------------------------------------------------- cue placements
        Command::InsertPlacement {
            folder,
            at,
            placement,
        } => {
            let len = folder_mut(p, folder)?.placements.len();
            check_index(at, len)?;
            claim_id(p, placement.id.0)?;
            let id = placement.id;
            folder_mut(p, folder)?.placements.insert(at, placement);
            if let Err(e) = check_folder_valid(p, folder) {
                folder_mut(p, folder)?.placements.remove(at);
                return Err(e);
            }
            Ok(Command::RemovePlacement { placement: id })
        }
        Command::RemovePlacement { placement } => {
            for f in &mut p.folders {
                if let Some(at) = f.placements.iter().position(|c| c.id == placement) {
                    let removed = f.placements.remove(at);
                    return Ok(Command::InsertPlacement {
                        folder: f.uid,
                        at,
                        placement: removed,
                    });
                }
            }
            Err(not_found(placement.0))
        }
        Command::SetPlacement { placement } => {
            let uid = p
                .find_placement(placement.id)
                .map(|(f, _)| f.uid)
                .ok_or_else(|| not_found(placement.id.0))?;
            let f = folder_mut(p, uid)?;
            let slot = f
                .placements
                .iter_mut()
                .find(|c| c.id == placement.id)
                .ok_or_else(|| not_found(placement.id.0))?;
            let before = std::mem::replace(slot, placement);
            let id = before.id;
            if let Err(e) = check_folder_valid(p, uid) {
                if let Some(slot) = folder_mut(p, uid)?
                    .placements
                    .iter_mut()
                    .find(|c| c.id == id)
                {
                    *slot = before;
                }
                return Err(e);
            }
            Ok(Command::SetPlacement { placement: before })
        }

        // ------------------------------------------------------ audio clips
        Command::InsertClip { folder, at, clip } => {
            let len = folder_mut(p, folder)?.audio_clips.len();
            check_index(at, len)?;
            claim_id(p, clip.id.0)?;
            let id = clip.id;
            folder_mut(p, folder)?.audio_clips.insert(at, clip);
            if let Err(e) = check_folder_valid(p, folder) {
                folder_mut(p, folder)?.audio_clips.remove(at);
                return Err(e);
            }
            Ok(Command::RemoveClip { clip: id })
        }
        Command::RemoveClip { clip } => {
            for f in &mut p.folders {
                if let Some(at) = f.audio_clips.iter().position(|c| c.id == clip) {
                    let removed = f.audio_clips.remove(at);
                    return Ok(Command::InsertClip {
                        folder: f.uid,
                        at,
                        clip: removed,
                    });
                }
            }
            Err(not_found(clip.0))
        }
        Command::SetClip { clip } => {
            let uid = p
                .folders
                .iter()
                .find(|f| f.audio_clips.iter().any(|c| c.id == clip.id))
                .map(|f| f.uid)
                .ok_or_else(|| not_found(clip.id.0))?;
            let f = folder_mut(p, uid)?;
            let slot = f
                .audio_clips
                .iter_mut()
                .find(|c| c.id == clip.id)
                .ok_or_else(|| not_found(clip.id.0))?;
            let before = std::mem::replace(slot, clip);
            let id = before.id;
            if let Err(e) = check_folder_valid(p, uid) {
                if let Some(slot) = folder_mut(p, uid)?
                    .audio_clips
                    .iter_mut()
                    .find(|c| c.id == id)
                {
                    *slot = before;
                }
                return Err(e);
            }
            Ok(Command::SetClip { clip: before })
        }

        // ---------------------------------------------------------- markers
        Command::InsertMarker { folder, at, marker } => {
            let len = folder_mut(p, folder)?.markers.len();
            check_index(at, len)?;
            claim_id(p, marker.id.0)?;
            let id = marker.id;
            folder_mut(p, folder)?.markers.insert(at, marker);
            Ok(Command::RemoveMarker { marker: id })
        }
        Command::RemoveMarker { marker } => {
            for f in &mut p.folders {
                if let Some(at) = f.markers.iter().position(|m| m.id == marker) {
                    let removed = f.markers.remove(at);
                    return Ok(Command::InsertMarker {
                        folder: f.uid,
                        at,
                        marker: removed,
                    });
                }
            }
            Err(not_found(marker.0))
        }
        Command::SetMarker { marker } => {
            for f in &mut p.folders {
                if let Some(slot) = f.markers.iter_mut().find(|m| m.id == marker.id) {
                    let before = std::mem::replace(slot, marker);
                    return Ok(Command::SetMarker { marker: before });
                }
            }
            Err(not_found(marker.id.0))
        }

        // --------------------------------------------------- settings, assets
        Command::SetSettings { settings } => {
            let before = p.settings();
            let backup = p.clone();
            p.set_settings(settings);
            let report = validate(p);
            let outputs_problem = report.0.iter().any(|prob| {
                !matches!(prob, hs_model::Problem::NextIdTooLow { .. }) && is_settings_problem(prob)
            });
            if outputs_problem {
                let report =
                    hs_model::Report(report.0.into_iter().filter(is_settings_problem).collect());
                *p = backup;
                return Err(ProjectError::Invalid(report));
            }
            Ok(Command::SetSettings { settings: before })
        }
        Command::AddAsset { asset } => {
            if p.assets.iter().any(|a| a.id == asset.id) {
                return Err(rejected("this audio file is already in the project"));
            }
            if !asset.id.is_well_formed() {
                return Err(rejected("asset id is not a SHA-256 digest"));
            }
            let id = asset.id.clone();
            p.assets.push(asset);
            Ok(Command::RemoveAsset { asset: id })
        }
        Command::RemoveAsset { asset } => {
            // Deleting a file deletes every clip using it, in every song: leaving a clip
            // that names a missing file would be an invalid project. The UI asks for
            // confirmation before sending this, because it can touch several songs at once.
            let at = p
                .assets
                .iter()
                .position(|a| a.id == asset)
                .ok_or_else(|| not_found(0))?;
            let mut undo = Vec::new();
            for f in &mut p.folders {
                let (taken, kept): (Vec<_>, Vec<_>) = std::mem::take(&mut f.audio_clips)
                    .into_iter()
                    .enumerate()
                    .partition(|(_, c)| c.asset == asset);
                let uid = f.uid;
                f.audio_clips = kept.into_iter().map(|(_, c)| c).collect();
                for (at, clip) in taken {
                    undo.push(Command::InsertClip {
                        folder: uid,
                        at,
                        clip,
                    });
                }
            }
            let removed = p.assets.remove(at);
            // The asset goes back FIRST: the clips that follow name it.
            undo.insert(0, Command::AddAsset { asset: removed });
            Ok(Command::batch(undo))
        }
    }
}

fn is_settings_problem(p: &hs_model::Problem) -> bool {
    use hs_model::Problem as P;
    matches!(
        p,
        P::DuplicateOutputId(_)
            | P::BadOutput { .. }
            | P::BadSetting { .. }
            | P::UnknownOutput { .. }
    )
}

fn folder_ids(f: &Folder) -> Vec<u64> {
    let mut ids = vec![f.uid.0];
    ids.extend(f.lanes.iter().map(|l| l.id.0));
    ids.extend(f.cue_defs.iter().map(|c| c.id.0));
    ids.extend(f.placements.iter().map(|p| p.id.0));
    ids.extend(f.audio_clips.iter().map(|c| c.id.0));
    ids.extend(f.markers.iter().map(|m| m.id.0));
    ids
}

/// Shift every placement of the given definitions by `delta`, as a batch of `SetPlacement`.
///
/// Placements that would start before 0 are clamped to 0 (so a group moved left keeps its
/// relative order, compressed at the wall, rather than failing).
pub fn shift_cues(project: &Project, ids: &[CueId], delta: ShowTime) -> Command {
    let mut out = Vec::new();
    for folder in &project.folders {
        for at in &folder.placements {
            if !ids.contains(&at.cue) {
                continue;
            }
            let start = (at.start + delta).max(ShowTime::ZERO);
            if start != at.start {
                let mut moved = at.clone();
                moved.start = start;
                out.push(Command::SetPlacement { placement: moved });
            }
        }
    }
    Command::batch(out)
}

/// Shift every placement with the given placement ids by `delta`.
///
/// This is the one the timeline uses: an operator selects rows, not definitions.
pub fn shift_placements(project: &Project, ids: &[PlacementId], delta: ShowTime) -> Command {
    let mut out = Vec::new();
    for id in ids {
        if let Some(at) = project.placement(*id) {
            let start = (at.start + delta).max(ShowTime::ZERO);
            if start != at.start {
                let mut moved = at.clone();
                moved.start = start;
                out.push(Command::SetPlacement { placement: moved });
            }
        }
    }
    Command::batch(out)
}
