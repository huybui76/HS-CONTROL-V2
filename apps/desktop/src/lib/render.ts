/**
 * Drawing the timeline.
 *
 * The renderer takes a 2D context and a frame of data and draws it. It is deliberately not
 * a Svelte component: the canvas is redrawn every animation frame while playing, and a
 * component that re-renders on every state change would drop frames.
 *
 * Performance rules that keep 5 000 cues under the budget:
 *
 * * Pixels, not DOM. One `fillRect` per visible cue, and only cues inside the viewport are
 *   visited (cues are sorted by start, so the visible range is a binary search).
 * * Text is the expensive part, so labels are drawn only when a cue is wide enough to hold
 *   them, and the ruler is drawn from the tick spacing rather than per pixel.
 * * No allocations inside the per-cue loop beyond what the canvas API needs.
 */

import type { Fps } from './fps';
import {
  CUE_INSET,
  clipDuration,
  cueRect,
  curvePoints,
  playheadX,
  tickSpacing,
  xAtTime,
  type Layout,
  type Viewport,
} from './timeline';
import { timecodeOf } from './timecode';
import type { CueView, FolderView, StatusView } from './types';

export interface Theme {
  background: string;
  laneAlt: string;
  laneLine: string;
  grid: string;
  gridStrong: string;
  text: string;
  textMuted: string;
  cueBody: string;
  cueText: string;
  selected: string;
  playhead: string;
  waveform: string;
  clip: string;
  muted: string;
  keyframe: string;
}

/** The palette the canvas draws with, kept in step with `app.css`. */
export const DARK: Theme = {
  background: '#0b0e12',
  laneAlt: '#0e1219',
  laneLine: '#13181e',
  grid: '#151a21',
  gridStrong: '#2a3346',
  text: '#e9eef5',
  textMuted: '#8b96a4',
  cueBody: '#1d2536',
  cueText: '#0b0d13',
  selected: '#ffffff',
  playhead: '#ff4f57',
  waveform: '#37d9c4',
  clip: '#1b2b3d',
  muted: '#3a3f4d',
  keyframe: '#ffffff',
};

export interface Frame {
  viewport: Viewport;
  layout: Layout;
  folder: FolderView | null;
  fps: Fps;
  playhead: bigint;
  /** Cue ids that are selected. */
  selection: ReadonlySet<number>;
  /** Waveform peaks per audio clip id: min/max pairs in -1..1. */
  peaks: ReadonlyMap<number, { min: number; max: number }[]>;
  /**
   * The length of each asset, by asset id.
   *
   * A clip that has not been trimmed has no end of its own, so its rectangle comes from the
   * source file. Without this an untrimmed clip (which is what importing produces) would draw
   * as zero wide and appear to be missing.
   */
  assets?: ReadonlyMap<string, bigint>;
  theme?: Theme;
  /** Scale for devicePixelRatio, so lines are crisp on a retina display. */
  dpr: number;
  /** Show keyframe handles on the selected Float cue. */
  showKeyframes?: boolean;
}

/** A lane's kind, as the snapshot names it. */
export type LaneKind = 'video' | 'audio' | 'rec' | 'note';

/**
 * The wash behind a lane, so the three kinds are separable at a glance from across the desk.
 *
 * These are deliberately low alpha: a cue is drawn on top of the lane, and a lane that is too
 * loud makes the clip colours harder to read. Video is red, audio green, the recorder yellow,
 * matching the lane names in the gutter. Blue is not used — the selection and playhead own it.
 *
 * These are the same values the gutter uses in `Timeline.svelte`, so a lane reads as one band
 * rather than two differently-tinted halves.
 */
export function laneTint(kind: LaneKind): string | null {
  switch (kind) {
    case 'video':
      return 'rgba(255, 79, 87, 0.042)';
    case 'audio':
      return 'rgba(52, 229, 160, 0.042)';
    case 'rec':
      return 'rgba(245, 181, 68, 0.048)';
    case 'note':
      return 'rgba(139, 150, 164, 0.03)';
    default:
      return null;
  }
}

/** The half-open range of cues that can be visible, found by binary search. */
export function visibleCueRange(cues: CueView[], viewport: Viewport): [number, number] {
  const from = viewport.start;
  const to = viewport.start + BigInt(Math.round(viewport.width * viewport.nsPerPixel));
  // First cue whose end is past the left edge. Cues are sorted by start; a cue may extend
  // left of `from` only if it started before it, so start the scan a little earlier.
  let lo = 0;
  let hi = cues.length;
  const startNs = (c: CueView) => BigInt(c.start);
  while (lo < hi) {
    const mid = (lo + hi) >> 1;
    const cue = cues[mid]!;
    if (startNs(cue) + BigInt(cue.dur) < from) lo = mid + 1;
    else hi = mid;
  }
  const first = lo;
  lo = first;
  hi = cues.length;
  while (lo < hi) {
    const mid = (lo + hi) >> 1;
    if (startNs(cues[mid]!) <= to) lo = mid + 1;
    else hi = mid;
  }
  return [first, lo];
}

