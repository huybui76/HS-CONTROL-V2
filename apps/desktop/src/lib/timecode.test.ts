import { describe, expect, it } from 'vitest';
import { formatTimecode } from './timecode';

const SEC = 1_000_000_000;

describe('formatTimecode', () => {
  it('formats zero', () => {
    expect(formatTimecode(0, 30)).toBe('00:00:00:00');
  });

  it('formats h:m:s:f at 25 fps', () => {
    const ns = (3600 + 2 * 60 + 3) * SEC + 12 * (SEC / 25);
    expect(formatTimecode(ns, 25)).toBe('01:02:03:12');
  });

  it('rolls frames into seconds', () => {
    expect(formatTimecode(1 * SEC, 30)).toBe('00:00:01:00');
    expect(formatTimecode(1 * SEC - 1, 30)).toBe('00:00:00:29');
  });

  it('prefixes negative positions', () => {
    expect(formatTimecode(-1 * SEC, 30)).toBe('-00:00:01:00');
  });

  it('rejects bad input', () => {
    expect(() => formatTimecode(Number.NaN, 30)).toThrow(RangeError);
    expect(() => formatTimecode(0, 0)).toThrow(RangeError);
    expect(() => formatTimecode(0, 29.97)).toThrow(RangeError);
  });
});
