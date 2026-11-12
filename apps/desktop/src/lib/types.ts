/**
 * The shapes the Rust core sends the UI.
 *
 * These mirror the `serde` types in `apps/desktop/src-tauri/src/view.rs` and
 * `state.rs`. They are written by hand because the two sides are separate crates; the Rust
 * test `a_snapshot_serialises_to_the_shape_the_frontend_reads` is the other half of the
 * contract, so a rename on either side shows up as a failure rather than a blank panel.
 */

import type { FpsId } from './fps';

export type PlayState = 'stopped' | 'playing' | 'paused';

/** Positions in nanoseconds, as strings: a JS number loses precision past 104 days. */
export type Nanos = string;

export interface LaneView {
  id: number;
  name: string;
  kind: 'video' | 'audio' | 'rec' | 'note';
  locked: boolean;
  height: number;
}

export interface KeyView {
  at: Nanos;
  value: number;
}

export type CueModeName = 'trigger' | 'piano' | 'float';

export interface MidiBindingView {
  channel: number;
  kind: 'note' | 'cc';
  number: number;
}

export type CueTarget = 'all' | { only: string[] };

export interface CueView {
  /** The placement's id: what a row on the timeline selects and drags. */
  id: number;
  /** The definition this row places. Two rows may share it. */
  cue: number;
  /** How many rows of this song place the same definition, counting this one. */
  uses: number;
  lane: number;
  name: string;
  start: Nanos;
  dur: Nanos;
  muted: boolean;
  address: string;
  target: CueTarget;
  mode: CueModeName;
  /** The argument the cue sends, as loose JSON (`1`, `0.5`, `"text"`). */
  args?: unknown[];
  color: string;
  note: string;
  /** Float curve points, only for Float cues. */
  keys?: KeyView[];
  /** Video length for SMPTE chase, only for Trigger cues. */
  chase?: Nanos;
  midi?: MidiBindingView;
  /** Interpolation of a Float curve. */
  interp?: 'linear' | 'hold' | 'ease';
}

export interface ClipView {
  id: number;
  lane: number;
  asset: string;
  name: string;
  start: Nanos;
  trimIn: Nanos;
  trimOut: Nanos | null;
  gainDb: number;
  fadeIn: Nanos;
  fadeOut: Nanos;
}

export interface FolderView {
  uid: number;
  id: string;
  name: string;
  offset: Nanos;
  color: string;
  lanes: LaneView[];
  /** One row per placement: what the timeline draws. */
  cues: CueView[];
  /** The song's cue definitions, each once, with how many rows place it. */
  cueDefs: CueDefView[];
  clips: ClipView[];
}

/** A cue definition: the reusable half of a cue, with no position. */
export interface CueDefView {
  id: number;
  name: string;
  /** How many times this cue is placed on the song's timeline. */
  uses: number;
  address: string;
  target: CueTarget;
  mode: CueModeName;
  args?: unknown[];
  color: string;
  note: string;
  keys?: KeyView[];
  chase?: Nanos;
  midi?: MidiBindingView;
  interp?: 'linear' | 'hold' | 'ease';
}

/**
 * One song as the sidebar's song list shows it.
 *
 * It carries the song's cue definitions, so the sidebar can list every song's cues without the
 * song being the one open on the timeline. The list is rebuilt only when the document changes,
 * so this costs nothing per tick.
 */
export interface FolderSummary {
  uid: number;
  id: string;
  name: string;
  color: string;
  /** The song's timecode offset. */
  offset: Nanos;
  /** How many rows the song has on its timeline. */
  rows: number;
  cueDefs: CueDefView[];
}

/** What the engine reports about the transport, for interpolation. */
export interface TransportAnchor {
  /** Monotonic clock reading, in nanoseconds since the app started. */
  mono: Nanos;
  /** Show position at that moment. */
  show: Nanos;
}

export interface TransportView {
  state: PlayState;
  seq: number;
  anchor: TransportAnchor;
  folderUid: number | null;
}

export type LtcState = 'none' | 'no_signal' | 'freewheel' | 'locked';

export interface ResolumeStatus {
  alive: number;
  known: number;
}

export interface AudioStatus {
  device: string;
  ok: boolean;
  error?: string;
}

export interface StatusView {
  resolume: ResolumeStatus;
  ltc: LtcState;
  audio: AudioStatus;
  backup: 'off' | 'following' | 'active' | 'conflict';
  dirty: boolean;
}

export interface OutputView {
  id: string;
  name: string;
  host: string;
  port: number;
  enabled: boolean;
  state: 'ready' | 'disabled' | 'unavailable';
  error?: string;
  sent: number;
  errors: number;
}

export interface LearnTargetView {
  cueId?: number;
  transport?: string;
}

export interface MidiPanel {
  inputs: string[];
  outputs: string[];
  input: string | null;
  open: boolean;
  error?: string;
  learning?: LearnTargetView;
}

export interface LearnedView {
  address: string;
  hits: number;
  /** The last arguments, as a short label. */
  args: string;
  /** The same arguments in OSC form, so picking an address also picks its values. */
  values: unknown[];
}

