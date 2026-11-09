/** Minimal timecode formatting for the P0 scaffold. Real frame math lives in Rust (hs-timecode, P1). */

const NS_PER_SECOND = 1_000_000_000;

function pad(value: number, width = 2): string {
  return String(value).padStart(width, '0');
}

/** Format nanoseconds as HH:MM:SS:FF for a non-drop integer frame rate. */
export function formatTimecode(ns: number, fps: number): string {
  if (!Number.isFinite(ns) || !Number.isInteger(fps) || fps <= 0) {
    throw new RangeError('formatTimecode needs finite ns and a positive integer fps');
  }
  const negative = ns < 0;
  const totalFrames = Math.floor((Math.abs(ns) / NS_PER_SECOND) * fps);
  const frames = totalFrames % fps;
  const totalSeconds = Math.floor(totalFrames / fps);
  const seconds = totalSeconds % 60;
  const minutes = Math.floor(totalSeconds / 60) % 60;
  const hours = Math.floor(totalSeconds / 3600);
  const body = `${pad(hours)}:${pad(minutes)}:${pad(seconds)}:${pad(frames)}`;
  return negative ? `-${body}` : body;
}
