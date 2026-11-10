<script lang="ts">
  /**
   * Left column: the transport, the four tabs, the song list and the cue stack.
   *
   * The cue list is ordered by start time, because that is how a cue stack is read. Dragging
   * a row moves the cue in that order: the core places it between its new neighbours, which
   * is the only thing a start-time ordering can honestly mean.
   */
  import { fpsById } from '../lib/fps';
  import { t } from '../lib/i18n/index.svelte';
  import { sortedCues } from '../lib/cues';
  import { show } from '../lib/store.svelte';
  import { timecodeOf, timecodeToNanos } from '../lib/timecode';
  import { ui } from '../lib/ui.svelte';
  import type { Command } from '../lib/types';

  interface Props {
    oncommand?: (cmd: Command) => void;
    selectedCue?: number | null;
    onselect?: (id: number | null) => void;
    onimport?: () => void;
    onsave?: () => void;
    onopen?: () => void;
  }
  let { oncommand, selectedCue = null, onselect, onimport, onsave, onopen }: Props = $props();

  let query = $state('');
  let dragging = $state<number | null>(null);
  let dropTarget = $state<number | null>(null);

  const fps = $derived(fpsById(show.snapshot.fps));
  const folder = $derived(show.snapshot.folder);
  const matching = $derived.by(() => {
    const q = query.trim().toLowerCase();
    const all = sortedCues(folder);
    if (!q) return all;
    return all.filter(
      (c) => c.name.toLowerCase().includes(q) || c.address.toLowerCase().includes(q),
    );
  });
  const assets = $derived(show.snapshot.panel.assets);
  const usedAssets = $derived(new Set((folder?.clips ?? []).map((c) => c.asset)));

  function dragStart(event: DragEvent, id: number) {
    dragging = id;
    event.dataTransfer?.setData('text/plain', String(id));
    if (event.dataTransfer) event.dataTransfer.effectAllowed = 'move';
  }

  function dragOver(event: DragEvent, id: number) {
    if (dragging === null || dragging === id) return;
    event.preventDefault();
    if (event.dataTransfer) event.dataTransfer.dropEffect = 'move';
    dropTarget = id;
  }

  function drop(event: DragEvent, id: number) {
    event.preventDefault();
    const moving =
      dragging ?? Number.parseInt(event.dataTransfer?.getData('text/plain') ?? '', 10);
    dropping();
    if (!Number.isFinite(moving) || moving === id) return;
    oncommand?.({ kind: 'move_cue_in_list', id: moving, before: id });
  }

  function dropping() {
    dragging = null;
    dropTarget = null;
  }

  /** Add a clip at the playhead: the position an operator is looking at. */
  function addClip(asset: string) {
    const audio = folder?.lanes.find((l) => l.kind === 'audio');
    if (!audio) return;
    oncommand?.({ kind: 'add_clip', asset, lane: audio.id, start: show.playhead.now().toString() });
  }

  function setOffset(text: string) {
    if (!folder) return;
    const value = timecodeToNanos(text.trim(), fps);
    if (value !== null) {
      oncommand?.({ kind: 'set_folder_offset', uid: folder.uid, offset: value.toString() });
    }
  }

  const offsetLabel = $derived(folder ? timecodeOf(BigInt(folder.offset), fps) : '—');

  /** Add a cue on the first lane of a kind, at the playhead. */
  function addCue(kind: 'video' | 'audio' = 'video') {
    const lane = folder?.lanes.find((l) => l.kind === kind) ?? folder?.lanes[0];
    if (!lane) return;
    oncommand?.({
      kind: 'add_cue',
      lane: lane.id,
      start: show.playhead.now().toString(),
      dur: (BigInt(fps.den) * 1_000_000_000n * 2n / BigInt(fps.num)).toString(),
    });
  }

  /** Inline icons rather than glyphs: a missing glyph in the operator's font is an empty box
   *  on a control panel, and half of these symbols are not in the system font. */
  const tabs = $derived([
    {
      id: 'songs' as const,
      label: t('side.songs'),
      path: 'M3 4h10M3 8h10M3 12h6',
    },
    {
      id: 'music' as const,
      label: t('side.music'),
      path: 'M6 12V4l6-1v8M6 12a1.6 1.6 0 11-3.2 0 1.6 1.6 0 013.2 0zM12 11a1.6 1.6 0 11-3.2 0 1.6 1.6 0 013.2 0z',
    },
    {
      id: 'save' as const,
      label: t('side.saveTab'),
      path: 'M3 3h8l2 2v8H3zM6 3v4h4V3M6 13V9h4v4',
    },
    {
      id: 'open' as const,
      label: t('side.openTab'),
      path: 'M2 5h5l1.5 2H14v6H2z',
    },
  ]);
</script>