export interface OscPanel {
  bind: string;
  running: boolean;
  learning: boolean;
  error?: string;
  received: number;
  learned: LearnedView[];
}

export interface AssetView {
  id: string;
  name: string;
  ext: string;
  duration: Nanos;
  /** Size of the stored file, in bytes. The UI formats it. */
  bytes: number;
  /** How many songs place a clip of this file. */
  songs: number;
}

/**
 * The audition row under the music list.
 *
 * Auditioning is not part of the show: this describes the monitor, never the transport.
 */
export interface AuditionView {
  asset?: string;
  playing: boolean;
  looping: boolean;
  speed: number;
  position: Nanos;
  length: Nanos;
  error?: string;
}

export interface RemoteView {
  enabled: boolean;
  port: number;
  /** The address a phone should open. Empty when no interface was found. */
  url: string;
  /** Whether the server is listening, as opposed to configured. */
  running: boolean;
  /** Open sockets: is the tablet actually connected? */
  clients: number;
  /** The mDNS name, when it is advertised. */
  mdns?: string;
  error?: string;
  /** A PIN that is not 4 to 6 digits is ignored, and this says why. */
  warning?: string;
  pinRequired: boolean;
}

export interface LanPeerView {
  node: string;
  name: string;
  role: string;
  priority: number;
  term: number;
  silenceMs: number;
  playing: boolean;
}

/** The backup/takeover state. */
export interface LanView {
  enabled: boolean;
  role: 'main' | 'backup';
  running: boolean;
  /** Whether this machine may send OSC right now. */
  maySend: boolean;
  decision: string;
  term: number;
  holder?: string;
  takenOver: boolean;
  projectDiffers: boolean;
  peers: LanPeerView[];
  error?: string;
}

export interface AutomationView {
  autoTrigger: boolean;
  ltcEnabled: boolean;
  ltcOffset: Nanos;
  ltcDevice: string | null;
  ltcChannel: number;
  ltcOpen: boolean;
  ltcFrames: number;
  /** Whether MIDI REC is taking events. */
  recording: boolean;
}

/** Everything that is not the show or the transport: the panels and their lists. */
export interface Panel {
  outputs: OutputView[];
  audition: AuditionView;
  midi: MidiPanel;
  osc: OscPanel;
  automation: AutomationView;
  remote: RemoteView;
  lan: LanView;
  assets: AssetView[];
  /** Configuration problems, already worded by the core. */
  problems: string[];
  backup: 'off' | 'active';
  autosaves: string[];
}

/** One waveform level: `bucketFrames` samples per bar, and the min/max of each bar. */
export interface PeaksLevel {
  bucketFrames: number;
  min: number[];
  max: number[];
}

export interface PeaksPayload {
  asset: string;
  rate: number;
  frames: number;
  duration: Nanos;
  /** Coarsest first, finest last. */
  levels: PeaksLevel[];
}

/** The whole UI state at one moment. */
export interface Snapshot {
  /** Increases with every snapshot; a gap means something was missed. */
  revision: number;
  projectName: string;
  fps: FpsId;
  folder: FolderView | null;
  folders: FolderSummary[];
  transport: TransportView;
  status: StatusView;
  /** Length of the current folder, for the "remaining" clock. */
  folderEnd: Nanos;
  /** Next cue after the playhead, for the countdown. */
  nextCue: { id: number; name: string; start: Nanos } | null;
  panel: Panel;
}

/**
 * What the core pushes: only the parts that changed.
 *
 * A 5 000 cue folder is about a megabyte of JSON, and sending it thirty times a second would
 * cost more than drawing it. The folder is therefore sent only on the tick after an edit;
 * `folderChanged` is what distinguishes "unchanged" from "the folder is now empty".
 *
 * `nextCue` is `null` twice over: absent means unchanged, present-and-null means there is no
 * next cue. That is why it is typed as a nested optional.
 */
export interface Delta {
  revision: number;
  folderChanged: boolean;
  folder?: FolderView | null;
  folders?: Snapshot['folders'];
  projectName?: string;
  fps?: FpsId;
  transport?: TransportView;
  status?: StatusView;
  folderEnd?: Nanos;
  nextCue?: Snapshot['nextCue'];
  panel?: Panel;
}

/** What the core reports after a command. */
export interface CommandResult {
  ok: boolean;
  error?: string;
  path?: string;
  /** A short confirmation for a command that succeeded without touching a file. */
  message?: string;
}

/** Everything the inspector can change about one cue, sent back whole. */
export interface IncomingCue {
  id: number;
  lane: number;
  name: string;
  start: Nanos;
  dur: Nanos;
  muted: boolean;
  address: string;
  mode: CueModeName;
  /** The argument the cue sends, as loose JSON (`1`, `0.5`, `"text"`). */
  args?: unknown[];
  color: string;
  note: string;
  chase?: Nanos;
  keys?: KeyView[];
  interp?: 'linear' | 'hold' | 'ease';
  midi?: MidiBindingView;
  target?: CueTarget;
}

