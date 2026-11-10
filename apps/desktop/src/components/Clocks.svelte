<script lang="ts">
  /**
   * The four big clocks: current position, LTC input, next cue countdown, and how much of
   * the folder is left.
   *
   * The current position is interpolated from the transport anchor at the display rate, so
   * it counts smoothly instead of stepping at the snapshot rate. Everything else is derived
   * from the same interpolated position, so the four clocks can never disagree.
   */
  import { onMount } from 'svelte';
  import { fpsById } from '../lib/fps';
  import { humanDuration } from '../lib/format';
  import { t } from '../lib/i18n/index.svelte';
  import { show } from '../lib/store.svelte';
  import { timecodeOf } from '../lib/timecode';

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
  const ltc = $derived(show.snapshot.status.ltc);
  const ltcLive = $derived(ltc === 'locked' || ltc === 'freewheel');
</script>

<div class="clocks">
  <div class="clock" data-testid="clock-current-box">
    <span class="label">{t('clock.current')}</span>
    <span class="value" data-testid="timecode">{timecodeOf(now, fps)}</span>
  </div>
  <div class="clock" class:dim={!ltcLive}>
    <span class="label">
      {t('clock.ltcIn')}
      {#if ltc === 'no_signal' || ltc === 'none'}
        <span class="badge warn">{t('status.ltcNoSignal')}</span>
      {/if}
      {#if ltc === 'freewheel'}<span class="badge warn">{t('status.ltcFreewheel')}</span>{/if}
      {#if ltc === 'locked'}<span class="badge ok">{t('status.ltcLocked')}</span>{/if}
    </span>
    <span class="value small" class:mono={true}>
      {ltc === 'none' ? t('clock.noLtc') : timecodeOf(now, fps)}
    </span>
  </div>
  <div class="clock">
    <span class="label">{t('clock.next')}</span>
    <span class="value small" data-testid="clock-next">
      {#if next}
        <span class="neg">-{timecodeOf(countdown ?? 0n, fps)}</span>
        <span class="name">{next.name}</span>
      {:else}
        —
      {/if}
    </span>
  </div>
  <div class="clock">
    <span class="label">{t('clock.remaining')}</span>
    <span class="value small">{humanDuration(remaining)}</span>
  </div>
</div>

<style>
  .clocks {
    display: flex;
    gap: 10px;
    align-items: stretch;
  }
  .clock {
    display: flex;
    flex-direction: column;
    gap: 2px;
    padding: 6px 12px;
    min-width: 148px;
    background: var(--panel-2);
    border: 1px solid var(--line);
    border-radius: 6px;
  }
  .clock.dim .value {
    color: var(--muted);
  }
  .label {
    display: flex;
    gap: 6px;
    align-items: center;
    font-size: 10px;
    letter-spacing: 0.09em;
    text-transform: uppercase;
    color: var(--muted);
    white-space: nowrap;
  }
  .value {
    font: 600 30px/1.05 var(--font-mono);
    font-variant-numeric: tabular-nums;
    color: var(--accent);
    white-space: nowrap;
  }
  .value.small {
    font-size: 18px;
    color: var(--text);
  }
  .value.mono {
    font-family: var(--font-mono);
  }
  .neg {
    color: var(--warn);
    margin-right: 8px;
  }
  .name {
    font-family: var(--font-sans);
    font-size: 12px;
    color: var(--muted);
  }
  .badge {
    padding: 1px 5px;
    border-radius: 3px;
    font-size: 9px;
    letter-spacing: 0.04em;
    text-transform: none;
  }
  .badge.warn {
    background: rgba(250, 204, 21, 0.16);
    color: var(--warn);
  }
  .badge.ok {
    background: rgba(74, 222, 128, 0.14);
    color: var(--ok);
  }
</style>
