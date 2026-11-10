<script lang="ts">
  /**
   * Right panel: OSC, the show LAN, recording, MIDI, and everything else.
   *
   * The tabs follow the four things an operator actually touches mid-show. Everything that
   * has no tab (the web remote, problems, autosaves, assets, the project buttons) lives
   * under OTHER rather than being dropped: an operator who needs to switch the remote on ten
   * minutes before doors still has to be able to find it.
   *
   * The panel states facts before controls: which output failed and why comes before the
   * field that fixes it.
   */
  import qrcode from 'qrcode-generator';
  import { pickFile } from '../lib/bridge';
  import { t } from '../lib/i18n/index.svelte';
  import { show } from '../lib/store.svelte';
  import { ui } from '../lib/ui.svelte';
  import type { Command } from '../lib/types';
  import type { RightTab } from '../lib/ui.svelte';

  interface Props {
    oncommand?: (cmd: Command) => void;
    /** The OSC address picked during a learn, for the inspector to consume. */
    onnotice?: (text: string) => void;
  }
  let { oncommand, onnotice }: Props = $props();

  const status = $derived(show.snapshot.status);
  const panel = $derived(show.snapshot.panel);
  const automation = $derived(panel.automation);
  const folder = $derived(show.snapshot.folder);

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

  let newOscPort = $state('');
  function applyOscPort() {
    const port = Number.parseInt(newOscPort, 10);
    if (Number.isFinite(port) && port > 0 && port < 65536) {
      oncommand?.({ kind: 'set_osc_port', port });
      newOscPort = '';
    }
  }

  let testAddress = $state('/composition/layers/1/clips/1/connect');
  let testArgs = $state('1');
  function sendTest() {
    // Comma separated, so "1, 0.5" sends an int and a float. A blank field sends no argument.
    const args = testArgs
      .split(',')
      .map((s) => s.trim())
      .filter((s) => s.length > 0)
      .map((s) => (/^-?\d+$/.test(s) ? Number.parseInt(s, 10) : /^-?\d*\.\d+$/.test(s) ? Number.parseFloat(s) : s));
    oncommand?.({ kind: 'send_osc', address: testAddress.trim(), args });
  }

  let recWindow = $state(150);
  const recMode = $state<'overdub' | 'replace'>('overdub');

  const tabs = $derived([
    { id: 'osc' as RightTab, label: t('right.tabOsc'), icon: '◇' },
    { id: 'lan' as RightTab, label: t('right.tabLan'), icon: '◐' },
    { id: 'rec' as RightTab, label: t('right.tabRec'), icon: '▣' },
    { id: 'midi' as RightTab, label: t('right.tabMidi'), icon: '⬡' },
    { id: 'other' as RightTab, label: t('right.tabOther'), icon: '⋯' },
  ]);

  /** Outputs that report ready, for the "n verified" counter. */
  const verified = $derived(panel.outputs.filter((o) => o.state === 'ready').length);
  const bindings = $derived(
    (folder?.cues ?? []).filter((c) => c.midi).length,
  );
  const recLane = $derived(folder?.lanes.find((l) => l.kind === 'rec') ?? null);
</script>