/** Commands the UI sends to the core. */
export type Command =
  | { kind: 'play' }
  | { kind: 'pause' }
  | { kind: 'stop' }
  | { kind: 'seek'; position: Nanos }
  | { kind: 'nudge'; frames: number }
  | { kind: 'select_folder'; uid: number }
  | { kind: 'set_cue'; cue: IncomingCue }
  | { kind: 'delete_cues'; ids: number[] }
  | { kind: 'duplicate_cues'; ids: number[] }
  | { kind: 'add_cue'; lane: number; start: Nanos; dur: Nanos }
  | {
      kind: 'place_cue';
      cue: number;
      folder?: number;
      lane: number;
      start: Nanos;
      dur: Nanos;
    }
  | { kind: 'delete_cue_defs'; ids: number[] }
  | { kind: 'set_folder_color'; uid: number; color: string }
  | { kind: 'set_folder_name'; uid: number; name: string }
  | { kind: 'split_cues'; ids: number[]; at: Nanos }
  | { kind: 'move_cue_in_list'; id: number; before: number | null }
  | { kind: 'set_auto_trigger'; on: boolean }
  | { kind: 'set_ltc'; on: boolean }
  | { kind: 'set_ltc_device'; device: string | null }
  | { kind: 'set_ltc_channel'; channel: number }
  | { kind: 'set_fps'; fps: FpsId }
  | { kind: 'set_folder_offset'; uid: number; offset: Nanos }
  | { kind: 'learn_start'; cueId: number | null; transport: string | null }
  | { kind: 'learn_cancel' }
  | { kind: 'pick_learned'; cueId: number; address: string; args: unknown[] }
  | { kind: 'undo' }
  | { kind: 'redo' }
  | { kind: 'save'; path?: string }
  | { kind: 'open'; path: string }
  | { kind: 'recover' }
  | { kind: 'new_project' }
  | { kind: 'start_rec' }
  | { kind: 'stop_rec' }
  | { kind: 'import_audio'; path: string }
  | { kind: 'remove_asset'; id: string }
  | { kind: 'add_clip'; asset: string; lane: number; start: Nanos }
  | { kind: 'set_output'; id: string; host?: string; port?: number; enabled?: boolean }
  | { kind: 'add_output' }
  | { kind: 'remove_output'; id: string }
  | { kind: 'retry_osc' }
  | { kind: 'set_osc_port'; port: number }
  | { kind: 'set_midi_input'; name: string | null }
  | { kind: 'set_project_name'; name: string }
  | { kind: 'clear_midi'; cueId: number }
  | { kind: 'next_cue' }
  | { kind: 'fire_cue'; cue: number }
  | { kind: 'set_remote'; enabled: boolean; port?: number; pin?: string | null }
  | {
      kind: 'set_lan';
      enabled: boolean;
      role?: 'main' | 'backup';
      name?: string;
      group?: string;
      priority?: number;
      takeoverMs?: number;
      followMain?: boolean;
    }
  | { kind: 'claim_show' }
  | { kind: 'add_lane'; laneKind: 'video' | 'audio' | 'rec' | 'note' }
  | { kind: 'remove_lane'; lane: number }
  | { kind: 'set_lane_lock'; lane: number; locked: boolean }
  | { kind: 'add_folder'; name: string | null }
  | { kind: 'remove_folder'; uid: number }
  | { kind: 'audition_play'; asset: string }
  | { kind: 'audition_pause' }
  | { kind: 'audition_stop' }
  | { kind: 'audition_loop'; on: boolean }
  | { kind: 'audition_speed'; speed: number }
  | { kind: 'send_osc'; address: string; args: unknown[] };

export const EMPTY_PANEL: Panel = {
  outputs: [],
  audition: {
    playing: false,
    looping: false,
    speed: 1,
    position: '0',
    length: '0',
  },
  midi: { inputs: [], outputs: [], input: null, open: false },
  osc: { bind: '', running: false, learning: false, received: 0, learned: [] },
  automation: {
    autoTrigger: true,
    ltcEnabled: false,
    ltcOffset: '0',
    ltcDevice: null,
    ltcChannel: 0,
    ltcOpen: false,
    ltcFrames: 0,
    recording: false,
  },
  remote: {
    enabled: false,
    port: 4040,
    url: '',
    running: false,
    clients: 0,
    pinRequired: false,
  },
  lan: {
    enabled: false,
    role: 'main',
    running: false,
    maySend: true,
    decision: 'active',
    term: 1,
    takenOver: false,
    projectDiffers: false,
    peers: [],
  },
  assets: [],
  problems: [],
  backup: 'off',
  autosaves: [],
};

export const EMPTY_SNAPSHOT: Snapshot = {
  revision: 0,
  projectName: '',
  fps: '25',
  folder: null,
  folders: [],
  transport: { state: 'stopped', seq: 0, anchor: { mono: '0', show: '0' }, folderUid: null },
  status: {
    resolume: { alive: 0, known: 0 },
    ltc: 'none',
    audio: { device: '', ok: false },
    backup: 'off',
    dirty: false,
  },
  folderEnd: '0',
  nextCue: null,
  panel: EMPTY_PANEL,
};
