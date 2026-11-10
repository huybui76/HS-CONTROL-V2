/**
 * View preferences that belong to the operator, not to the show.
 *
 * These are deliberately *not* in the project: a zoom level or a panel width is a property
 * of this screen, and baking it into `show.hsshow` would mean sending a colleague's window
 * layout to the backup machine. They persist in `localStorage` instead, so a restart looks
 * the way it looked when the operator closed it.
 *
 * Everything here is reactive, so a control reads it directly and a change redraws.
 */

/**
 * Storage key.
 *
 * The zoom was a dead control until now: the slider wrote a percentage that nothing read, so
 * every value already saved under the old key (a stray 9%, a lane height of 24 px) describes
 * a view the operator never actually saw. Rather than inherit those, the key is versioned, so
 * an existing install starts from the defaults once and keeps real values from then on.
 */
const STORAGE_KEY = 'hs-control.ui.v2';

/** The zoom range, shared with the timeline so the slider and the wheel agree on limits. */
export const ZOOM_MIN = 0.05;
export const ZOOM_MAX = 8;

export type RightTab = 'osc' | 'lan' | 'rec' | 'midi' | 'other';
export type SideTab = 'songs' | 'music' | 'save' | 'open';
interface Persisted {
  zoom: number;
  laneHeight: number;
  volume: number;
  compact: boolean;
  rightTab: RightTab;
  sideTab: SideTab;
}

const DEFAULTS: Persisted = {
  zoom: 0.7,
  laneHeight: 48,
  volume: 0.9,
  compact: false,
  rightTab: 'osc',
  sideTab: 'songs',
};

/** The four ways of looking at the left column; `save` and `open` perform their action and
 *  return to `songs`, so only `songs` and `music` persist as a view. */
function isSideTab(value: unknown): value is SideTab {
  return value === 'songs' || value === 'music' || value === 'save' || value === 'open';
}

function stored(): Persisted {
  try {
    const raw = globalThis.localStorage?.getItem(STORAGE_KEY);
    if (!raw) return { ...DEFAULTS };
    const parsed = JSON.parse(raw) as Partial<Persisted>;
    return {
      zoom: clamp(parsed.zoom ?? DEFAULTS.zoom, ZOOM_MIN, ZOOM_MAX),
      laneHeight: clamp(parsed.laneHeight ?? DEFAULTS.laneHeight, 24, 96),
      volume: clamp(parsed.volume ?? DEFAULTS.volume, 0, 1),
      compact: parsed.compact ?? DEFAULTS.compact,
      rightTab: isRightTab(parsed.rightTab) ? parsed.rightTab : DEFAULTS.rightTab,
      sideTab: isSideTab(parsed.sideTab) ? parsed.sideTab : DEFAULTS.sideTab,
    };
  } catch {
    // A corrupt or unavailable store must not stop the show from opening.
    return { ...DEFAULTS };
  }
}

function clamp(value: number, low: number, high: number): number {
  return Number.isFinite(value) ? Math.min(high, Math.max(low, value)) : low;
}

function isRightTab(value: unknown): value is RightTab {
  return value === 'osc' || value === 'lan' || value === 'rec' || value === 'midi' || value === 'other';
}

class UiStore {
  zoom = $state(0.7);
  laneHeight = $state(48);
  volume = $state(0.9);
  compact = $state(false);
  rightTab = $state<RightTab>('osc');
  sideTab = $state<SideTab>('songs');
  /** Which menu is open, so only one dropdown shows at a time. */
  menu = $state<string | null>(null);
  /** The strip's collapse, for a small screen or a second monitor. */
  stripOpen = $state(true);
  /** Pending write of the preferences; a wheel zoom changes them many times a second. */
  private saveTimer: ReturnType<typeof setTimeout> | undefined;

  constructor() {
    const saved = stored();
    this.zoom = saved.zoom;
    this.laneHeight = saved.laneHeight;
    this.volume = saved.volume;
    this.compact = saved.compact;
    this.rightTab = saved.rightTab;
    this.sideTab = saved.sideTab;
  }

  /** Persist. Called from the setters below rather than from an effect, because a drag
   *  writes many values and only the last one needs to reach disk. */
  private save(): void {
    clearTimeout(this.saveTimer);
    this.saveTimer = setTimeout(() => this.write(), 250);
  }

  private write(): void {
    try {
      globalThis.localStorage?.setItem(
        STORAGE_KEY,
        JSON.stringify({
          zoom: this.zoom,
          laneHeight: this.laneHeight,
          volume: this.volume,
          compact: this.compact,
          rightTab: this.rightTab,
          sideTab: this.sideTab,
        } satisfies Persisted),
      );
    } catch {
      // Remembering preferences is a convenience; failing to is not an error.
    }
  }

  setZoom(value: number): void {
    this.zoom = clamp(value, ZOOM_MIN, ZOOM_MAX);
    this.save();
  }

  setLaneHeight(value: number): void {
    this.laneHeight = Math.round(clamp(value, 24, 96));
    this.save();
  }

  setVolume(value: number): void {
    this.volume = clamp(value, 0, 1);
    this.save();
  }

  toggleCompact(): void {
    this.compact = !this.compact;
    this.save();
  }

  setRightTab(tab: RightTab): void {
    this.rightTab = tab;
    this.save();
  }

  setSideTab(tab: SideTab): void {
    // `save` and `open` are actions rather than views; remembering one would leave the
    // column looking empty on the next launch.
    this.sideTab = tab === 'save' || tab === 'open' ? 'songs' : tab;
    this.save();
  }

  toggleMenu(key: string): void {
    this.menu = this.menu === key ? null : key;
  }

  closeMenu(): void {
    this.menu = null;
  }
}

export const ui = new UiStore();
