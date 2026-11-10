<script lang="ts">
  /**
   * Right panel: OSC outputs, OSC input and learn, the web remote QR, MIDI and the backup
   * state.
   *
   * This is the panel an operator looks at when something is wrong, so it states the facts
   * first (which output failed and why, which device is missing) and puts the controls
   * underneath.
   */
  import qrcode from 'qrcode-generator';
  import { pickFile } from '../lib/bridge';
  import { t } from '../lib/i18n/index.svelte';
  import { show } from '../lib/store.svelte';
  import type { Command } from '../lib/types';

  interface Props {
    oncommand?: (cmd: Command) => void;
    /** The OSC address picked during a learn, for the inspector to consume. */
    onnotice?: (text: string) => void;
  }
  let { oncommand, onnotice }: Props = $props();

  const status = $derived(show.snapshot.status);
  const panel = $derived(show.snapshot.panel);
  const automation = $derived(panel.automation);

  /** A data-URL QR for the remote address. Regenerated only when the URL changes. */
  const qr = $derived.by(() => {
    const url = panel.remote.url;
    if (!url || !panel.remote.enabled) return null;
    try {
      const code = qrcode(0, 'M');
      code.addData(url);
      code.make();
      return code.createDataURL(4, 8);
    } catch {
      return null;
    }
  });

  const lanDecision = $derived(
    {
      active: t('right.lanDecision.active'),
      following: t('right.lanDecision.following'),
      taken_over: t('right.lanDecision.taken_over'),
    }[panel.lan.decision.replace(/:.*$/, '')] ?? t('right.lanDecision.standby'),
  );

  const labels: Record<string, string> = $derived({
    ready: t('right.outputReady'),
    disabled: t('right.outputDisabled'),
    unavailable: t('right.outputUnavailable'),
  });

  async function saveAs() {
    const path = await pickFile('save');
    if (path) oncommand?.({ kind: 'save', path });
  }

  async function open() {
    const path = await pickFile('open');
    if (path) oncommand?.({ kind: 'open', path });
  }

  async function importAudio() {
    const path = await pickFile('audio');
    if (path) oncommand?.({ kind: 'import_audio', path });
  }

  function editOutput(id: string, field: 'host' | 'port', text: string) {
    if (field === 'host') {
      oncommand?.({ kind: 'set_output', id, host: text.trim() });
      return;
    }
    const port = Number.parseInt(text, 10);
    if (Number.isFinite(port) && port > 0 && port < 65536) {
      oncommand?.({ kind: 'set_output', id, port });
    }
  }

  const errorText = $derived(show.lastError);
  const notice = $derived(show.notice);
  let noticeShown = $state<string | null>(null);

  $effect(() => {
    if (notice && notice !== noticeShown) {
      noticeShown = notice;
      onnotice?.(notice);
    }
  });

  let pinDraft = $state<string | null>(null);
  let newOscPort = $state('');
  function applyOscPort() {
    const port = Number.parseInt(newOscPort, 10);
    if (Number.isFinite(port) && port > 0 && port < 65536) {
      oncommand?.({ kind: 'set_osc_port', port });
      newOscPort = '';
    }
  }

  let projectName = $state('');
  $effect(() => {
    projectName = show.snapshot.projectName;
  });
</script>

