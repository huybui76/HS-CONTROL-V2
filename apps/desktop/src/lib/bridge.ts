import type { UnlistenFn } from '@tauri-apps/api/event';

/** Payload of the `clock` event emitted by the Rust core. */
export interface ClockPayload {
  /** Show position in nanoseconds. */
  ns: number;
  /** Monotonic sequence number, increases by one per event. */
  seq: number;
}

export function isTauri(): boolean {
  return typeof window !== 'undefined' && '__TAURI_INTERNALS__' in window;
}

/** App version from the Rust core, or `dev` when running in a plain browser. */
export async function appVersion(): Promise<string> {
  if (!isTauri()) return 'dev';
  const { invoke } = await import('@tauri-apps/api/core');
  return invoke<string>('app_version');
}

/** Subscribe to clock events. Outside Tauri this is a no-op. */
export async function onClock(handler: (payload: ClockPayload) => void): Promise<UnlistenFn> {
  if (!isTauri()) return () => {};
  const { listen } = await import('@tauri-apps/api/event');
  return listen<ClockPayload>('clock', (event) => handler(event.payload));
}
