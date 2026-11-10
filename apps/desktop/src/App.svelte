<script lang="ts">
  /**
   * The main window.
   *
   * Layout: status bar on top, transport and clocks, then the cue sidebar, the timeline and
   * the inspector, with the outputs panel on the right. Keyboard shortcuts are bound here so
   * they work whatever has focus (except inside a text field).
   *
   * Every command goes through `send`, which reports the core's verdict. A rejected edit is
   * shown rather than swallowed: an operator who typed an invalid OSC address needs to know
   * it did not take.
   */
  import { onMount } from 'svelte';
  import Clocks from './components/Clocks.svelte';
  import CueInspector from './components/CueInspector.svelte';
  import OscPicker from './components/OscPicker.svelte';
  import RightPanel from './components/RightPanel.svelte';
  import Sidebar from './components/Sidebar.svelte';
  import StatusBar from './components/StatusBar.svelte';
  import Timeline from './components/Timeline.svelte';
  import Transport from './components/Transport.svelte';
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
  import type { Command } from './lib/types';

  let selectedCue = $state<number | null>(null);
  let version = $state('dev');
  let timeline = $state<ReturnType<typeof Timeline> | null>(null);
  let toast = $state<string | null>(null);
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
    if (result.ok && result.path) notify(result.path);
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
  <StatusBar />
  <div class="topbar">
    <Transport oncommand={(cmd) => void send(cmd)} onminiwindow={() => void showMini()} />
    <Clocks />
    <div class="tools">
      <button onclick={() => timeline?.zoomOut()} aria-label={t('transport.zoomOut')}>−</button>
      <button onclick={() => timeline?.zoomIn()} aria-label={t('transport.zoomIn')}>+</button>
      <button onclick={() => timeline?.zoomToFit()}>{t('transport.fit')}</button>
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
    </div>
  </div>

  <div class="main">
    <Sidebar
      oncommand={(cmd) => void send(cmd)}
      selectedCue={selectedCue}
      onselect={(id) => (selectedCue = id)}
      onimport={importAudio}
    />
    <div class="centre">
      <Timeline
        bind:this={timeline}
        oncommand={(cmd) => void send(cmd)}
        onselect={(id) => (selectedCue = id)}
        {selectedCue}
      />
      <footer class="hintbar">
        <span>{t('hint.version', { version })}</span>
        <span>{t('hint.shortcuts')}</span>
      </footer>
    </div>
    <CueInspector cueId={selectedCue} oncommand={(cmd) => void send(cmd)} />
    <RightPanel oncommand={(cmd) => void send(cmd)} onnotice={notify} />
  </div>

  <OscPicker cueId={selectedCue} oncommand={(cmd) => void send(cmd)} onclose={() => {}} />

  {#if show.lastError}
    <p class="toast error" role="alert">
      {t('common.error')}: {show.lastError}
    </p>
  {:else if toast}
    <p class="toast" role="status">{t('common.saved', { path: toast })}</p>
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
  .topbar {
    display: flex;
    align-items: center;
    gap: 16px;
    padding: 10px 12px;
    border-bottom: 1px solid var(--line);
    background: var(--panel);
    flex-wrap: wrap;
  }
  .tools {
    margin-left: auto;
    display: flex;
    gap: 6px;
    align-items: center;
  }
  .tools button {
    padding: 6px 10px;
    height: 34px;
    background: var(--panel-2);
    border: 1px solid var(--line);
    border-radius: 6px;
    color: var(--text);
    font-size: 11px;
    cursor: pointer;
  }
  .tools button:disabled {
    opacity: 0.45;
    cursor: default;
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
  }
  .hintbar {
    display: flex;
    justify-content: space-between;
    gap: 12px;
    padding: 4px 12px;
    border-top: 1px solid var(--line);
    background: var(--panel);
    color: var(--muted);
    font-size: 10px;
  }
  .toast {
    position: fixed;
    left: 50%;
    bottom: 26px;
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
    border-color: rgba(248, 113, 113, 0.55);
    color: var(--danger);
  }
</style>
