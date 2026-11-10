<script lang="ts">
  /**
   * The cue properties panel.
   *
   * Every field writes through `set_cue`, so the core validates it and the snapshot comes
   * back with whatever was actually accepted. That is what makes an invalid address visibly
   * bounce instead of sitting in the field looking saved.
   */
  import { fpsById } from '../lib/fps';
  import { t } from '../lib/i18n/index.svelte';
  import { looksLikeAddress, normaliseKeys, toIncoming } from '../lib/cues';
  import { show } from '../lib/store.svelte';
  import { timecodeOf, timecodeToNanos } from '../lib/timecode';
  import type { Command, CueView, KeyView } from '../lib/types';

  interface Props {
    cueId?: number | null;
    oncommand?: (cmd: Command) => void;
  }
  let { cueId = null, oncommand }: Props = $props();

  const fps = $derived(fpsById(show.snapshot.fps));
  const cue = $derived(show.snapshot.folder?.cues.find((c) => c.id === cueId) ?? null);
  const outputs = $derived(show.snapshot.panel.outputs);
  const learning = $derived(show.snapshot.panel.midi.learning);
  const learningThis = $derived(learning?.cueId === cue?.id);

  function patch(changes: Partial<CueView>) {
    if (!cue) return;
    oncommand?.({ kind: 'set_cue', cue: toIncoming(cue, changes) });
  }

  function setTime(field: 'start' | 'dur', text: string) {
    const value = timecodeToNanos(text, fps);
    if (value === null) return;
    patch({ [field]: value.toString() } as Partial<CueView>);
  }

  function oneFrame(): bigint {
    return (BigInt(fps.den) * 1_000_000_000n + BigInt(fps.num) - 1n) / BigInt(fps.num);
  }

  function nudgeTime(field: 'start' | 'dur', frames: number) {
    if (!cue) return;
    const current = BigInt(cue[field]) + oneFrame() * BigInt(frames);
    patch({ [field]: (current < 0n ? 0n : current).toString() } as Partial<CueView>);
  }

  function setChase(text: string) {
    const trimmed = text.trim();
    if (!trimmed) {
      patch({ chase: undefined });
      return;
    }
    const value = timecodeToNanos(trimmed, fps);
    if (value === null || value === 0n) return;
    patch({ chase: value.toString() });
  }

  const colorPresets = [
    '#5ea1ff', '#3dffa0', '#ffd166', '#ff8a5c', '#ff5c8a', '#c084fc',
    '#22d3ee', '#a3e635', '#f472b6', '#94a3b8',
  ];

  /** Keyframe edits are local until the field loses focus, so typing is not fought. */
  function editKey(index: number, changes: Partial<KeyView>) {
    if (!cue?.keys) return;
    const keys = cue.keys.map((k, i) => (i === index ? { ...k, ...changes } : k));
    patch({ keys: normaliseKeys(keys, cue.dur) });
  }

  function deleteKey(index: number) {
    if (!cue?.keys) return;
    const keys = cue.keys.filter((_, i) => i !== index);
    // A Float cue with no keys would send nothing; keep at least one.
    patch({ keys: keys.length > 0 ? normaliseKeys(keys, cue.dur) : cue.keys.slice(0, 1) });
  }

  function addKey() {
    if (!cue) return;
    const keys = cue.keys ?? [];
    const at = keys.length === 0 ? 0n : BigInt(keys[keys.length - 1]!.at);
    const value = keys.length === 0 ? 0 : keys[keys.length - 1]!.value;
    const next: KeyView[] = [...keys, { at: at.toString(), value }];
    patch({ keys: normaliseKeys(next, cue.dur) });
  }

  function setMode(mode: CueView['mode']) {
    if (!cue) return;
    if (mode === 'float') {
      // Switching to Float with no curve leaves nothing to send, so seed one that fades in.
      const keys: KeyView[] =
        cue.keys && cue.keys.length > 0
          ? cue.keys
          : [
              { at: '0', value: 0 },
              { at: cue.dur, value: 1 },
            ];
      patch({ mode, keys, interp: cue.interp ?? 'linear' });
      return;
    }
    patch({ mode });
  }

  const targetValue = $derived(
    !cue ? 'all' : cue.target === 'all' ? 'all' : 'only',
  );
  const targetIds = $derived(
    !cue || cue.target === 'all' ? [] : cue.target.only,
  );

  function toggleTarget(id: string) {
    if (!cue) return;
    const current = targetIds.includes(id)
      ? targetIds.filter((x) => x !== id)
      : [...targetIds, id];
    if (current.length === 0) {
      patch({ target: 'all' });
      return;
    }
    patch({ target: { only: current } });
  }

  const warnings = $derived.by(() => {
    if (!cue) return [];
    const list: string[] = [];
    if (!cue.address) list.push(t('insp.warn.noAddress'));
    else if (!looksLikeAddress(cue.address)) list.push(t('insp.warn.badAddress'));
    if (cue.mode === 'float' && (!cue.keys || cue.keys.length === 0)) {
      list.push(t('insp.warn.emptyCurve'));
    }
    if (cue.muted) list.push(t('insp.warn.muted'));
    const usable = outputs.filter((o) => o.enabled && o.state === 'ready');
    if (cue.target === 'all' && usable.length === 0) list.push(t('insp.warn.noTarget'));
    if (cue.target !== 'all' && cue.target.only.length === 0) list.push(t('insp.warn.noTarget'));
    return list;
  });

  function learn() {
    if (!cue) return;
    oncommand?.({ kind: 'learn_start', cueId: cue.id, transport: null });
  }

  function clearMidi() {
    if (!cue) return;
    oncommand?.({ kind: 'clear_midi', cueId: cue.id });
  }
