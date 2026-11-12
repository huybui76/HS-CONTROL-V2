import { describe, expect, it } from 'vitest';
import { Playhead, applyDelta } from './show';
import type { Delta, Snapshot, TransportView } from './types';
import { EMPTY_SNAPSHOT } from './types';

const emptyForTests = () => EMPTY_SNAPSHOT;

function snapshot(overrides: Partial<Snapshot> = {}): Snapshot {
  return { ...structuredClone(EMPTY_SNAPSHOT), revision: 1, ...overrides };
}

const transport = (over: Partial<TransportView> = {}): TransportView => ({
  state: 'stopped',
  seq: 0,
  anchor: { mono: '1000', show: '0' },
  folderUid: 1,
  ...over,
});

const whole = (snapshot: Snapshot): Delta => ({
  revision: snapshot.revision,
  folderChanged: true,
  folder: snapshot.folder,
  folders: snapshot.folders,
  projectName: snapshot.projectName,
  fps: snapshot.fps,
  transport: snapshot.transport,
  status: snapshot.status,
  folderEnd: snapshot.folderEnd,
  nextCue: snapshot.nextCue,
  panel: snapshot.panel,
});

describe('applying deltas', () => {
  it('a full delta replaces everything', () => {
    const target = snapshot({ projectName: 'Whole' });
    const { snapshot: built } = applyDelta(EMPTY_SNAPSHOT, whole(target));
    expect(built).toEqual(target);
  });

  it('an empty delta changes nothing but the revision', () => {
    const before = snapshot();
    const { snapshot: after, folder, transport } = applyDelta(before, { revision: 9, folderChanged: false });
    expect(folder).toBe(false);
    expect(transport).toBe(false);
    expect(after.revision).toBe(9);
    expect(after.folder).toEqual(before.folder);
    expect(after.transport).toEqual(before.transport);
  });

  it('a transport-only delta leaves the folder object identical', () => {
    const before = snapshot({ folder: folderWithCue('10') });
    const moved = transport({ state: 'playing', seq: 1 });
    const { snapshot: after, folder, transport: movedTransport } = applyDelta(before, {
      revision: before.revision,
      folderChanged: false,
      transport: moved,
    });
    expect(movedTransport).toBe(true);
    expect(folder).toBe(false);
    expect(after.transport).toEqual(moved);
    expect(after.folder).toBe(before.folder);
  });

  it('a folder delta bumps the folder and keeps the transport', () => {
    const before = snapshot({ folder: folderWithCue('10') });
    const changed = folderWithCue('20');
    const { snapshot: after, folder } = applyDelta(before, {
      revision: before.revision,
      folderChanged: true,
      folder: changed,
    });
    expect(folder).toBe(true);
    expect(after.folder!.cues[0]!.start).toBe('20');
    expect(after.transport).toEqual(before.transport);
  });

  it('an absent next cue is unchanged, a present null means there is none', () => {
    const before = snapshot({ nextCue: { id: 1, name: 'A', start: '5' } });
    const unchanged = applyDelta(before, { revision: 3, folderChanged: false }).snapshot;
    expect(unchanged.nextCue).toEqual(before.nextCue);
    const cleared = applyDelta(before, {
      revision: 4,
      folderChanged: false,
      nextCue: null,
    }).snapshot;
    expect(cleared.nextCue).toBeNull();
  });

  it('a folder that becomes empty is not confused with an unchanged one', () => {
    const before = snapshot({ folder: folderWithCue('0') });
    const { snapshot: after } = applyDelta(before, {
      revision: 5,
      folderChanged: true,
      folder: null,
    });
    expect(after.folder).toBeNull();
  });

  it('the panel is replaced wholesale when it changes', () => {
    const before = snapshot();
    const panel = structuredClone(before.panel);
    panel.outputs = [
      {
        id: 'resolume',
        name: 'Resolume',
        host: '127.0.0.1',
        port: 7001,
        enabled: true,
        state: 'unavailable',
        error: 'connection refused',
        sent: 0,
        errors: 1,
      },
    ];
    const { snapshot: after } = applyDelta(before, {
      revision: 6,
      folderChanged: false,
      panel,
    });
    expect(after.panel.outputs[0]!.state).toBe('unavailable');
  });
});

