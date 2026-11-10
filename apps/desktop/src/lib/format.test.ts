import { describe, expect, it } from 'vitest';
import { clamp, humanDuration, ns, percent } from './format';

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
});
