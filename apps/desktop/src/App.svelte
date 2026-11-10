<script lang="ts">
  /**
   * The main window.
   *
   * Layout, top to bottom: the menu bar, the strip with the show-wide switches, then the
   * three columns — songs and cues, the clocks and the timeline, and the tabbed panel — with
   * the cue inspector under the timeline and a status line at the foot.
   *
   * Every command goes through `send`, which reports the core's verdict. A rejected edit is
   * shown rather than swallowed: an operator who typed an invalid OSC address needs to know
   * it did not take.
   */
  import { onMount } from 'svelte';
  import Clocks from './components/Clocks.svelte';
  import CueInspector from './components/CueInspector.svelte';
  import MenuBar from './components/MenuBar.svelte';
  import OscPicker from './components/OscPicker.svelte';
  import RightPanel from './components/RightPanel.svelte';
  import Sidebar from './components/Sidebar.svelte';
  import Strip from './components/Strip.svelte';
  import Timeline from './components/Timeline.svelte';
  import {
    command,
    appVersion,
    onFileDrop,
    onSnapshot,
    pickFile,
    requestSnapshot,
    showMini,
  } from './lib/bridge';
  import { t } from './lib/i18n/index.svelte';
  import { show } from './lib/store.svelte';
  import { ui } from './lib/ui.svelte';
  import type { Command } from './lib/types';

  let selectedCue = $state<number | null>(null);
  let version = $state('dev');
  let timeline = $state<ReturnType<typeof Timeline> | null>(null);
  let toast = $state<string | null>(null);
  /** Every output's send counter, so the status line has one number for "TX". */
  const tx = $derived(show.snapshot.panel.outputs.reduce((sum, o) => sum + o.sent, 0));
  const status = $derived(show.snapshot.status);
  const resolumeGood = $derived(status.resolume.known > 0 && status.resolume.alive > 0);
  let toastTimer: ReturnType<typeof setTimeout> | undefined;

  function notify(text: string) {
    toast = text;
    clearTimeout(toastTimer);
    toastTimer = setTimeout(() => (toast = null), 3200);
  }

  async function send(cmd: Command) {
    const result = await command(cmd);
    if (!result) return;
    show.report(result);
    if (result.ok && result.message) notify(result.message);
    else if (result.ok && result.path) notify(t('common.saved', { path: result.path }));
    // A deleted cue cannot stay selected.
    if (
      result.ok &&
      (cmd.kind === 'delete_cues' || cmd.kind === 'new_project' || cmd.kind === 'open') &&
      selectedCue !== null
    ) {
      selectedCue = null;
    }
  }

  async function importAudio() {
    const path = await pickFile('audio');
    if (path) void send({ kind: 'import_audio', path });
  }

  async function saveAs() {
    const path = await pickFile('save');
    if (path) void send({ kind: 'save', path });
  }

  async function open() {
    const path = await pickFile('open');
    if (path) void send({ kind: 'open', path });
  }

  /** Dropped files are imported as audio; the first one that is not audio is reported. */
  async function dropped(paths: string[]) {
    for (const path of paths) {
      void send({ kind: 'import_audio', path });
    }
  }

  onMount(() => {
    let unlistenSnapshot: (() => void) | undefined;
    let unlistenDrop: (() => void) | undefined;
    let disposed = false;
    void appVersion().then((v) => (version = v));
    // A reload asks for the current state first, so the display is right before the first
    // push arrives: the show itself never noticed the reload.
    void requestSnapshot().then((snapshot) => {
      if (snapshot) show.apply(snapshot);
    });
    void onSnapshot((snapshot) => show.apply(snapshot)).then((fn) => {
      if (disposed) fn();
      else unlistenSnapshot = fn;
    });
    void onFileDrop((paths) => void dropped(paths)).then((fn) => {
      if (disposed) fn();
      else unlistenDrop = fn;
    });

    const onKey = (event: KeyboardEvent) => {
      const target = event.target as HTMLElement | null;
      const typing =
        target &&
        (target.tagName === 'INPUT' ||
          target.tagName === 'TEXTAREA' ||
          target.tagName === 'SELECT' ||
          target.isContentEditable);
      const mod = event.metaKey || event.ctrlKey;
      if (typing) {
        // Escape still cancels a learn, even from a field: that is the panic key.
        if (event.key === 'Escape') void send({ kind: 'learn_cancel' });
        return;
      }
      if (mod && event.key.toLowerCase() === 'z') {
        event.preventDefault();
        void send(event.shiftKey ? { kind: 'redo' } : { kind: 'undo' });
        return;
      }
      if (mod && event.key.toLowerCase() === 's') {
        event.preventDefault();
        void send({ kind: 'save' });
        return;
      }
      if (mod && event.key.toLowerCase() === 'd') {
        event.preventDefault();
        if (selectedCue !== null) void send({ kind: 'duplicate_cues', ids: [selectedCue] });
        return;
      }
      if (mod && event.key.toLowerCase() === 'f') {
        event.preventDefault();
        const root = document.documentElement;
        if (document.fullscreenElement) void document.exitFullscreen();
        else void root.requestFullscreen().catch(() => notify(t('common.notInBrowser')));
        return;
      }
      switch (event.key) {
        case ' ':
          event.preventDefault();
          void send(
            show.snapshot.transport.state === 'playing' ? { kind: 'pause' } : { kind: 'play' },
          );
          break;
        case 'Enter':
        case 'Home':
          event.preventDefault();
          void send({ kind: 'seek', position: '0' });
          break;
        case 'ArrowLeft':
          event.preventDefault();
          void send({ kind: 'nudge', frames: event.shiftKey ? -10 : -1 });
          break;
        case 'ArrowRight':
          event.preventDefault();
          void send({ kind: 'nudge', frames: event.shiftKey ? 10 : 1 });
          break;
        case 't':
        case 'T': {
          const next = show.snapshot.nextCue;
          event.preventDefault();
          void send({ kind: 'seek', position: next ? next.start : '0' });
          break;
        }
        case 's':
        case 'S':
          if (selectedCue !== null) {
            event.preventDefault();
            timeline?.splitSelection();
          }
          break;
        case 'Escape':
          void send({ kind: 'learn_cancel' });
          break;
        case 'Delete':
        case 'Backspace':
          if (selectedCue !== null) {
            event.preventDefault();
            void send({ kind: 'delete_cues', ids: [selectedCue] });
            selectedCue = null;
          }
          break;
        default:
          break;
      }
    };
    window.addEventListener('keydown', onKey);
    return () => {
      disposed = true;
      unlistenSnapshot?.();
      unlistenDrop?.();
      window.removeEventListener('keydown', onKey);
      clearTimeout(toastTimer);
    };
  });
