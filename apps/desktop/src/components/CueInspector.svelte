<script lang="ts">
  /**
   * The cue properties panel, laid out as three rows under the timeline.
   *
   * The three rows are the three questions an operator asks in order: what is this cue, what
   * does it send, and how does it look. The name, timings and OSC address are on the first
   * two rows because those are the ones touched mid-show; the curve, targets, MIDI and note
   * are behind the disclosure at the bottom, where a mis-click costs nothing.
   *
   * Every field writes through `set_cue`, so the core validates it and the snapshot comes back
   * with whatever was actually accepted. That is what makes an invalid address visibly bounce
   * instead of sitting in the field looking saved.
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

  /** A single argument as the text the operator types. A missing one reads as `1`. */
  const argLabel = $derived.by(() => {
    const first = cue?.args?.[0];
    if (first === undefined || first === null) return cue ? '1' : '';
    return typeof first === 'number' ? String(first) : String(first);
  });

  function setArgs(text: string) {
    const trimmed = text.trim();
    if (!trimmed) {
      patch({ args: [1] });
      return;
    }
    const value = /^-?\d+$/.test(trimmed)
      ? Number.parseInt(trimmed, 10)
      : /^-?\d*\.\d+$/.test(trimmed)
        ? Number.parseFloat(trimmed)
        : trimmed;
    patch({ args: [value] });
  }

  const colorPresets = [
    '#f5b544', '#ffd166', '#d7e05a', '#7bd88f', '#34e5a0', '#37d9c4',
    '#56b6f0', '#4a8fff', '#a78bfa', '#d67af0', '#f06595', '#ff4f57',
    '#ff8a5c', '#8b96a4', '#e6edf5',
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

  const targetValue = $derived(!cue ? 'all' : cue.target === 'all' ? 'all' : 'only');
  const targetIds = $derived(!cue || cue.target === 'all' ? [] : cue.target.only);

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

  /** Fire this cue now, without moving the transport: the "play this one" button. */
  function fireNow() {
    if (!cue) return;
    oncommand?.({ kind: 'fire_cue', cue: cue.id });
  }

  let advanced = $state(false);
</script>

<section class="inspector" aria-label={t('insp.title')}>
  <div class="titlebar">
    <span class="title">{t('insp.title')}</span>
    {#if cue}
      <button class="adv" class:on={advanced} onclick={() => (advanced = !advanced)}>
        {advanced ? '▾' : '▸'} {t('insp.curve')}
      </button>
    {/if}
  </div>

  {#if !cue}
    <p class="empty">{t('insp.empty')}</p>
  {:else}
    <div class="row">
      <label class="fld g2">
        <span>{t('insp.name')}</span>
        <input value={cue.name} oninput={(e) => patch({ name: e.currentTarget.value })} />
      </label>
      <label class="fld g1">
        <span>{t('insp.start')}</span>
        <input
          class="mono num"
          value={timecodeOf(BigInt(cue.start), fps)}
          onchange={(e) => setTime('start', e.currentTarget.value)}
        />
      </label>
      <div class="steps">
        <button class="step" onclick={() => nudgeTime('start', -1)} aria-label={t('insp.earlier')}>−</button>
        <button class="step" onclick={() => nudgeTime('start', 1)} aria-label={t('insp.later')}>+</button>
      </div>
      <label class="fld g1">
        <span>{t('insp.length')}</span>
        <input
          class="mono num"
          value={timecodeOf(BigInt(cue.dur), fps)}
          onchange={(e) => setTime('dur', e.currentTarget.value)}
        />
      </label>
      <button class="play" onclick={fireNow}>{t('insp.playNow')}</button>
    </div>

    <div class="row">
      <label class="fld g2">
        <span>{t('insp.address')}</span>
        <div class="withbtn">
          <input
            class="mono"
            value={cue.address}
            placeholder={t('insp.addressPlaceholder')}
            onchange={(e) => patch({ address: e.currentTarget.value.trim() })}
          />
          <button onclick={learn} title={t('insp.fromOscTitle')}>{t('insp.fromOsc')}</button>
        </div>
      </label>
      <label class="fld wsm">
        <span>{t('insp.args')}</span>
        <input class="mono num" value={argLabel} onchange={(e) => setArgs(e.currentTarget.value)} />
      </label>
      <div class="modes">
        {#each ['trigger', 'piano', 'float'] as mode (mode)}
          <button
            class:on={cue.mode === mode}
            onclick={() => setMode(mode as CueView['mode'])}
            aria-pressed={cue.mode === mode}
          >
            {t(`insp.mode.${mode}Short` as 'insp.mode.triggerShort')}
          </button>
        {/each}
      </div>
    </div>

    <div class="row colors">
      <span class="lbl">{t('insp.colour')}</span>
      <div class="sw">
        {#each colorPresets as color (color)}
          <button
            class="swatch"
            class:on={cue.color === color}
            style="background: {color}"
            onclick={() => patch({ color })}
            aria-label="{t('insp.colour')} {color}"
          ></button>
        {/each}
      </div>
      <button class="soft" onclick={() => patch({ muted: !cue.muted })}>
        {cue.muted ? '◑' : '◐'} {t('insp.hideClip')}
      </button>
    </div>

    {#if learningThis}
      <p class="learning">
        <strong>{t('learn.waiting')}</strong>
        <span>{t('learn.hint')}</span>
        <button onclick={() => oncommand?.({ kind: 'learn_cancel' })}>{t('learn.cancel')}</button>
      </p>
    {/if}

    {#if advanced}
      <div class="advanced">
        {#if cue.mode === 'trigger'}
          <label class="fld">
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
            <label class="fld">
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

        <label class="fld">
          <span>{t('insp.targets')}</span>
          <select
            value={targetValue}
            onchange={(e) =>
              patch({
                target:
                  e.currentTarget.value === 'all'
                    ? 'all'
                    : { only: targetIds.length ? targetIds : outputs.map((o) => o.id) },
              })}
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

        <label class="fld">
          <span>{t('insp.note')}</span>
          <textarea rows="2" value={cue.note} oninput={(e) => patch({ note: e.currentTarget.value })}></textarea>
        </label>

        {#if warnings.length}
          <ul class="warnings">
            {#each warnings as warning (warning)}<li>{warning}</li>{/each}
          </ul>
        {/if}
      </div>
    {/if}
  {/if}
</section>

<style>
  .inspector {
    flex: none;
    border-top: 1px solid var(--line);
    background: var(--panel);
    padding: 7px 11px 9px;
    display: flex;
    flex-direction: column;
    gap: 6px;
    max-height: 42vh;
    overflow-y: auto;
  }
  .titlebar {
    display: flex;
    align-items: center;
    gap: 8px;
  }
  .title {
    font-size: 9px;
    letter-spacing: 0.19em;
    color: #6f7b89;
    font-weight: 800;
    text-transform: uppercase;
  }
  .adv {
    margin-left: auto;
    padding: 2px 7px;
    background: transparent;
    border: 1px solid var(--line-2);
    border-radius: 3px;
    color: var(--muted);
    font-size: 9px;
    cursor: pointer;
  }
  .adv.on {
    color: var(--accent-2);
    border-color: #2f4a75;
  }
  .row {
    display: flex;
    align-items: flex-end;
    gap: 7px;
    min-width: 0;
  }
  .fld {
    display: flex;
    flex-direction: column;
    gap: 3px;
    min-width: 0;
  }
  .fld > span {
    font-size: 8px;
    letter-spacing: 0.15em;
    color: #6f7b89;
    font-weight: 700;
    text-transform: uppercase;
  }
  .g2 {
    flex: 1.4;
  }
  .g1 {
    flex: 1;
  }
  .wsm {
    flex: 0 0 74px;
  }
  input,
  select,
  textarea {
    height: 25px;
    box-sizing: border-box;
    padding: 0 8px;
    background: #0a0e12;
    border: 1px solid var(--line-2);
    border-radius: 3px;
    color: #e3ecf5;
    font-size: 11px;
    font-family: inherit;
    width: 100%;
    min-width: 0;
  }
  textarea {
    height: auto;
    padding: 5px 8px;
    resize: vertical;
  }
  .mono {
    font-family: var(--font-mono);
    font-variant-numeric: tabular-nums;
  }
  .num {
    color: var(--warn);
    text-align: center;
    letter-spacing: 0.05em;
  }
  .withbtn {
    display: flex;
    gap: 4px;
  }
  .withbtn input {
    flex: 1;
  }
  .withbtn button,
  .soft,
  .step,
  .adv,
  .keyshead button,
  .midi button {
    padding: 0 9px;
    height: 25px;
    background: var(--panel-3);
    border: 1px solid var(--line-2);
    border-radius: 3px;
    color: #bcc7d3;
    font-size: 9.5px;
    cursor: pointer;
    white-space: nowrap;
  }
  .withbtn button:hover,
  .soft:hover,
  .step:hover,
  .midi button:hover {
    border-color: #3a4552;
    color: #fff;
  }
  .steps {
    display: flex;
    gap: 3px;
  }
  .step {
    width: 22px;
    padding: 0;
    display: grid;
    place-items: center;
  }
  .play {
    height: 25px;
    padding: 0 11px;
    border-radius: 3px;
    border: 1px solid #3d7ffb;
    background: #111c30;
    color: #a7c3ff;
    font-size: 10.5px;
    white-space: nowrap;
    cursor: pointer;
  }
  .play:hover {
    background: #16253f;
    color: #d0dcff;
  }
  .modes {
    display: flex;
    gap: 3px;
    flex: none;
  }
  .modes button {
    height: 25px;
    padding: 0 10px;
    border-radius: 3px;
    border: 1px solid var(--line-2);
    background: var(--panel-2);
    color: #b6c2cf;
    font-size: 10.5px;
    white-space: nowrap;
    cursor: pointer;
  }
  .modes button.on {
    border-color: #9a7722;
    background: #1f1a0c;
    color: var(--warn);
  }
  .colors {
    align-items: center;
  }
  .lbl {
    font-size: 8px;
    letter-spacing: 0.15em;
    color: #6f7b89;
    font-weight: 700;
    flex: none;
  }
  .sw {
    display: flex;
    gap: 4px;
    flex-wrap: wrap;
  }
  .swatch {
    width: 15px;
    height: 15px;
    padding: 0;
    border-radius: 3px;
    border: 1px solid rgba(0, 0, 0, 0.4);
    cursor: pointer;
  }
  .swatch.on {
    box-shadow: 0 0 0 2px rgba(255, 255, 255, 0.6);
  }
  .soft {
    margin-left: auto;
    display: flex;
    align-items: center;
    gap: 5px;
  }
  .advanced {
    display: flex;
    flex-wrap: wrap;
    gap: 10px;
    padding-top: 4px;
    border-top: 1px solid var(--line);
  }
  .advanced > .fld {
    flex: 1 1 190px;
  }
  .learning {
    display: flex;
    align-items: center;
    gap: 10px;
    margin: 0;
    padding: 6px 9px;
    border: 1px solid rgba(245, 181, 68, 0.4);
    border-radius: 4px;
    background: rgba(245, 181, 68, 0.08);
    color: var(--warn);
    font-size: 10px;
  }
  .keys ol {
    list-style: none;
    margin: 4px 0 0;
    padding: 0;
    display: flex;
    flex-direction: column;
    gap: 3px;
    max-height: 132px;
    overflow-y: auto;
  }
  .keys li {
    display: flex;
    gap: 4px;
  }
  .keys .time {
    width: 96px;
    flex: none;
  }
  .keys .val {
    width: 68px;
    flex: none;
  }
  .keyshead {
    display: flex;
    align-items: center;
    gap: 6px;
    font-size: 8px;
    letter-spacing: 0.15em;
    color: #6f7b89;
    font-weight: 700;
    text-transform: uppercase;
  }
  .keyshead button {
    margin-left: auto;
    height: 20px;
  }
  .targets {
    list-style: none;
    margin: 4px 0 0;
    padding: 0;
    display: flex;
    flex-direction: column;
    gap: 2px;
  }
  .check {
    display: flex;
    align-items: center;
    gap: 6px;
    font-size: 10px;
  }
  .check input {
    width: auto;
    height: auto;
  }
  .addr {
    margin-left: auto;
    font: 9px var(--font-mono);
    color: var(--muted-2);
  }
  .midi {
    display: flex;
    align-items: center;
    gap: 8px;
    font-size: 10px;
  }
  .midi .k {
    font-size: 8px;
    letter-spacing: 0.15em;
    color: #6f7b89;
    font-weight: 700;
  }
  .midi .none {
    color: var(--muted-2);
  }
  .warnings {
    flex: 1 1 100%;
    list-style: none;
    margin: 0;
    padding: 0;
    display: flex;
    flex-direction: column;
    gap: 2px;
  }
  .warnings li {
    font-size: 9.5px;
    color: var(--warn);
  }
  .empty {
    margin: 4px 0;
    font-size: 11px;
    color: var(--muted);
  }
</style>