/** Draw one frame. */
export function draw(ctx: CanvasRenderingContext2D, frame: Frame): void {
  const { viewport, layout, folder, dpr } = frame;
  const theme = frame.theme ?? DARK;
  const width = viewport.width;
  const height = layout.height;

  ctx.save();
  ctx.scale(dpr, dpr);
  ctx.clearRect(0, 0, width, height);

  // One flat shade behind every lane. Alternating light and dark bands used to separate the
  // rows, but they read as stripes across the whole timeline; the lane line does that job.
  ctx.fillStyle = theme.background;
  ctx.fillRect(0, 0, width, height);

  // The ruler gets its own band above the lanes, so its timecodes do not sit on top of the
  // first lane's cues.
  ctx.fillStyle = theme.laneAlt;
  ctx.fillRect(0, 0, width, layout.header);
  ctx.fillStyle = theme.laneLine;
  ctx.fillRect(0, layout.header - 1, width, 1);

  for (const row of layout.rows) {
    const tint = laneTint(row.lane.kind);
    if (tint) {
      ctx.fillStyle = tint;
      ctx.fillRect(0, row.y, width, row.h);
    }
    ctx.fillStyle = theme.laneLine;
    ctx.fillRect(0, row.y + row.h - 1, width, 1);
  }

  // Ruler.
  drawRuler(ctx, frame, theme);

  if (folder) {
    drawClips(ctx, frame, theme);
    // Cues, only the visible ones.
    const [from, to] = visibleCueRange(folder.cues, viewport);
    for (let i = from; i < to; i++) {
      const cue = folder.cues[i]!;
      const rect = cueRect(viewport, layout, cue);
      if (!rect) continue;
      const selected = frame.selection.has(cue.id);
      drawCue(ctx, theme, rect, cue, selected, frame);
      if (selected && cue.mode === 'float' && frame.showKeyframes !== false) {
        drawKeyframes(ctx, theme, rect, cue);
      }
    }
  }

  // Playhead on top.
  const px = playheadX(viewport, frame.playhead);
  if (px !== null) {
    ctx.fillStyle = theme.playhead;
    ctx.fillRect(Math.round(px), 0, 2, height);
  }
  ctx.restore();
}

/** Audio clips and their waveforms, drawn under the cues. */
function drawClips(ctx: CanvasRenderingContext2D, frame: Frame, theme: Theme): void {
  const folder = frame.folder;
  if (!folder) return;
  const { viewport, layout } = frame;
  const width = viewport.width;
  for (const clip of folder.clips) {
    const row = layout.rows.find((r) => r.lane.id === clip.lane);
    if (!row) continue;
    // An untrimmed clip still has to draw; its length is the asset's, looked up here.
    const dur = clipDuration(clip, frame.assets?.get(clip.asset) ?? 0n);
    if (dur === 0n) continue;
    const x0 = xAtTime(viewport, BigInt(clip.start));
    const x1 = xAtTime(viewport, BigInt(clip.start) + dur);
    if (x1 < 0 || x0 > width) continue;
    const y = row.y + CUE_INSET;
    const h = row.h - CUE_INSET * 2;
    ctx.fillStyle = theme.clip;
    const w = Math.max(2, x1 - x0);
    ctx.fillRect(x0, y, w, h);
    // The left and right edges are the trim points; a firmer line makes them findable.
    ctx.fillStyle = theme.gridStrong;
    ctx.fillRect(x0, y, 1, h);
    ctx.fillRect(x0 + w - 1, y, 1, h);
    const peaks = frame.peaks.get(clip.id);
    if (peaks && peaks.length > 0) drawWaveform(ctx, theme, peaks, x0, y, w, h);
    if (w > 30) {
      ctx.save();
      ctx.beginPath();
      ctx.rect(x0 + 2, y, w - 4, h);
      ctx.clip();
      ctx.fillStyle = theme.textMuted;
      ctx.font = '10px var(--font-mono, monospace)';
      ctx.textBaseline = 'bottom';
      ctx.fillText(clip.name, x0 + 4, y + h - 3);
      ctx.restore();
    }
  }
}

