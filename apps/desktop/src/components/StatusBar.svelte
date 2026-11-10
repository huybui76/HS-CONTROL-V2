<script lang="ts">
  /** The top bar: project, fps, and the state of everything the show depends on. */
  import { t } from '../lib/i18n/index.svelte';
  import { i18n } from '../lib/i18n/index.svelte';
  import { show } from '../lib/store.svelte';

  const status = $derived(show.snapshot.status);
  const resolumeGood = $derived(status.resolume.known > 0 && status.resolume.alive > 0);
  const ltcGood = $derived(status.ltc === 'locked');
  const ltcWarn = $derived(status.ltc === 'freewheel' || status.ltc === 'no_signal');
  const ltcText = $derived(
    {
      none: t('status.ltcOff'),
      no_signal: t('status.ltcNoSignal'),
      freewheel: t('status.ltcFreewheel'),
      locked: t('status.ltcLocked'),
    }[status.ltc],
  );
</script>

<header class="bar">
  <div class="left">
    <strong class="project">{show.snapshot.projectName || t('app.untitled')}</strong>
    {#if status.dirty}
      <span class="dot dirty" title={t('app.unsaved')} aria-label={t('app.unsaved')}></span>
    {/if}
    <span class="fps">{show.snapshot.fps} {t('app.fps')}</span>
  </div>
  <div class="right">
    <span
      class="pill"
      class:ok={resolumeGood}
      class:bad={!resolumeGood}
      title={t('status.resolumeTitle')}
    >
      {t('status.resolume', { alive: status.resolume.alive, known: status.resolume.known })}
    </span>
    <span class="pill" class:ok={ltcGood} class:warn={ltcWarn} title={t('status.ltc', { state: ltcText })}>
      {t('status.ltc', { state: ltcText })}
    </span>
    <span
      class="pill"
      class:ok={status.audio.ok}
      class:bad={!status.audio.ok}
      title={status.audio.error ?? t('status.audioError')}
    >
      {status.audio.device || t('status.audioNone')}
    </span>
    <span
      class="pill"
      class:ok={status.backup === 'active'}
      class:warn={status.backup === 'conflict'}
    >
      {t('status.backup', {
        state:
          {
            off: t('status.backupOff'),
            active: t('status.backupActive'),
            following: t('status.backupFollowing'),
            conflict: t('status.backupConflict'),
          }[status.backup] ?? status.backup,
      })}
    </span>
    <label class="lang" title={t('status.language')}>
      <select
        value={i18n.locale}
        onchange={(e) => i18n.set(e.currentTarget.value === 'en' ? 'en' : 'vi')}
        aria-label={t('status.language')}
      >
        <option value="vi">VI</option>
        <option value="en">EN</option>
      </select>
    </label>
  </div>
</header>

<style>
  .bar {
    display: flex;
    justify-content: space-between;
    align-items: center;
    gap: 16px;
    padding: 8px 12px;
    border-bottom: 1px solid var(--line);
    background: var(--panel);
  }
  .left,
  .right {
    display: flex;
    align-items: center;
    gap: 8px;
  }
  .project {
    font-size: 13px;
  }
  .dot {
    width: 7px;
    height: 7px;
    border-radius: 50%;
  }
  .dot.dirty {
    background: var(--warn);
  }
  .fps {
    color: var(--muted);
    font-size: 11px;
  }
  .pill {
    padding: 3px 8px;
    border: 1px solid var(--line);
    border-radius: 999px;
    font-size: 11px;
    color: var(--muted);
    white-space: nowrap;
  }
  .pill.ok {
    color: var(--ok);
    border-color: rgba(74, 222, 128, 0.35);
  }
  .pill.warn {
    color: var(--warn);
    border-color: rgba(250, 204, 21, 0.4);
  }
  .pill.bad {
    color: var(--danger);
    border-color: rgba(248, 113, 113, 0.4);
  }
  .lang select {
    padding: 3px 4px;
    background: var(--panel-2);
    border: 1px solid var(--line);
    border-radius: 5px;
    color: var(--text);
    font-size: 10px;
    cursor: pointer;
  }
</style>
