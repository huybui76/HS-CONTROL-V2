/**
 * Reactive store for snapshots, plus the bits of local UI state that outlive a component.
 *
 * All pure logic lives in `show.ts`, which has no Svelte runes and is unit-tested directly.
 * This file adds reactivity, applies patches, caches waveforms, and keeps the last command
 * error so a rejected edit is visible instead of silent.
 */

import { applyDelta, Playhead } from './show';
import type { CommandResult, Delta, Nanos, PeaksPayload, Snapshot } from './types';
import { EMPTY_SNAPSHOT } from './types';

/** The waveform cache keeps the last few clips decoded; a show reuses a handful of songs. */
const PEAKS_CACHE = 24;

class ShowStore {
  snapshot = $state<Snapshot>(EMPTY_SNAPSHOT);
  /** Bumped when the folder's cues change, so the canvas knows to redraw its cache. */
  folderRevision = $state(0);
  /** The last command that failed, shown until the next successful one. */
  lastError = $state<string | null>(null);
  /** A short confirmation, e.g. where the project was saved. */
  notice = $state<string | null>(null);
  playhead = new Playhead();
  /** Waveform peaks by asset id, in draw order (`min`,`max` pairs). */
  peaks = $state(new Map<string, PeaksPayload>());

  /** Apply a delta from the core. */
  apply(delta: Delta): void {
    const previousRevision = this.snapshot.revision;
    const { snapshot, folder, transport } = applyDelta(this.snapshot, delta);
    this.snapshot = snapshot;
    if (transport) this.playhead.setTransport(snapshot.transport);
    if (folder) this.folderRevision += 1;
    // A new revision means the document changed; the previous error is stale.
    if (delta.revision !== previousRevision) this.lastError = null;
  }

  /** Record the outcome of a command. */
  report(result: CommandResult): void {
    if (result.ok) {
      this.lastError = null;
      if (result.path) this.notice = result.path;
      return;
    }
    this.lastError = result.error ?? 'unknown error';
  }

  /** Peaks for an asset, from the cache. */
  peaksOf(asset: string): PeaksPayload | undefined {
    return this.peaks.get(asset);
  }

  /** Store peaks, evicting the oldest entries beyond the cap. */
  putPeaks(payload: PeaksPayload): void {
    const next = new Map(this.peaks);
    next.delete(payload.asset);
    next.set(payload.asset, payload);
    while (next.size > PEAKS_CACHE) {
      const oldest = next.keys().next();
      if (oldest.done) break;
      next.delete(oldest.value);
    }
    this.peaks = next;
  }

  /** The peaks as the renderer wants them: one min/max pair per bar, for one asset. */
  waveform(asset: string, targetColumns: number): { min: number; max: number }[] {
    const payload = this.peaks.get(asset);
    if (!payload || payload.levels.length === 0) return [];
    // Pick the finest level whose bar count is still at most `targetColumns`: coarser levels
    // are cheaper to draw, finer ones show detail the screen cannot use.
    let chosen = payload.levels[0]!;
    for (const level of payload.levels) {
      if (level.min.length <= targetColumns) chosen = level;
      else break;
    }
    const buckets: { min: number; max: number }[] = [];
    for (let i = 0; i < chosen.min.length; i++) {
      buckets.push({ min: chosen.min[i] ?? 0, max: chosen.max[i] ?? 0 });
    }
    return buckets;
  }

  reset(): void {
    this.snapshot = EMPTY_SNAPSHOT;
    this.folderRevision = 0;
    this.lastError = null;
    this.notice = null;
    this.peaks = new Map();
  }

  /** The offset of the current folder, in nanoseconds, for the offset field. */
  folderOffset(): Nanos {
    return this.snapshot.folder?.offset ?? '0';
  }
}

export const show = new ShowStore();
