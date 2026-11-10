/** Frame rates, with the same exact rational representation as the Rust core. */

export type FpsId = '23.976' | '24' | '25' | '29.97' | '29.97df' | '30';

export interface Fps {
  id: FpsId;
  /** Numerator of the exact rate. */
  num: number;
  /** Denominator: 1001 for the NTSC family, 1 otherwise. */
  den: number;
  /** Frames per timecode second: the highest frame number shown is nominal - 1. */
  nominal: number;
  drop: boolean;
}

export const FPS_ALL: readonly Fps[] = [
  { id: '23.976', num: 24000, den: 1001, nominal: 24, drop: false },
  { id: '24', num: 24, den: 1, nominal: 24, drop: false },
  { id: '25', num: 25, den: 1, nominal: 25, drop: false },
  { id: '29.97', num: 30000, den: 1001, nominal: 30, drop: false },
  { id: '29.97df', num: 30000, den: 1001, nominal: 30, drop: true },
  { id: '30', num: 30, den: 1, nominal: 30, drop: false },
];

const DEFAULT_FPS = FPS_ALL[3]!;

export function fpsById(id: string): Fps {
  return FPS_ALL.find((f) => f.id === id) ?? DEFAULT_FPS;
}

export function fpsLabel(fps: Fps): string {
  return fps.id;
}

/** Exact frames per second, for pixel maths. */
export function fpsExact(fps: Fps): number {
  return fps.num / fps.den;
}