<aside class="sidebar" aria-label={t('side.cues')}>
  <div class="transport" role="toolbar" aria-label={t('transport.toolbar')}>
    <button
      class="tb"
      onclick={() => oncommand?.({ kind: 'seek', position: '0' })}
      title={t('transport.return')}
      aria-label={t('transport.return')}
    >
      <svg viewBox="0 0 16 16"><path d="M3.5 3v10M13 3L5.5 8 13 13z" /></svg>
    </button>
    <button
      class="tb play"
      onclick={() =>
        oncommand?.(
          show.snapshot.transport.state === 'playing' ? { kind: 'pause' } : { kind: 'play' },
        )}
      title={show.snapshot.transport.state === 'playing' ? t('transport.pause') : t('transport.play')}
      aria-label={show.snapshot.transport.state === 'playing' ? t('transport.pause') : t('transport.play')}
    >
      {#if show.snapshot.transport.state === 'playing'}
        <svg viewBox="0 0 16 16"><rect x="4" y="3" width="3" height="10" /><rect x="9" y="3" width="3" height="10" /></svg>
      {:else}
        <svg viewBox="0 0 16 16"><path d="M5 3l8 5-8 5z" /></svg>
      {/if}
    </button>
    <button
      class="tb stop"
      onclick={() => oncommand?.({ kind: 'stop' })}
      title={t('transport.stop')}
      aria-label={t('transport.stop')}
    >
      <svg viewBox="0 0 16 16"><rect x="4" y="4" width="8" height="8" rx="1" /></svg>
    </button>
    <button
      class="tb"
      onclick={() => oncommand?.({ kind: 'undo' })}
      title={t('menu.undo')}
      aria-label={t('menu.undo')}
    >
      <svg viewBox="0 0 16 16"><path d="M4 8h6a3 3 0 010 6H7M4 8l3-3M4 8l3 3" /></svg>
    </button>
  </div>

  <div class="tabs" role="tablist">
    {#each tabs as tab (tab.id)}
      <button
        role="tab"
        aria-selected={ui.sideTab === tab.id}
        class:on={ui.sideTab === tab.id}
        onclick={() => {
          ui.setSideTab(tab.id);
          if (tab.id === 'save') onsave?.();
          if (tab.id === 'open') onopen?.();
        }}
      >
        <svg viewBox="0 0 16 16" aria-hidden="true"><path d={tab.path} /></svg>
        <span>{tab.label}</span>
      </button>
    {/each}
  </div>

  <div class="rowtools">
    <button onclick={() => addCue('video')} disabled={!folder}>{t('side.addCue')}</button>
    <button onclick={() => oncommand?.({ kind: 'add_folder', name: null })}>
      {t('side.addSong')}
    </button>
    <button
      class="del"
      onclick={() => folder && oncommand?.({ kind: 'remove_folder', uid: folder.uid })}
      disabled={!folder || show.snapshot.folders.length <= 1}
      title={t('menu.deleteFolder')}
    >
      {t('side.delete')}
    </button>
  </div>

  {#if ui.sideTab === 'music'}
    <div class="music">
      <button class="import" onclick={() => onimport?.()}>{t('side.import')}</button>
      {#if assets.length === 0}
        <p class="empty">{t('side.emptyImport')}</p>
      {:else}
        <ul class="assets">
          {#each assets as asset (asset.id)}
            <li>
              <span class="aname" title={asset.name}>{asset.name}</span>
              <span class="adur">{timecodeOf(BigInt(asset.duration), fps)}</span>
              {#if usedAssets.has(asset.id)}
                <span class="tag">{t('right.assetUsed')}</span>
              {/if}
              <button
                class="add"
                onclick={() => addClip(asset.id)}
                title={t('side.addToLane')}
                aria-label="{t('side.addToLane')} {asset.name}"
                disabled={!folder?.lanes.some((l) => l.kind === 'audio')}
              >
                +
              </button>
            </li>
          {/each}
        </ul>
      {/if}
      <div class="drop" role="note">{t('side.dropMusic')}</div>
    </div>
  {:else}
    <div class="folders">
      {#each show.snapshot.folders as f (f.uid)}
        <button
          class="folder"
          class:active={f.uid === folder?.uid}
          onclick={() => oncommand?.({ kind: 'select_folder', uid: f.uid })}
        >
          <span class="dot" style="background: {f.color}"></span>
          <span class="fname">{f.name}</span>
          <span class="badge">{f.id}</span>
        </button>
      {/each}
    </div>

    <label class="offsetrow">
      <span>{t('side.offset')}</span>
      <input
        class="mono"
        value={offsetLabel}
        onchange={(e) => setOffset(e.currentTarget.value)}
        aria-label={t('side.offset')}
        disabled={!folder}
      />
    </label>

    <label class="search">
      <span class="sr">{t('side.search')}</span>
      <input placeholder={t('side.searchPlaceholder')} bind:value={query} />
    </label>

    <ol class="cues" ondragover={(e) => e.preventDefault()}>
      {#each matching as cue (cue.id)}
        <li
          draggable="true"
          ondragstart={(e) => dragStart(e, cue.id)}
          ondragover={(e) => dragOver(e, cue.id)}
          ondragleave={() => (dropTarget = null)}
          ondrop={(e) => drop(e, cue.id)}
          ondragend={dropping}
          class:dragging={dragging === cue.id}
          class:target={dropTarget === cue.id}
        >
          <button
            class="cue"
            class:active={cue.id === selectedCue}
            class:muted={cue.muted}
            style="--cue: {cue.color}"
            onclick={() => onselect?.(cue.id)}
            ondblclick={() => oncommand?.({ kind: 'seek', position: cue.start })}
            title={cue.address || t('side.noAddress')}
          >
            <i class="bar"></i>
            <span class="txt">
              <b>{cue.name || cue.address || t('side.untitledCue')}</b>
              {#if !cue.address}
                <small>{t('side.noAddress')}</small>
              {:else}
                <small class="addr">{cue.address}</small>
              {/if}
            </span>
            <span class="time">{timecodeOf(BigInt(cue.start), fps)}</span>
          </button>
        </li>
      {/each}
    </ol>
    {#if matching.length === 0}
      <p class="empty">
        {query.trim() ? t('side.noMatch') : folder ? t('side.noCues') : t('side.noFolders')}
      </p>
    {/if}
    {#if matching.length > 1}
      <p class="hint">{t('side.dragHint')}</p>
    {/if}
  {/if}
</aside>

<style>
  .sidebar {
    width: 15.4%;
    min-width: 210px;
    max-width: 260px;
    flex: none;
    display: flex;
    flex-direction: column;
    background: var(--panel);
    border-right: 1px solid var(--line);
    min-height: 0;
  }
  .transport {
    display: flex;
    gap: 4px;
    padding: 9px 9px 7px;
  }
  .tb {
    flex: 1;
    height: 30px;
    display: grid;
    place-items: center;
    border-radius: 4px;
    border: 1px solid var(--line-2);
    background: var(--panel-3);
    color: #cdd7e2;
    cursor: pointer;
  }
  .tb:hover {
    background: #1a212a;
    border-color: #33404e;
  }
  .tb.play {
    color: var(--ok);
  }
  .tb.stop {
    color: #ff6b70;
    border-color: #43272a;
    background: #1d1417;
  }
  .tb svg {
    width: 13px;
    height: 13px;
    fill: currentColor;
    stroke: none;
  }
  .tabs {
    display: grid;
    grid-template-columns: repeat(4, 1fr);
    gap: 5px;
    padding: 0 9px 8px;
  }
  .tabs button {
    height: 38px;
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 3px;
    border-radius: 5px;
    border: 1px solid var(--line-2);
    background: var(--panel-2);
    color: #bcc7d3;
    font-size: 11px;
    cursor: pointer;
  }
  .tabs button svg {
    width: 13px;
    height: 13px;
    fill: none;
    stroke: currentColor;
    stroke-width: 1.4;
    stroke-linecap: round;
    stroke-linejoin: round;
    opacity: 0.9;
  }
  .tabs button.on svg {
    stroke-width: 1.7;
  }
  .tabs button.on {
    background: linear-gradient(#f7c355, #eda733);
    border-color: #f9cb6f;
    color: #22190a;
    font-weight: 800;
  }
  .rowtools {
    display: flex;
    gap: 5px;
    padding: 0 9px 9px;
  }
  .rowtools button {
    height: 26px;
    padding: 0 9px;
    border-radius: 4px;
    border: 1px solid var(--line-2);
    background: var(--panel-3);
    color: #bcc8d5;
    font-size: 10.5px;
    cursor: pointer;
  }
  .rowtools button:hover:not(:disabled) {
    border-color: #33404e;
    color: #fff;
  }
  .rowtools button:disabled {
    opacity: 0.4;
    cursor: default;
  }
  .rowtools .del {
    margin-left: auto;
    color: #ff8588;
    border-color: #3d2528;
    background: #1a1214;
  }
  .folders {
    display: flex;
    flex-direction: column;
    gap: 3px;
    padding: 0 9px;
    max-height: 110px;
    overflow-y: auto;
  }
  .folder {
    display: flex;
    align-items: center;
    gap: 6px;
    height: 30px;
    padding: 0 8px;
    border-radius: 4px;
    border: 1px solid transparent;
    background: transparent;
    color: var(--text);
    font-size: 11.5px;
    text-align: left;
    cursor: pointer;
  }
  .folder.active {
    border-color: #2b4468;
    background: #131b26;
  }
  .folder .fname {
    font-weight: 700;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .folder .badge {
    margin-left: auto;
    padding: 1px 6px;
    border-radius: 8px;
    background: #26313d;
    color: #9fadbc;
    font: 9px var(--font-mono);
  }
  .offsetrow {
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 10px 11px 6px;
  }
  .offsetrow span {
    font-size: 9px;
    letter-spacing: 0.17em;
    color: var(--muted-2);
    font-weight: 700;
  }
  .offsetrow input {
    flex: 1;
    min-width: 0;
    height: 25px;
    padding: 0 7px;
    border: 1px solid var(--line-2);
    border-radius: 3px;
    background: #0a0e12;
    color: var(--warn);
    font-size: 11.5px;
    font-variant-numeric: tabular-nums;
  }
  .offsetrow input:disabled {
    color: var(--muted-2);
  }
  .search {
    padding: 0 11px 7px;
  }
  .search input {
    width: 100%;
    box-sizing: border-box;
    padding: 5px 8px;
    background: var(--panel-2);
    border: 1px solid var(--line);
    border-radius: 4px;
    color: var(--text);
    font-size: 11px;
  }
  .sr {
    position: absolute;
    width: 1px;
    height: 1px;
    overflow: hidden;
    clip: rect(0 0 0 0);
  }
  .cues {
    list-style: none;
    margin: 0;
    padding: 0 9px 9px;
    overflow-y: auto;
    flex: 1;
    min-height: 0;
    display: flex;
    flex-direction: column;
    gap: 3px;
  }
  .cues li.target {
    box-shadow: inset 0 2px 0 var(--accent);
  }
  .cues li.dragging {
    opacity: 0.45;
  }
  .cue {
    display: flex;
    align-items: center;
    gap: 7px;
    width: 100%;
    min-height: 38px;
    padding: 0 8px 0 0;
    border-radius: 4px;
    border: 1px solid transparent;
    background: #111620;
    color: var(--text);
    text-align: left;
    cursor: grab;
    overflow: hidden;
  }
  .cue:hover {
    background: #151c26;
  }
  .cue.active {
    border-color: #3d7ffb;
    background: #131c2b;
  }
  .cue .bar {
    width: 3px;
    align-self: stretch;
    flex: none;
    background: var(--cue);
  }
  .cue .txt {
    display: flex;
    flex-direction: column;
    gap: 2px;
    min-width: 0;
    padding: 6px 0 6px 6px;
    flex: 1;
  }
  .cue b {
    font-size: 11px;
    font-weight: 600;
    color: #dde6f0;
    line-height: 1.1;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .cue small {
    font-size: 8.5px;
    line-height: 1.1;
    color: #bb6669;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .cue small.addr {
    color: var(--muted-2);
  }
  .cue.muted b {
    color: var(--muted);
    text-decoration: line-through;
  }
  .cue .time {
    font: 9.5px var(--font-mono);
    color: #6a7683;
    font-variant-numeric: tabular-nums;
    flex: none;
  }
  .dot {
    width: 8px;
    height: 8px;
    border-radius: 2px;
  }
  .empty {
    margin: 6px 11px;
    color: var(--muted);
    font-size: 11px;
    line-height: 1.5;
  }
  .hint {
    margin: 0 11px 8px;
    font-size: 10px;
    color: var(--muted-2);
  }
  .music {
    display: flex;
    flex-direction: column;
    gap: 8px;
    padding: 0 9px 9px;
    min-height: 0;
    overflow-y: auto;
  }
  .import {
    padding: 6px 10px;
    background: var(--panel-2);
    border: 1px solid var(--line);
    border-radius: 5px;
    color: var(--text);
    font-size: 11px;
    cursor: pointer;
  }
  .assets {
    list-style: none;
    margin: 0;
    padding: 0;
    display: flex;
    flex-direction: column;
    gap: 3px;
  }
  .assets li {
    display: grid;
    grid-template-columns: 1fr auto auto auto;
    gap: 6px;
    align-items: center;
    padding: 4px 6px;
    background: var(--panel-2);
    border-radius: 4px;
    font-size: 11px;
  }
  .aname {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .adur {
    font: 9px var(--font-mono);
    color: var(--muted);
  }
  .tag {
    font-size: 9px;
    color: var(--ok);
  }
  .add {
    padding: 1px 6px;
    background: transparent;
    border: 1px solid var(--line);
    border-radius: 4px;
    color: var(--text);
    cursor: pointer;
    font-size: 12px;
    line-height: 1.2;
  }
  .add:disabled {
    opacity: 0.4;
    cursor: not-allowed;
  }
  .drop {
    display: grid;
    place-items: center;
    padding: 18px;
    border: 1px dashed var(--line);
    border-radius: 6px;
    color: var(--muted);
    font-size: 11px;
    text-align: center;
  }
</style>
