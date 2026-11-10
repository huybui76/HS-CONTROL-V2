<script lang="ts">
  /**
   * Transport controls, plus the show-wide switches next to them.
   *
   * Everything here sends a command and lets the snapshot decide what it looks like: a
   * button that was clicked does not change its own state, so the UI can never show a
   * playing transport while the engine is stopped.
   */
  import { FPS_ALL, fpsById } from '../lib/fps';
  import { t } from '../lib/i18n/index.svelte';
  import { show } from '../lib/store.svelte';
  import { timecodeOf, timecodeToNanos } from '../lib/timecode';
  import type { FpsId } from '../lib/fps';
  import type { Command } from '../lib/types';

  interface Props {
    oncommand?: (cmd: Command) => void;
    onminiwindow?: () => void;
  }
  let { oncommand, onminiwindow }: Props = $props();

  const state = $derived(show.snapshot.transport.state);
  const playing = $derived(state === 'playing');
  const automation = $derived(show.snapshot.panel.automation);
  const recording = $derived(automation.recording);
  const fps = $derived(fpsById(show.snapshot.fps));
  const folder = $derived(show.snapshot.folder);

  function send(cmd: Command) {
    oncommand?.(cmd);
  }

  function playPause() {
    send(playing ? { kind: 'pause' } : { kind: 'play' });
  }

  /** Jump to the start of the next cue, the way a cue stack is worked. */
  function nextCue() {
    const next = show.snapshot.nextCue;
    if (next) {
      send({ kind: 'seek', position: next.start });
      return;
    }
    // Past the last cue: go back to the top, which is what an operator expects.
    send({ kind: 'seek', position: '0' });
  }

  function setOffset(text: string) {
    if (!folder) return;
    const value = timecodeToNanos(text.trim(), fps);
    if (value !== null) send({ kind: 'set_folder_offset', uid: folder.uid, offset: value.toString() });
  }

  // The field shows a timecode because that is what `set_folder_offset` parses back; a
  // round trip through the field must not change the value.
  const offsetLabel = $derived(folder ? timecodeOf(BigInt(folder.offset), fps) : '—');
</script>

<div class="transport" role="toolbar" aria-label={t('transport.toolbar')}>
  <button
    class="icon"
    onclick={() => send({ kind: 'seek', position: '0' })}
    title={t('transport.return')}
    aria-label={t('transport.return')}
  >
    <svg viewBox="0 0 16 16" aria-hidden="true"><rect x="2.5" y="3" width="1.8" height="10" /><path d="M13 3l-8 5 8 5z" /></svg>
  </button>
  <button
    class="icon"
    onclick={() => send({ kind: 'stop' })}
    title={t('transport.stop')}
    aria-label={t('transport.stop')}
  >
    <svg viewBox="0 0 16 16" aria-hidden="true"><rect x="3" y="3" width="10" height="10" rx="1" /></svg>
  </button>
  <button
    class="icon primary"
    onclick={playPause}
    title={playing ? t('transport.pause') : t('transport.play')}
    aria-label={playing ? t('transport.pause') : t('transport.play')}
    aria-pressed={playing}
  >
    {#if playing}
      <svg viewBox="0 0 16 16" aria-hidden="true"><rect x="4" y="3" width="3" height="10" /><rect x="9" y="3" width="3" height="10" /></svg>
    {:else}
      <svg viewBox="0 0 16 16" aria-hidden="true"><path d="M4 3l9 5-9 5z" /></svg>
    {/if}
  </button>
  <button
    class="icon"
    onclick={nextCue}
    title={t('transport.nextCue')}
    aria-label={t('transport.nextCue')}
  >
    <svg viewBox="0 0 16 16" aria-hidden="true"><path d="M3 3l8 5-8 5z" /><rect x="11.7" y="3" width="1.8" height="10" /></svg>
  </button>

  <button
    class="toggle"
    class:active={automation.autoTrigger}
    onclick={() => send({ kind: 'set_auto_trigger', on: !automation.autoTrigger })}
    title={t('transport.autoTriggerTitle')}
    aria-pressed={automation.autoTrigger}
  >
    {t('transport.autoTrigger')}
  </button>
  <button
    class="toggle"
    class:active={automation.ltcEnabled}
    onclick={() => send({ kind: 'set_ltc', on: !automation.ltcEnabled })}
    title={t('transport.ltcTitle')}
    aria-pressed={automation.ltcEnabled}
  >
    {t('transport.ltc')}
  </button>
  <button
    class="toggle rec"
    class:active={recording}
    onclick={() => send(recording ? { kind: 'stop_rec' } : { kind: 'start_rec' })}
    title={recording ? t('transport.stopRec') : t('transport.rec')}
    aria-pressed={recording}
  >
    REC
  </button>

  <label class="field">
    <span class="k">{t('transport.fps')}</span>
    <select
      value={show.snapshot.fps}
      onchange={(e) => send({ kind: 'set_fps', fps: e.currentTarget.value as FpsId })}
      aria-label={t('transport.fps')}
    >
      {#each FPS_ALL as rate (rate.id)}
        <option value={rate.id}>{rate.id}</option>
      {/each}
    </select>
  </label>
  <label class="field" title={t('transport.offsetTitle')}>
    <span class="k">{t('transport.offset')}</span>
    <input
      class="mono"
      value={offsetLabel}
      onchange={(e) => setOffset(e.currentTarget.value)}
      aria-label={t('transport.offsetTitle')}
    />
  </label>

  {#if onminiwindow}
    <button class="toggle" onclick={onminiwindow} title={t('transport.miniTitle')}>
      {t('transport.mini')}
    </button>
  {/if}
</div>

<style>
  .transport {
    display: flex;
    gap: 6px;
    align-items: center;
    flex-wrap: wrap;
  }
  button.icon {
    display: grid;
    place-items: center;
    width: 38px;
    height: 34px;
    border: 1px solid var(--line);
    border-radius: 6px;
    background: var(--panel-2);
    color: var(--text);
    cursor: pointer;
  }
  button.icon:hover {
    border-color: var(--accent);
  }
  button.icon.primary {
    width: 52px;
    background: var(--accent);
    color: #08111f;
    border-color: var(--accent);
  }
  .toggle {
    height: 34px;
    padding: 0 10px;
    background: var(--panel-2);
    border: 1px solid var(--line);
    border-radius: 6px;
    color: var(--muted);
    font-size: 11px;
    cursor: pointer;
  }
  .toggle.active {
    border-color: var(--accent);
    color: var(--accent);
  }
  .toggle.rec.active {
    border-color: var(--danger);
    color: var(--danger);
  }
  .field {
    display: flex;
    align-items: center;
    gap: 4px;
    height: 34px;
    padding: 0 6px;
    border: 1px solid var(--line);
    border-radius: 6px;
    background: var(--panel-2);
  }
  .field .k {
    font-size: 9px;
    letter-spacing: 0.08em;
    color: var(--muted);
  }
  .field select,
  .field input {
    background: transparent;
    border: none;
    color: var(--text);
    font-size: 11px;
    padding: 2px;
  }
  .field input {
    width: 84px;
    font-family: var(--font-mono);
    font-variant-numeric: tabular-nums;
  }
  svg {
    width: 16px;
    height: 16px;
    fill: currentColor;
  }
</style>
