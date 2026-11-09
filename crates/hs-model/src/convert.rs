//! Turn a folder of the model into what the scheduler needs.

use hs_osc::{OutputId, Target};
use hs_sched::{
    ChaseSpec, CompileError, CompiledShow, CueBody, CueId as SchedCueId, CueSpec,
    Interp as SchedInterp, Keyframe as SchedKeyframe, OutputLead, SchedConfig,
};
use hs_timecode::ShowTime;

use crate::ids::FolderUid;
use crate::model::{Cue, CueMode, CueTarget, Folder, Interp, Project, SchedSettings};

fn ms(v: u32) -> ShowTime {
    ShowTime::from_millis(i64::from(v))
}

/// Scheduler settings plus the enabled outputs' lead times.
pub fn sched_config(project: &Project) -> SchedConfig {
    let s: &SchedSettings = &project.sched;
    SchedConfig {
        prefire: ms(s.prefire_ms),
        catch_up: ms(s.catch_up_ms),
        max_late: ms(s.max_late_ms),
        strict_tol: ms(s.strict_tol_ms),
        lookahead: ms(s.lookahead_ms),
        float_hz: s.float_hz,
        float_epsilon: s.float_epsilon,
        release_pianos_on_stop: s.release_pianos_on_stop,
        position_template: s.position_template.clone(),
        outputs: project
            .outputs
            .iter()
            .filter(|o| o.enabled)
            .map(|o| OutputLead {
                id: OutputId::new(o.id.clone()),
                lead: ShowTime::from_millis(i64::from(o.latency_offset_ms)),
            })
            .collect(),
    }
}

/// One cue as the scheduler sees it. Cue times are already on the folder's own timeline.
/// The folder `offset` only changes how that timeline is labelled in the UI (and matched
/// against LTC), so nothing is added here.
pub fn cue_spec(cue: &Cue) -> CueSpec {
    let body = match &cue.mode {
        CueMode::Trigger { args, chase } => CueBody::Trigger {
            args: args.clone(),
            chase: chase.map(|c| ChaseSpec {
                video_duration: c.video_duration,
            }),
        },
        CueMode::Piano { on, off } => CueBody::Piano {
            on: on.clone(),
            off: off.clone(),
        },
        CueMode::Float { keys, interp } => CueBody::Float {
            keys: keys
                .iter()
                .map(|k| SchedKeyframe {
                    at: k.at,
                    value: k.value,
                })
                .collect(),
            interp: match interp {
                Interp::Linear => SchedInterp::Linear,
                Interp::Hold => SchedInterp::Hold,
                Interp::Ease => SchedInterp::Ease,
            },
        },
    };
    CueSpec {
        id: SchedCueId(cue.id.0),
        start: cue.start,
        dur: cue.dur,
        muted: cue.muted,
        address: cue.address.clone(),
        target: match &cue.target {
            CueTarget::All => Target::All,
            CueTarget::Only(ids) => Target::Only(ids.iter().cloned().map(OutputId::new).collect()),
        },
        body,
    }
}

/// Compile a folder. `revision` must change whenever the project changes.
pub fn compile_folder(folder: &Folder, revision: u64) -> Result<CompiledShow, CompileError> {
    CompiledShow::compile(
        folder.uid.0,
        revision,
        folder.cues.iter().map(cue_spec).collect(),
    )
}

/// Compile the folder with the given uid, or `None` if there is no such folder.
pub fn compile_project_folder(
    project: &Project,
    uid: FolderUid,
    revision: u64,
) -> Option<Result<CompiledShow, CompileError>> {
    project.folder(uid).map(|f| compile_folder(f, revision))
}
