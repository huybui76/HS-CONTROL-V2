import { describe, expect, it } from 'vitest';
import { fpsById } from './fps';
import {
  clipDuration,
  clipRect,
  cueRect,
  cuesInRect,
  curvePoints,
  hitTest,
  keyframeAt,
  keyframeDrag,
  laneAtY,
  layoutLanes,
  movedStart,
  playheadX,
  resizedDuration,
  resizedStart,
  RULER_HEIGHT,
  scrollBy,
  tickSpacing,
  timeAtX,
  visibleRange,
  xAtTime,
  zoomAt,
} from './timeline';
import type { Viewport } from './timeline';
import type { CueView, FolderView, LaneView } from './types';

const fps = fpsById('25'); // 40 ms frames

const lanes: LaneView[] = [
  { id: 2, name: 'V1', kind: 'video', locked: false, height: 50 },
  { id: 3, name: 'V2', kind: 'video', locked: false, height: 30 },
  { id: 4, name: 'A1', kind: 'audio', locked: false, height: 60 },
];

function cue(id: number, lane: number, startMs: number, durMs: number): CueView {
  return {
    id,
    cue: id,
    uses: 1,
    lane,
    name: `Cue ${id}`,
    start: String(startMs * 1_000_000),
    dur: String(durMs * 1_000_000),
    muted: false,
    address: '/a',
    target: 'all',
    mode: 'trigger',
    color: '#5ea1ff',
    note: '',
  };
}

const folder: FolderView = {
  uid: 1,
  id: 'S',
  name: 'Song',
  offset: '0',
  color: '#5ea1ff',
  lanes,
  cueDefs: [],
  cues: [cue(1, 2, 1000, 500), cue(2, 2, 2000, 500), cue(3, 4, 1500, 1000)],
  clips: [],
};

/** 1 px = 10 ms, view starts at t=0. */
const view: Viewport = { start: 0n, nsPerPixel: 10_000_000, width: 800 };

describe('layout', () => {
  it('puts the ruler in its own band above the lanes', () => {
    const l = layoutLanes(folder);
    expect(l.header).toBe(RULER_HEIGHT);
    // Two video lanes then audio, below the band.
    expect(l.rows.map((r) => r.y)).toEqual([26, 76, 106]);
    expect(l.height).toBe(26 + 50 + 30 + 60);
    expect(l.rows[2]!.h).toBe(60);
  });

  it('orders video above audio above the recorder, whatever the folder order', () => {
    const mixed: FolderView = {
      ...folder,
      lanes: [
        { id: 9, name: 'R', kind: 'rec', locked: false, height: 40 },
        { id: 7, name: 'A1', kind: 'audio', locked: false, height: 40 },
        { id: 8, name: 'V2', kind: 'video', locked: false, height: 40 },
        { id: 6, name: 'V1', kind: 'video', locked: false, height: 40 },
      ],
    };
    const names = layoutLanes(mixed).rows.map((r) => r.lane.name);
    // The folder lists V2 before V1, and lanes of one kind keep that order.
    expect(names).toEqual(['V2', 'V1', 'A1', 'R']);
  });

  it('keeps same-kind lanes in the order the operator put them', () => {
    const twoVideo: FolderView = {
      ...folder,
      lanes: [
        { id: 1, name: 'V1', kind: 'video', locked: false, height: 40 },
        { id: 2, name: 'V2', kind: 'video', locked: false, height: 40 },
        { id: 3, name: 'V3', kind: 'video', locked: false, height: 40 },
      ],
    };
    expect(layoutLanes(twoVideo).rows.map((r) => r.lane.name)).toEqual(['V1', 'V2', 'V3']);
  });

  it('maps a y to a lane', () => {
    const l = layoutLanes(folder);
    // Per-row: the first lane starts below the ruler band.
    expect(laneAtY(l, RULER_HEIGHT)).toBe(0);
    expect(laneAtY(l, RULER_HEIGHT + 49)).toBe(0);
    expect(laneAtY(l, RULER_HEIGHT + 50)).toBe(1);
    expect(laneAtY(l, l.height - 1)).toBe(2);
    expect(laneAtY(l, l.height)).toBe(-1);
    expect(laneAtY(l, -1)).toBe(-1);
  });

  it('a click on the ruler band belongs to no lane', () => {
    const l = layoutLanes(folder);
    expect(laneAtY(l, 0)).toBe(-1);
    expect(laneAtY(l, RULER_HEIGHT - 1)).toBe(-1);
  });

  it('an empty folder keeps the ruler band', () => {
    const l = layoutLanes(null);
    expect(l.rows).toEqual([]);
    expect(l.header).toBe(RULER_HEIGHT);
    expect(l.height).toBe(RULER_HEIGHT);
  });
});

