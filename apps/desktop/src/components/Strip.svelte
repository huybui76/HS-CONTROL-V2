<script lang="ts">
  /**
   * The strip above the timeline: the show-wide switches, the offset, and the tools.
   *
   * Everything that is a *state* comes from the snapshot and everything that is a *view*
   * comes from `ui`, so a button never lies: auto trigger reads the core's answer, and the
   * zoom slider reads the frontend's preference.
   */
  import { onMount } from 'svelte';
  import { t } from '../lib/i18n/index.svelte';
  import { show } from '../lib/store.svelte';
  import { timecodeOf, timecodeToNanos } from '../lib/timecode';
  import { fpsById } from '../lib/fps';
  import { ui } from '../lib/ui.svelte';
  import type { Command } from '../lib/types';

  interface Props {
    oncommand?: (cmd: Command) => void;
    onminiwindow?: () => void;
  }
  let { oncommand, onminiwindow }: Props = $props();

  const automation = $derived(show.snapshot.panel.automation);
  const ltc = $derived(show.snapshot.status.ltc);
  const folder = $derived(show.snapshot.folder);
  const fps = $derived(fpsById(show.snapshot.fps));
  const recording = $derived(automation.recording);

  /** A steady blink while the transport plays, so a frozen picture is obviously frozen. */
  let beat = $state(false);
  onMount(() => {
    const id = setInterval(() => (beat = !beat), 500);
    return () => clearInterval(id);
  });
  const playing = $derived(show.snapshot.transport.state === 'playing');

  const offsetLabel = $derived(folder ? timecodeOf(BigInt(folder.offset), fps) : '—');

  function setOffset(text: string) {
    if (!folder) return;
    const value = timecodeToNanos(text.trim(), fps);
    if (value !== null) {
      oncommand?.({ kind: 'set_folder_offset', uid: folder.uid, offset: value.toString() });
    }
  }

  const ltcBad = $derived(ltc === 'no_signal' || ltc === 'none');
  const ltcWarn = $derived(ltc === 'freewheel');
</script>

