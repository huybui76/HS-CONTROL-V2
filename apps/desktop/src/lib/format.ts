/** Small display helpers shared by the components. */

import type { Nanos } from './types';

/** Parse the nanosecond strings the core sends. */
export function ns(value: Nanos | bigint): bigint {
  return typeof value === 'bigint' ? value : BigInt(value);
}

/** A signed countdown like "-00:00:02:14". */
export function withSign(text: string, negative: boolean): string {
  return negative ? `-${text}` : text;
}

/** "3 of 12" style counts. */
export function clamp(value: number, min: number, max: number): number {
  return Math.min(max, Math.max(min, value));
}

/** Percent for a progress bar. */
export function percent(part: bigint, whole: bigint): number {
  if (whole <= 0n) return 0;
  return clamp(Number((part * 1000n) / whole) / 10, 0, 100);
}

/** Human text for a duration of nanoseconds: "1h 02m" or "3m 40s". */
export function humanDuration(value: bigint): string {
  const totalSeconds = Number(value / 1_000_000_000n);
  const hours = Math.floor(totalSeconds / 3600);
  const minutes = Math.floor((totalSeconds % 3600) / 60);
  const seconds = totalSeconds % 60;
  if (hours > 0) return `${hours}h ${String(minutes).padStart(2, '0')}m`;
  if (minutes > 0) return `${minutes}m ${String(seconds).padStart(2, '0')}s`;
  return `${seconds}s`;
}
