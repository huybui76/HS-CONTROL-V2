/**
 * Timeline geometry: the maths that turns show time into pixels and back.
 *
 * Everything here is pure and unit tested. The canvas renderer and the pointer handlers both
 * use it, so a click lands on the cue the user sees rather than on the one the maths thinks
 * is there.
 *
 * Coordinates:
 *   - `x` is a pixel offset inside the lane area (folders starting after the gutter).
 *   - show time is nanoseconds since the start of the folder, as a `bigint`.
 */

import type { Fps } from './fps';
import { frameOf, snapToFrame, timeOfFrame } from './timecode';
import type { CueView, FolderView, LaneView } from './types';

/** How the view is zoomed and scrolled. */
export interface Viewport {
  /** Show nanoseconds at the left edge of the lane area. */
  start: bigint;
  /** Nanoseconds per pixel. Larger means more zoomed out. */
  nsPerPixel: number;
  /** Width of the lane area in CSS pixels. */
  width: number;
}

export interface Rect {
  x: number;
  y: number;
  w: number;
  h: number;
}

/**
 * Height of the ruler band above the lanes, in CSS pixels.
 *
 * The ruler used to be painted over the top lane, so the first lane's cues fought with the
 * timecodes for the same pixels. Giving it its own band keeps the two apart.
 */
export const RULER_HEIGHT = 26;

/**
 * Display order of the lane kinds: video on top, audio in the middle, the recorder at the
 * bottom, notes last. `index` still refers to the position in `folder.lanes`, so commands
 * keep addressing the lane the model knows.
 */
const KIND_RANK: Record<string, number> = { video: 0, audio: 1, rec: 2, note: 3 };

/** Vertical layout: the ruler band, then one row per lane. */
export interface Layout {
  /** Lane index (into `folder.lanes`) at each y range. */
  rows: { lane: LaneView; index: number; y: number; h: number }[];
  /** Height of the ruler band; the rows start below it. */
  header: number;
  /** Total height, header included. */
  height: number;
}

/**
 * Lay the lanes out below the ruler, ordered video → audio → recorder.
 *
 * The order is applied here rather than only when a lane is added, so a folder saved before
 * the rule existed still shows its video lanes on top. Sorting is stable, so lanes of the same
 * kind keep the order the operator put them in.
 */
export function layoutLanes(folder: FolderView | null, laneHeightDefault = 48): Layout {
  if (!folder) return { rows: [], header: RULER_HEIGHT, height: RULER_HEIGHT };
  const ordered = folder.lanes
    .map((lane, index) => ({ lane, index }))
    .sort((a, b) => (KIND_RANK[a.lane.kind] ?? 9) - (KIND_RANK[b.lane.kind] ?? 9));
  let y = RULER_HEIGHT;
  const rows = ordered.map(({ lane, index }) => {
    const h = lane.height > 0 ? lane.height : laneHeightDefault;
    const row = { lane, index, y, h };
    y += h;
    return row;
  });
  return { rows, header: RULER_HEIGHT, height: y };
}

/** Show time at a pixel. */
export function timeAtX(viewport: Viewport, x: number): bigint {
  const ns = viewport.start + BigInt(Math.round(x * viewport.nsPerPixel));
  return ns < 0n ? 0n : ns;
}

/** Pixel for a show time. Can be negative or past the width; callers clip. */
export function xAtTime(viewport: Viewport, ns: bigint): number {
  return Number(ns - viewport.start) / viewport.nsPerPixel;
}

/** The visible span. */
export function visibleRange(viewport: Viewport): { from: bigint; to: bigint } {
  return { from: viewport.start, to: timeAtX(viewport, viewport.width) };
}

/** Which row contains a y offset, or -1. */
export function laneAtY(layout: Layout, y: number): number {
  const row = rowAtY(layout, y);
  return row ? row.index : -1;
}

/**
 * The row containing a y offset, or null.
 *
 * Rows are ordered video → audio → recorder, so a row's position in `layout.rows` is not its
 * position in `folder.lanes`. Callers that need the lane itself must take the row from here
 * rather than using `laneAtY` as an index into `rows`.
 */
export function rowAtY(layout: Layout, y: number): Layout['rows'][number] | null {
  for (const row of layout.rows) {
    if (y >= row.y && y < row.y + row.h) return row;
  }
  return null;
}

/** A cue's rectangle in the lane area, or `null` if it is entirely off screen. */
export function cueRect(viewport: Viewport, layout: Layout, cue: CueView): Rect | null {
  const row = layout.rows.find((r) => r.lane.id === cue.lane);
  if (!row) return null;
  const x0 = xAtTime(viewport, BigInt(cue.start));
  const x1 = xAtTime(viewport, BigInt(cue.start) + BigInt(cue.dur));
  if (x1 < 0 || x0 > viewport.width) return null;
  // A cue shorter than a few pixels is still drawn wide enough to see and to grab.
  const w = Math.max(MIN_CUE_PX, x1 - x0);
  return { x: x0, y: row.y + CUE_INSET, w, h: row.h - CUE_INSET * 2 };
}