<div class="strip">
  <button
    class="auto"
    class:on={automation.autoTrigger}
    onclick={() => oncommand?.({ kind: 'set_auto_trigger', on: !automation.autoTrigger })}
    aria-pressed={automation.autoTrigger}
  >
    ⚡ {automation.autoTrigger ? t('strip.autoTriggerOn') : t('strip.autoTriggerOff')}
  </button>

  <button
    class="ltc"
    class:on={automation.ltcEnabled}
    onclick={() => oncommand?.({ kind: 'set_ltc', on: !automation.ltcEnabled })}
    aria-pressed={automation.ltcEnabled}
    title={t('transport.ltcTitle')}
  >
    <i class="led" class:lit={automation.ltcEnabled}></i>
    {automation.ltcEnabled ? t('strip.ltcOn') : t('strip.ltcOff')}
  </button>

  {#if automation.ltcEnabled}
    <span class="signal" class:bad={ltcBad} class:warn={ltcWarn}>
      {#if ltc === 'locked'}
        LTC {t('status.ltcLocked')}
      {:else if ltc === 'freewheel'}
        {t('status.ltcFreewheel')}
      {:else}
        {t('strip.noSignal')}
      {/if}
    </span>
  {/if}

  <span class="dot" class:on={playing && beat}></span>

  <button
    class="rec"
    class:on={recording}
    onclick={() => oncommand?.(recording ? { kind: 'stop_rec' } : { kind: 'start_rec' })}
    aria-pressed={recording}
    title={recording ? t('transport.stopRec') : t('transport.rec')}
  >
    <i class="recmark"></i>{recording ? t('transport.stopRec') : t('transport.rec')}
  </button>

  <div class="sep"></div>
  <label class="offset">
    <span>{t('strip.offset')}</span>
    <input
      class="mono"
      value={offsetLabel}
      onchange={(e) => setOffset(e.currentTarget.value)}
      aria-label={t('transport.offsetTitle')}
      disabled={!folder}
    />
  </label>

  <div class="grow"></div>

  {#if onminiwindow}
    <button class="mini" onclick={onminiwindow} title={t('transport.miniTitle')}>
      ▣ {t('strip.miniPanel')}
    </button>
  {/if}
  <button
    class="mini"
    onclick={() => (ui.stripOpen = !ui.stripOpen)}
    title={t('strip.collapse')}
    aria-label={t('strip.collapse')}
  >
    {ui.stripOpen ? '⌃' : '⌄'}
  </button>
</div>

<style>
  .strip {
    display: flex;
    align-items: center;
    gap: 9px;
    height: 52px;
    padding: 0 11px;
    background: #0d1014;
    border-bottom: 1px solid var(--line);
    flex: none;
    overflow: hidden;
  }
  .auto {
    display: flex;
    align-items: center;
    gap: 8px;
    height: 34px;
    padding: 0 15px;
    border-radius: 4px;
    border: 1px solid var(--line-2);
    background: var(--panel-2);
    color: var(--muted);
    font-size: 12px;
    font-weight: 800;
    letter-spacing: 0.05em;
    cursor: pointer;
    white-space: nowrap;
  }
  .auto.on {
    border-color: #2fe3a0;
    background: #2fe3a0;
    color: #06231a;
    box-shadow: 0 0 18px rgba(52, 229, 160, 0.25);
  }
  .ltc,
  .rec,
  .mini {
    display: flex;
    align-items: center;
    gap: 7px;
    height: 34px;
    padding: 0 13px;
    border-radius: 4px;
    border: 1px solid var(--line-2);
    background: var(--panel-2);
    color: #c6d0dc;
    font-size: 11.5px;
    cursor: pointer;
    white-space: nowrap;
  }
  .ltc.on {
    border-color: #2f5aa8;
    color: var(--accent-2);
  }
  .led {
    width: 9px;
    height: 9px;
    border-radius: 50%;
    border: 1px solid #5b6570;
    background: #1a1f26;
  }
  .led.lit {
    background: var(--ok);
    border-color: var(--ok);
  }
  .signal {
    padding: 4px 8px;
    border: 1px solid #3a4149;
    border-radius: 2px;
    font-size: 8.5px;
    font-weight: 700;
    letter-spacing: 0.13em;
    color: #9aa5b1;
    white-space: nowrap;
  }
  .signal.warn {
    color: var(--warn);
    border-color: #4a3c1f;
  }
  .signal.bad {
    color: var(--muted);
  }
  .dot {
    width: 8px;
    height: 8px;
    border-radius: 50%;
    background: #232a33;
  }
  .dot.on {
    background: var(--ok);
    box-shadow: 0 0 10px rgba(52, 229, 160, 0.7);
  }
  .rec {
    color: var(--muted);
  }
  .rec.on {
    color: var(--danger);
    border-color: #43272a;
    background: #1d1417;
  }
  .recmark {
    width: 9px;
    height: 9px;
    border-radius: 50%;
    background: currentColor;
  }
  .sep {
    width: 1px;
    height: 24px;
    background: var(--line-2);
  }
  .offset {
    display: flex;
    align-items: center;
    gap: 8px;
  }
  .offset span {
    font-size: 9.5px;
    letter-spacing: 0.15em;
    color: var(--muted-2);
    font-weight: 700;
  }
  .offset input {
    width: 108px;
    height: 28px;
    padding: 0 8px;
    border: 1px solid var(--line-2);
    border-radius: 3px;
    background: #0a0e12;
    color: var(--warn);
    font-size: 12px;
    font-variant-numeric: tabular-nums;
  }
  .offset input:disabled {
    color: var(--muted-2);
  }
  .grow {
    flex: 1;
  }
  .mini {
    font-size: 10.5px;
  }
</style>
