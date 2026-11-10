/**
 * Cue list helpers shared by the sidebar, the timeline and the inspector.
 *
 * A cue comes from the core with everything the UI needs; these functions only sort, look
 * up, and turn an edit back into the shape the core accepts.
 */

import { timeOfFrame, timecodeToNanos } from './timecode';
import type { Fps } from './fps';
import type { CueView, FolderView, IncomingCue, KeyView, Nanos } from './types';

/** Cues in the order they start, which is the order a cue list is read in. */
export function sortedCues(folder: FolderView | null): CueView[] {
  return (folder?.cues ?? []).slice().sort((a, b) => {
    const delta = BigInt(a.start) - BigInt(b.start);
    if (delta !== 0n) return delta < 0n ? -1 : 1;
    return a.id - b.id;
  });
}

export function cueById(folder: FolderView | null, id: number | null): CueView | null {
  if (id === null) return null;
  return folder?.cues.find((c) => c.id === id) ?? null;
}

/** Every cue between two positions, used by "select all in view" style actions. */
export function cuesBetween(folder: FolderView | null, from: bigint, to: bigint): CueView[] {
  return (folder?.cues ?? []).filter((c) => {
    const start = BigInt(c.start);
    const end = start + BigInt(c.dur);
    return start < to && end > from;
  });
}

/** Turn a cue back into the shape the core takes, with optional overrides. */
export function toIncoming(cue: CueView, changes: Partial<CueView> = {}): IncomingCue {
  const merged: CueView = { ...cue, ...changes };
  return {
    id: merged.id,
    lane: merged.lane,
    name: merged.name,
    start: merged.start,
    dur: merged.dur,
    muted: merged.muted,
    address: merged.address,
    mode: merged.mode,
    ...(merged.args && merged.args.length > 0 ? { args: merged.args } : {}),
    color: merged.color,
    note: merged.note,
    ...(merged.chase ? { chase: merged.chase } : {}),
    ...(merged.keys ? { keys: merged.keys } : {}),
    ...(merged.interp ? { interp: merged.interp } : {}),
    ...(merged.midi ? { midi: merged.midi } : {}),
    ...(merged.target ? { target: merged.target } : {}),
  };
}

/** Sort keyframes and keep the first and last inside the cue. */
export function normaliseKeys(keys: KeyView[], dur: Nanos): KeyView[] {
  const end = BigInt(dur);
  return keys
    .map((k) => {
      const at = BigInt(k.at);
      const clamped = at < 0n ? 0n : at > end ? end : at;
      return { at: clamped.toString(), value: Math.min(1, Math.max(0, k.value)) };
    })
    .sort((a, b) => (BigInt(a.at) < BigInt(b.at) ? -1 : 1));
}

/**
 * Parse a timecode typed into a field. Empty input means "off" for the optional fields, and
 * an unparseable string is refused rather than silently turned into zero.
 */
export function parseField(text: string, fps: Fps): bigint | null {
  const trimmed = text.trim();
  if (!trimmed) return null;
  return timecodeToNanos(trimmed, fps);
}

/** The default length of a new cue: one second, on the frame grid. */
export function defaultDuration(fps: Fps): bigint {
  return timeOfFrame(fps.nominal, fps) - timeOfFrame(0, fps);
}

/** True when the cue's address is something the core would accept. */
export function looksLikeAddress(address: string): boolean {
  return /^\/[^\s#*,?\[\]{}]*$/.test(address);
}
