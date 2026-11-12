import { describe, expect, it } from 'vitest';
import { fpsById } from './fps';
import {
  cueById,
  cuesBetween,
  defaultDuration,
  looksLikeAddress,
  normaliseKeys,
  parseField,
  sortedCues,
  toIncoming,
} from './cues';
import type { CueView, FolderView } from './types';

function cue(id: number, start: number, extra: Partial<CueView> = {}): CueView {
  return {
    id,
    cue: id,
    uses: 1,
    lane: 2,
    name: `Cue ${id}`,
    start: String(start),
    dur: '1000000000',
    muted: false,
    address: '/a',
    target: 'all',
    mode: 'trigger',
    color: '#5ea1ff',
    note: '',
    ...extra,
  };
}

const folder: FolderView = {
  uid: 1,
  id: 'S',
  name: 'Song',
  offset: '0',
  color: '#5ea1ff',
  lanes: [{ id: 2, name: 'V1', kind: 'video', locked: false, height: 48 }],
  cueDefs: [],
  clips: [],
  cues: [cue(3, 5_000_000_000), cue(1, 1_000_000_000), cue(2, 3_000_000_000)],
};

describe('the cue list', () => {
  it('is ordered by start time, then id', () => {
    expect(sortedCues(folder).map((c) => c.id)).toEqual([1, 2, 3]);
    const tied = { ...folder, cues: [cue(9, 1), cue(4, 1)] };
    expect(sortedCues(tied).map((c) => c.id)).toEqual([4, 9]);
  });

  it('is empty for no folder', () => {
    expect(sortedCues(null)).toEqual([]);
  });

  it('looks a cue up by id and tolerates no selection', () => {
    expect(cueById(folder, 2)?.start).toBe('3000000000');
    expect(cueById(folder, 99)).toBeNull();
    expect(cueById(folder, null)).toBeNull();
  });

  it('finds the cues overlapping a span, including one that started earlier', () => {
    const wide = { ...folder, cues: [cue(1, 0, { dur: '10000000000' }), cue(2, 9_000_000_000)] };
    const ids = cuesBetween(wide, 2_000_000_000n, 3_000_000_000n).map((c) => c.id);
    expect(ids).toContain(1);
    const at9 = cuesBetween(wide, 8_000_000_000n, 9_500_000_000n).map((c) => c.id);
    expect(at9).toEqual([1, 2]);
  });
});

describe('turning an edit back into a command', () => {
  it('carries every field the core accepts', () => {
    const source = cue(1, 2_000_000_000, {
      mode: 'float',
      keys: [{ at: '0', value: 0.2 }],
      interp: 'ease',
      midi: { channel: 1, kind: 'cc', number: 7 },
      target: { only: ['resolume'] },
    });
    const incoming = toIncoming(source, { name: 'Renamed' });
    expect(incoming.name).toBe('Renamed');
    expect(incoming.mode).toBe('float');
    expect(incoming.keys).toEqual([{ at: '0', value: 0.2 }]);
    expect(incoming.interp).toBe('ease');
    expect(incoming.midi).toEqual({ channel: 1, kind: 'cc', number: 7 });
    expect(incoming.target).toEqual({ only: ['resolume'] });
  });

  it('omits optional fields instead of sending undefined', () => {
    const incoming = toIncoming(cue(1, 0));
    expect('chase' in incoming).toBe(false);
    expect('keys' in incoming).toBe(false);
    expect('midi' in incoming).toBe(false);
  });
});

describe('keyframes', () => {
  it('sort by time and clamp value and position', () => {
    const keys = normaliseKeys(
      [
        { at: '2000000000', value: 3 },
        { at: '-1', value: -2 },
        { at: '1000000000', value: 0.5 },
        { at: '99999999999', value: 0.9 },
      ],
      '2000000000',
    );
    expect(keys.map((k) => k.at)).toEqual(['0', '1000000000', '2000000000', '2000000000']);
    expect(keys.map((k) => k.value)).toEqual([0, 0.5, 1, 0.9]);
  });
});

describe('timecode fields', () => {
  const fps = fpsById('25');

  it('parses a timecode and treats empty as off', () => {
    expect(parseField('', fps)).toBeNull();
    expect(parseField('  ', fps)).toBeNull();
    expect(parseField('00:00:01:00', fps)).toBe(1_000_000_000n);
  });

  it('refuses rubbish rather than turning it into zero', () => {
    expect(parseField('later', fps)).toBeNull();
    expect(parseField('00:99:00:00', fps)).toBeNull();
  });

  it('new cues are one second long, on the frame grid', () => {
    expect(defaultDuration(fps)).toBe(1_000_000_000n);
    expect(defaultDuration(fpsById('24'))).toBe(1_000_000_000n);
  });
});

describe('address check', () => {
  it('accepts a normal address', () => {
    expect(looksLikeAddress('/composition/layers/1/clips/1/connect')).toBe(true);
  });

  it('refuses an empty or malformed one', () => {
    expect(looksLikeAddress('')).toBe(false);
    expect(looksLikeAddress('composition')).toBe(false);
    expect(looksLikeAddress('/bad space')).toBe(false);
  });
});
