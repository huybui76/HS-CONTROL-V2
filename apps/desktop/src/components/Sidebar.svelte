<script lang="ts">
  /**
   * Left column: the transport, the four tabs, the song list and the cue stack.
   *
   * The cue list is ordered by start time, because that is how a cue stack is read. Dragging
   * a row moves the cue in that order: the core places it between its new neighbours, which
   * is the only thing a start-time ordering can honestly mean.
   */
  import { clockDuration, humanBytes } from '../lib/format';
  import { fpsById } from '../lib/fps';
  import { t } from '../lib/i18n/index.svelte';
  import { show } from '../lib/store.svelte';
  import { timecodeOf, timecodeToNanos } from '../lib/timecode';
  import { ui } from '../lib/ui.svelte';
  import type { Command, CueDefView, FolderSummary } from '../lib/types';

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
  /** Which song cards are expanded. A Set, so several can be open at once. */
  let open = $state<Set<number>>(new Set());
  /**
   * How the music library is ordered. `name` is the default because an operator looks for a
   * song by title; the others answer "what is the longest / biggest file?", which is how a
   * show that will not fit in memory gets found.
   */
  let order = $state<'name' | 'length' | 'size'>('name');

  const fps = $derived(fpsById(show.snapshot.fps));
  const folder = $derived(show.snapshot.folder);
  const songs = $derived(show.snapshot.folders);
  const rawAssets = $derived(show.snapshot.panel.assets);
  const audition = $derived(show.snapshot.panel.audition);
  const assets = $derived.by(() => {
    const list = rawAssets.slice();
    if (order === 'name') {
      list.sort((a, b) => a.name.localeCompare(b.name, undefined, { numeric: true }));
    } else if (order === 'length') {
      list.sort((a, b) => Number(BigInt(b.duration) - BigInt(a.duration)));
    } else {
      list.sort((a, b) => b.bytes - a.bytes);
    }
    return list;
  });

  /** The file the audition row is currently pointed at, if it is in the library. */
  const auditioned = $derived(
    audition.asset ? rawAssets.find((a) => a.id === audition.asset) ?? null : null,
  );

  /**
   * Play or pause the audition for one file.
   *
   * Pressing play on the file already loaded resumes it rather than restarting, which is what
   * the button means once a song is loaded; pressing it on another file switches.
   */
  function toggleAudition(id: string) {
    if (audition.playing && audition.asset === id) {
      oncommand?.({ kind: 'audition_pause' });
    } else if (audition.asset === id && !audition.playing) {
      // Resume is a play from the monitor's point of view; the monitor keeps its position.
      oncommand?.({ kind: 'audition_play', asset: id });
    } else {
      oncommand?.({ kind: 'audition_play', asset: id });
    }
  }

  function deleteAsset(id: string, name: string, songs: number) {
    const text =
      songs > 0
        ? t('side.deleteAssetConfirm', { name, songs })
        : t('side.deleteAssetUnused', { name });
    if (!globalThis.confirm?.(text)) return;
    oncommand?.({ kind: 'remove_asset', id });
  }

  /**
   * The song whose cues the card lists. When the operator has not expanded anything, the
   * selected song is open, so the column is not empty on first launch.
   */
  const isOpen = (song: FolderSummary) =>
    open.has(song.uid) || (open.size === 0 && song.uid === folder?.uid);

  /** Cue definitions matching the search, per song. */
  function matchingCues(song: FolderSummary): CueDefView[] {
    const q = query.trim().toLowerCase();
    if (!q) return song.cueDefs;
    return song.cueDefs.filter(
      (c) => c.name.toLowerCase().includes(q) || c.address.toLowerCase().includes(q),
    );
  }

  const anyMatch = $derived(songs.some((s) => matchingCues(s).length > 0));

  function toggle(uid: number) {
    const next = new Set(open);
    // The selected song is open implicitly while nothing is expanded; expanding something
    // must therefore start from what is on screen, or the first click would close it.
    if (next.size === 0 && folder) next.add(folder.uid);
    if (next.has(uid)) next.delete(uid);
    else next.add(uid);
    open = next;
  }

  /** Add a clip at the playhead: the position an operator is looking at. */
  function addClip(asset: string) {
    const audio = folder?.lanes.find((l) => l.kind === 'audio');
    if (!audio) return;
    oncommand?.({ kind: 'add_clip', asset, lane: audio.id, start: show.playhead.now().toString() });
  }

  function setOffset(uid: number, text: string) {
    const value = timecodeToNanos(text.trim(), fps);
    if (value !== null) oncommand?.({ kind: 'set_folder_offset', uid, offset: value.toString() });
  }

  /**
   * Drop a cue definition onto the timeline.
   *
   * The drag carries the definition's id; the timeline decides the lane and the time from
   * where it was released. `text/plain` is the id so a drop on the sidebar's own list can be
   * recognised and ignored.
   */
  function dragCue(event: DragEvent, def: CueDefView) {
    event.dataTransfer?.setData('text/plain', String(def.id));
    event.dataTransfer?.setData('application/x-hs-cue', String(def.id));
    if (event.dataTransfer) event.dataTransfer.effectAllowed = 'copy';
  }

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

  /** Delete a cue definition, and every placement of it, after confirming. */
  function deleteCueDef(def: CueDefView) {
    const name = def.name || def.address || t('side.untitledCue');
    if (!globalThis.confirm?.(t('side.deleteCueDefConfirm', { name }))) return;
    oncommand?.({ kind: 'delete_cue_defs', ids: [def.id] });
  }

  function deleteSong(song: FolderSummary) {
    if (!globalThis.confirm?.(t('side.deleteSongConfirm', { name: song.name }))) return;
    oncommand?.({ kind: 'remove_folder', uid: song.uid });
  }

  /** A short, readable colour for a song card's swatch. */
  const SWATCHES = ['#5ea1ff', '#34e5a0', '#f5b544', '#ff6b5e', '#a78bfa', '#4dd4e0'];

  function cycleColour(song: FolderSummary) {
    const at = SWATCHES.indexOf(song.color);
    const color = SWATCHES[(at + 1) % SWATCHES.length] ?? SWATCHES[0]!;
    oncommand?.({ kind: 'set_folder_color', uid: song.uid, color });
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
      <div class="mhead">
        <h2>{t('side.library')}</h2>
        <span class="pill">{assets.length}</span>
        <div class="grow"></div>
        <button
          class="sort"
          onclick={() =>
            (order = order === 'name' ? 'length' : order === 'length' ? 'size' : 'name')}
          title={order === 'name'
            ? t('side.sortName')
            : order === 'length'
              ? t('side.sortLength')
              : t('side.sortSize')}
          aria-label={order === 'name'
            ? t('side.sortName')
            : order === 'length'
              ? t('side.sortLength')
              : t('side.sortSize')}
        >
          {order === 'name' ? 'A→Z' : order === 'length' ? '▶▶' : 'MB'}
        </button>
      </div>

      <button class="import" onclick={() => onimport?.()}>
        <span class="plus">+</span>
        <span class="ipt">
          <b>{t('side.addMusic')}</b>
          <small>{t('side.importHint')}</small>
        </span>
      </button>

      <div class="playrow" role="toolbar" aria-label={t('side.audition')}>
        <button
          class="pb play"
          class:on={audition.playing}
          disabled={!auditioned}
          onclick={() => auditioned && toggleAudition(auditioned.id)}
          title={audition.playing ? t('side.auditionPause') : t('side.audition')}
          aria-label={audition.playing ? t('side.auditionPause') : t('side.audition')}
        >
          {#if audition.playing}
            <svg viewBox="0 0 16 16" aria-hidden="true">
              <rect x="4" y="3" width="3" height="10" /><rect x="9" y="3" width="3" height="10" />
            </svg>
          {:else}
            <svg viewBox="0 0 16 16" aria-hidden="true"><path d="M5 3l8 5-8 5z" /></svg>
          {/if}
        </button>
        <button
          class="pb"
          disabled={!auditioned}
          onclick={() => oncommand?.({ kind: 'audition_stop' })}
          title={t('side.auditionPause')}
          aria-label={t('side.auditionPause')}
        >
          <svg viewBox="0 0 16 16" aria-hidden="true"><rect x="4" y="4" width="8" height="8" rx="1" /></svg>
        </button>
        <button
          class="pb loop"
          class:on={audition.looping}
          onclick={() => oncommand?.({ kind: 'audition_loop', on: !audition.looping })}
          title={t('side.auditionLoop')}
          aria-label={t('side.auditionLoop')}
          aria-pressed={audition.looping}
        >
          <svg viewBox="0 0 16 16" aria-hidden="true">
            <path d="M3 6h8a2 2 0 012 2M13 10H5a2 2 0 01-2-2" />
            <path d="M10 4l2 2-2 2M6 12l-2-2 2-2" />
          </svg>
        </button>
        <button
          class="pb rate"
          onclick={() => {
            // Cycle through the speeds the core accepts; it refuses anything else.
            const list = [0.5, 0.75, 1, 1.5];
            const at = list.indexOf(audition.speed);
            const speed = list[(at + 1) % list.length] ?? 1;
            oncommand?.({ kind: 'audition_speed', speed });
          }}
          title={t('side.auditionSpeed')}
          aria-label={t('side.auditionSpeed')}
        >
          {audition.speed}×
        </button>
      </div>

      {#if audition.error}
        <p class="aerr">{t('side.auditionFailed')}: {audition.error}</p>
      {/if}

      {#if auditioned}
        <div class="nowplaying">
          <span class="npname" title={auditioned.name}>{auditioned.name}</span>
          <span class="nptime">
            {clockDuration(BigInt(audition.position))} / {clockDuration(BigInt(audition.length))}
          </span>
          <div class="npbar">
            <i
              style="width: {BigInt(audition.length) > 0n
                ? Number((BigInt(audition.position) * 1000n) / BigInt(audition.length)) / 10
                : 0}%"
            ></i>
          </div>
        </div>
      {/if}

      {#if assets.length === 0}
        <p class="empty">{t('side.emptyImport')}</p>
      {:else}
        <ul class="assets">
          {#each assets as asset, i (asset.id)}
            <li class="asset" class:playing={audition.asset === asset.id}>
              <span class="num">{i + 1}.</span>
              <button
                class="amain"
                onclick={() => toggleAudition(asset.id)}
                title={audition.asset === asset.id && audition.playing
                  ? t('side.auditionPause')
                  : t('side.audition')}
              >
                <span class="aname" title={asset.name}>{asset.name}</span>
                <span class="ameta">
                  <span class="fmt" class:wav={asset.ext === 'wav'}>{asset.ext.toUpperCase()}</span>
                  <span>{clockDuration(BigInt(asset.duration))}</span>
                  <span class="dot">·</span>
                  <span>{humanBytes(asset.bytes)}</span>
                  {#if asset.songs > 0}
                    <span class="used">{t('side.usedInSongs', { n: asset.songs })}</span>
                  {/if}
                </span>
              </button>
              <button
                class="aadd"
                onclick={() => addClip(asset.id)}
                title={t('side.addToLane')}
                aria-label="{t('side.addToLane')} {asset.name}"
                disabled={!folder?.lanes.some((l) => l.kind === 'audio')}
              >
                +
              </button>
              <button
                class="adel"
                onclick={() => deleteAsset(asset.id, asset.name, asset.songs)}
                title={t('side.deleteAsset')}
                aria-label="{t('side.deleteAsset')} {asset.name}"
              >
                <svg viewBox="0 0 16 16" aria-hidden="true">
                  <path d="M3 4.5h10M6.5 4.5V3h3v1.5M5 4.5l.6 9h4.8l.6-9" />
                </svg>
              </button>
            </li>
          {/each}
        </ul>
      {/if}
      <div class="drop" role="note">{t('side.dropMusic')}</div>
    </div>
  {:else}
    <label class="search">
      <span class="sr">{t('side.search')}</span>
      <input placeholder={t('side.searchPlaceholder')} bind:value={query} />
    </label>

    <div class="songs">
      {#each songs as song (song.uid)}
        {@const cues = matchingCues(song)}
        {@const expanded = isOpen(song)}
        <section class="song" class:selected={song.uid === folder?.uid}>
          <div class="shead">
            <button
              class="chev"
              class:open={expanded}
              onclick={() => toggle(song.uid)}
              aria-label={song.name}
              aria-expanded={expanded}
            >
              <svg viewBox="0 0 16 16" aria-hidden="true"><path d="M6 3l5 5-5 5z" /></svg>
            </button>
            <button
              class="sname"
              onclick={() => oncommand?.({ kind: 'select_folder', uid: song.uid })}
              title={song.name}
            >
              {song.name}
            </button>
            <span class="badge" class:zero={cues.length === 0}>{cues.length}</span>
            <button
              class="swatch"
              style="--sw: {song.color}"
              onclick={() => cycleColour(song)}
              title={t('side.colorSong')}
              aria-label={t('side.colorSong')}
            ></button>
            <button
              class="del"
              onclick={() => deleteSong(song)}
              disabled={songs.length <= 1}
              title={t('menu.deleteFolder')}
              aria-label={t('menu.deleteFolder')}
            >
              <svg viewBox="0 0 16 16" aria-hidden="true">
                <path d="M3 4.5h10M6.5 4.5V3h3v1.5M5 4.5l.6 9h4.8l.6-9M6.8 7v4.5M9.2 7v4.5" />
              </svg>
            </button>
          </div>

          {#if expanded}
            <label class="offsetrow">
              <span>{t('side.offset')}</span>
              <input
                class="mono"
                value={timecodeOf(BigInt(song.offset), fps)}
                onchange={(e) => setOffset(song.uid, e.currentTarget.value)}
                aria-label={t('side.offset')}
              />
            </label>

            <ol class="cues">
              {#each cues as def (def.id)}
                <li>
                  <button
                    class="cue"
                    class:active={folder?.cues.some(
                      (c) => c.cue === def.id && c.id === selectedCue,
                    )}
                    style="--cue: {def.color}"
                    draggable="true"
                    ondragstart={(e) => dragCue(e, def)}
                    title={t('side.dragToTimeline')}
                    onclick={() => {
                      // Clicking a cue opens the song it belongs to, so the inspector and the
                      // timeline are showing what the operator just pointed at.
                      if (song.uid !== folder?.uid) {
                        oncommand?.({ kind: 'select_folder', uid: song.uid });
                      }
                      const first = folder?.cues.find((c) => c.cue === def.id);
                      onselect?.(first?.id ?? null);
                    }}
                    ondblclick={() => oncommand?.({ kind: 'fire_cue', cue: def.id })}
                  >
                    <i class="bar"></i>
                    <span class="txt">
                      <b>{def.name || def.address || t('side.untitledCue')}</b>
                      {#if !def.address}
                        <small>{t('side.noAddress')}</small>
                      {:else}
                        <small class="addr">{def.address}</small>
                      {/if}
                    </span>
                    <span class="uses" class:zero={def.uses === 0}>
                      {def.uses === 0 ? t('side.unused') : t('side.usesCount', { n: def.uses })}
                    </span>
                  </button>
                  <button
                    class="cuedel"
                    onclick={() => deleteCueDef(def)}
                    title={t('side.deleteCueDef')}
                    aria-label="{t('side.deleteCueDef')} {def.name}"
                  >
                    <svg viewBox="0 0 16 16" aria-hidden="true">
                      <path d="M3 4.5h10M6.5 4.5V3h3v1.5M5 4.5l.6 9h4.8l.6-9" />
                    </svg>
                  </button>
                </li>
              {/each}
            </ol>
            {#if cues.length === 0}
              <p class="empty">
                {query.trim() ? t('side.noMatch') : t('side.noCuesInSong')}
              </p>
            {/if}
          {/if}
        </section>
      {/each}
      {#if songs.length === 0}
        <p class="empty">{t('side.noFolders')}</p>
      {/if}
      {#if query.trim() && !anyMatch}
        <p class="empty">{t('side.noMatch')}</p>
      {/if}
    </div>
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
  .empty {
    margin: 6px 11px;
    color: var(--muted);
    font-size: 11px;
    line-height: 1.5;
  }

  /* ---- songs tab: one card per song, each expandable ---- */
  .songs {
    display: flex;
    flex-direction: column;
    gap: 6px;
    padding: 0 9px 9px;
    overflow-y: auto;
    flex: 1;
    min-height: 0;
  }
  .song {
    border: 1px solid #1e2733;
    border-radius: 6px;
    background: #0e1420;
    overflow: hidden;
    flex: none;
  }
  .song.selected {
    border-color: #2b4a7d;
  }
  .shead {
    display: flex;
    align-items: center;
    gap: 5px;
    padding: 4px 4px 4px 2px;
  }
  .chev {
    flex: none;
    width: 18px;
    height: 22px;
    display: grid;
    place-items: center;
    padding: 0;
    border: 0;
    border-radius: 3px;
    background: transparent;
    color: #8b96a4;
    cursor: pointer;
    transition: transform 0.12s ease;
  }
  .chev.open {
    transform: rotate(90deg);
  }
  .chev svg {
    width: 11px;
    height: 11px;
    fill: currentColor;
  }
  .sname {
    flex: 1;
    min-width: 0;
    padding: 0;
    border: 0;
    background: transparent;
    color: var(--text);
    font-size: 11.5px;
    font-weight: 700;
    text-align: left;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    cursor: pointer;
  }
  .sname:hover {
    color: #fff;
  }
  .shead .badge {
    flex: none;
    min-width: 17px;
    padding: 0 5px;
    border-radius: 8px;
    background: #2447a8;
    color: #dbe6ff;
    font: 9px var(--font-mono);
    text-align: center;
    line-height: 15px;
  }
  .shead .badge.zero {
    background: #26313d;
    color: #8b96a4;
  }
  .swatch {
    flex: none;
    width: 14px;
    height: 14px;
    padding: 0;
    border-radius: 3px;
    border: 1px solid #2f3947;
    background: var(--sw);
    cursor: pointer;
  }
  .del {
    flex: none;
    width: 20px;
    height: 20px;
    padding: 0;
    display: grid;
    place-items: center;
    border: 0;
    border-radius: 3px;
    background: transparent;
    color: #6a7683;
    cursor: pointer;
  }
  .del:hover:not(:disabled) {
    color: var(--danger);
    background: #1d1417;
  }
  .del:disabled {
    opacity: 0.3;
    cursor: default;
  }
  .del svg {
    width: 12px;
    height: 12px;
    fill: none;
    stroke: currentColor;
    stroke-width: 1.2;
    stroke-linecap: round;
    stroke-linejoin: round;
  }
  .cues {
    list-style: none;
    margin: 0;
    padding: 0 5px 5px;
    display: flex;
    flex-direction: column;
    gap: 2px;
  }
  .cues li {
    display: flex;
    align-items: stretch;
    gap: 2px;
  }
  .cues li .cue {
    flex: 1;
    min-width: 0;
  }
  .cuedel {
    flex: none;
    width: 20px;
    padding: 0;
    display: grid;
    place-items: center;
    border: 0;
    border-radius: 3px;
    background: transparent;
    color: #4c5765;
    cursor: pointer;
  }
  .cuedel:hover {
    color: var(--danger);
    background: #1d1417;
  }
  .cuedel svg {
    width: 12px;
    height: 12px;
    fill: none;
    stroke: currentColor;
    stroke-width: 1.2;
    stroke-linecap: round;
    stroke-linejoin: round;
  }
  .uses {
    flex: none;
    align-self: center;
    padding-right: 3px;
    font: 9px var(--font-mono);
    color: #7f8a97;
    white-space: nowrap;
  }
  .uses.zero {
    color: #4d5561;
  }

  /* ---- music tab ---- */
  .mhead {
    display: flex;
    align-items: center;
    gap: 6px;
    padding: 8px 2px 7px;
  }
  .mhead h2 {
    margin: 0;
    font-size: 11.5px;
    font-weight: 800;
    letter-spacing: 0.04em;
    color: #b7c0cb;
    text-transform: uppercase;
  }
  .mhead .pill {
    min-width: 18px;
    height: 16px;
    padding: 0 5px;
    border-radius: 8px;
    background: #2c4bb0;
    color: #dbe6ff;
    font: 9px var(--font-mono);
    line-height: 16px;
    text-align: center;
  }
  .mhead .grow {
    flex: 1;
  }
  .sort {
    padding: 2px 6px;
    border: 1px solid var(--line-2);
    border-radius: 4px;
    background: var(--panel-3);
    color: #bcc8d5;
    font: 9px var(--font-mono);
    cursor: pointer;
  }
  .sort:hover {
    border-color: #33404e;
    color: #fff;
  }
  .import {
    display: flex;
    align-items: center;
    gap: 8px;
    width: 100%;
    box-sizing: border-box;
    padding: 8px;
    margin-bottom: 7px;
    border: 1.5px dashed #3b414b;
    border-radius: 7px;
    background: rgba(18, 21, 26, 0.55);
    color: var(--text);
    cursor: pointer;
    text-align: left;
  }
  .import:hover {
    border-color: #4d5563;
    background: rgba(24, 28, 35, 0.7);
  }
  .import .plus {
    flex: none;
    width: 26px;
    height: 26px;
    border-radius: 6px;
    background: linear-gradient(180deg, #4f74ff, #3a5ae0);
    color: #fff;
    display: grid;
    place-items: center;
    font-size: 17px;
    font-weight: 300;
    line-height: 1;
  }
  .ipt {
    min-width: 0;
  }
  .ipt b {
    display: block;
    font-size: 10.5px;
    font-weight: 700;
    color: #eef3f9;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .ipt small {
    display: block;
    margin-top: 1px;
    font-size: 8.5px;
    color: #717c89;
    letter-spacing: 0.02em;
  }
  .playrow {
    display: grid;
    grid-template-columns: 1fr 1fr 1fr 1fr;
    gap: 4px;
    margin-bottom: 7px;
  }
  .pb {
    height: 26px;
    border-radius: 5px;
    border: 1px solid #333740;
    background: linear-gradient(180deg, #22252c, #181b21);
    color: #c9d2dd;
    cursor: pointer;
    display: grid;
    place-items: center;
    font: 9.5px var(--font-mono);
    padding: 0;
  }
  .pb:hover:not(:disabled) {
    border-color: #4a505b;
    color: #fff;
  }
  .pb:disabled {
    opacity: 0.4;
    cursor: default;
  }
  .pb svg {
    width: 12px;
    height: 12px;
    fill: currentColor;
  }
  .pb.play.on {
    border-color: #37ce94;
    color: #45e6a4;
    background: linear-gradient(180deg, #10251c, #0d1a14);
  }
  .pb.loop.on {
    border-color: #3d68c9;
    color: #6f9dff;
    background: linear-gradient(180deg, #111a2b, #0e1520);
  }
  .pb.loop svg {
    fill: none;
    stroke: currentColor;
    stroke-width: 1.3;
    stroke-linecap: round;
    stroke-linejoin: round;
  }
  .pb.rate {
    font-size: 10.5px;
    font-weight: 700;
  }
  .aerr {
    margin: 0 0 6px;
    font-size: 9.5px;
    color: #ff8588;
    line-height: 1.35;
  }
  .nowplaying {
    display: grid;
    grid-template-columns: 1fr auto;
    gap: 1px 6px;
    margin-bottom: 7px;
    padding: 5px 6px;
    border-radius: 5px;
    background: #101720;
    border: 1px solid #1d2836;
  }
  .npname {
    min-width: 0;
    font-size: 9.5px;
    font-weight: 700;
    color: #dfe8f3;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .nptime {
    font: 9px var(--font-mono);
    color: #7f8a97;
    font-variant-numeric: tabular-nums;
    white-space: nowrap;
  }
  .npbar {
    grid-column: 1 / -1;
    height: 3px;
    margin-top: 3px;
    border-radius: 2px;
    background: #1d2632;
    overflow: hidden;
  }
  .npbar i {
    display: block;
    height: 100%;
    background: #45e6a4;
  }
  .music .assets {
    list-style: none;
    margin: 0;
    padding: 0;
    display: flex;
    flex-direction: column;
    gap: 4px;
  }
  .asset {
    display: flex;
    align-items: center;
    gap: 4px;
    padding: 5px 4px 5px 6px;
    border-radius: 5px;
    border: 1px solid transparent;
    background: #101318;
  }
  .asset.playing {
    border-color: #2a5c46;
    background: #0d1a15;
  }
  .asset .num {
    flex: none;
    font: 9px var(--font-mono);
    color: #7f8a97;
    padding-top: 1px;
  }
  .amain {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: 2px;
    padding: 0;
    border: 0;
    background: transparent;
    color: var(--text);
    text-align: left;
    cursor: pointer;
  }
  .aname {
    font-size: 10.5px;
    font-weight: 700;
    color: #eef3f9;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .ameta {
    display: flex;
    align-items: center;
    gap: 4px;
    font: 8.5px var(--font-mono);
    color: #8b96a4;
    font-variant-numeric: tabular-nums;
  }
  .ameta .dot {
    color: #4d5561;
  }
  .fmt {
    padding: 0 3px;
    border-radius: 3px;
    border: 1px solid #372f4e;
    background: #1e1a2e;
    color: #a99cf5;
    font-weight: 800;
    font-size: 8px;
    letter-spacing: 0.04em;
  }
  .fmt.wav {
    border-color: #22483b;
    background: #131f1a;
    color: #57d6a9;
  }
  .used {
    padding: 0 3px;
    border-radius: 3px;
    background: #2b2113;
    border: 1px solid #4a3a1d;
    color: #d8b06a;
    font-size: 8px;
  }
  .aadd,
  .adel {
    flex: none;
    width: 18px;
    height: 20px;
    padding: 0;
    display: grid;
    place-items: center;
    border: 0;
    border-radius: 3px;
    background: transparent;
    color: #6a7683;
    cursor: pointer;
  }
  .aadd {
    font-size: 13px;
    line-height: 1;
  }
  .aadd:hover:not(:disabled) {
    background: #16202b;
    color: #7ea6ff;
  }
  .aadd:disabled {
    opacity: 0.3;
    cursor: default;
  }
  .adel:hover {
    background: #1d1417;
    color: var(--danger);
  }
  .adel svg {
    width: 11px;
    height: 11px;
    fill: none;
    stroke: currentColor;
    stroke-width: 1.3;
    stroke-linecap: round;
    stroke-linejoin: round;
  }
  .music .drop {
    margin-top: 7px;
    padding: 9px;
    border: 1px dashed var(--line);
    border-radius: 5px;
    color: var(--muted);
    font-size: 9.5px;
    text-align: center;
  }
</style>