function drawRuler(ctx: CanvasRenderingContext2D, frame: Frame, theme: Theme): void {
  const { viewport, fps } = frame;
  const { nsPerTick, pxPerTick } = tickSpacing(viewport);
  if (pxPerTick < 4) return;
  // Start at the first tick at or after the left edge.
  const firstTick = ((viewport.start + nsPerTick - 1n) / nsPerTick) * nsPerTick;
  ctx.font = '11px ui-monospace, SFMono-Regular, Menlo, monospace';
  ctx.textBaseline = 'top';
  for (let t = firstTick; ; t += nsPerTick) {
    const x = xAtTime(viewport, t);
    if (x > viewport.width) break;
    const strong = t % (10n * nsPerTick) === 0n;
    // The grid starts under the ruler band; a line through the timecodes would cut them up.
    ctx.fillStyle = strong ? theme.gridStrong : theme.grid;
    ctx.fillRect(Math.round(x), frame.layout.header, 1, frame.layout.height - frame.layout.header);
    ctx.fillStyle = strong ? theme.text : theme.textMuted;
    ctx.fillText(shortTimecode(t, fps), Math.round(x) + 3, 4);
  }
}

/** A compact label: keep the fields that matter at the ruler's zoom. */
function shortTimecode(ns: bigint, fps: Fps): string {
  const full = timecodeOf(ns, fps);
  // "HH:MM:SS:FF" -> drop the hours when they are zero.
  return full.startsWith('00:') ? full.slice(3) : full;
}

function drawCue(
  ctx: CanvasRenderingContext2D,
  theme: Theme,
  rect: { x: number; y: number; w: number; h: number },
  cue: CueView,
  selected: boolean,
  frame: Frame,
): void {
  ctx.fillStyle = cue.muted ? theme.muted : cue.color;
  ctx.globalAlpha = cue.muted ? 0.5 : 0.92;
  ctx.fillRect(rect.x, rect.y, rect.w, rect.h);
  ctx.globalAlpha = 1;

  if (selected) {
    ctx.strokeStyle = theme.selected;
    ctx.lineWidth = 2;
    ctx.strokeRect(rect.x + 1, rect.y + 1, rect.w - 2, rect.h - 2);
  }

  // A Float cue draws its curve.
  if (cue.mode === 'float' && cue.keys && rect.w > 12) {
    const pts = curvePoints({ start: 0n, nsPerPixel: 1, width: 0 }, rect, cue);
    if (pts.length > 1) {
      ctx.strokeStyle = theme.text;
      ctx.lineWidth = 1.5;
      ctx.beginPath();
      ctx.moveTo(pts[0]!.x, pts[0]!.y);
      for (const p of pts.slice(1)) ctx.lineTo(p.x, p.y);
      ctx.stroke();
    }
  }

  // Chase cues carry a marker so a chased clip is recognisable at a glance.
  if (cue.mode === 'trigger' && cue.chase && rect.w > 10) {
    ctx.fillStyle = theme.background;
    ctx.fillRect(rect.x, rect.y, 2, rect.h);
  }

  // A label only when it fits.
  if (rect.w > 24 && rect.h >= 14) {
    ctx.save();
    ctx.beginPath();
    ctx.rect(rect.x + 3, rect.y, rect.w - 6, rect.h);
    ctx.clip();
    ctx.fillStyle = theme.cueText;
    ctx.font = '11px system-ui, -apple-system, sans-serif';
    ctx.textBaseline = 'top';
    const label = cue.name || cue.address;
    ctx.fillText(label, rect.x + 5, rect.y + 3);
    ctx.restore();
  }
  let _ = frame;
}

/** Square handles on the selected cue's keyframes, so they can be found and grabbed. */
function drawKeyframes(
  ctx: CanvasRenderingContext2D,
  theme: Theme,
  rect: { x: number; y: number; w: number; h: number },
  cue: CueView,
): void {
  const points = curvePoints({ start: 0n, nsPerPixel: 1, width: 0 }, rect, cue);
  ctx.fillStyle = theme.keyframe;
  ctx.strokeStyle = theme.background;
  ctx.lineWidth = 1;
  for (const p of points) {
    ctx.fillRect(p.x - 3, p.y - 3, 6, 6);
    ctx.strokeRect(p.x - 3, p.y - 3, 6, 6);
  }
}

function drawWaveform(
  ctx: CanvasRenderingContext2D,
  theme: Theme,
  peaks: { min: number; max: number }[],
  x: number,
  y: number,
  w: number,
  h: number,
): void {
  ctx.fillStyle = theme.waveform;
  const mid = y + h / 2;
  const half = h / 2 - 1;
  // One line per pixel column: the peak cache is sampled by column.
  const columns = Math.max(1, Math.floor(w));
  for (let i = 0; i < columns; i++) {
    const p = peaks[Math.floor((i / columns) * peaks.length)];
    if (!p) continue;
    const top = mid - Math.max(p.max, 0) * half;
    const bottom = mid - Math.min(p.min, 0) * half;
    ctx.fillRect(x + i, top, 1, Math.max(1, bottom - top));
  }
}

/** A status colour for the badge in the top bar. */
export function statusColor(status: StatusView, theme: Theme = DARK): string {
  if (!status.audio.ok) return theme.playhead;
  if (status.ltc === 'locked') return theme.waveform;
  return theme.textMuted;
}