<aside class="right" aria-label={t('right.outputs')}>
  <div class="tabs" role="tablist">
    {#each tabs as tab (tab.id)}
      <button
        role="tab"
        aria-selected={ui.rightTab === tab.id}
        class:on={ui.rightTab === tab.id}
        onclick={() => ui.setRightTab(tab.id)}
      >
        <i>{tab.icon}</i>{tab.label}
      </button>
    {/each}
    <span class="auth" title={t('right.verified', { n: verified })}>
      <i class="dot" class:ok={verified > 0}></i>{verified}
    </span>
  </div>

  {#if errorText}
    <p class="error" role="alert">
      <strong>{t('common.error')}:</strong>
      {errorText}
    </p>
  {/if}

  <div class="pane">
    {#if ui.rightTab === 'osc'}
      <div class="head">
        <h3>{t('right.oscAddresses')}</h3>
        <button onclick={() => oncommand?.({ kind: 'add_output' })}>{t('right.addOutput')}</button>
      </div>

      <div class="row">
        <span>{t('right.listenPort')}</span>
        <input
          class="mono"
          placeholder={String(panel.osc.bind.split(':').pop() ?? 7000)}
          bind:value={newOscPort}
          aria-label={t('right.oscPort')}
        />
        <button
          class="dan"
          onclick={() => oncommand?.({ kind: 'set_osc_port', port: 0 })}
          title={t('common.turnOff')}
        >
          {panel.osc.running ? t('common.turnOff') : t('common.turnOn')}
        </button>
      </div>
      <p class="help">
        {panel.osc.bind} · {t('right.oscReceived', { n: panel.osc.received })}
        {#if panel.osc.error}· <span class="bad">{panel.osc.error}</span>{/if}
      </p>

      {#if panel.outputs.length === 0}
        <p class="empty">{t('right.noOutputs')}</p>
      {/if}
      {#each panel.outputs as output (output.id)}
        <div class="card">
          <div class="chead">
            <i class="ico" class:ok={output.state === 'ready'} class:bad={output.state === 'unavailable'}></i>
            <b>{output.name}</b>
            <button
              onclick={() =>
                oncommand?.({ kind: 'set_output', id: output.id, enabled: !output.enabled })}
            >
              {output.enabled ? t('right.connected') : t('common.turnOn')}
            </button>
          </div>
          <div class="two">
            <label>
              <span>{t('right.hostIp')}</span>
              <input
                value={output.host}
                onchange={(e) => editOutput(output.id, 'host', e.currentTarget.value)}
                aria-label="{t('right.outputHost')} {output.name}"
              />
            </label>
            <label>
              <span>{t('right.port')}</span>
              <input
                class="mono"
                value={output.port}
                onchange={(e) => editOutput(output.id, 'port', e.currentTarget.value)}
                aria-label="{t('right.outputPort')} {output.name}"
              />
            </label>
          </div>
          {#if output.error}
            <p class="why">{output.error}</p>
          {:else}
            <p class="note">{t('right.probeHint')}</p>
          {/if}
          <div class="row tiny">
            <span class="dim">{t('insp.outputCounters', { sent: output.sent, errors: output.errors })}</span>
            <button onclick={() => oncommand?.({ kind: 'retry_osc' })}>{t('right.probe')}</button>
            <button
              class="ibtn"
              onclick={() => oncommand?.({ kind: 'remove_output', id: output.id })}
              aria-label="{t('right.removeOutput')} {output.name}"
              title={t('right.removeOutput')}
            >
              🗑
            </button>
          </div>
        </div>
      {/each}

      <h4>{t('right.testSend')}</h4>
      <input
        class="full mono"
        bind:value={testAddress}
        aria-label={t('right.testSend')}
      />
      <div class="row">
        <input class="mono" bind:value={testArgs} aria-label={t('insp.args')} />
        <button onclick={sendTest} disabled={!testAddress.trim()}>{t('common.send')}</button>
      </div>

      <h4>{t('right.receivedToCue')}</h4>
      <div class="row">
        <button disabled title={t('common.none')}>{t('right.dedupe')}</button>
        <button class="pri" disabled title={t('common.none')}>{t('right.allToCue')}</button>
      </div>
      {#if panel.osc.learned.length > 0}
        <ul class="learned">
          {#each panel.osc.learned.slice(0, 8) as item (item.address)}
            <li>
              <button
                disabled={!folder}
                onclick={() => {
                  const cue =
                    folder?.cues.find((c) => c.id === show.snapshot.nextCue?.id) ??
                    folder?.cues[0];
                  if (cue) {
                    oncommand?.({
                      kind: 'pick_learned',
                      cueId: cue.id,
                      address: item.address,
                      args: item.values,
                    });
                  }
                }}
              >
                {item.address}
              </button>
              <span class="dim">{item.args}</span>
            </li>
          {/each}
        </ul>
      {/if}
    {/if}

    {#if ui.rightTab === 'lan'}
      <div class="head">
        <h3>{t('right.lan')}</h3>
        <button
          onclick={() =>
            oncommand?.({
              kind: 'set_lan',
              enabled: !panel.lan.enabled,
              role: panel.lan.role,
            })}
        >
          {panel.lan.enabled ? t('common.off') : t('right.lanOn')}
        </button>
      </div>
      {#if !panel.lan.enabled}
        <p class="empty">{t('right.lanOff')}</p>
      {:else}
        <p class="state" class:ok={panel.lan.maySend} class:bad={!panel.lan.maySend}>
          {panel.lan.maySend ? t('right.lanMaySend') : t('right.lanQuiet')} · {lanDecision}
        </p>
        {#if panel.lan.projectDiffers}
          <p class="warnText">{t('right.lanProjectDiffers')}</p>
        {/if}
        {#if panel.lan.error}
          <p class="why">{t('right.lanError')}: {panel.lan.error}</p>
        {/if}
        <label class="fld">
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
        <label class="fld">
          <span>{t('right.lanGroup')}</span>
          <input
            value=""
            placeholder="show"
            onchange={(e) =>
              oncommand?.({ kind: 'set_lan', enabled: true, group: e.currentTarget.value.trim() })}
            aria-label={t('right.lanGroup')}
          />
        </label>
        <label class="fld">
          <span>{t('right.lanPriority')}</span>
          <input
            class="mono"
            type="number"
            min="0"
            max="255"
            value={panel.lan.peers.length + 10}
            onchange={(e) =>
              oncommand?.({
                kind: 'set_lan',
                enabled: true,
                priority: Number.parseInt(e.currentTarget.value, 10) || 10,
              })}
            aria-label={t('right.lanPriority')}
          />
        </label>
        <h4>{t('right.lanPeers')}</h4>
        {#if panel.lan.peers.length === 0}
          <p class="empty">{t('right.lanNoPeers')}</p>
        {:else}
          <ul class="peers">
            {#each panel.lan.peers as peer (peer.node)}
              <li>
                <span class="pname">{peer.name}</span>
                <span class="prole">{peer.role} · p{peer.priority}</span>
                <span class="dim">{t('right.lanSilence', { ms: peer.silenceMs })}</span>
              </li>
            {/each}
          </ul>
        {/if}
        <button class="dan" onclick={() => oncommand?.({ kind: 'claim_show' })}>
          {t('right.lanClaim')}
        </button>
      {/if}
    {/if}

    {#if ui.rightTab === 'rec'}
      <div class="head"><h3>{t('right.automation', {})}</h3></div>
      <p class="state" class:ok={automation.ltcOpen} class:bad={automation.ltcEnabled && !automation.ltcOpen}>
        {automation.ltcEnabled ? t('strip.ltcOn') : t('strip.ltcOff')}
        · {automation.ltcFrames} frames
      </p>
      <label class="fld">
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
      <label class="fld">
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

      <div class="head"><h3>{t('transport.rec')} MIDI</h3></div>
      <p class="state">{recLane ? recLane.name : t('common.none')}</p>
      <div class="row">
        <span>{t('right.recWindow')}</span>
        <input
          class="mono"
          type="number"
          min="20"
          max="2000"
          bind:value={recWindow}
          aria-label={t('right.recWindow')}
        />
        <span class="dim">ms</span>
      </div>
      <div class="row">
        <span>{t('right.recMode')}</span>
        <span class="dim">{recMode === 'overdub' ? t('right.recOverdub') : t('right.recReplace')}</span>
      </div>
      <button
        class="pri full"
        class:dan={automation.recording}
        onclick={() => oncommand?.(automation.recording ? { kind: 'stop_rec' } : { kind: 'start_rec' })}
      >
        {automation.recording ? t('right.stopRec') : t('right.startRec')}
      </button>
      <p class="help">
        Trong {recWindow} ms sau mỗi sự kiện MIDI, app nghe OSC phản hồi từ Resolume để suy ra địa
        chỉ thật. Không có phản hồi → cue giữ trạng thái “chưa có địa chỉ”.
      </p>
    {/if}

    {#if ui.rightTab === 'midi'}
      <div class="head">
        <h3>{t('right.midi')}</h3>
        <button onclick={() => oncommand?.({ kind: 'retry_osc' })}>{t('right.midiRefresh')}</button>
      </div>
      <p class="state" class:ok={panel.midi.open}>
        {panel.midi.open ? t('right.midiOpen') : t('right.midiClosed')}
        {#if panel.midi.learning}<span class="warn"> · {t('insp.learning')}</span>{/if}
      </p>
      {#if panel.midi.error}
        <p class="why">{panel.midi.error}</p>
      {/if}
      <label class="fld">
        <span>{t('right.midiIn')}</span>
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
      </label>
      <label class="fld">
        <span>{t('right.midiOut')}</span>
        <select disabled aria-label={t('right.midiOut')}>
          <option>{t('right.midiNone')}</option>
        </select>
      </label>
      <div class="row">
        <span class="dim">{t('right.bindings', { n: bindings })}</span>
        <button
          disabled={!show.snapshot.folder}
          onclick={() => {
            const cue = show.snapshot.nextCue;
            oncommand?.({ kind: 'learn_start', cueId: cue ? cue.id : null, transport: null });
          }}
        >
          {t('insp.learn')}
        </button>
      </div>
      <p class="help">{t('right.midiLearnHint')}</p>
    {/if}

    {#if ui.rightTab === 'other'}
      <div class="head">
        <h3>{t('right.remote')}</h3>
        <button
          onclick={() =>
            oncommand?.({
              kind: 'set_remote',
              enabled: !panel.remote.enabled,
              port: panel.remote.port,
            })}
        >
          {panel.remote.enabled ? t('common.off') : t('right.remoteOn')}
        </button>
      </div>
      {#if panel.remote.enabled && panel.remote.running}
        {#if qr}
          <img class="qr" src={qr} alt="QR {panel.remote.url}" width="140" height="140" />
        {:else}
          <p class="empty">{t('right.remoteNoAddress')}</p>
        {/if}
        <p class="url mono">{panel.remote.url || '—'}</p>
        <p class="counters">
          {t('right.remoteClients', { n: panel.remote.clients })}
          {#if panel.remote.mdns}· {t('right.remoteMdns', { name: panel.remote.mdns })}{/if}
        </p>
        {#if panel.remote.warning}<p class="warnText">{panel.remote.warning}</p>{/if}
        <p class="help">{t('right.remoteWarning')}</p>
        <div class="row">
          <label class="fld">
            <span>{t('right.remotePort')}</span>
            <input
              class="mono"
              type="number"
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
          <label class="fld">
            <span>{t('right.remotePin')}</span>
            <input
              class="mono"
              type="text"
              inputmode="numeric"
              maxlength="6"
              placeholder={t('right.remotePinHint')}
              onchange={(e) =>
                oncommand?.({
                  kind: 'set_remote',
                  enabled: true,
                  pin: e.currentTarget.value.trim() || null,
                })}
              aria-label={t('right.remotePin')}
            />
          </label>
        </div>
      {:else if panel.remote.enabled}
        <p class="why">
          {t('right.remoteError')}{#if panel.remote.error}: {panel.remote.error}{/if}
        </p>
      {:else}
        <p class="empty">{t('right.remoteOff')}</p>
      {/if}

      <div class="head"><h4>{t('right.problems')}</h4></div>
      {#if panel.problems.length === 0}
        <p class="empty">{t('right.noProblems')}</p>
      {:else}
        <ul class="problems">
          {#each panel.problems as problem (problem)}<li>{problem}</li>{/each}
        </ul>
      {/if}

      <div class="head">
        <h4>{t('right.autosaves')}</h4>
        <button onclick={() => oncommand?.({ kind: 'recover' })}>{t('right.recover')}</button>
      </div>
      {#if panel.autosaves.length === 0}
        <p class="empty">{t('right.noAutosaves')}</p>
      {:else}
        <p class="counters">{t('right.autosaveLatest')}: {panel.autosaves[0]}</p>
      {/if}

      <div class="head">
        <h4>{t('right.assets')}</h4>
        <button onclick={importAudio}>{t('side.import')}</button>
      </div>
      {#if panel.assets.length === 0}
        <p class="empty">{t('right.noAssets')}</p>
      {:else}
        <p class="counters">{t('right.assetsCount', { n: panel.assets.length })}</p>
        <ul class="assets">
          {#each panel.assets as asset (asset.id)}
            <li>
              <span class="aname" title={asset.name}>{asset.name}</span>
              <button
                class="ibtn"
                onclick={() => oncommand?.({ kind: 'remove_asset', id: asset.id })}
                aria-label="{t('insp.delete')} {asset.name}"
                title={t('insp.delete')}
              >
                ×
              </button>
            </li>
          {/each}
        </ul>
      {/if}

      <div class="head"><h4>PROJECT</h4></div>
      <div class="grid2">
        <button onclick={() => oncommand?.({ kind: 'save' })}>{t('right.save')}</button>
        <button onclick={saveAs}>{t('right.saveAs')}</button>
        <button onclick={open}>{t('right.open')}</button>
        <button onclick={() => oncommand?.({ kind: 'new_project' })}>{t('right.new')}</button>
      </div>
      <p class="counters">
        {status.backup === 'active' ? t('right.backupActive') : t('right.backupOff')}
      </p>
    {/if}
  </div>
</aside>

<style>
  .right {
    width: 22%;
    min-width: 300px;
    max-width: 360px;
    flex: none;
    display: flex;
    flex-direction: column;
    background: var(--panel);
    border-left: 1px solid var(--line);
    min-height: 0;
  }
  .tabs {
    display: flex;
    align-items: center;
    gap: 2px;
    height: 38px;
    padding: 0 8px;
    border-bottom: 1px solid var(--line);
    background: #0d1014;
    flex: none;
  }
  .tabs button {
    display: flex;
    align-items: center;
    gap: 3px;
    height: 26px;
    padding: 0 6px;
    border-radius: 3px;
    border: 1px solid transparent;
    background: transparent;
    color: #7e8a97;
    font-size: 10px;
    font-weight: 800;
    letter-spacing: 0.06em;
    cursor: pointer;
    white-space: nowrap;
    flex: none;
  }
  .tabs button i {
    font-style: normal;
    font-size: 8px;
  }
  .tabs button:hover {
    color: #cdd7e2;
  }
  .tabs button.on {
    color: #a8c6ff;
    background: #141f33;
    border-color: #293c5c;
  }
  .auth {
    display: flex;
    align-items: center;
    gap: 4px;
    margin-left: auto;
    padding-left: 6px;
    font-size: 9px;
    color: var(--muted-2);
    white-space: nowrap;
    flex: none;
  }
  .auth .dot {
    width: 6px;
    height: 6px;
    border-radius: 50%;
    background: var(--muted-2);
  }
  .auth .dot.ok {
    background: var(--ok);
    box-shadow: 0 0 8px rgba(52, 229, 160, 0.6);
  }
  .pane {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    padding: 10px 11px 14px;
    display: flex;
    flex-direction: column;
    gap: 8px;
  }
  .head {
    display: flex;
    align-items: center;
    gap: 6px;
  }
  h3,
  h4 {
    margin: 0;
    font-size: 9px;
    letter-spacing: 0.18em;
    color: #78848f;
    font-weight: 800;
    text-transform: uppercase;
  }
  .head button {
    margin-left: auto;
  }
  button {
    padding: 4px 9px;
    background: var(--panel-2);
    border: 1px solid var(--line-2);
    border-radius: 3px;
    color: #bcc7d3;
    font-size: 9.5px;
    cursor: pointer;
    white-space: nowrap;
  }
  button:hover:not(:disabled) {
    border-color: #3a4552;
    color: #fff;
  }
  button:disabled {
    opacity: 0.5;
    cursor: default;
  }
  button.dan {
    color: #ff8588;
    border-color: #3d2528;
    background: #1a1214;
  }
  button.pri {
    border-color: #3d7ffb;
    background: linear-gradient(#3b78f0, #2f63d6);
    color: #fff;
    font-weight: 700;
  }
  button.full {
    width: 100%;
  }
  .grid2 {
    display: grid;
    grid-template-columns: 1fr 1fr;
    gap: 5px;
  }
  .row {
    display: flex;
    align-items: center;
    gap: 7px;
    font-size: 10.5px;
    color: #b3bfcc;
  }
  .row input {
    width: 80px;
  }
  .row input.mono {
    font-family: var(--font-mono);
  }
  .row.tiny {
    font-size: 9px;
  }
  .row.tiny button {
    padding: 3px 7px;
  }
  .row span:first-child {
    flex: none;
  }
  input,
  select {
    width: 100%;
    box-sizing: border-box;
    padding: 5px 7px;
    background: #0a0e12;
    border: 1px solid var(--line-2);
    border-radius: 3px;
    color: var(--text);
    font-size: 10.5px;
    font-family: inherit;
  }
  .mono {
    font-family: var(--font-mono);
    font-variant-numeric: tabular-nums;
  }
  .full {
    width: 100%;
  }
  .fld {
    display: flex;
    flex-direction: column;
    gap: 3px;
  }
  .fld span {
    font-size: 7.5px;
    letter-spacing: 0.15em;
    color: var(--muted-2);
    font-weight: 800;
    text-transform: uppercase;
  }
  .card {
    display: flex;
    flex-direction: column;
    gap: 7px;
    padding: 9px;
    border: 1px solid var(--line-2);
    border-radius: 5px;
    background: #10151b;
  }
  .chead {
    display: flex;
    align-items: center;
    gap: 6px;
  }
  .chead b {
    font-size: 11px;
  }
  .chead button {
    margin-left: auto;
  }
  .ico {
    width: 9px;
    height: 9px;
    border-radius: 2px;
    background: var(--muted-2);
  }
  .ico.ok {
    background: var(--accent);
    box-shadow: 0 0 8px rgba(74, 143, 255, 0.55);
  }
  .ico.bad {
    background: var(--danger);
  }
  .two {
    display: grid;
    grid-template-columns: 1fr 70px;
    gap: 6px;
  }
  .two label {
    display: flex;
    flex-direction: column;
    gap: 3px;
    min-width: 0;
  }
  .two label span {
    font-size: 7.5px;
    letter-spacing: 0.15em;
    color: var(--muted-2);
    font-weight: 800;
  }
  .note {
    margin: 0;
    padding: 6px 7px;
    border: 1px solid #22334e;
    border-radius: 3px;
    background: #111c30;
    color: #a7c3ff;
    font-size: 9px;
    line-height: 1.45;
  }
  .help {
    margin: 0;
    font-size: 9px;
    line-height: 1.5;
    color: #66727f;
  }
  .empty {
    margin: 0;
    font-size: 10.5px;
    line-height: 1.5;
    color: var(--muted);
  }
  .state {
    margin: 0;
    font-size: 10.5px;
    color: var(--text);
  }
  .state.ok {
    color: var(--ok);
  }
  .state.bad {
    color: var(--danger);
  }
  .warn {
    color: var(--warn);
  }
  .warnText {
    margin: 0;
    font-size: 9px;
    line-height: 1.45;
    color: var(--warn);
  }
  .why {
    margin: 0;
    font-size: 9px;
    line-height: 1.45;
    color: var(--danger);
  }
  .bad {
    color: var(--danger);
  }
  .dim {
    font-size: 9px;
    color: #5f6b78;
  }
  .counters {
    margin: 0;
    font: 9px var(--font-mono);
    color: var(--muted);
    overflow-wrap: anywhere;
  }
  .error {
    margin: 8px 11px 0;
    padding: 7px;
    border: 1px solid rgba(255, 79, 87, 0.4);
    border-radius: 4px;
    background: rgba(255, 79, 87, 0.09);
    color: var(--danger);
    font-size: 10px;
  }
  .ibtn {
    width: 23px;
    padding: 0;
    height: 23px;
    display: grid;
    place-items: center;
    margin-left: auto;
  }
  .qr {
    align-self: center;
    image-rendering: pixelated;
    background: #fff;
    padding: 5px;
    border-radius: 5px;
  }
  .url {
    margin: 0;
    font-size: 10px;
    text-align: center;
    color: #a8c6ff;
    word-break: break-all;
  }
  .assets,
  .problems,
  .peers,
  .learned {
    list-style: none;
    margin: 0;
    padding: 0;
    display: flex;
    flex-direction: column;
    gap: 4px;
  }
  .assets li,
  .peers li,
  .learned li {
    display: flex;
    align-items: center;
    gap: 6px;
    font-size: 10px;
  }
  .problems li {
    font-size: 9.5px;
    line-height: 1.4;
    color: var(--warn);
  }
  .aname,
  .pname {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .url {
    overflow-wrap: anywhere;
  }
  .prole {
    font: 9px var(--font-mono);
    color: var(--muted);
  }
  .learned li button {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    text-align: left;
    font-family: var(--font-mono);
    font-size: 9px;
  }
</style>