<aside class="right" aria-label={t('right.outputs')}>
  {#if errorText}
    <p class="error" role="alert">
      <strong>{t('common.error')}:</strong>
      {errorText}
    </p>
  {/if}

  <section>
    <h2>{t('insp.name')}</h2>
    <input
      value={projectName}
      onchange={(e) => oncommand?.({ kind: 'set_project_name', name: e.currentTarget.value.trim() })}
      aria-label={t('insp.name')}
    />
    <div class="buttons">
      <button onclick={() => oncommand?.({ kind: 'save' })}>{t('right.save')}</button>
      <button onclick={saveAs}>{t('right.saveAs')}</button>
      <button onclick={open}>{t('right.open')}</button>
      <button onclick={() => oncommand?.({ kind: 'recover' })}>{t('right.recover')}</button>
      <button onclick={() => oncommand?.({ kind: 'new_project' })}>{t('right.new')}</button>
    </div>
  </section>

  <section>
    <h2>{t('right.outputs')}</h2>
    {#if panel.outputs.length === 0}
      <p class="empty">{t('right.noOutputs')}</p>
    {/if}
    {#each panel.outputs as output (output.id)}
      <div class="output">
        <div class="head">
          <label class="check">
            <input
              type="checkbox"
              checked={output.enabled}
              onchange={(e) =>
                oncommand?.({ kind: 'set_output', id: output.id, enabled: e.currentTarget.checked })}
              aria-label="{t('right.outputEnabled')} {output.name}"
            />
            <span class="name">{output.name}</span>
          </label>
          <span
            class="state"
            class:ok={output.state === 'ready'}
            class:warn={output.state === 'disabled'}
            class:bad={output.state === 'unavailable'}
          >
            {labels[output.state]}
          </span>
          <button
            class="icon"
            onclick={() => oncommand?.({ kind: 'remove_output', id: output.id })}
            aria-label="{t('right.removeOutput')} {output.name}"
            title={t('right.removeOutput')}
          >
            ×
          </button>
        </div>
        <div class="addr">
          <input
            class="host"
            value={output.host}
            onchange={(e) => editOutput(output.id, 'host', e.currentTarget.value)}
            aria-label="{t('right.outputHost')} {output.name}"
          />
          <input
            class="port mono"
            value={output.port}
            onchange={(e) => editOutput(output.id, 'port', e.currentTarget.value)}
            aria-label="{t('right.outputPort')} {output.name}"
          />
        </div>
        {#if output.error}
          <p class="why">{output.error}</p>
        {/if}
        <p class="counters">
          {t('insp.outputCounters', { sent: output.sent, errors: output.errors })}
        </p>
      </div>
    {/each}
    <button onclick={() => oncommand?.({ kind: 'add_output' })}>{t('right.addOutput')}</button>
  </section>

  <section>
    <h2>{t('right.oscIn')}</h2>
    <p class="state" class:bad={!!panel.osc.error}>
      {panel.osc.bind}
      {#if !panel.osc.running}<span class="bad"> · {t('right.outputUnavailable')}</span>{/if}
    </p>
    {#if panel.osc.error}
      <p class="why">{panel.osc.error}</p>
    {/if}
    <p class="counters">{t('right.oscReceived', { n: panel.osc.received })}</p>
    <div class="addr">
      <input
        class="port mono"
        placeholder={String(panel.osc.bind.split(':').pop() ?? 7000)}
        bind:value={newOscPort}
        aria-label={t('right.oscPort')}
      />
      <button onclick={applyOscPort} disabled={!newOscPort}>{t('right.oscPort')}</button>
      <button onclick={() => oncommand?.({ kind: 'retry_osc' })}>{t('right.oscRetry')}</button>
    </div>
  </section>

  <section>
    <h2>{t('right.remote')}</h2>
    {#if !panel.remote.enabled}
      <p class="empty">{t('right.remoteOff')}</p>
      <button onclick={() => oncommand?.({ kind: 'set_remote', enabled: true })}>
        {t('right.remoteOn')}
      </button>
    {:else}
      {#if panel.remote.running}
        {#if qr}
          <img
            class="qr"
            src={qr}
            alt="QR {panel.remote.url}"
            width="150"
            height="150"
          />
        {:else}
          <p class="empty">{t('right.remoteNoAddress')}</p>
        {/if}
        <p class="url mono">{panel.remote.url || '—'}</p>
        <a class="open" href={panel.remote.url} target="_blank" rel="noreferrer">
          {t('right.remoteOpen')}
        </a>
        <p class="counters">
          {t('right.remoteClients', { n: panel.remote.clients })}
          {#if panel.remote.mdns}
            · {t('right.remoteMdns', { name: panel.remote.mdns })}
          {/if}
        </p>
      {:else}
        <p class="why">
          {t('right.remoteError')}{#if panel.remote.error}: {panel.remote.error}{/if}
        </p>
      {/if}
      {#if panel.remote.warning}
        <p class="warnText">{panel.remote.warning}</p>
      {/if}
      <p class="why">{t('right.remoteWarning')}</p>
      <label class="field">
        <span>{t('right.remotePort')}</span>
        <input
          class="mono"
          type="number"
          min="1"
          max="65535"
          value={panel.remote.port}
          onchange={(e) => {
            const port = Number.parseInt(e.currentTarget.value, 10);
            if (Number.isFinite(port) && port > 0 && port < 65536) {
              oncommand?.({ kind: 'set_remote', enabled: true, port });
            }
          }}
          aria-label={t('right.remotePort')}
        />
      </label>
      <label class="field">
        <span>{t('right.remotePin')}</span>
        <input
          class="mono"
          type="text"
          inputmode="numeric"
          maxlength="6"
          value={pinDraft ?? ''}
          placeholder={t('right.remotePinHint')}
          oninput={(e) => (pinDraft = e.currentTarget.value)}
          onchange={(e) =>
            oncommand?.({
              kind: 'set_remote',
              enabled: true,
              pin: e.currentTarget.value.trim() || null,
            })}
          aria-label={t('right.remotePin')}
        />
      </label>
      <button onclick={() => oncommand?.({ kind: 'set_remote', enabled: false })}>
        {t('right.remoteOffButton')}
      </button>
    {/if}
  </section>

  <section>
    <h2>{t('right.midi')}</h2>
    <p class="state">
      {panel.midi.open ? t('right.midiOpen') : t('right.midiClosed')}
      {#if panel.midi.learning}
        <span class="warn"> · {t('insp.learning')}</span>
      {/if}
    </p>
    {#if panel.midi.error}
      <p class="why">{panel.midi.error}</p>
    {/if}
    <select
      value={panel.midi.input ?? ''}
      onchange={(e) =>
        oncommand?.({ kind: 'set_midi_input', name: e.currentTarget.value || null })}
      aria-label={t('right.midi')}
    >
      <option value="">{t('right.midiNone')}</option>
      {#each panel.midi.inputs as input (input)}
        <option value={input}>{input}</option>
      {/each}
    </select>
  </section>

  <section>
    <h2>{t('right.automation', {})}</h2>
    <label class="check">
      <input
        type="checkbox"
        checked={automation.ltcEnabled}
        onchange={(e) => oncommand?.({ kind: 'set_ltc', on: e.currentTarget.checked })}
      />
      {t('transport.ltc')}
      <span class="state" class:ok={automation.ltcOpen} class:bad={automation.ltcEnabled && !automation.ltcOpen}>
        {automation.ltcEnabled
          ? automation.ltcOpen
            ? t('right.midiOpen')
            : t('right.outputUnavailable')
          : t('common.off')}
      </span>
    </label>
    <label class="field">
      <span>{t('right.ltcChannel')}</span>
      <input
        class="mono"
        value={automation.ltcChannel + 1}
        onchange={(e) => {
          const channel = Number.parseInt(e.currentTarget.value, 10);
          if (Number.isFinite(channel) && channel >= 1 && channel <= 16) {
            oncommand?.({ kind: 'set_ltc_channel', channel: channel - 1 });
          }
        }}
        aria-label={t('right.ltcChannel')}
      />
    </label>
    <label class="field" title={t('right.ltcDevice')}>
      <span>{t('right.ltcDevice')}</span>
      <input
        class="mono"
        value={automation.ltcDevice ?? ''}
        placeholder={t('insp.defaultDevice')}
        onchange={(e) =>
          oncommand?.({ kind: 'set_ltc_device', device: e.currentTarget.value.trim() || null })}
        aria-label={t('right.ltcDevice')}
      />
    </label>
    <p class="counters">{t('insp.ltcFrames', { n: automation.ltcFrames })}</p>
  </section>

  <section>
    <h2>{t('right.lan')}</h2>
    {#if !panel.lan.enabled}
      <p class="empty">{t('right.lanOff')}</p>
      <button onclick={() => oncommand?.({ kind: 'set_lan', enabled: true, role: 'backup' })}>
        {t('right.lanOn')}
      </button>
    {:else}
      <p class="state" class:bad={!panel.lan.maySend} class:ok={panel.lan.maySend}>
        {panel.lan.maySend ? t('right.lanMaySend') : t('right.lanQuiet')}
        · {lanDecision}
      </p>
      {#if panel.lan.holder}
        <p class="why">{panel.lan.holder}</p>
      {/if}
      {#if panel.lan.projectDiffers}
        <p class="warnText">{t('right.lanProjectDiffers')}</p>
      {/if}
      {#if panel.lan.error}
        <p class="why">{t('right.lanError')}: {panel.lan.error}</p>
      {/if}
      <label class="field">
        <span>{t('right.lanRole')}</span>
        <select
          value={panel.lan.role}
          onchange={(e) =>
            oncommand?.({
              kind: 'set_lan',
              enabled: true,
              role: e.currentTarget.value === 'backup' ? 'backup' : 'main',
            })}
          aria-label={t('right.lanRole')}
        >
          <option value="main">{t('right.lanMain')}</option>
          <option value="backup">{t('right.lanBackup')}</option>
        </select>
      </label>
      <label class="field">
        <span>{t('right.lanName')}</span>
        <input
          value={panel.lan.peers.length === 0 ? '' : ''}
          placeholder={show.snapshot.projectName}
          onchange={(e) =>
            oncommand?.({ kind: 'set_lan', enabled: true, name: e.currentTarget.value.trim() })}
          aria-label={t('right.lanName')}
        />
      </label>
      <p class="counters">{t('right.lanPeers')}</p>
      {#if panel.lan.peers.length === 0}
        <p class="empty">{t('right.lanNoPeers')}</p>
      {:else}
        <ul class="peers">
          {#each panel.lan.peers as peer (peer.node)}
            <li>
              <span class="pname">{peer.name}</span>
              <span class="prole">{peer.role} · p{peer.priority}</span>
              <span class="psilence">{t('right.lanSilence', { ms: peer.silenceMs })}</span>
            </li>
          {/each}
        </ul>
      {/if}
      <button onclick={() => oncommand?.({ kind: 'claim_show' })} title={t('right.lanClaimTitle')}>
        {t('right.lanClaim')}
      </button>
      <button onclick={() => oncommand?.({ kind: 'set_lan', enabled: false })}>
        {t('common.off')}
      </button>
    {/if}
  </section>

  <section>
    <h2>{t('right.backup')}</h2>
    <p class="state" class:bad={status.backup === 'conflict'}>
      {status.backup === 'active' ? t('right.backupActive') : t('right.backupOff')}
    </p>
  </section>

  <section>
    <h2>{t('right.assets')}</h2>
    {#if panel.assets.length === 0}
      <p class="empty">{t('right.noAssets')}</p>
    {/if}
    <ul class="assets">
      {#each panel.assets as asset (asset.id)}
        <li>
          <span class="aname" title={asset.name}>{asset.name}</span>
          <button
            class="icon"
            onclick={() => oncommand?.({ kind: 'remove_asset', id: asset.id })}
            aria-label="{t('insp.delete')} {asset.name}"
            title={t('insp.delete')}
          >
            ×
          </button>
        </li>
      {/each}
    </ul>
    <button onclick={importAudio}>{t('side.import')}</button>
  </section>

  <section>
    <h2>{t('right.problems')}</h2>
    {#if panel.problems.length === 0}
      <p class="empty">{t('right.noProblems')}</p>
    {:else}
      <ul class="problems">
        {#each panel.problems as problem (problem)}<li>{problem}</li>{/each}
      </ul>
    {/if}
  </section>
</aside>

<style>
  .right {
    width: 244px;
    flex: 0 0 244px;
    display: flex;
    flex-direction: column;
    gap: 14px;
    padding: 12px;
    border-left: 1px solid var(--line);
    background: var(--panel);
    overflow-y: auto;
  }
  section {
    display: flex;
    flex-direction: column;
    gap: 6px;
  }
  h2 {
    margin: 0;
    font-size: 10px;
    letter-spacing: 0.1em;
    text-transform: uppercase;
    color: var(--muted);
  }
  .empty {
    margin: 0;
    font-size: 11px;
    line-height: 1.5;
    color: var(--muted);
  }
  .state {
    margin: 0;
    font-size: 11px;
    color: var(--text);
  }
  .state.bad .bad,
  .bad {
    color: var(--danger);
  }
  .warn {
    color: var(--warn);
  }
  .counters {
    margin: 0;
    font: 9px var(--font-mono);
    color: var(--muted);
  }
  .why {
    margin: 0;
    font-size: 10px;
    line-height: 1.4;
    color: var(--danger);
  }
  .error {
    margin: 0;
    padding: 8px;
    border: 1px solid rgba(248, 113, 113, 0.4);
    border-radius: 6px;
    background: rgba(248, 113, 113, 0.09);
    color: var(--danger);
    font-size: 11px;
  }
  input,
  select {
    width: 100%;
    box-sizing: border-box;
    padding: 5px 7px;
    background: var(--panel-2);
    border: 1px solid var(--line);
    border-radius: 5px;
    color: var(--text);
    font-size: 11px;
    font-family: inherit;
  }
  .mono {
    font-family: var(--font-mono);
    font-variant-numeric: tabular-nums;
  }
  button {
    padding: 5px 9px;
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
  button:disabled {
    opacity: 0.45;
    cursor: default;
  }
  button.icon {
    padding: 1px 6px;
    line-height: 1.2;
  }
  .buttons {
    display: flex;
    flex-wrap: wrap;
    gap: 4px;
  }
  .output {
    display: flex;
    flex-direction: column;
    gap: 4px;
    padding: 7px;
    border: 1px solid var(--line);
    border-radius: 6px;
  }
  .output .head {
    display: flex;
    align-items: center;
    gap: 6px;
  }
  .output .name {
    font-size: 11px;
  }
  .output .state {
    margin-left: auto;
    font-size: 9px;
  }
  .state.ok {
    color: var(--ok);
  }
  .state.warn {
    color: var(--warn);
  }
  .state.bad {
    color: var(--danger);
  }
  .check {
    display: flex;
    align-items: center;
    gap: 5px;
    font-size: 11px;
  }
  .check input {
    width: auto;
  }
  .addr {
    display: flex;
    gap: 4px;
  }
  .addr .host {
    flex: 1;
    min-width: 0;
    font-family: var(--font-mono);
  }
  .addr .port {
    width: 64px;
  }
  .field {
    display: flex;
    align-items: center;
    gap: 6px;
    font-size: 10px;
    color: var(--muted);
  }
  .field input {
    width: 64px;
  }
  .qr {
    align-self: center;
    image-rendering: pixelated;
    background: #fff;
    padding: 4px;
    border-radius: 4px;
  }
  .url {
    margin: 0;
    font-size: 10px;
    color: var(--text);
    word-break: break-all;
  }
  .open {
    color: var(--accent);
    font-size: 11px;
  }
  .warnText {
    margin: 0;
    font-size: 10px;
    line-height: 1.4;
    color: var(--warn);
  }
  .field span {
    flex: 0 0 auto;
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
    display: flex;
    align-items: center;
    gap: 6px;
    font-size: 11px;
  }
  .aname {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .peers {
    list-style: none;
    margin: 0;
    padding: 0;
    display: flex;
    flex-direction: column;
    gap: 3px;
  }
  .peers li {
    display: grid;
    grid-template-columns: 1fr auto;
    gap: 4px;
    font-size: 10px;
    color: var(--text);
  }
  .prole,
  .psilence {
    color: var(--muted);
    font-family: var(--font-mono);
  }
  .peers li .psilence {
    grid-column: 1 / -1;
  }
  .state.ok {
    color: var(--ok);
  }
  .problems {
    margin: 0;
    padding-left: 16px;
    font-size: 10px;
    line-height: 1.45;
    color: var(--warn);
  }
</style>
