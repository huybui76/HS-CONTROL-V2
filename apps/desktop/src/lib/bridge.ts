/**
 * The link to the Rust core.
 *
 * Outside Tauri (a plain browser, the tests) every call is a harmless no-op, so the UI can
 * be developed and tested without the shell. `invoke` is imported lazily to keep the
 * browser bundle from failing on the import.
 */

import type { Command, CommandResult, Delta, PeaksPayload } from './types';

export type { Command };

export function isTauri(): boolean {
  return typeof window !== 'undefined' && '__TAURI_INTERNALS__' in window;
}

/** App version, or `dev` in a browser. */
export async function appVersion(): Promise<string> {
  if (!isTauri()) return 'dev';
  const { invoke } = await import('@tauri-apps/api/core');
  return invoke<string>('app_version');
}

/**
 * Send a command to the core and return its verdict.
 *
 * The core validates every edit against the model rules, so a rejection is a normal answer,
 * not an error: `ok: false` comes with the reason and the UI shows it. `null` means there
 * is no core to send it to (the browser preview).
 */
export async function command(cmd: Command): Promise<CommandResult | null> {
  if (!isTauri()) return null;
  const { invoke } = await import('@tauri-apps/api/core');
  try {
    return await invoke<CommandResult>('command', { command: cmd });
  } catch (error) {
    console.error('command failed', cmd, error);
    return { ok: false, error: String(error) };
  }
}

/** Waveform peaks for one asset. Cached by the caller; the answer never changes. */
export async function assetPeaks(asset: string): Promise<PeaksPayload | null> {
  if (!isTauri()) return null;
  const { invoke } = await import('@tauri-apps/api/core');
  try {
    return await invoke<PeaksPayload | null>('asset_peaks', { asset });
  } catch (error) {
    console.error('peaks failed', asset, error);
    return null;
  }
}

/** Show the always-on-top mini window. */
export async function showMini(): Promise<boolean> {
  if (!isTauri()) return false;
  const { invoke } = await import('@tauri-apps/api/core');
  try {
    return await invoke<boolean>('show_mini');
  } catch {
    return false;
  }
}

/** A native open/save dialog. Returns `null` outside Tauri or when cancelled. */
export async function pickFile(kind: 'open' | 'save' | 'audio'): Promise<string | null> {
  if (!isTauri()) return null;
  const { open, save } = await import('@tauri-apps/plugin-dialog');
  if (kind === 'save') {
    const path = await save({
      defaultPath: 'show.hsshow',
      filters: [{ name: 'HS Control show', extensions: ['hsshow'] }],
    });
    return path ?? null;
  }
  const path = await open({
    multiple: false,
    directory: false,
    filters:
      kind === 'audio'
        ? [{ name: 'Audio', extensions: ['wav', 'aif', 'aiff', 'mp3', 'flac', 'm4a', 'aac', 'ogg'] }]
        : [{ name: 'HS Control show', extensions: ['hsshow'] }],
  });
  return typeof path === 'string' ? path : null;
}

/**
 * Ask for the whole state (on startup and after a webview reload).
 *
 * The answer is a delta with every part present, so the UI has one shape to apply.
 */
export async function requestSnapshot(): Promise<Delta | null> {
  if (!isTauri()) return null;
  const { invoke } = await import('@tauri-apps/api/core');
  try {
    return await invoke<Delta>('snapshot');
  } catch (error) {
    console.error('snapshot failed', error);
    return null;
  }
}

/** Listen for the deltas the core pushes, at 30 Hz while anything changes. */
export async function onSnapshot(handler: (delta: Delta) => void): Promise<() => void> {
  if (!isTauri()) return () => {};
  const { listen } = await import('@tauri-apps/api/event');
  return listen<Delta>('snapshot', (event) => handler(event.payload));
}

/**
 * Files dropped onto the window, as absolute paths.
 *
 * A webview cannot read a dropped file's bytes without a permission prompt per file, but it
 * *can* see the path. The core opens it, which keeps the project bundle self-contained.
 */
export async function onFileDrop(handler: (paths: string[]) => void): Promise<() => void> {
  if (!isTauri()) return () => {};
  const { getCurrentWebview } = await import('@tauri-apps/api/webview');
  return getCurrentWebview().onDragDropEvent((event) => {
    if (event.payload.type === 'drop') handler(event.payload.paths);
  });
}

/** The `clock` event from the P0 scaffold is still used by the mini window. */
export interface ClockPayload {
  ns: number;
  seq: number;
}

export async function onClock(handler: (payload: ClockPayload) => void): Promise<() => void> {
  if (!isTauri()) return () => {};
  const { listen } = await import('@tauri-apps/api/event');
  return listen<ClockPayload>('clock', (event) => handler(event.payload));
}