describe('time and pixels', () => {
  it('converts both ways', () => {
    expect(timeAtX(view, 0)).toBe(0n);
    expect(timeAtX(view, 100)).toBe(1_000_000_000n);
    expect(xAtTime(view, 1_000_000_000n)).toBe(100);
  });

  it('never reports a negative time', () => {
    expect(timeAtX(view, -50)).toBe(0n);
  });

  it('reports the visible range', () => {
    const r = visibleRange(view);
    expect(r.from).toBe(0n);
    expect(r.to).toBe(8_000_000_000n);
  });
});

describe('cue rectangles', () => {
  it('places a cue where its time puts it', () => {
    const l = layoutLanes(folder);
    const r = cueRect(view, l, folder.cues[0]!)!;
    expect(r.x).toBe(100);
    expect(r.w).toBe(50);
    // The cue sits inside its lane, which starts below the ruler band.
    expect(r.y).toBe(RULER_HEIGHT + 3);
    expect(r.h).toBe(44);
  });

  it('draws a very short cue wide enough to see', () => {
    const l = layoutLanes(folder);
    const r = cueRect(view, l, cue(9, 2, 100, 0))!;
    expect(r.w).toBeGreaterThanOrEqual(4);
  });

  it('returns null for a cue outside the view', () => {
    const l = layoutLanes(folder);
    expect(cueRect(view, l, cue(9, 2, 100_000, 100))).toBeNull();
    expect(cueRect(view, l, cue(9, 99, 0, 100))).toBeNull();
  });
});

describe('hit testing', () => {
  const l = layoutLanes(folder);

  it('finds the body', () => {
    expect(hitTest(view, l, folder.cues, 125, 20 + RULER_HEIGHT)).toEqual({ cueId: 1, kind: 'body' });
  });

  it('finds the handles at the ends', () => {
    expect(hitTest(view, l, folder.cues, 101, 20 + RULER_HEIGHT)).toEqual({ cueId: 1, kind: 'start' });
    expect(hitTest(view, l, folder.cues, 149, 20 + RULER_HEIGHT)).toEqual({ cueId: 1, kind: 'end' });
  });

  it('misses the empty part of a lane and the gap between lanes', () => {
    expect(hitTest(view, l, folder.cues, 300, 20 + RULER_HEIGHT)).toBeNull();
    expect(hitTest(view, l, folder.cues, 125, 145 + RULER_HEIGHT)).toBeNull();
  });

  it('picks the cue on its own lane, not the one above', () => {
    // Lane 2 (A1) spans y 80..140; cue 3 is there at x 150..250.
    expect(hitTest(view, l, folder.cues, 200, 100 + RULER_HEIGHT)).toEqual({ cueId: 3, kind: 'body' });
    // On the video lane the same x is the *start* of cue 2 (2000 ms = x 200), not cue 3.
    expect(hitTest(view, l, folder.cues, 200, 20 + RULER_HEIGHT)?.cueId).toBe(2);
    // And a spot on the video lane with no cue under it is empty.
    expect(hitTest(view, l, folder.cues, 400, 20 + RULER_HEIGHT)).toBeNull();
  });

  it('a cue drawn later wins where two overlap', () => {
    const overlapping = [cue(1, 2, 1000, 1000), cue(2, 2, 1200, 500)];
    expect(hitTest(view, l, overlapping, 130, 20 + RULER_HEIGHT)?.cueId).toBe(2);
  });

  it('a marquee selects everything it touches', () => {
    const ids = cuesInRect(view, l, folder.cues, { x0: 90, y0: 0, x1: 260, y1: 140 });
    expect(ids.sort()).toEqual([1, 2, 3]);
    const onlyTop = cuesInRect(view, l, folder.cues, { x0: 90, y0: 0, x1: 160, y1: 49 });
    expect(onlyTop).toEqual([1]);
  });

  it('a backwards marquee works too', () => {
    const ids = cuesInRect(view, l, folder.cues, { x0: 260, y0: 140, x1: 90, y1: 0 });
    expect(ids.sort()).toEqual([1, 2, 3]);
  });
});

