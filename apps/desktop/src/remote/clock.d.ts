/**
 * Types for the remote's clock, which is plain JavaScript.
 *
 * The page ships as a single classic script so a tablet needs no bundler, no module graph and
 * no build step. TypeScript still needs to know its shape for the tests, and this is that
 * shape: keep it in step with `clock.js`.
 */

export interface AnchorInput {
  mono: number;
  show: number;
  playing: boolean;
}

export interface RemoteClockOptions {
  now?: () => number;
  trustedSamples?: number;
}

export interface ClockSample {
  rtt: number;
  offset: number;
}

export declare class RemoteClock {
  constructor(options?: RemoteClockOptions);
  now: () => number;
  trustedSamples: number;
  offset: number;
  offsetKnown: boolean;
  offsetRtt: number;
  samples: ClockSample[];
  anchor: { mono: number; show: number; playing: boolean } | null;
  anchorReceived: number;
  lastMessage: number;

  onAnchor(anchor: AnchorInput): void;
  ping(): number;
  onPong(client: number, server: number): void;
  position(at?: number): number | null;
  isLive(at?: number, timeoutMs?: number): boolean;
  uncertainty(): number | null;
}

export declare function formatTimecode(nanos: number, fpsId: string): string;
export declare function formatRemaining(nanos: number): string;
export declare function formatCountdown(nanos: number, fpsId: string): string;
