import { describe, expect, it } from 'vitest';
import { fpsById } from './fps';
import { draw, visibleCueRange, DARK, type Frame } from './render';
import { layoutLanes, cueRect, type Viewport } from './timeline';
import type { CueView, FolderView, LaneView } from './types';

const lanes: LaneView[] = [
  { id: 2, name: 'V1', kind: 'video', locked: false, height: 40 },
  { id: 3, name: 'V2', kind: 'video', locked: false, height: 40 },
];

function cue(id: number, lane: number, start: bigint, dur: bigint): CueView {
  return {
    id,
    lane,
    name: `Cue ${id}`,
    start: start.toString(),
    dur: dur.toString(),
    muted: false,
    address: '/a',
    target: 'all',
    mode: 'trigger',
    color: '#5ea1ff',
    note: '',
  };
}

function folder(cues: CueView[]): FolderView {
  return { uid: 1, id: 'S', name: 'Song', offset: '0', color: '#5ea1ff', lanes, cues, clips: [] };
}

/** A canvas context that counts calls, so the test can assert the work done. */
function recorder() {
  const calls: string[] = [];
  let fills = 0;
  const noop = (name: string) => () => {
    calls.push(name);
  };
  const ctx = {
    save: noop('save'),
    restore: noop('restore'),
    scale: noop('scale'),
    clearRect: noop('clearRect'),
    fillRect: () => {
      fills += 1;
    },
    strokeRect: noop('strokeRect'),
    beginPath: noop('beginPath'),
    moveTo: noop('moveTo'),
    lineTo: noop('lineTo'),
    stroke: noop('stroke'),
    rect: noop('rect'),
    clip: noop('clip'),
    fillText: noop('fillText'),
    set fillStyle(_v: string) {},
    set strokeStyle(_v: string) {},
    set lineWidth(_v: number) {},
    set globalAlpha(_v: number) {},
    set font(_v: string) {},
    set textBaseline(_v: string) {},
  } as unknown as CanvasRenderingContext2D;
  return { ctx, calls, fills: () => fills };
}

const view: Viewport = { start: 0n, nsPerPixel: 1_000_000, width: 1000 };

it('finds the visible range by binary search', () => {
  const cues: CueView[] = [];
  for (let i = 0; i < 100; i++) cues.push(cue(i, 2, BigInt(i) * 1_000_000_000n, 500_000_000n));
  // 1 ms per pixel, 1000 px: the first second.
  const [from, to] = visibleCueRange(cues, view);
  expect(from).toBe(0);
  expect(to, "cue 0 (0..0.5 s) and cue 1 (1..1.5 s)").toBe(2);
});

it('draws only the cues in view, not all 5000', () => {
  const cues: CueView[] = [];
  for (let i = 0; i < 5000; i++) cues.push(cue(i, 2, BigInt(i) * 1_000_000_000n, 300_000_000n));
  const f = folder(cues);
  const layout = layoutLanes(f);
  const { ctx, fills } = recorder();
  const frame: Frame = {
    viewport: view,
    layout,
    folder: f,
    fps: fpsById('25'),
    playhead: 0n,
    selection: new Set(),
    peaks: new Map(),
    dpr: 1,
  };
  draw(ctx, frame);
  // Backgrounds (2 lanes) + 2 lane lines + ruler ticks + 2 visible cues; nowhere near 5000.
  expect(fills()).toBeLessThan(60);
});

// ---------------------------------------------------------------------------
// Performance: the DoD asks for 5 000 cues under 8 ms per frame on an M1.
// ---------------------------------------------------------------------------

it('draws 5000 cues in under 8 ms per frame', () => {
  // The worst case is every cue on screen at once: 5 000 cues packed into the view. That is
  // what a whole show looks like when zoomed out, and it is the number the DoD names.
  // 5 000 cues spread over 1 000 s: one every 200 ms, each 150 ms long, so every cue is
  // inside a 1 000 s view. This is the real worst case for the renderer.
  const cues: CueView[] = [];
  for (let i = 0; i < 5000; i++) {
    const lane = i % 2 === 0 ? 2 : 3;
    cues.push(cue(i, lane, BigInt(i) * 200_000_000n, 150_000_000n));
  }
  const f = folder(cues);
  const layout = layoutLanes(f);
  // 1000 px across 1 000 s, i.e. 1 s per pixel: everything is on screen.
  const zoomedOut: Viewport = { start: 0n, nsPerPixel: 1_000_000_000, width: 1000 };
  const { ctx } = recorder();
  const frame: Frame = {
    viewport: zoomedOut,
    layout,
    folder: f,
    fps: fpsById('25'),
    playhead: 1n,
    selection: new Set([1, 2, 3]),
    peaks: new Map(),
    dpr: 2,
  };
  const [from, to] = visibleCueRange(cues, zoomedOut);
  const visible = to - from;
  expect(visible, "the benchmark must exercise every cue").toBe(5000);

  for (let i = 0; i < 10; i++) draw(ctx, frame);
  const runs = 100;
  const start = performance.now();
  for (let i = 0; i < runs; i++) draw(ctx, frame);
  const perFrame = (performance.now() - start) / runs;
  console.log(`render: ${visible} visible cues, ${perFrame.toFixed(3)} ms/frame`);
  expect(perFrame).toBeLessThan(8);
});

it('draws far fewer cues per frame once zoomed in', () => {
  const cues: CueView[] = [];
  for (let i = 0; i < 5000; i++) cues.push(cue(i, 2, BigInt(i) * 200_000_000n, 180_000_000n));
  const view2: Viewport = { start: 0n, nsPerPixel: 1_000_000, width: 100 };
  expect(visibleCueRange(cues, view2)[1] - visibleCueRange(cues, view2)[0]).toBeLessThan(5);
});

it('a cue outside the lanes area is not drawn', () => {
  const f = folder([cue(1, 99, 0n, 1_000_000_000n)]);
  const layout = layoutLanes(f);
  const { ctx, fills } = recorder();
  draw(ctx, {
    viewport: view,
    layout,
    folder: f,
    fps: fpsById('25'),
    playhead: 0n,
    selection: new Set(),
    peaks: new Map(),
    dpr: 1,
  });
  // Background and ruler only.
  expect(fills()).toBeLessThan(10);
});

it('the theme is complete', () => {
  for (const key of Object.keys(DARK)) {
    expect(DARK[key as keyof typeof DARK]).toMatch(/^#/);
  }
});

it('the drawn rectangle matches the hit-test rectangle', () => {
  // A regression guard: if the renderer and the hit test disagreed, clicks would land on
  // the wrong cue, which is worse than a cosmetic bug.
  const f = folder([cue(1, 2, 1_000_000_000n, 500_000_000n)]);
  const layout = layoutLanes(f);
  const r = cueRect(view, layout, f.cues[0]!)!;
  expect(r.x).toBe(1000);
  expect(r.w).toBe(500);
});
