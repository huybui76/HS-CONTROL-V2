<script lang="ts">
  import { onMount } from 'svelte';
  import { appVersion, onClock } from './lib/bridge';
  import { formatTimecode } from './lib/timecode';

  const FPS = 30;

  let ns = $state(0);
  let version = $state('...');
  let timecode = $derived(formatTimecode(ns, FPS));

  onMount(() => {
    let unlisten: (() => void) | undefined;
    let disposed = false;

    appVersion().then((v) => {
      version = v;
    });
    onClock((payload) => {
      ns = payload.ns;
    }).then((fn) => {
      if (disposed) fn();
      else unlisten = fn;
    });

    return () => {
      disposed = true;
      unlisten?.();
    };
  });
</script>

<main>
  <h1>HS Control</h1>
  <p class="timecode" data-testid="timecode" aria-live="off">{timecode}</p>
  <p class="meta">v<span data-testid="version">{version}</span> · {FPS} fps</p>
</main>

<style>
  main {
    display: grid;
    place-content: center;
    height: 100%;
    text-align: center;
    gap: 0.5rem;
  }
  h1 {
    margin: 0;
    font-size: 1rem;
    letter-spacing: 0.2em;
    text-transform: uppercase;
    color: var(--muted);
  }
  .timecode {
    margin: 0;
    font-size: 5rem;
    font-variant-numeric: tabular-nums;
    font-family: ui-monospace, 'SF Mono', Menlo, Consolas, monospace;
    color: var(--accent);
  }
  .meta {
    margin: 0;
    color: var(--muted);
  }
</style>
