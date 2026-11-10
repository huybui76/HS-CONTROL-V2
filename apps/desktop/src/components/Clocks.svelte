<script lang="ts">
  /**
   * The three big clocks: current position, the next cue, and what is left.
   *
   * There is deliberately no fourth "LTC in" clock: the LTC state lives on the strip above,
   * where the switch that arms it is, and two places showing the same number invites
   * comparing them. Everything here is derived from the one interpolated position, so the
   * three can never disagree.
   */
  import { onMount } from 'svelte';
  import { fpsById } from '../lib/fps';
  import { t } from '../lib/i18n/index.svelte';
  import { show } from '../lib/store.svelte';
  import { timecodeOf } from '../lib/timecode';
  import type { Command } from '../lib/types';

  interface Props {
    oncommand?: (cmd: Command) => void;
  }
  let { oncommand }: Props = $props();

  let now = $state(0n);

  onMount(() => {
    let raf = 0;
    const tick = () => {
      now = show.playhead.now();
      raf = requestAnimationFrame(tick);
    };
    raf = requestAnimationFrame(tick);
    return () => cancelAnimationFrame(raf);
  });

  const fps = $derived(fpsById(show.snapshot.fps));
  const folderEnd = $derived(BigInt(show.snapshot.folderEnd));
  const remaining = $derived(folderEnd > now ? folderEnd - now : 0n);
  const next = $derived(show.snapshot.nextCue);
  const countdown = $derived(
    next ? (BigInt(next.start) > now ? BigInt(next.start) - now : 0n) : null,
  );

  /** Move by whole frames: the unit a cue is actually placed in. */
  function nudge(frames: number) {
    oncommand?.({ kind: 'nudge', frames });
  }
</script>

<div class="clocks">
  <div class="clk now">
    <span class="label">{t('clock.current')}</span>
    <div class="box">
      <span class="tc" data-testid="timecode">{timecodeOf(now, fps)}</span>
    </div>
  </div>

  <div class="clk next">
    <span class="label">{t('clock.next')}</span>
    <div class="row">
      <div class="box">
        <span class="tc" data-testid="clock-next">
          {next ? timecodeOf(BigInt(next.start), fps) : '—'}
        </span>
      </div>
      {#if next}
        <span class="name" title={next.name}>{next.name}</span>
      {/if}
    </div>
  </div>

  <div class="clk rem">
    <span class="label">{t('clock.remaining')}</span>
    <div class="row">
      <button class="nudge" onclick={() => nudge(-1)} title="-1 frame" aria-label="-1 frame">
        ⏴
      </button>
      <span class="step">−1</span>
      <div class="box">
        <span class="tc">
          {countdown !== null ? timecodeOf(countdown, fps) : timecodeOf(remaining, fps)}
        </span>
      </div>
      <span class="step">+1</span>
      <button class="nudge" onclick={() => nudge(1)} title="+1 frame" aria-label="+1 frame">
        ⏵
      </button>
    </div>
  </div>
</div>

<style>
  .clocks {
    display: grid;
    grid-template-columns: minmax(0, 0.92fr) minmax(0, 1.06fr) minmax(0, 1.02fr);
    border-bottom: 1px solid var(--line);
    background: #0b0e12;
    flex: none;
  }
  .clk {
    display: flex;
    flex-direction: column;
    gap: 7px;
    padding: 9px 11px 11px;
    border-right: 1px solid var(--line);
    min-width: 0;
  }
  .clk:last-child {
    border-right: 0;
  }
  .label {
    font-size: 10.5px;
    font-weight: 800;
    letter-spacing: 0.19em;
    color: var(--muted);
  }
  .now .label {
    color: var(--accent-2);
  }
  .rem .label {
    color: var(--ok);
  }
  .row {
    display: flex;
    align-items: center;
    gap: 7px;
    min-width: 0;
  }
  .box {
    display: inline-block;
    flex: 0 1 auto;
    min-width: 0;
    padding: 4px 11px;
    border: 1px solid var(--line-2);
    border-radius: 3px;
    background: #0a0e12;
    min-width: 0;
  }
  .now .box {
    border-color: #2f5aa8;
  }
  .rem .box {
    border-color: #1f6b52;
  }
  .row > .box {
    overflow: hidden;
  }
  .tc {
    font-family: var(--font-mono);
    font-size: clamp(15px, 1.62vw, 28px);
    font-weight: 700;
    letter-spacing: 0.03em;
    font-variant-numeric: tabular-nums;
    line-height: 1.05;
    white-space: nowrap;
    overflow: hidden;
  }
  .now .tc {
    color: var(--accent-2);
  }
  .rem .tc {
    color: var(--ok);
  }
  .name {
    font-size: 11px;
    min-width: 0;
    flex: 0 1 auto;
    font-weight: 700;
    color: #e2ebf4;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .nudge {
    width: 26px;
    height: 26px;
    border-radius: 3px;
    border: 1px solid var(--line-2);
    background: var(--panel-2);
    color: #9aa6b3;
    font-size: 11px;
    cursor: pointer;
    flex: none;
  }
  .nudge:hover {
    color: #fff;
    border-color: #3a4552;
  }
  .step {
    font-size: 9.5px;
    color: #7b8794;
    font-variant-numeric: tabular-nums;
    flex: none;
  }
</style>
