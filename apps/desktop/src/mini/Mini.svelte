<script lang="ts">
  /**
   * The mini window: just the clock and the transport, always on top.
   *
   * It subscribes to the same snapshot events as the main window, so it needs no separate
   * state and cannot disagree with it.
   */
  import { onMount } from 'svelte';
  import { command, onSnapshot, requestSnapshot } from '../lib/bridge';
  import { fpsById } from '../lib/fps';
  import { show } from '../lib/store.svelte';
  import { timecodeOf } from '../lib/timecode';

  let now = $state(0n);

  onMount(() => {
    let unlisten: (() => void) | undefined;
    let disposed = false;
    void requestSnapshot().then((s) => s && show.apply(s));
    void onSnapshot((s) => show.apply(s)).then((fn) => {
      if (disposed) fn();
      else unlisten = fn;
    });
    let raf = 0;
    const tick = () => {
      now = show.playhead.now();
      raf = requestAnimationFrame(tick);
    };
    raf = requestAnimationFrame(tick);
    return () => {
      disposed = true;
      unlisten?.();
      cancelAnimationFrame(raf);
    };
  });

  const fps = $derived(fpsById(show.snapshot.fps));
  const playing = $derived(show.snapshot.transport.state === 'playing');
  const next = $derived(show.snapshot.nextCue);
  const countdown = $derived(next ? BigInt(next.start) - now : null);
</script>

<div class="mini">
  <p class="tc" data-testid="mini-timecode">{timecodeOf(now, fps)}</p>
  <p class="next">
    {#if next && countdown !== null && countdown > 0n}
      <span class="neg">-{timecodeOf(countdown, fps)}</span> {next.name}
    {:else}
      &nbsp;
    {/if}
  </p>
  <div class="buttons">
    <button onclick={() => command({ kind: 'seek', position: '0' })} aria-label="Return to start">
      ⏮
    </button>
    <button class="play" onclick={() => command(playing ? { kind: 'pause' } : { kind: 'play' })}>
      {playing ? 'Pause' : 'Play'}
    </button>
    <button onclick={() => command({ kind: 'stop' })}>Stop</button>
  </div>
</div>

<style>
  :global(html),
  :global(body) {
    margin: 0;
    background: #0b0d13;
    color: #e8ecf4;
    font-family: ui-sans-serif, system-ui, -apple-system, sans-serif;
    overflow: hidden;
  }
  .mini {
    display: flex;
    flex-direction: column;
    gap: 2px;
    padding: 8px 12px;
  }
  .tc {
    margin: 0;
    font: 600 30px/1 ui-monospace, Menlo, monospace;
    font-variant-numeric: tabular-nums;
    color: #5ea1ff;
  }
  .next {
    margin: 0;
    font-size: 11px;
    color: #8b93a7;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .neg {
    color: #facc15;
    font-family: ui-monospace, monospace;
  }
  .buttons {
    display: flex;
    gap: 6px;
    margin-top: 4px;
  }
  button {
    flex: 1;
    padding: 5px;
    background: #161c28;
    border: 1px solid #232b3b;
    border-radius: 5px;
    color: #e8ecf4;
    font-size: 11px;
    cursor: pointer;
  }
  button.play {
    flex: 2;
    background: #5ea1ff;
    border-color: #5ea1ff;
    color: #08111f;
    font-weight: 600;
  }
</style>