</script>

<div class="app">
  <MenuBar
    oncommand={(cmd) => void send(cmd)}
    onnotice={notify}
    onnewwindow={() => void showMini()}
  />
  <Strip oncommand={(cmd) => void send(cmd)} onminiwindow={() => void showMini()} />

  <div class="main">
    <Sidebar
      oncommand={(cmd) => void send(cmd)}
      selectedCue={selectedCue}
      onselect={(id) => (selectedCue = id)}
      onimport={importAudio}
      onsave={() => void send({ kind: 'save' })}
      onopen={open}
    />

    <section class="centre">
      <Clocks oncommand={(cmd) => void send(cmd)} />

      <div class="tlhead">
        <h3>TIMELINE <em>—</em> {t('timeline.main')}</h3>
        <div class="grow"></div>
        <button onclick={() => void send({ kind: 'add_lane', laneKind: 'video' })}>
          {t('timeline.addVideo')}
        </button>
        <button onclick={() => void send({ kind: 'add_lane', laneKind: 'audio' })}>
          {t('timeline.addAudio')}
        </button>
        <button onclick={() => void send({ kind: 'add_lane', laneKind: 'rec' })}>
          {t('timeline.addRec')}
        </button>
      </div>

      <div class="toolbar">
        <button class="on">{t('timeline.select')}</button>
        <button onclick={() => timeline?.zoomOut()} aria-label={t('transport.zoomOut')}>−</button>
        <button onclick={() => timeline?.zoomIn()} aria-label={t('transport.zoomIn')}>+</button>
        <button onclick={() => timeline?.zoomToFit()}>{t('transport.fit')}</button>
        <span class="vsep"></span>
        <button onclick={() => timeline?.addCue()} title={t('timeline.addCue')}>
          {t('timeline.addCue')}
        </button>
        <button
          onclick={() => selectedCue !== null && timeline?.splitSelection()}
          disabled={selectedCue === null}
          title={t('timeline.split')}
        >
          {t('timeline.split')}
        </button>
        <button
          onclick={() => selectedCue !== null && void send({ kind: 'duplicate_cues', ids: [selectedCue] })}
          disabled={selectedCue === null}
        >
          {t('timeline.copy')}
        </button>
        <button disabled title={t('common.none')}>{t('timeline.paste')}</button>
        <button disabled title={t('common.none')}>{t('timeline.hide')}</button>
        <button
          onclick={() => selectedCue !== null && void send({ kind: 'delete_cues', ids: [selectedCue] })}
          disabled={selectedCue === null}
        >
          {t('timeline.delete')}
        </button>
        <span class="vsep"></span>
        <span class="selcount">
          {selectedCue !== null
            ? t('timeline.selected', { n: 1 })
            : t('timeline.selected', { n: 0 })}
        </span>
        <div class="grow"></div>
        <span class="tlcount">
          {t('timeline.stats', {
            cues: show.snapshot.folder?.cues.length ?? 0,
            lanes: show.snapshot.folder?.lanes.length ?? 0,
          })}
        </span>
      </div>

      <Timeline
        bind:this={timeline}
        oncommand={(cmd) => void send(cmd)}
        onselect={(id) => (selectedCue = id)}
        {selectedCue}
      />

      <CueInspector cueId={selectedCue} oncommand={(cmd) => void send(cmd)} />
    </section>

    <RightPanel oncommand={(cmd) => void send(cmd)} onnotice={notify} />
  </div>

  <OscPicker cueId={selectedCue} oncommand={(cmd) => void send(cmd)} onclose={() => {}} />

  <footer class="statusbar">
    <span>{t('hint.version', { version })}</span>
    <span>{t('hint.shortcuts')}</span>
    <div class="stats">
      <span class="pill" class:ok={resolumeGood} class:bad={!resolumeGood}>
        Resolume <b>{status.resolume.alive}/{status.resolume.known}</b>
      </span>
      <span class="pill" class:ok={status.audio.ok} class:bad={!status.audio.ok}>
        {status.audio.device || t('status.audioNone')}
      </span>
      <span>RX <b>{show.snapshot.panel.osc.received}</b></span>
      <span>TX <b>{tx}</b></span>
      <span>Cue <b>{show.snapshot.folder?.cues.length ?? 0}</b></span>
      <span>Lane <b>{show.snapshot.folder?.lanes.length ?? 0}</b></span>
    </div>
  </footer>

  {#if show.lastError}
    <p class="toast error" role="alert">
      {t('common.error')}: {show.lastError}
    </p>
  {:else if toast}
    <p class="toast" role="status">{toast}</p>
  {/if}
</div>



<style>
  .app {
    display: flex;
    flex-direction: column;
    height: 100vh;
    min-height: 0;
    background: var(--bg);
    color: var(--text);
  }
  .main {
    display: flex;
    flex: 1;
    min-height: 0;
  }
  .centre {
    display: flex;
    flex-direction: column;
    flex: 1;
    min-width: 0;
    min-height: 0;
    background: #0b0e12;
  }
  .tlhead {
    display: flex;
    align-items: center;
    gap: 9px;
    padding: 9px 12px;
    border-bottom: 1px solid var(--line);
    background: #0d1014;
    flex: none;
  }
  .tlhead h3 {
    margin: 0;
    font-size: 11.5px;
    letter-spacing: 0.17em;
    font-weight: 800;
    color: #c8d2de;
  }
  .tlhead h3 em {
    font-style: normal;
    color: #6c7885;
    margin: 0 4px;
  }
  .tlhead button {
    height: 29px;
    padding: 0 12px;
    border-radius: 3px;
    border: 1px solid var(--line-2);
    background: linear-gradient(#1a2028, #151a21);
    color: #d5dfe9;
    font-size: 11.5px;
    font-weight: 700;
    letter-spacing: 0.06em;
    cursor: pointer;
  }
  .tlhead button:hover {
    border-color: #46525f;
    color: #fff;
  }
  .toolbar {
    display: flex;
    align-items: center;
    gap: 4px;
    padding: 6px 11px;
    border-bottom: 1px solid var(--line);
    background: #0f1217;
    flex: none;
    overflow: hidden;
  }
  .toolbar button {
    height: 25px;
    padding: 0 9px;
    border-radius: 3px;
    border: 1px solid var(--line-2);
    background: var(--panel-2);
    color: #bcc7d3;
    font-size: 10.5px;
    white-space: nowrap;
    cursor: pointer;
  }
  .toolbar button:hover:not(:disabled) {
    border-color: #3a4552;
    color: #fff;
  }
  .toolbar button:disabled {
    opacity: 0.45;
    cursor: default;
  }
  .toolbar button.on {
    border-color: #3d7ffb;
    background: linear-gradient(#3b78f0, #2f63d6);
    color: #fff;
    font-weight: 700;
  }
  .vsep {
    width: 1px;
    height: 16px;
    background: var(--line-2);
    margin: 0 4px;
    flex: none;
  }
  .selcount {
    padding: 2px 7px;
    border-radius: 9px;
    border: 1px solid #26374f;
    background: #141f33;
    color: #9dc0ff;
    font-size: 9.5px;
    white-space: nowrap;
  }
  .tlcount {
    font-size: 9.5px;
    color: #6a7683;
    white-space: nowrap;
  }
  .statusbar {
    display: flex;
    align-items: center;
    gap: 14px;
    height: 25px;
    padding: 0 12px;
    border-top: 1px solid var(--line);
    background: #0d1014;
    color: #78848f;
    font-size: 9.5px;
    flex: none;
  }
  .statusbar .stats {
    margin-left: auto;
    display: flex;
    gap: 11px;
    font-variant-numeric: tabular-nums;
  }
  .statusbar b {
    color: #93a0ae;
    font-weight: 600;
  }
  .statusbar .pill.ok b,
  .statusbar .pill.ok {
    color: var(--ok);
  }
  .statusbar .pill.bad b,
  .statusbar .pill.bad {
    color: var(--danger);
  }
  .toast {
    position: fixed;
    left: 50%;
    bottom: 40px;
    transform: translateX(-50%);
    margin: 0;
    padding: 8px 14px;
    border: 1px solid var(--line);
    border-radius: 6px;
    background: var(--panel-2);
    color: var(--text);
    font-size: 12px;
    max-width: 60vw;
    box-shadow: 0 8px 24px rgba(0, 0, 0, 0.4);
  }
  .toast.error {
    border-color: rgba(255, 79, 87, 0.55);
    color: var(--danger);
  }
</style>
