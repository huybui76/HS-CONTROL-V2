<script lang="ts">
  /**
   * The menu bar.
   *
   * Every item is a command that already exists somewhere else in the app, or it is
   * disabled: a menu entry that silently does nothing is worse than a greyed-out one, because
   * the operator keeps pressing it. The items that are not built yet say so in their title.
   */
  import { pickFile } from '../lib/bridge';
  import { FPS_ALL } from '../lib/fps';
  import { t } from '../lib/i18n/index.svelte';
  import { i18n } from '../lib/i18n/index.svelte';
  import { show } from '../lib/store.svelte';
  import { ui, ZOOM_MAX, ZOOM_MIN } from '../lib/ui.svelte';
  import type { Command } from '../lib/types';
  import type { FpsId } from '../lib/fps';

  interface Props {
    oncommand?: (cmd: Command) => void;
    onnotice?: (text: string) => void;
    onnewwindow?: () => void;
  }
  let { oncommand, onnotice, onnewwindow }: Props = $props();

  const status = $derived(show.snapshot.status);
  const folder = $derived(show.snapshot.folder);

  /** A menu item. `hint` is the shortcut, `why` the reason it is disabled. */
  interface Item {
    label: string;
    hint?: string;
    run?: () => void;
    why?: string;
    separator?: boolean;
  }

  let projectName = $state('');
  $effect(() => {
    projectName = show.snapshot.projectName;
  });

  async function saveAs() {
    const path = await pickFile('save');
    if (path) oncommand?.({ kind: 'save', path });
  }

  async function open() {
    const path = await pickFile('open');
    if (path) oncommand?.({ kind: 'open', path });
  }

  function goFullscreen() {
    const root = document.documentElement;
    if (document.fullscreenElement) void document.exitFullscreen();
    else void root.requestFullscreen().catch(() => onnotice?.(t('common.notInBrowser')));
  }

  function showPanel(tab: 'osc' | 'lan' | 'rec' | 'midi' | 'other') {
    ui.setRightTab(tab);
    ui.closeMenu();
  }

  const fileMenu = $derived<Item[]>([
    { label: t('menu.newFile'), hint: 'Ctrl+N', run: () => oncommand?.({ kind: 'new_project' }) },
    { label: t('menu.openFile'), hint: 'Ctrl+O', run: () => void open() },
    { label: '', separator: true },
    { label: t('menu.save'), hint: 'Ctrl+S', run: () => oncommand?.({ kind: 'save' }) },
    { label: t('menu.saveAs'), hint: 'Ctrl+Shift+S', run: () => void saveAs() },
    { label: '', separator: true },
    {
      label: t('menu.deleteFolder'),
      run: () => folder && oncommand?.({ kind: 'remove_folder', uid: folder.uid }),
      why: show.snapshot.folders.length <= 1 ? 'a show needs one song' : undefined,
    },
    { label: t('menu.quit') },
  ]);

  const editMenu = $derived<Item[]>([
    { label: t('menu.undo'), hint: 'Ctrl+Z', run: () => oncommand?.({ kind: 'undo' }) },
    { label: t('menu.redo'), hint: 'Ctrl+Y', run: () => oncommand?.({ kind: 'redo' }) },
    { label: '', separator: true },
    { label: t('menu.cutClip'), hint: 'S', why: 'select a cue in the timeline first' },
    { label: t('menu.copyClip'), hint: 'Ctrl+D', why: 'select a cue in the timeline first' },
    { label: t('menu.pasteAtPlayhead'), hint: 'Ctrl+V', why: 'select a cue in the timeline first' },
    { label: t('menu.deleteClip'), hint: 'Del', why: 'select a cue in the timeline first' },
    { label: '', separator: true },
    { label: t('menu.theme'), why: 'one theme, tuned for a dark control room' },
    { label: '', separator: true },
    {
      label: t('menu.ltcSettings'),
      run: () => {
        ui.setRightTab('rec');
        ui.closeMenu();
      },
    },
  ]);

  const viewMenu = $derived<Item[]>([
    { label: t('menu.fullscreen'), hint: 'Ctrl+F', run: goFullscreen },
    { label: '', separator: true },
    { label: t('menu.ltcWaveform'), run: () => showPanel('rec') },
    { label: t('menu.oscMonitor'), run: () => showPanel('osc') },
    { label: '', separator: true },
    { label: t('menu.oscAddresses'), run: () => showPanel('osc') },
    { label: t('menu.webRemote'), run: () => showPanel('other') },
    { label: t('menu.backup'), run: () => showPanel('lan') },
  ]);

  const windowMenu = $derived<Item[]>([
    { label: t('menu.minimise') },
    { label: t('menu.maximise') },
    { label: t('menu.centre') },
    { label: '', separator: true },
    { label: t('menu.tileScreen'), hint: 'Ctrl+F', run: goFullscreen },
    { label: '', separator: true },
    { label: t('menu.miniPanel'), run: () => onnewwindow?.() },
    { label: '', separator: true },
    {
      label: `${show.snapshot.projectName || t('app.untitled')} — ${t('menu.projectCues')}`,
      run: () => showPanel('other'),
    },
  ]);

  const helpMenu = $derived<Item[]>([
    { label: t('menu.shortcuts'), run: () => onnotice?.(t('hint.shortcuts')) },
    { label: '', separator: true },
    { label: t('menu.licences') },
    { label: '', separator: true },
    { label: t('menu.about'), run: () => onnotice?.(`HS Control 0.1.0 · ${status.audio.device || t('status.audioNone')}`) },
  ]);

  const langMenu = $derived<Item[]>([
    {
      label: t('menu.languageVi'),
      hint: i18n.locale === 'vi' ? '✓' : '',
      run: () => i18n.set('vi'),
    },
    {
      label: t('menu.languageEn'),
      hint: i18n.locale === 'en' ? '✓' : '',
      run: () => i18n.set('en'),
    },
  ]);

  const menus = $derived([
    { key: 'file', label: t('menu.file'), items: fileMenu },
    { key: 'edit', label: t('menu.edit'), items: editMenu },
    { key: 'view', label: t('menu.view'), items: viewMenu },
    { key: 'window', label: t('menu.window'), items: windowMenu },
    { key: 'help', label: t('menu.help'), items: helpMenu },
    { key: 'lang', label: t('menu.language'), items: langMenu },
  ]);

  /** Hovering another title while one is open switches to it, the way a native menu does. */
  function hover(key: string) {
    if (ui.menu !== null) ui.menu = key;
  }

  function run(item: Item) {
    if (item.why) return;
    ui.closeMenu();
    item.run?.();
  }
