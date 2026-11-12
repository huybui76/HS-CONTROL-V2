import { describe, expect, it } from 'vitest';
import { clamp, clockDuration, humanBytes, humanDuration, ns, percent } from './format';

describe('format helpers', () => {
  it('parses nanosecond strings, including past 2^53', () => {
    expect(ns('123')).toBe(123n);
    expect(ns(5n)).toBe(5n);
    expect(ns('9007199254740993')).toBe(9007199254740993n);
  });

  it('clamps', () => {
    expect(clamp(5, 0, 3)).toBe(3);
    expect(clamp(-1, 0, 3)).toBe(0);
    expect(clamp(2, 0, 3)).toBe(2);
  });

  it('percentages never divide by zero', () => {
    expect(percent(5n, 10n)).toBe(50);
    expect(percent(1n, 0n)).toBe(0);
    expect(percent(-5n, 10n)).toBe(0);
    expect(percent(50n, 10n)).toBe(100);
  });

  it('duration text', () => {
    expect(humanDuration(45n * 1_000_000_000n)).toBe('45s');
    expect(humanDuration(220n * 1_000_000_000n)).toBe('3m 40s');
    expect(humanDuration(3720n * 1_000_000_000n)).toBe('1h 02m');
  });

  it('file sizes use binary units with one decimal from a megabyte up', () => {
    expect(humanBytes(0)).toBe('0 KB');
    expect(humanBytes(-5)).toBe('0 KB');
    expect(humanBytes(900)).toBe('900 B');
    expect(humanBytes(5 * 1024 * 1024)).toBe('5.0 MB');
    // A 5 minute MP3 and a 314 MB WAV: the two sizes from the design.
    expect(humanBytes(5_242_880)).toBe('5.0 MB');
    expect(humanBytes(329_357_312)).toBe('314.1 MB');
  });

  it('a song length reads like a player, not like a bank balance', () => {
    expect(clockDuration(297n * 1_000_000_000n)).toBe('4:57');
    expect(clockDuration(1781n * 1_000_000_000n)).toBe('29:41');
    expect(clockDuration(3723n * 1_000_000_000n)).toBe('1:02:03');
    expect(clockDuration(5n * 1_000_000_000n)).toBe('0:05');
  });
});