describe('dragging', () => {
  it('moves a cue by whole frames', () => {
    const start = 1_000_000_000n;
    // 10 px at 10 ms/px = +100 ms, landing exactly between frames 27 and 28 at 25 fps.
    // A half frame rounds up, as in the core, so the cue lands on frame 28.
    expect(movedStart(start, 10, view, fps)).toBe(1_120_000_000n);
    // A full frame is exact.
    expect(movedStart(start, 4, view, fps)).toBe(1_040_000_000n);
  });

  it('never drags a cue before zero', () => {
    expect(movedStart(100_000_000n, -500, view, fps)).toBe(0n);
  });

  it('resizes the end by whole frames and keeps at least one frame', () => {
    const start = 1_000_000_000n;
    const dur = timeMs(500);
    expect(resizedDuration(start, dur, 10, view, fps)).toBe(timeMs(600));
    // Dragging far left clamps to one frame.
    expect(resizedDuration(start, dur, -5000, view, fps)).toBe(40_000_000n);
  });

  it('resizing the start keeps the end fixed', () => {
    const start = timeMs(1000);
    const dur = timeMs(500);
    const r = resizedStart(start, dur, 10, view, fps);
    // +100 ms snaps to frame 28 (1120 ms); the end stays at 1500 ms.
    expect(r.start).toBe(timeMs(1120));
    expect(r.start + r.dur).toBe(timeMs(1500));
  });

  it('resizing the start past the end leaves one frame', () => {
    const start = timeMs(1000);
    const dur = timeMs(100); // 1000..1100 ms
    const r = resizedStart(start, dur, 500, view, fps);
    // The end is at 1100 ms; the start clamps to exactly one frame before it.
    expect(r.start + r.dur, "the end still does not move").toBe(timeMs(1100));
    expect(r.dur).toBe(timeMs(40));
    expect(r.start).toBe(timeMs(1060));
  });

  it('lands on a frame start at every rate', () => {
    for (const id of ['23.976', '24', '25', '29.97df', '30']) {
      const f = fpsById(id);
      const moved = movedStart(0n, 1000, view, f);
      // The result must be exactly the start of some frame, which is true when converting
      // back to a frame and forward again changes nothing.
      expect(timecodeRoundTrip(moved, f), id).toBe(moved);
    }
  });
});

function timeMs(ms: number): bigint {
  return BigInt(Math.round(ms * 1_000_000));
}

/** Frame -> time -> frame must be the identity, which is what "on a frame start" means. */
function timecodeRoundTrip(ns: bigint, f: ReturnType<typeof fpsById>): bigint {
  const num = BigInt(f.num);
  const den = BigInt(f.den);
  const unit = den * 1_000_000_000n;
  let frame = (ns * num) / unit;
  if ((ns * num) % unit !== 0n && ns < 0n) frame -= 1n;
  const scaled = frame * den * 1_000_000_000n;
  let t = scaled / num;
  if (scaled % num !== 0n && scaled > 0n) t += 1n;
  return t;
}

describe('zoom and scroll', () => {
  it('keeps the time under the pointer while zooming', () => {
    const before = timeAtX(view, 400);
    const zoomed = zoomAt(view, 0.5, 400);
    expect(timeAtX(zoomed, 400)).toBe(before);
    expect(zoomed.nsPerPixel).toBe(5_000_000);
  });

  it('clamps the zoom range', () => {
    let v: Viewport = view;
    for (let i = 0; i < 100; i++) v = zoomAt(v, 0.5, 0);
    expect(v.nsPerPixel).toBeGreaterThanOrEqual(200);
    let w: Viewport = view;
    for (let i = 0; i < 100; i++) w = zoomAt(w, 2, 0);
    expect(w.nsPerPixel).toBeLessThanOrEqual(4e9);
  });

  it('scrolls and stops at zero', () => {
    expect(scrollBy(view, 10).start).toBe(100_000_000n);
    expect(scrollBy(view, -1000).start).toBe(0n);
  });

  it('tick spacing keeps labels readable at every zoom', () => {
    // Readable zoom range: between 0.2 us and 1 s per pixel.
    for (const nsPerPixel of [200, 1e4, 1e6, 1e8, 1e9]) {
      const { pxPerTick } = tickSpacing({ ...view, nsPerPixel });
      expect(pxPerTick, `${nsPerPixel} ns/px`).toBeGreaterThanOrEqual(80);
      expect(pxPerTick, `${nsPerPixel} ns/px`).toBeLessThanOrEqual(24 * 3600 * 1e9 / nsPerPixel);
    }
  });
});

