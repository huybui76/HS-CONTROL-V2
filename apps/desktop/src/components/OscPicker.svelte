<script lang="ts">
  /**
   * The "pick from OSC" dialog.
   *
   * The operator moves a control in Resolume; the core reports the addresses it heard, with
   * the values they carried. Choosing one binds that address to the cue and, when the
   * values are floats, turns the cue into a Float curve seeded with the value that arrived.
   *
   * It is a panel rather than a floating window because a modal on a show computer is one
   * more thing to dismiss mid-show.
   */
  import { t } from '../lib/i18n/index.svelte';
  import { show } from '../lib/store.svelte';
  import type { Command } from '../lib/types';

  interface Props {
    /** The cue being edited, or `null` to close. */
    cueId: number | null;
    oncommand?: (cmd: Command) => void;
    onclose?: () => void;
  }
  let { cueId, oncommand, onclose }: Props = $props();

  const osc = $derived(show.snapshot.panel.osc);
  const open = $derived(cueId !== null && show.snapshot.panel.midi.learning?.cueId === cueId);

  function pick(address: string, values: unknown[]) {
    if (cueId === null) return;
    oncommand?.({ kind: 'pick_learned', cueId, address, args: values });
    onclose?.();
  }

  function cancel() {
    oncommand?.({ kind: 'learn_cancel' });
    onclose?.();
  }
</script>

{#if open}
  <div class="learn" role="dialog" aria-label={t('learn.title')} aria-modal="false">
    <header>
      <strong>{t('learn.title')}</strong>
      <button onclick={cancel} aria-label={t('learn.cancel')}>×</button>
    </header>
    <p class="hint">{t('learn.hint')}</p>
    {#if osc.learned.length === 0}
      <p class="empty">{t('learn.waiting')}</p>
    {:else}
      <ul>
        {#each osc.learned as learned (learned.address)}
          <li>
            <button class="addr" onclick={() => pick(learned.address, learned.values)}>
              <span class="path">{learned.address}</span>
              <span class="args">
                {#if learned.args}{learned.args}{:else}—{/if}
              </span>
              <span class="hits">×{learned.hits}</span>
            </button>
          </li>
        {/each}
      </ul>
    {/if}
    {#if osc.error}
      <p class="error">{osc.error}</p>
    {/if}
  </div>
{/if}

<style>
  .learn {
    position: fixed;
    right: 264px;
    bottom: 40px;
    width: 380px;
    max-height: 340px;
    display: flex;
    flex-direction: column;
    gap: 6px;
    padding: 10px;
    background: var(--panel);
    border: 1px solid var(--accent);
    border-radius: 8px;
    box-shadow: 0 12px 32px rgba(0, 0, 0, 0.5);
    z-index: 20;
  }
  header {
    display: flex;
    justify-content: space-between;
    align-items: center;
    font-size: 12px;
  }
  header button {
    background: transparent;
    border: none;
    color: var(--muted);
    font-size: 15px;
    cursor: pointer;
  }
  .hint,
  .empty {
    margin: 0;
    font-size: 11px;
    color: var(--muted);
  }
  ul {
    list-style: none;
    margin: 0;
    padding: 0;
    overflow-y: auto;
    display: flex;
    flex-direction: column;
    gap: 3px;
  }
  .addr {
    display: grid;
    grid-template-columns: 1fr auto auto;
    gap: 8px;
    align-items: center;
    width: 100%;
    padding: 5px 8px;
    background: var(--panel-2);
    border: 1px solid var(--line);
    border-radius: 5px;
    color: var(--text);
    font-size: 11px;
    text-align: left;
    cursor: pointer;
  }
  .addr:hover {
    border-color: var(--accent);
  }
  .path {
    font-family: var(--font-mono);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .args {
    font-family: var(--font-mono);
    font-size: 10px;
    color: var(--accent);
  }
  .hits {
    font: 9px var(--font-mono);
    color: var(--muted);
  }
  .error {
    margin: 0;
    font-size: 10px;
    color: var(--danger);
  }
</style>