</script>

<svelte:window onclick={() => ui.closeMenu()} onkeydown={(e) => e.key === 'Escape' && ui.closeMenu()} />

<header class="menubar">
  <div class="brand">HS<em>CONTROL</em></div>

  {#each menus as menu (menu.key)}
    <div class="slot">
      <button
        class="title"
        class:open={ui.menu === menu.key}
        onclick={(e) => {
          e.stopPropagation();
          ui.toggleMenu(menu.key);
        }}
        onmouseenter={() => hover(menu.key)}
        aria-haspopup="menu"
        aria-expanded={ui.menu === menu.key}
      >
        {menu.label}
      </button>
      {#if ui.menu === menu.key}
        <div class="dropdown" role="menu">
          {#each menu.items as item, i (i)}
            {#if item.separator}
              <div class="sep"></div>
            {:else}
              <button
                class="item"
                class:off={Boolean(item.why)}
                role="menuitem"
                disabled={Boolean(item.why)}
                title={item.why}
                onclick={() => run(item)}
              >
                <span>{item.label}</span>
                {#if item.hint}<span class="k">{item.hint}</span>{/if}
              </button>
            {/if}
          {/each}
        </div>
      {/if}
    </div>
  {/each}

  <div class="end">
    <label class="proj">
      <i class="sq" class:dirty={status.dirty}></i>
      <input
        value={projectName}
        placeholder={t('app.untitled')}
        onchange={(e) =>
          oncommand?.({ kind: 'set_project_name', name: e.currentTarget.value.trim() })}
        aria-label={t('insp.name')}
      />
    </label>
    <label class="fps">
      <span>FPS</span>
      <select
        value={show.snapshot.fps}
        onchange={(e) =>
          oncommand?.({ kind: 'set_fps', fps: e.currentTarget.value as FpsId })}
        aria-label={t('transport.fps')}
      >
        {#each FPS_ALL as rate (rate.id)}
          <option value={rate.id}>{rate.id}</option>
        {/each}
      </select>
    </label>

    <label class="slider" title={t('strip.zoom')}>
      <span class="ic">◇</span>
      <input
        type="range"
        min={Math.round(ZOOM_MIN * 100)}
        max={Math.round(ZOOM_MAX * 100)}
        value={Math.round(ui.zoom * 100)}
        oninput={(e) => ui.setZoom(Number(e.currentTarget.value) / 100)}
        aria-label={t('strip.zoom')}
      />
      <b>{Math.round(ui.zoom * 100)}%</b>
    </label>
    <label class="slider" title={t('strip.laneHeight')}>
      <span class="ic">▤</span>
      <input
        type="range"
        min="24"
        max="96"
        value={ui.laneHeight}
        oninput={(e) => ui.setLaneHeight(Number(e.currentTarget.value))}
        aria-label={t('strip.laneHeight')}
      />
      <b>{ui.laneHeight}px</b>
    </label>

    <button class="pill" class:on={ui.compact} onclick={() => ui.toggleCompact()}>
      {t('strip.small')}
    </button>
    <button
      class="gear"
      title={t('side.folderSettings')}
      onclick={() => {
        ui.setRightTab('other');
        ui.closeMenu();
      }}
    >
      ⚙
    </button>
  </div>
</header>

<style>
  .menubar {
    display: flex;
    align-items: stretch;
    gap: 1px;
    height: 44px;
    padding: 0 10px;
    background: #0d1014;
    border-bottom: 1px solid var(--line);
    flex: none;
  }
  .brand {
    display: flex;
    align-items: center;
    gap: 3px;
    padding-right: 14px;
    font-size: 12px;
    font-weight: 800;
    letter-spacing: 0.06em;
    color: var(--text);
  }
  .brand em {
    font-style: normal;
    color: var(--warn);
  }
  .slot {
    position: relative;
    display: flex;
  }
  .title {
    padding: 0 13px;
    background: transparent;
    border: 0;
    border-radius: 3px;
    color: #e2e9f1;
    font-size: 14px;
    font-weight: 600;
    cursor: default;
    white-space: nowrap;
  }
  .title:hover,
  .title.open {
    background: #232932;
  }
  .dropdown {
    position: absolute;
    top: 42px;
    left: 0;
    min-width: 330px;
    padding: 7px 0;
    background: #191d23;
    border: 1px solid #2d343e;
    border-radius: 4px;
    box-shadow: 0 22px 50px rgba(0, 0, 0, 0.66);
    z-index: 90;
  }
  .item {
    display: flex;
    align-items: center;
    gap: 12px;
    width: 100%;
    padding: 9px 20px;
    background: transparent;
    border: 0;
    color: #eef3f9;
    font-size: 14px;
    font-weight: 600;
    text-align: left;
    cursor: default;
    white-space: nowrap;
  }
  .item:hover:not(:disabled) {
    background: #252b34;
  }
  .item.off {
    color: #6b7481;
  }
  .item .k {
    margin-left: auto;
    padding-left: 24px;
    color: #7d8794;
    font-size: 12px;
    font-weight: 500;
  }
  .sep {
    height: 1px;
    margin: 7px 0;
    background: #2b323b;
  }

  .end {
    margin-left: auto;
    display: flex;
    align-items: center;
    gap: 9px;
  }
  .proj {
    display: flex;
    align-items: center;
    gap: 7px;
    padding: 5px 10px;
    background: var(--panel-2);
    border: 1px solid var(--line-2);
    border-radius: 5px;
  }
  .proj input {
    width: 108px;
    background: transparent;
    border: 0;
    color: #dbe4ee;
    font-size: 12px;
  }
  .proj .sq {
    width: 9px;
    height: 9px;
    border-radius: 2px;
    background: var(--ok);
  }
  .proj .sq.dirty {
    background: var(--warn);
  }
  .fps {
    display: flex;
    align-items: center;
    gap: 6px;
  }
  .fps span {
    font-size: 9.5px;
    letter-spacing: 0.16em;
    color: var(--muted-2);
    font-weight: 700;
  }
  .fps select {
    padding: 5px 8px;
    background: var(--panel-2);
    border: 1px solid var(--line-2);
    border-radius: 5px;
    font-size: 12px;
  }
  .slider {
    display: flex;
    align-items: center;
    gap: 7px;
  }
  .slider .ic {
    color: var(--muted-2);
    font-size: 10px;
  }
  .slider input {
    width: 70px;
    accent-color: var(--text);
  }
  .slider b {
    min-width: 36px;
    font-size: 10.5px;
    font-weight: 500;
    color: #a8b3c0;
    text-align: right;
    font-variant-numeric: tabular-nums;
  }
  .pill {
    padding: 6px 10px;
    background: var(--panel-2);
    border: 1px solid var(--line-2);
    border-radius: 5px;
    color: #b6c1ce;
    font-size: 9.5px;
    letter-spacing: 0.14em;
    cursor: pointer;
  }
  .pill.on {
    border-color: var(--accent);
    color: var(--accent);
  }
  .gear {
    width: 32px;
    height: 28px;
    border-radius: 6px;
    border: 1px solid #3d7ffb;
    background: linear-gradient(#3b78f0, #2f63d6);
    color: #fff;
    font-size: 14px;
    cursor: pointer;
  }
</style>
