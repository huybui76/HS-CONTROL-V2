<script lang="ts">
  /**
   * Left sidebar: folders, the cue list, and the music library.
   *
   * The cue list is ordered by start time, because that is how a cue stack is read. Dragging
   * a row moves the cue in that order: the core places it between its new neighbours, which
   * is the only thing a start-time ordering can honestly mean.
   */
  import { fpsById } from '../lib/fps';
  import { t } from '../lib/i18n/index.svelte';
  import { sortedCues } from '../lib/cues';
  import { show } from '../lib/store.svelte';
  import { timecodeOf } from '../lib/timecode';
  import type { Command } from '../lib/types';

  interface Props {
    oncommand?: (cmd: Command) => void;
    selectedCue?: number | null;
    onselect?: (id: number | null) => void;
    onimport?: () => void;
  }
  let { oncommand, selectedCue = null, onselect, onimport }: Props = $props();

  let query = $state('');
  let tab = $state<'cues' | 'music'>('cues');
  let dragging = $state<number | null>(null);
  let dropTarget = $state<number | null>(null);

  const fps = $derived(fpsById(show.snapshot.fps));
  const folder = $derived(show.snapshot.folder);
  const matched = $derived.by(() => {
    const q = query.trim().toLowerCase();
    const all = sortedCues(folder);
    if (!q) return all;
    return all.filter(
      (c) => c.name.toLowerCase().includes(q) || c.address.toLowerCase().includes(q),
    );
  });
  const assets = $derived(show.snapshot.panel.assets);
  const usedAssets = $derived(
    new Set((folder?.clips ?? []).map((c) => c.asset)),
  );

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
    const start = show.playhead.now().toString();
    oncommand?.({ kind: 'add_clip', asset, lane: audio.id, start });
  }
</script>

<aside class="sidebar" aria-label={t('side.cues')}>
  <div class="tabs" role="tablist">
    <button
      role="tab"
      aria-selected={tab === 'cues'}
      class:active={tab === 'cues'}
      onclick={() => (tab = 'cues')}>{t('side.cues')}</button
    >
    <button
      role="tab"
      aria-selected={tab === 'music'}
      class:active={tab === 'music'}
      onclick={() => (tab = 'music')}>{t('side.music')}</button
    >
  </div>

  {#if tab === 'cues'}
    <label class="search">
      <span class="sr">{t('side.search')}</span>
      <input placeholder={t('side.searchPlaceholder')} bind:value={query} />
    </label>

    <div class="folders">
      {#each show.snapshot.folders as f (f.uid)}
        <button
          class="folder"
          class:active={f.uid === folder?.uid}
          onclick={() => oncommand?.({ kind: 'select_folder', uid: f.uid })}
        >
          <span class="dot" style="background: {f.color}"></span>
          <span class="fname">{f.name}</span>
          <span class="fid">{f.id}</span>
        </button>
      {/each}
      {#if show.snapshot.folders.length === 0}
        <p class="empty">{t('side.noFolders')}</p>
      {/if}
    </div>

    <ol class="cues" ondragover={(e) => e.preventDefault()}>
      {#each matched as cue (cue.id)}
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
            onclick={() => onselect?.(cue.id)}
            ondblclick={() => oncommand?.({ kind: 'seek', position: cue.start })}
            title={cue.address}
          >
            <span class="dot" style="background: {cue.color}"></span>
            <span class="name">{cue.name || cue.address || t('side.untitledCue')}</span>
            <span class="time">{timecodeOf(BigInt(cue.start), fps)}</span>
            <span class="mode">{cue.mode[0]?.toUpperCase()}</span>
          </button>
        </li>
      {/each}
    </ol>
    {#if matched.length === 0 && folder}
      <p class="empty">{query.trim() ? t('side.noMatch') : t('side.noCues')}</p>
    {/if}
    {#if matched.length > 1}
      <p class="hint">{t('side.dragHint')}</p>
    {/if}
  {:else}
    <div class="music">
      <button class="import" onclick={() => onimport?.()}>{t('side.import')}</button>
      <p class="empty">{t('side.dropMusicHint')}</p>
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
      <div class="drop" role="note" aria-label={t('side.dropMusic')}>{t('side.dropMusic')}</div>
    </div>
  {/if}
</aside>

<style>
  .sidebar {
    width: 244px;
    flex: 0 0 244px;
    display: flex;
    flex-direction: column;
    gap: 8px;
    padding: 10px;
    border-right: 1px solid var(--line);
    background: var(--panel);
    min-height: 0;
  }
  .tabs {
    display: flex;
    gap: 4px;
  }
  .tabs button {
    flex: 1;
    padding: 5px;
    background: transparent;
    border: 1px solid var(--line);
    border-radius: 5px;
    color: var(--muted);
    font-size: 11px;
    cursor: pointer;
  }
  .tabs button.active {
    color: var(--text);
    border-color: var(--accent);
  }
  .search input {
    width: 100%;
    box-sizing: border-box;
    padding: 6px 8px;
    background: var(--panel-2);
    border: 1px solid var(--line);
    border-radius: 5px;
    color: var(--text);
    font-size: 12px;
  }
  .sr {
    position: absolute;
    width: 1px;
    height: 1px;
    overflow: hidden;
    clip: rect(0 0 0 0);
  }
  .folders {
    display: flex;
    flex-direction: column;
    gap: 2px;
    max-height: 132px;
    overflow-y: auto;
  }
  .folder {
    display: grid;
    grid-template-columns: 8px 1fr auto;
    gap: 6px;
    align-items: center;
    padding: 5px 7px;
    background: transparent;
    border: 1px solid transparent;
    border-radius: 5px;
    color: var(--text);
    font-size: 12px;
    text-align: left;
    cursor: pointer;
  }
  .folder.active {
    border-color: var(--accent);
    background: var(--panel-2);
  }
  .fid {
    font: 9px var(--font-mono);
    color: var(--muted);
  }
  .cues {
    list-style: none;
    margin: 0;
    padding: 0;
    overflow-y: auto;
    flex: 1;
    min-height: 0;
  }
  .cues li.target {
    box-shadow: inset 0 2px 0 var(--accent);
  }
  .cues li.dragging {
    opacity: 0.45;
  }
  .cue {
    display: grid;
    grid-template-columns: 8px 1fr auto 14px;
    gap: 6px;
    align-items: center;
    width: 100%;
    padding: 5px 6px;
    background: transparent;
    border: 1px solid transparent;
    border-radius: 4px;
    color: var(--text);
    font-size: 12px;
    text-align: left;
    cursor: grab;
  }
  .cue:hover {
    background: var(--panel-2);
  }
  .cue.active {
    border-color: var(--accent);
    background: var(--panel-2);
  }
  .cue.muted .name {
    color: var(--muted);
    text-decoration: line-through;
  }
  .cue .name {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .cue .time {
    font: 10px var(--font-mono);
    color: var(--muted);
  }
  .cue .mode {
    font-size: 9px;
    color: var(--muted);
  }
  .dot {
    width: 8px;
    height: 8px;
    border-radius: 2px;
  }
  .empty {
    color: var(--muted);
    font-size: 11px;
    line-height: 1.5;
    margin: 0;
  }
  .hint {
    margin: 0;
    font-size: 10px;
    color: var(--muted);
  }
  .music {
    display: flex;
    flex-direction: column;
    gap: 8px;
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