function folderWithCue(start: string): Snapshot['folder'] {
  return {
    uid: 1,
    id: 'SONG',
    name: 'Song',
    offset: '0',
    color: '#5ea1ff',
    lanes: [{ id: 2, name: 'V1', kind: 'video', locked: false, height: 48 }],
    cueDefs: [],
    cues: [
      {
        id: 5,
        cue: 5,
        uses: 1,
        lane: 2,
        name: 'Cue',
        start,
        dur: '1000000000',
        muted: false,
        address: '/a',
        target: 'all',
        mode: 'trigger',
        color: '#5ea1ff',
        note: '',
      },
    ],
    clips: [],
  };
}

describe('playhead interpolation', () => {
  it('stands still when not playing', () => {
    const p = new Playhead();
    p.setTransport(transport({ state: 'paused', anchor: { mono: '1000', show: '5000' } }), 1000n);
    expect(p.at(9_999_999n)).toBe(5000n);
    expect(p.isPlaying).toBe(false);
  });

  it('advances with the monotonic clock while playing', () => {
    const p = new Playhead();
    p.setTransport(transport({ state: 'playing', anchor: { mono: '1000000', show: '0' } }), 1_000_000n);
    expect(p.at(1_000_000n)).toBe(0n);
    expect(p.at(1_500_000n)).toBe(500_000n);
    expect(p.at(3_000_000n)).toBe(2_000_000n);
  });

  it('a clock that steps backwards does not rewind the show', () => {
    const p = new Playhead();
    p.setTransport(transport({ state: 'playing', anchor: { mono: '1000000', show: '700' } }), 1_000_000n);
    expect(p.at(500_000n)).toBe(700n);
  });

  it('a new anchor after a seek jumps immediately', () => {
    const p = new Playhead();
    p.setTransport(transport({ state: 'playing', anchor: { mono: '1000000', show: '0' } }), 1_000_000n);
    p.setTransport(transport({ state: 'playing', seq: 2, anchor: { mono: '2000000', show: '9000000000' } }), 2_000_000n);
    expect(p.at(2_000_000n)).toBe(9_000_000_000n);
  });

  it('keeps nanosecond precision that a float would lose', () => {
    const p = new Playhead();
    const big = '9007199254740993'; // 2^53 + 1
    p.setTransport(transport({ state: 'playing', anchor: { mono: '0', show: big } }), 0n);
    expect(p.at(0n).toString()).toBe(big);
    expect(p.at(1n).toString()).toBe('9007199254740994');
  });
});

describe('the anchor clock domain', () => {
  it('interpolates from the local arrival reading, not the core clock', () => {
    // The core has been running for an hour; the page loaded a moment ago. Using the core's
    // own reading would jump the playhead an hour forward.
    const p = new Playhead();
    const coreRanForAnHour = '3600000000000';
    p.setTransport(
      transport({ state: 'playing', anchor: { mono: coreRanForAnHour, show: '0' } }),
      5_000n,
    );
    expect(p.at(5_000n)).toBe(0n);
    expect(p.at(5_500n)).toBe(500n);
  });
});

describe('repeated anchors', () => {
  it('a delta for an unrelated change does not reset the playhead', () => {
    const p = new Playhead();
    const t = transport({ state: 'playing', anchor: { mono: '1000', show: '0' } });
    p.setTransport(t, 1_000n);
    expect(p.at(1_500n)).toBe(500n);
    // Same anchor, later arrival: the next cue changed, nothing about the transport did.
    p.setTransport({ ...t }, 1_400n);
    expect(p.at(1_500n)).toBe(500n);
  });

  it('a seek with a new anchor re-bases', () => {
    const p = new Playhead();
    p.setTransport(transport({ state: 'playing', anchor: { mono: '1000', show: '0' } }), 1_000n);
    p.setTransport(
      transport({ state: 'playing', seq: 2, anchor: { mono: '2000', show: '7000' } }),
      2_000n,
    );
    expect(p.at(2_100n)).toBe(7_100n);
  });
});

describe('the empty state', () => {
  it('is a valid snapshot with revision 0', () => {
    expect(EMPTY_SNAPSHOT.revision).toBe(0);
  });
});
