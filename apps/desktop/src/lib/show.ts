/**
 * Pure state logic for the UI: snapshot diffing and playhead interpolation.
 *
 * Kept free of Svelte runes so it can be unit-tested directly; `store.svelte.ts` wraps it in
 * reactive state.
 */

import type { Delta, Snapshot, TransportView } from './types';

function sameTransport(a: TransportView, b: TransportView): boolean {
  return a.state === b.state && a.seq === b.seq && a.anchor.mono === b.anchor.mono && a.anchor.show === b.anchor.show;
}

/**
 * Apply a delta on top of the state the UI already has.
 *
 * Returns the new snapshot and which parts moved, so the store can bump the canvas revision
 * and re-anchor the playhead without comparing anything itself.
 */
export function applyDelta(
  previous: Snapshot,
  delta: Delta,
): { snapshot: Snapshot; folder: boolean; transport: boolean } {
  const next: Snapshot = {
    ...previous,
    revision: delta.revision,
    projectName: delta.projectName ?? previous.projectName,
    fps: delta.fps ?? previous.fps,
    transport: delta.transport ?? previous.transport,
    status: delta.status ?? previous.status,
    folderEnd: delta.folderEnd ?? previous.folderEnd,
    nextCue: 'nextCue' in delta ? (delta.nextCue ?? null) : previous.nextCue,
    panel: delta.panel ?? previous.panel,
    folder: delta.folderChanged ? (delta.folder ?? null) : previous.folder,
    folders: delta.folders ?? previous.folders,
  };
  return {
    snapshot: next,
    folder: delta.folderChanged,
    transport: delta.transport !== undefined,
  };
}

/**
 * Interpolated playhead.
 *
 * The anchor the core sends is stamped with *its* monotonic clock, whose origin is the
 * process start. The webview's `performance.now()` has a different origin, so subtracting
 * one from the other would move the playhead by however long the app had been running
 * before the page loaded.
 *
 * Instead the transport is paired with the local reading taken when it arrived, and
 * interpolation runs from there. The cost is the time between the core sampling the anchor
 * and the message arriving (a millisecond or two on the same machine), which is far below
 * a frame and does not drift.
 */
export class Playhead {
  /** Local clock reading at which the current anchor was received. */
  private anchorLocal = 0n;
  private anchorShow = 0n;
  private playing = false;
  /** The core's anchor, so a snapshot that repeats it does not restart interpolation. */
  private coreAnchor = '';

  /**
   * Adopt a transport. `receivedAt` is the local monotonic reading at arrival, in
   * nanoseconds; it defaults to the browser's clock, which is what the app passes.
   *
   * A snapshot can arrive for a reason other than the transport moving (the next cue
   * changed, a device appeared). Those repeat the same anchor, and re-basing on the old
   * position would snap the playhead backwards, so an unchanged anchor only updates the
   * play state.
   */
  setTransport(transport: TransportView, receivedAt?: bigint): void {
    const key = `${transport.anchor.mono}:${transport.anchor.show}:${transport.seq}`;
    this.playing = transport.state === 'playing';
    if (key === this.coreAnchor) return;
    this.coreAnchor = key;
    this.anchorLocal = receivedAt ?? localNow();
    this.anchorShow = BigInt(transport.anchor.show);
  }

  /** Position at local monotonic time `local` (nanoseconds). */
  at(local: bigint): bigint {
    if (!this.playing) return this.anchorShow;
    const elapsed = local > this.anchorLocal ? local - this.anchorLocal : 0n;
    return this.anchorShow + elapsed;
  }

  /** Position now, from the browser's performance clock. */
  now(): bigint {
    return this.at(localNow());
  }

  get isPlaying(): boolean {
    return this.playing;
  }
}

/** The browser's monotonic clock, in nanoseconds. */
export function localNow(): bigint {
  return BigInt(Math.round(performance.now() * 1e6));
}