</script>

<aside class="inspector" aria-label={t('insp.title')}>
  <h2>{t('insp.title')}</h2>
  {#if !cue}
    <p class="empty">{t('insp.empty')}</p>
  {:else}
    <label>
      <span>{t('insp.name')}</span>
      <input value={cue.name} oninput={(e) => patch({ name: e.currentTarget.value })} />
    </label>

    <div class="row">
      <label class="grow">
        <span>{t('insp.start')}</span>
        <input
          class="mono"
          value={timecodeOf(BigInt(cue.start), fps)}
          onchange={(e) => setTime('start', e.currentTarget.value)}
        />
      </label>
      <button
        class="step"
        onclick={() => nudgeTime('start', -1)}
        aria-label={t('insp.earlier')}
      >
        −
      </button>
      <button
        class="step"
        onclick={() => nudgeTime('start', 1)}
        aria-label={t('insp.later')}
      >
        +
      </button>
      <label class="grow">
        <span>{t('insp.length')}</span>
        <input
          class="mono"
          value={timecodeOf(BigInt(cue.dur), fps)}
          onchange={(e) => setTime('dur', e.currentTarget.value)}
        />
      </label>
    </div>

    <fieldset>
      <legend>{t('insp.mode')}</legend>
      <div class="segmented">
        {#each ['trigger', 'piano', 'float'] as mode (mode)}
          <button
            class:active={cue.mode === mode}
            onclick={() => setMode(mode as CueView['mode'])}
            aria-pressed={cue.mode === mode}
          >
            {t(`insp.mode.${mode}` as 'insp.mode.trigger')}
          </button>
        {/each}
      </div>
    </fieldset>

    <label>
      <span>{t('insp.address')}</span>
      <div class="row">
        <input
          class="mono grow"
          value={cue.address}
          placeholder={t('insp.addressPlaceholder')}
          onchange={(e) => patch({ address: e.currentTarget.value.trim() })}
        />
        <button onclick={learn} title={t('insp.fromOscTitle')}>{t('insp.fromOsc')}</button>
      </div>
    </label>

    {#if learningThis}
      <p class="learning">
        <strong>{t('learn.waiting')}</strong>
        <span>{t('learn.hint')}</span>
        <button onclick={() => oncommand?.({ kind: 'learn_cancel' })}>{t('learn.cancel')}</button>
      </p>
    {/if}

    {#if cue.mode === 'trigger'}
      <label>
        <span>{t('insp.chase')}</span>
        <input
          class="mono"
          placeholder={t('insp.chaseOff')}
          value={cue.chase ? timecodeOf(BigInt(cue.chase), fps) : ''}
          onchange={(e) => setChase(e.currentTarget.value)}
        />
      </label>
    {/if}

    {#if cue.mode === 'float'}
      <div class="keys">
        <div class="keyshead">
          <span>{t('insp.keyframes')}</span>
          <button onclick={addKey}>{t('insp.addKey')}</button>
        </div>
        <ol>
          {#each cue.keys ?? [] as key, index (index)}
            <li>
              <input
                class="mono time"
                value={timecodeOf(BigInt(key.at), fps)}
                onchange={(e) => {
                  const at = timecodeToNanos(e.currentTarget.value, fps);
                  if (at !== null) editKey(index, { at: at.toString() });
                }}
                aria-label="{t('insp.start')} {index + 1}"
              />
              <input
                class="val"
                type="number"
                min="0"
                max="1"
                step="0.01"
                value={key.value}
                onchange={(e) => editKey(index, { value: Number(e.currentTarget.value) })}
                aria-label={t('insp.value', { n: index + 1 })}
              />
              <button class="step" onclick={() => deleteKey(index)} aria-label={t('insp.delete')}>
                ×
              </button>
            </li>
          {/each}
        </ol>
        <label class="interp">
          <span>{t('insp.interp')}</span>
          <select
            value={cue.interp ?? 'linear'}
            onchange={(e) => patch({ interp: e.currentTarget.value as CueView['interp'] })}
          >
            <option value="linear">{t('insp.interp.linear')}</option>
            <option value="hold">{t('insp.interp.hold')}</option>
            <option value="ease">{t('insp.interp.ease')}</option>
          </select>
        </label>
      </div>
    {/if}

    <fieldset>
      <legend>{t('insp.targets')}</legend>
      <select
        value={targetValue}
        onchange={(e) =>
          patch({ target: e.currentTarget.value === 'all' ? 'all' : { only: targetIds.length ? targetIds : outputs.map((o) => o.id) } })}
      >
        <option value="all">{t('insp.targetAll')}</option>
        <option value="only">{t('insp.targetOnly')}</option>
      </select>
      {#if targetValue === 'only'}
        <ul class="targets">
          {#each outputs as output (output.id)}
            <li>
              <label class="check">
                <input
                  type="checkbox"
                  checked={targetIds.includes(output.id)}
                  onchange={() => toggleTarget(output.id)}
                />
                {output.name}
                <span class="addr">{output.host}:{output.port}</span>
              </label>
            </li>
          {/each}
        </ul>
      {/if}
    </fieldset>

    <div class="toggles">
      <label class="check">
        <input type="checkbox" checked={cue.muted} onchange={(e) => patch({ muted: e.currentTarget.checked })} />
        {t('insp.muted')}
      </label>
    </div>

    <label>
      <span>{t('insp.colour')}</span>
      <div class="swatches">
        {#each colorPresets as color (color)}
          <button
            class="swatch"
            class:active={cue.color === color}
            style="background: {color}"
            onclick={() => patch({ color })}
            aria-label="{t('insp.colour')} {color}"
          ></button>
        {/each}
      </div>
    </label>

    <label>
      <span>{t('insp.note')}</span>
      <textarea rows="2" value={cue.note} oninput={(e) => patch({ note: e.currentTarget.value })}></textarea>
    </label>

    <div class="midi">
      <span class="k">{t('insp.midi')}</span>
      {#if cue.midi}
        <span class="mono">
          {cue.midi.kind === 'note' ? 'Note' : 'CC'} {cue.midi.number} · ch {cue.midi.channel + 1}
        </span>
        <button onclick={learn}>{t('insp.relearn')}</button>
        <button onclick={clearMidi}>{t('insp.clearMidi')}</button>
      {:else}
        <span class="none">{t('insp.midiNone')}</span>
        <button onclick={learn}>{t('insp.learn')}</button>
      {/if}
    </div>

    {#if warnings.length}
      <ul class="warnings">
        {#each warnings as warning (warning)}<li>{warning}</li>{/each}
      </ul>
    {/if}
  {/if}
</aside>

<style>
  .inspector {
    width: 300px;
    flex: 0 0 300px;
    display: flex;
    flex-direction: column;
    gap: 10px;
    padding: 12px;
    border-left: 1px solid var(--line);
    background: var(--panel);
    overflow-y: auto;
  }
  h2 {
    margin: 0;
    font-size: 11px;
    letter-spacing: 0.1em;
    text-transform: uppercase;
    color: var(--muted);
  }
  label {
    display: flex;
    flex-direction: column;
    gap: 4px;
    font-size: 11px;
    color: var(--muted);
  }
  .row {
    display: flex;
    gap: 6px;
    align-items: flex-end;
  }
  .grow {
    flex: 1;
    min-width: 0;
  }
  input,
  select,
  textarea {
    width: 100%;
    box-sizing: border-box;
    padding: 6px 8px;
    background: var(--panel-2);
    border: 1px solid var(--line);
    border-radius: 5px;
    color: var(--text);
    font-size: 12px;
    font-family: inherit;
  }
  input.mono,
  .mono {
    font-family: var(--font-mono);
    font-variant-numeric: tabular-nums;
  }
  button {
    padding: 6px 10px;
    background: var(--panel-2);
    border: 1px solid var(--line);
    border-radius: 5px;
    color: var(--text);
    font-size: 11px;
    cursor: pointer;
  }
  button:hover {
    border-color: var(--accent);
  }
  button.step {
    padding: 6px 8px;
  }
  fieldset {
    border: none;
    padding: 0;
    margin: 0;
    display: flex;
    flex-direction: column;
    gap: 4px;
  }
  legend {
    padding: 0 0 4px;
    font-size: 11px;
    color: var(--muted);
  }
  .segmented {
    display: grid;
    grid-template-columns: repeat(3, 1fr);
    gap: 4px;
  }
  .segmented button.active {
    background: var(--accent);
    border-color: var(--accent);
    color: #08111f;
    font-weight: 600;
  }
  .swatches {
    display: flex;
    gap: 4px;
    flex-wrap: wrap;
  }
  .swatch {
    width: 22px;
    height: 22px;
    padding: 0;
    border-radius: 4px;
    border: 2px solid transparent;
  }
  .swatch.active {
    border-color: #fff;
  }
  .midi {
    display: flex;
    gap: 8px;
    align-items: center;
    font-size: 11px;
    flex-wrap: wrap;
  }
  .midi .none {
    color: var(--muted);
  }
  .k {
    color: var(--muted);
    letter-spacing: 0.08em;
  }
  .check {
    flex-direction: row;
    align-items: center;
    gap: 6px;
    font-size: 11px;
    color: var(--text);
  }
  .check input {
    width: auto;
  }
  .toggles {
    display: flex;
  }
  .targets {
    list-style: none;
    margin: 4px 0 0;
    padding: 0;
    display: flex;
    flex-direction: column;
    gap: 3px;
  }
  .addr {
    color: var(--muted);
    font: 9px var(--font-mono);
  }
  .keys {
    display: flex;
    flex-direction: column;
    gap: 4px;
  }
  .keyshead {
    display: flex;
    justify-content: space-between;
    align-items: center;
    font-size: 11px;
    color: var(--muted);
  }
  .keys ol {
    list-style: none;
    margin: 0;
    padding: 0;
    display: flex;
    flex-direction: column;
    gap: 3px;
  }
  .keys li {
    display: grid;
    grid-template-columns: 1fr 78px 30px;
    gap: 4px;
  }
  .keys .val {
    font-family: var(--font-mono);
  }
  .interp {
    margin-top: 4px;
  }
  .learning {
    display: flex;
    flex-direction: column;
    gap: 4px;
    margin: 0;
    padding: 8px;
    border: 1px solid rgba(94, 161, 255, 0.45);
    border-radius: 6px;
    background: rgba(94, 161, 255, 0.09);
    font-size: 11px;
    color: var(--text);
  }
  .learning span {
    color: var(--muted);
  }
  .warnings {
    margin: 0;
    padding: 8px 8px 8px 24px;
    border: 1px solid rgba(250, 204, 21, 0.35);
    border-radius: 6px;
    background: rgba(250, 204, 21, 0.07);
    color: var(--warn);
    font-size: 11px;
  }
  .empty {
    color: var(--muted);
    font-size: 12px;
  }
</style>