describe('playhead and curves', () => {
  it('hides the playhead outside the view', () => {
    expect(playheadX(view, 1_000_000_000n)).toBe(100);
    expect(playheadX(view, 0n)).toBe(0);
    expect(playheadX(view, 100_000_000_000n)).toBeNull();
  });

  it('draws a float curve across the cue', () => {
    const l = layoutLanes(folder);
    const fader: CueView = {
      ...cue(9, 2, 1000, 1000),
      mode: 'float',
      keys: [
        { at: '0', value: 0 },
        { at: '1000000000', value: 1 },
      ],
    };
    const r = cueRect(view, l, fader)!;
    const pts = curvePoints(view, r, fader);
    expect(pts).toHaveLength(2);
    expect(pts[0]!.x).toBeCloseTo(r.x);
    expect(pts[0]!.y).toBeCloseTo(r.y + r.h);
    expect(pts[1]!.x).toBeCloseTo(r.x + r.w);
    expect(pts[1]!.y).toBeCloseTo(r.y);
  });

  it('a cue without keys has no curve', () => {
    const l = layoutLanes(folder);
    const r = cueRect(view, l, folder.cues[0]!)!;
    expect(curvePoints(view, r, folder.cues[0]!)).toEqual([]);
  });
});

describe('clip geometry', () => {
  const folder: FolderView = {
    uid: 1,
    id: 'S',
    name: 'Song',
    offset: '0',
    color: '#5ea1ff',
    lanes: [{ id: 4, name: 'A1', kind: 'audio', locked: false, height: 48 }],
    cues: [],
    cueDefs: [],
    clips: [
      {
        id: 5,
        lane: 4,
        asset: 'abc',
        name: 'song.wav',
        start: '1000000000',
        trimIn: '0',
        trimOut: '4000000000',
        gainDb: 0,
        fadeIn: '0',
        fadeOut: '0',
      },
    ],
  };

  it('uses the trim points as the length', () => {
    const layout = layoutLanes(folder);
    expect(clipDuration(folder.clips[0]!, 0n)).toBe(4_000_000_000n);
    const rect = clipRect({ start: 0n, nsPerPixel: 1_000_000, width: 1000 }, layout, folder.clips[0]!, 0n);
    expect(rect!.x).toBe(1000);
    expect(rect!.w).toBe(4000);
  });

  it('a trimmed clip is shorter by the trim in', () => {
    const clipped = { ...folder.clips[0]!, trimIn: '1000000000' };
    expect(clipDuration(clipped, 0n)).toBe(3_000_000_000n);
  });

  it('a clip with no trim end falls back to the given length', () => {
    const open = { ...folder.clips[0]!, trimOut: null };
    expect(clipDuration(open, 7_000_000_000n)).toBe(7_000_000_000n);
  });
});

describe('keyframe editing', () => {
  const fps = fpsById('25');
  const cue: CueView = {
    id: 1,
    cue: 1,
    uses: 1,
    lane: 2,
    name: 'Fade',
    start: '0',
    dur: '2000000000',
    muted: false,
    address: '/opacity',
    target: 'all',
    mode: 'float',
    color: '#5ea1ff',
    note: '',
    keys: [
      { at: '0', value: 0 },
      { at: '2000000000', value: 1 },
    ],
  };
  const rect = { x: 0, y: 0, w: 200, h: 100 };
  const viewport = { start: 0n, nsPerPixel: 10_000_000, width: 1000 };

  it('finds a keyframe under the pointer', () => {
    // Key 0 is at 0 ns, so x = 0; value 0 is at the bottom.
    expect(keyframeAt(rect, cue, 0, 100)).toBe(0);
    // Key 1 is at 2 s of a 2 s cue, so x = 200; value 1 is at the top.
    expect(keyframeAt(rect, cue, 200, 0)).toBe(1);
    expect(keyframeAt(rect, cue, 50, 50)).toBeNull();
  });

  it('moves a keyframe in time and value, clamped to the cue', () => {
    // 10 px at 10 ms/px is 100 ms, snapped to the nearest 40 ms frame: three frames.
    const moved = keyframeDrag(cue, 0, 10, -50, rect, viewport, fps)!;
    expect(moved.at).toBe(120_000_000n);
    expect(moved.value).toBeCloseTo(0.5, 5);
  });

  it('cannot drag a keyframe before the cue or past its end', () => {
    const back = keyframeDrag(cue, 0, -1000, 0, rect, viewport, fps)!;
    expect(back.at).toBe(0n);
    const forward = keyframeDrag(cue, 1, 1000, 0, rect, viewport, fps)!;
    expect(forward.at).toBe(2_000_000_000n);
  });

  it('clamps the value to 0..1', () => {
    expect(keyframeDrag(cue, 0, 0, -500, rect, viewport, fps)!.value).toBe(1);
    expect(keyframeDrag(cue, 1, 0, 500, rect, viewport, fps)!.value).toBe(0);
  });
});