export const MIN_CUE_PX = 4;
export const CUE_INSET = 3;
/** How close to an edge a pointer counts as a resize handle. */
export const RESIZE_HANDLE_PX = 6;

export type HitKind = 'body' | 'start' | 'end';

export interface Hit {
  cueId: number;
  kind: HitKind;
}

/** What is under a point in the lane area. */
export function hitTest(
  viewport: Viewport,
  layout: Layout,
  cues: CueView[],
  x: number,
  y: number,
): Hit | null {
  const row = rowAtY(layout, y);
  if (!row) return null;
  const laneId = row.lane.id;
  // Iterate newest-first so a cue drawn on top wins, as it does visually.
  for (let i = cues.length - 1; i >= 0; i--) {
    const cue = cues[i]!;
    if (cue.lane !== laneId) continue;
    const r = cueRect(viewport, layout, cue);
    if (!r) continue;
    if (x < r.x - RESIZE_HANDLE_PX || x > r.x + r.w + RESIZE_HANDLE_PX) continue;
    if (y < r.y || y > r.y + r.h) continue;
    if (x <= r.x + RESIZE_HANDLE_PX) return { cueId: cue.id, kind: 'start' };
    if (x >= r.x + r.w - RESIZE_HANDLE_PX) return { cueId: cue.id, kind: 'end' };
    return { cueId: cue.id, kind: 'body' };
  }
  return null;
}

/** A duration in nanoseconds for an audio clip, using its trim points. */
export function clipDuration(clip: FolderView['clips'][number], fallback: bigint): bigint {
  const out = clip.trimOut === null ? fallback : BigInt(clip.trimOut);
  return out > BigInt(clip.trimIn) ? out - BigInt(clip.trimIn) : 0n;
}

/** A clip's rectangle, for drawing and for the "where did I drop it" question. */
export function clipRect(
  viewport: Viewport,
  layout: Layout,
  clip: FolderView['clips'][number],
  fallback: bigint,
): Rect | null {
  const row = layout.rows.find((r) => r.lane.id === clip.lane);
  if (!row) return null;
  const x0 = xAtTime(viewport, BigInt(clip.start));
  const x1 = xAtTime(viewport, BigInt(clip.start) + clipDuration(clip, fallback));
  if (x1 < 0 || x0 > viewport.width) return null;
  return { x: x0, y: row.y + CUE_INSET, w: Math.max(MIN_CUE_PX, x1 - x0), h: row.h - CUE_INSET * 2 };
}

/**
 * The keyframe under a point, if any. Keyframes are only grabbable when their cue is
 * selected, so a body drag on a Float cue still moves the cue.
 */
export function keyframeAt(
  rect: Rect,
  cue: CueView,
  x: number,
  y: number,
  radius = 6,
): number | null {
  const points = curvePoints({ start: 0n, nsPerPixel: 1, width: 0 }, rect, cue);
  for (let i = 0; i < points.length; i++) {
    const p = points[i]!;
    if (Math.abs(p.x - x) <= radius && Math.abs(p.y - y) <= radius) return i;
  }
  return null;
}

/**
 * Move a keyframe to follow the pointer. The time is clamped inside the cue and snapped to
 * the frame grid; the value is clamped to 0..1.
 */
export function keyframeDrag(
  cue: CueView,
  index: number,
  dxPixels: number,
  dyPixels: number,
  rect: Rect,
  viewport: Viewport,
  fps: Fps,
): { at: bigint; value: number } | null {
  const keys = cue.keys;
  if (!keys || !keys[index]) return null;
  const original = keys[index]!;
  const dur = BigInt(cue.dur) || 1n;
  const deltaNs = BigInt(Math.round(dxPixels * viewport.nsPerPixel));
  let at = BigInt(original.at) + deltaNs;
  at = at < 0n ? 0n : at > dur ? dur : snapToFrame(at, fps);
  // Up is more, and the rectangle's height maps 0..1.
  const valueDelta = rect.h === 0 ? 0 : -dyPixels / rect.h;
  const value = Math.min(1, Math.max(0, original.value + valueDelta));
  return { at, value };
}

/** Cues overlapping a marquee rectangle (a rubber-band selection). */
export function cuesInRect(
  viewport: Viewport,
  layout: Layout,
  cues: CueView[],
  rect: { x0: number; y0: number; x1: number; y1: number },
): number[] {
  const left = Math.min(rect.x0, rect.x1);
  const right = Math.max(rect.x0, rect.x1);
  const top = Math.min(rect.y0, rect.y1);
  const bottom = Math.max(rect.y0, rect.y1);
  const out: number[] = [];
  for (const cue of cues) {
    const r = cueRect(viewport, layout, cue);
    if (!r) continue;
    const overlaps = r.x < right && r.x + r.w > left && r.y < bottom && r.y + r.h > top;
    if (overlaps) out.push(cue.id);
  }
  return out;
}

/** Frame-snapped move of a cue by a pixel delta. Returns the new start. */
export function movedStart(
  original: bigint,
  dxPixels: number,
  viewport: Viewport,
  fps: Fps,
): bigint {
  const deltaNs = BigInt(Math.round(dxPixels * viewport.nsPerPixel));
  const raw = original + deltaNs;
  const snapped = snapToFrame(raw < 0n ? 0n : raw, fps);
  return snapped;
}

/** Frame-snapped new duration when dragging the end handle. */
export function resizedDuration(
  start: bigint,
  originalDur: bigint,
  dxPixels: number,
  viewport: Viewport,
  fps: Fps,
): bigint {
  const deltaNs = BigInt(Math.round(dxPixels * viewport.nsPerPixel));
  const end = snapToFrame((start + originalDur + deltaNs) as bigint, fps);
  const dur = end - start;
  // Never shorter than one frame: a zero-length cue cannot be grabbed again.
  return dur > 0n ? dur : timeOfFrame(1, fps) - timeOfFrame(0, fps);
}

/** Frame-snapped new start and duration when dragging the start handle. */
export function resizedStart(
  start: bigint,
  dur: bigint,
  dxPixels: number,
  viewport: Viewport,
  fps: Fps,
): { start: bigint; dur: bigint } {
  const deltaNs = BigInt(Math.round(dxPixels * viewport.nsPerPixel));
  const end = start + dur;
  const wanted = start + deltaNs;
  let newStart = snapToFrame(wanted < 0n ? 0n : wanted, fps);
  // The cue must keep at least one frame, and the end must not move. When the snap would
  // leave less than a frame, the start becomes end minus one frame; the duration is then
  // exact because the start and the end are both frame starts whenever the cue was created
  // on a frame grid, and the clamp is only approached from the right.
  const oneFrame = timeOfFrame(1, fps) - timeOfFrame(0, fps);
  if (end - newStart < oneFrame) newStart = end - oneFrame;
  if (newStart < 0n) newStart = 0n;
  return { start: newStart, dur: end - newStart };
}

/**
 * Choose a tick spacing for the ruler.
 *
 * The rule is a pixel width, not a time step: the chosen interval should be about 120 px
 * wide, which keeps labels apart without emptying the ruler. The steps are the ones a
 * timecode ruler uses, so the labels read naturally (1 s, 5 s, 30 s, 1 min...).
 */
export function tickSpacing(viewport: Viewport): { nsPerTick: bigint; pxPerTick: number } {
  const s = 1e9;
  const steps = [
    s, 2 * s, 5 * s, 10 * s, 15 * s, 30 * s, 60 * s, 120 * s, 300 * s, 600 * s, 900 * s,
    1800 * s, 3600 * s, 2 * 3600 * s, 6 * 3600 * s, 12 * 3600 * s, 24 * 3600 * s,
  ];
  const minPx = 80;
  // The narrowest step that is still at least 80 px wide. When even the widest step is
  // narrower than that (a very zoomed-out view), the widest step is used and the ruler
  // simply has fewer labels than pixels.
  const chosen = steps.find((step) => step / viewport.nsPerPixel >= minPx) ?? steps[steps.length - 1]!;
  return { nsPerTick: BigInt(Math.round(chosen)), pxPerTick: chosen / viewport.nsPerPixel };
}

/** Zoom centred on a pixel, keeping the time under the pointer fixed. */
export function zoomAt(
  viewport: Viewport,
  factor: number,
  anchorX: number,
  minNsPerPixel = 200,
  maxNsPerPixel = 4e9,
): Viewport {
  const nsPerPixel = Math.min(maxNsPerPixel, Math.max(minNsPerPixel, viewport.nsPerPixel * factor));
  // The time under the pointer must not move: startNew + anchorX * newScale == start +
  // anchorX * oldScale.
  const anchorTime = viewport.start + BigInt(Math.round(anchorX * viewport.nsPerPixel));
  const start = anchorTime - BigInt(Math.round(anchorX * nsPerPixel));
  return { ...viewport, nsPerPixel, start: start < 0n ? 0n : start };
}

/** Scroll by a pixel delta, never before zero. */
export function scrollBy(viewport: Viewport, dxPixels: number): Viewport {
  const shift = BigInt(Math.round(dxPixels * viewport.nsPerPixel));
  const start = viewport.start + shift;
  return { ...viewport, start: start < 0n ? 0n : start };
}

/** Where the playhead is, in pixels, or `null` when it is out of view. */
export function playheadX(viewport: Viewport, position: bigint): number | null {
  const x = xAtTime(viewport, position);
  return x < 0 || x > viewport.width ? null : x;
}

/** A cue's float curve as pixel points across its rectangle. */
export function curvePoints(
  viewport: Viewport,
  rect: Rect,
  cue: CueView,
  min = 0,
  max = 1,
): { x: number; y: number }[] {
  const keys = cue.keys ?? [];
  if (keys.length === 0) return [];
  const dur = Number(cue.dur) || 1;
  return keys.map((k) => {
    const x = rect.x + (Number(k.at) / dur) * rect.w;
    const t = (k.value - min) / (max - min || 1);
    return { x, y: rect.y + rect.h - t * rect.h };
  });
}
