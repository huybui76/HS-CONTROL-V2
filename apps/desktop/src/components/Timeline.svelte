<script lang="ts">
  /**
   * The timeline canvas.
   *
   * The canvas is redrawn in `requestAnimationFrame` while playing and on demand otherwise,
   * so the playhead moves at the display rate and scrolling stays smooth. State that only
   * affects drawing (viewport, selection, hover, drag) lives here rather than in the store,
   * which keeps Svelte from re-rendering the tree on every mouse move.
   *
   * Dragging edits a local copy for the frames in between and sends one command when the
   * drag ends: a show computer on a slow link must not send sixty commands per second, and
   * the core's history should have one undo step per drag, not sixty.
   */
  import { onMount, untrack } from 'svelte';
  import { assetPeaks } from '../lib/bridge';
  import { defaultDuration } from '../lib/cues';
  import { fpsById } from '../lib/fps';
  import { ns } from '../lib/format';
  import { t } from '../lib/i18n/index.svelte';
  import { draw, DARK } from '../lib/render';
  import { show } from '../lib/store.svelte';
  import { ui, ZOOM_MAX as uiZoomMax, ZOOM_MIN as uiZoomMin } from '../lib/ui.svelte';
  import {
    clipRect,
    cueRect,
    cuesInRect,
    keyframeAt,
    keyframeDrag,
    hitTest,
    layoutLanes,
    movedStart,
    resizedDuration,
    resizedStart,
    rowAtY,
    RULER_HEIGHT,
    scrollBy,
    timeAtX,
    zoomAt,
    type Rect,
    type Viewport,
  } from '../lib/timeline';
  import { timecodeOf } from '../lib/timecode';
  import type { Command, CueView } from '../lib/types';

  interface Props {
    /** Called when the user asks for something that changes the project. */
    oncommand?: (cmd: Command) => void;
    /** Row height scale, for a denser or roomier view. */
    dense?: boolean;
    /** Called with the cue the user just selected, so the inspector can follow. */
    onselect?: (id: number | null) => void;
    /** The cue selected elsewhere (the sidebar), mirrored into the canvas selection. */
    selectedCue?: number | null;
  }
  let { oncommand, dense = false, onselect, selectedCue = null }: Props = $props();

  /** Width of the lane-name gutter on the left, in CSS pixels. */
  const GUTTER = 84;
  /**
   * Nanoseconds per pixel at 100% zoom, i.e. 14 ms per pixel.
   *
   * The menu bar shows the zoom as a percentage, and a percentage has to mean something
   * absolute, so every other zoom is derived from this one number. It is chosen so the
   * default zoom of 0.7 lands on the 20 ms/px the timeline used to start at.
   */
  const ZOOM_BASE = 14_000_000;
  /**
   * The zoom range comes from the preferences store, so the slider, the wheel and the zoom
   * buttons cannot disagree about how far the timeline may go.
   */
  const ZOOM_MIN = uiZoomMin;
  const ZOOM_MAX = uiZoomMax;

  /** Nanoseconds per pixel for a zoom factor, clamped like the slider. */
  function nsPerPixelFor(zoom: number): number {
    return ZOOM_BASE / Math.min(ZOOM_MAX, Math.max(ZOOM_MIN, zoom));
  }

  /** The zoom factor a viewport is at, so the wheel can report it back to the slider. */
  function zoomOf(nsPerPixel: number): number {
    return Math.min(ZOOM_MAX, Math.max(ZOOM_MIN, ZOOM_BASE / nsPerPixel));
  }

  /** The finest and coarsest scales the zoom range can represent, for `zoomAt` and fit. */
  const NS_MIN = nsPerPixelFor(ZOOM_MAX);
  const NS_MAX = nsPerPixelFor(ZOOM_MIN);

  /** Keep a scale inside the representable range, so `ui.zoom` can describe it exactly. */
  function clampNsPerPixel(value: number): number {
    return Math.min(NS_MAX, Math.max(NS_MIN, value));
  }

  let canvas = $state<HTMLCanvasElement | null>(null);
  let wrap = $state<HTMLDivElement | null>(null);
  /** Width of the lane area, i.e. the canvas, which excludes the gutter. */
  let width = $state(1000);
  let viewport = $state<Viewport>({
    start: 0n,
    nsPerPixel: nsPerPixelFor(ui.zoom),
    width: 1000,
  });
  let selection = $state<Set<number>>(new Set());
  let hover = $state<{ x: number; y: number } | null>(null);
  let marquee = $state<{ x0: number; y0: number; x1: number; y1: number } | null>(null);
  /** The rectangle of the cue whose keyframe is being dragged, for the mapping. */
  let keyDrag = $state<null | { cueId: number; index: number; rect: Rect; startX: number; startY: number }>(
    null,
  );
  let drag = $state<null | {
    kind: 'body' | 'start' | 'end';
    cueId: number;
    startX: number;
    startY: number;
    lane: number;
    /** Every cue moved, with the position it had when the drag began. */
    original: { id: number; start: bigint; dur: bigint; lane: number }[];
    moved: boolean;
  }>(null);
  /** A keyframe being dragged: drawn from here so the snapshot is never mutated. */
  let keyPreview = $state<null | { cueId: number; index: number; at: string; value: number }>(null);
  let dpr = 1;
  let raf = 0;
  /** Waveform columns are cached per clip so a redraw does not resample every frame. */
  let waveforms = $state(new Map<number, { min: number; max: number }[]>());

  const folder = $derived(show.snapshot.folder);
  const laneHeight = $derived(ui.laneHeight);
  const baseLayout = $derived(layoutLanes(folder, dense ? 32 : laneHeight));
  const fps = $derived(fpsById(show.snapshot.fps));

  /**
   * While a drag is in flight, the cues are drawn from the preview rather than the snapshot:
   * the core answers a drag with one snapshot at the end, and waiting for it would make the
   * drag feel dead.
   */
  let preview = $state<Map<number, { start: bigint; dur: bigint; lane: number }> | null>(null);

  const drawFolder = $derived.by(() => {
    if (!folder) return null;
    const pending = preview;
    if (!pending) return folder;
    return {
      ...folder,
      cues: folder.cues.map((c) => {
        const moved = pending.get(c.id);
        let next = moved
          ? { ...c, start: moved.start.toString(), dur: moved.dur.toString(), lane: moved.lane }
          : c;
        const key = keyPreview;
        if (key && key.cueId === c.id && c.keys) {
          next = {
            ...next,
            keys: next.keys!.map((k, i) =>
              i === key.index ? { at: key.at, value: key.value } : k,
            ),
          };
        }
        return next;
      }),
    };
  });

  const layout = $derived(layoutLanes(drawFolder, dense ? 32 : laneHeight));
  const layoutHeight = $derived(baseLayout.height);

  /** How long each asset is, by id: the length an untrimmed clip is drawn at. */
  const assetDurations = $derived(
    new Map(show.snapshot.panel.assets.map((a) => [a.id, BigInt(a.duration)])),
  );

  /** Ask for the waveform of every clip that has no cached columns yet. */
  async function loadPeaks() {
    if (!folder) return;
    for (const clip of folder.clips) {
      if (waveforms.has(clip.id)) continue;
      if (!show.peaksOf(clip.asset)) {
        const payload = await assetPeaks(clip.asset);
        if (payload) show.putPeaks(payload);
      }
      const columns = Math.max(64, Math.round(width));
      const peaks = show.waveform(clip.asset, columns);
      if (peaks.length > 0) {
        const next = new Map(waveforms);
        next.set(clip.id, peaks);
        waveforms = next;
      }
    }
  }

  /** Redraw once, immediately. */
  function paint() {
    const ctx = canvas?.getContext('2d');
    if (!ctx || !canvas) return;
    draw(ctx, {
      viewport: { ...viewport, width },
      layout,
      folder: drawFolder,
      fps,
      playhead: show.playhead.now(),
      selection,
      peaks: waveforms,
      // An imported clip has no trim end of its own, so the renderer needs the source length
      // to know how wide to draw it. Without this every untrimmed clip vanished.
      assets: assetDurations,
      dpr,
      showKeyframes: selection.size === 1,
    });
  }

  /** The animation loop; only runs while the transport is playing or a drag is live. */
  function loop() {
    paint();
    raf = requestAnimationFrame(loop);
  }

  function startLoop() {
    if (!raf) raf = requestAnimationFrame(loop);
  }

  function stopLoop() {
    if (raf) cancelAnimationFrame(raf);
    raf = 0;
    paint();
  }

  /** Size the backing store to the lane area and the lanes' height. */
  function resize() {
    if (!wrap || !canvas) return;
    width = Math.max(1, wrap.clientWidth - GUTTER);
    dpr = window.devicePixelRatio || 1;
    // The height comes from the *lanes*, which are empty until the first snapshot arrives.
    // Sizing only once at mount leaves a zero-height canvas and an empty timeline, so this
    // runs again whenever the layout changes.
    const height = Math.max(layoutHeight, 120);
    canvas.width = Math.round(width * dpr);
    canvas.height = Math.round(height * dpr);
    canvas.style.width = `${width}px`;
    canvas.style.height = `${height}px`;
    viewport = { ...viewport, width };
    paint();
  }

  onMount(() => {
    resize();
    const observer = new ResizeObserver(resize);
    if (wrap) observer.observe(wrap);
    const unsubscribe = $effect.root(() => {
      $effect(() => {
        if (show.snapshot.transport.state === 'playing') startLoop();
        else stopLoop();
      });
      $effect(() => {
        // Any cue or lane change repaints, and the canvas may need to grow for new lanes.
        show.folderRevision;
        layoutHeight;
        // `resize` reads and writes the viewport and the width, which are reactive state:
        // tracking them here would make the effect invalidate itself on every run.
        untrack(() => resize());
      });
      $effect(() => {
        // A new folder or a new clip means new waveforms to fetch.
        show.folderRevision;
        untrack(() => void loadPeaks());
      });
      $effect(() => {
        // The menu bar's zoom slider is the one control that shows the zoom as a number, so
        // it drives the viewport here instead of sitting there as decoration. `zoom` is read
        // reactively; the viewport is written with the same centre the zoom was at, so
        // typing a new value zooms around the middle of the view rather than the left edge.
        const zoom = ui.zoom;
        const nsPerPixel = nsPerPixelFor(zoom);
        // `setViewport` reports a wheel zoom back through `ui.setZoom`, and the round trip
        // through a ratio can differ by one ulp; comparing exactly would then fight itself.
        if (Math.abs(viewport.nsPerPixel - nsPerPixel) <= nsPerPixel * 1e-9) return;
        untrack(() => {
          const anchorX = width / 2;
          const anchorTime =
            viewport.start + BigInt(Math.round(anchorX * viewport.nsPerPixel));
          const start = anchorTime - BigInt(Math.round(anchorX * nsPerPixel));
          viewport = { ...viewport, nsPerPixel, start: start < 0n ? 0n : start };
          paint();
        });
      });
      $effect(() => {
        // Selecting a cue in the sidebar highlights it here; a drag in progress keeps its
        // own selection, so this only follows when nothing is being moved.
        const id = selectedCue;
        if (drag || marquee) return;
        const has = id !== null && selection.has(id);
        if (id === null && selection.size === 0) return;
        if (id !== null && has && selection.size === 1) return;
        selection = id === null ? new Set() : new Set([id]);
        untrack(() => paint());
      });
    });
    return () => {
      observer.disconnect();
      unsubscribe();
      if (raf) cancelAnimationFrame(raf);
    };
  });

  function toLocal(event: PointerEvent | MouseEvent | WheelEvent): { x: number; y: number } {
    const rect = canvas!.getBoundingClientRect();
    return { x: event.clientX - rect.left, y: event.clientY - rect.top };
  }

  function selectedCues(): CueView[] {
    return (folder?.cues ?? []).filter((c) => selection.has(c.id));
  }

  function onPointerDown(event: PointerEvent) {
    const { x, y } = toLocal(event);
    canvas?.setPointerCapture(event.pointerId);

    // A keyframe of the selected Float cue wins over the cue body: the handles are drawn on
    // top, so a click on one must edit the key rather than start a move.
    if (selection.size === 1) {
      const cue = selectedCues()[0];
      if (cue && cue.mode === 'float' && cue.keys) {
        const rect = cueRect({ ...viewport, width }, layout, cue);
        if (rect) {
          const index = keyframeAt(rect, cue, x, y);
          if (index !== null) {
            keyDrag = { cueId: cue.id, index, rect, startX: x, startY: y };
            return;
          }
        }
      }
    }

    const hit = hitTest({ ...viewport, width }, layout, folder?.cues ?? [], x, y);
    if (hit) {
      if (event.shiftKey) {
        const next = new Set(selection);
        if (next.has(hit.cueId)) next.delete(hit.cueId);
        else next.add(hit.cueId);
        selection = next;
      } else if (!selection.has(hit.cueId)) {
        selection = new Set([hit.cueId]);
      }
      const cue = folder?.cues.find((c) => c.id === hit.cueId);
      if (!cue) return;
      onselect?.(cue.id);
      // A drag moves every selected cue together, which is how a group is retimed.
      const ids = selection.has(cue.id) ? [...selection] : [cue.id];
      drag = {
        kind: hit.kind,
        cueId: cue.id,
        startX: x,
        startY: y,
        lane: cue.lane,
        original: (folder?.cues ?? [])
          .filter((c) => ids.includes(c.id))
          .map((c) => ({ id: c.id, start: BigInt(c.start), dur: BigInt(c.dur), lane: c.lane })),
        moved: false,
      };
      return;
    }
    // Empty space: start a marquee, and clear the selection unless shift is held.
    if (!event.shiftKey) {
      selection = new Set();
      onselect?.(null);
    }
    marquee = { x0: x, y0: y, x1: x, y1: y };
  }

  function onPointerMove(event: PointerEvent) {
    const { x, y } = toLocal(event);
    hover = { x, y };

    if (keyDrag) {
      const cue = folder?.cues.find((c) => c.id === keyDrag!.cueId);
      if (!cue?.keys) return;
      const next = keyframeDrag(
        cue,
        keyDrag.index,
        x - keyDrag.startX,
        y - keyDrag.startY,
        keyDrag.rect,
        viewport,
        fps,
      );
      if (!next) return;
      keyPreview = {
        cueId: cue.id,
        index: keyDrag.index,
        at: next.at.toString(),
        value: next.value,
      };
      paint();
      return;
    }

    if (marquee) {
      marquee = { ...marquee, x1: x, y1: y };
      return;
    }
    if (drag) {
      const active = drag;
      const dx = x - active.startX;
      const principal = active.original.find((o) => o.id === active.cueId);
      if (!principal) return;
      const moved = new Map<number, { start: bigint; dur: bigint; lane: number }>();
      if (active.kind === 'body') {
        const newStart = movedStart(principal.start, dx, viewport, fps);
        const delta = newStart - principal.start;
        for (const o of active.original) {
          // A group move that would take any cue before zero stops the whole group at the
          // edge, so the cues keep their spacing instead of bunching up.
          const start = o.start + delta;
          moved.set(o.id, {
            start: start < 0n ? 0n : start,
            dur: o.dur,
            lane: o.lane,
          });
        }
        // Vertical drag moves the cue to another lane, but only for a single cue: a group
        // would need an offset for every lane and that is a different gesture.
        if (active.original.length === 1) {
          const row = layout.rows.find((r) => y >= r.y && y < r.y + r.h);
          if (row) moved.set(active.cueId, { ...moved.get(active.cueId)!, lane: row.lane.id });
        }
      } else if (active.kind === 'end') {
        for (const o of active.original) {
          moved.set(o.id, {
            start: o.start,
            dur: resizedDuration(o.start, o.dur, dx, viewport, fps),
            lane: o.lane,
          });
        }
      } else {
        for (const o of active.original) {
          const next = resizedStart(o.start, o.dur, dx, viewport, fps);
          moved.set(o.id, { start: next.start, dur: next.dur, lane: o.lane });
        }
      }
      active.moved = true;
      preview = moved;
      paint();
    }
  }

  function onPointerUp(event: PointerEvent) {
    const { x, y } = toLocal(event);
    canvas?.releasePointerCapture(event.pointerId);

    if (keyDrag) {
      const cue = folder?.cues.find((c) => c.id === keyDrag!.cueId);
      const preview = keyPreview;
      keyDrag = null;
      if (cue && preview) {
        // The command carries the whole cue with the key moved, so the core stores the same
        // curve the operator just dragged.
        const keys = (cue.keys ?? []).map((k, i) =>
          i === preview.index ? { at: preview.at, value: preview.value } : k,
        );
        oncommand?.({ kind: 'set_cue', cue: { ...toCommand(cue), keys } });
      }
      keyPreview = null;
      paint();
      return;
    }

    if (marquee) {
      const ids = cuesInRect({ ...viewport, width }, layout, folder?.cues ?? [], marquee);
      selection = new Set(event.shiftKey ? [...selection, ...ids] : ids);
      marquee = null;
      onselect?.(ids[ids.length - 1] ?? null);
      paint();
      return;
    }

    if (drag) {
      const moved = preview;
      drag = null;
      preview = null;
      if (moved) {
        // One command per cue: the core applies them as separate undo steps only if the
        // caller asks, and a group move reads as one action, so they are sent in a batch.
        for (const [id, next] of moved) {
          const cue = folder?.cues.find((c) => c.id === id);
          if (!cue) continue;
          oncommand?.({
            kind: 'set_cue',
            cue: toCommand({ ...cue, start: next.start.toString(), dur: next.dur.toString(), lane: next.lane }),
          });
        }
      }
      paint();
    }
    void x;
    void y;
  }

  /** A cue as the command wants it. */
  function toCommand(cue: CueView) {
    return {
      id: cue.id,
      lane: cue.lane,
      name: cue.name,
      start: cue.start,
      dur: cue.dur,
      muted: cue.muted,
      address: cue.address,
      mode: cue.mode,
      ...(cue.args && cue.args.length > 0 ? { args: cue.args } : {}),
      color: cue.color,
      note: cue.note,
      ...(cue.chase ? { chase: cue.chase } : {}),
      ...(cue.keys ? { keys: cue.keys } : {}),
      ...(cue.interp ? { interp: cue.interp } : {}),
      ...(cue.midi ? { midi: cue.midi } : {}),
      ...(cue.target ? { target: cue.target } : {}),
    };
  }

  /**
   * Move the viewport and keep the menu bar's zoom reading truthful.
   *
   * The percentage in the menu bar is the only place the zoom is displayed, and a wheel zoom
   * would otherwise leave it showing a number that no longer describes the view. Writing the
   * preference also persists it, so the next launch opens at the zoom that was last used.
   */
  function setViewport(next: Viewport) {
    viewport = next;
    const zoom = zoomOf(next.nsPerPixel);
    if (Math.abs(zoom - ui.zoom) > ui.zoom * 1e-9) ui.setZoom(zoom);
    paint();
  }

  function onWheel(event: WheelEvent) {
    event.preventDefault();
    const { x } = toLocal(event);
    if (event.ctrlKey || event.metaKey) {
      setViewport(zoomAt(viewport, event.deltaY > 0 ? 1.15 : 0.87, x, NS_MIN, NS_MAX));
    } else {
      // A trackpad sends both axes; the horizontal one is the one a timeline wants.
      const dx = Math.abs(event.deltaX) > Math.abs(event.deltaY) ? event.deltaX : event.deltaY;
      setViewport(scrollBy(viewport, dx));
    }
  }

  /**
   * Drop a cue dragged from the sidebar onto a lane.
   *
   * The sidebar sends the cue *definition's* id in `application/x-hs-cue`; the lane and the
   * time come from where the pointer is, so an operator drops a cue where they mean to place
   * it. The x is measured against the canvas, which is inset by the gutter, and `timeAtX`
   * converts it through the same viewport the drawing uses.
   */
  function onDrop(event: DragEvent) {
    const raw = event.dataTransfer?.getData('application/x-hs-cue');
    if (!raw) return;
    const cue = Number.parseInt(raw, 10);
    if (!Number.isFinite(cue)) return;
    event.preventDefault();
    const target = event.currentTarget as HTMLElement | null;
    const rect = target?.getBoundingClientRect();
    if (!rect) return;
    const x = event.clientX - rect.left;
    const y = event.clientY - rect.top;
    const row = rowAtY(layout, y);
    if (!row || row.lane.kind === 'audio' || row.lane.locked) return;
    const start = timeAtX(viewport, x);
    // A placed cue is the width the operator dragged it to be: the default is two frames,
    // which is long enough to see and grab, short enough for a trigger.
    const dur = (BigInt(fps.den) * 1_000_000_000n * 2n) / BigInt(fps.num);
    oncommand?.({
      kind: 'place_cue',
      cue,
      lane: row.lane.id,
      start: start.toString(),
      dur: dur.toString(),
    });
  }

  function onDragOver(event: DragEvent) {
    // Only a cue drag is ours; a file drop is the app's, and must keep its own handling.
    if (!event.dataTransfer?.types.includes('application/x-hs-cue')) return;
    event.preventDefault();
    event.dataTransfer.dropEffect = 'copy';
  }

  function onDblClick(event: MouseEvent) {
    const rect = canvas!.getBoundingClientRect();
    const at = timeAtX({ ...viewport, width }, event.clientX - rect.left);
    oncommand?.({ kind: 'seek', position: at.toString() });
  }

  /** Fit the whole folder in view. */
  export function zoomToFit() {
    const end = BigInt(show.snapshot.folderEnd);
    const span = end > 0n ? end : 60_000_000_000n;
    const nsPerPixel = clampNsPerPixel(Number(span) / Math.max(1, width - 20));
    setViewport({ start: 0n, nsPerPixel, width });
  }

  export function zoomIn() {
    setViewport(zoomAt(viewport, 0.8, width / 2, NS_MIN, NS_MAX));
  }

  export function zoomOut() {
    setViewport(zoomAt(viewport, 1.25, width / 2, NS_MIN, NS_MAX));
  }

  /** Add a cue on the first lane of the right kind, at the playhead. */
  export function addCue(kind: 'video' | 'audio' = 'video') {
    const lane = folder?.lanes.find((l) => l.kind === kind) ?? folder?.lanes[0];
    if (!lane) return;
    const start = show.playhead.now();
    const dur = defaultDuration(fps);
    oncommand?.({ kind: 'add_cue', lane: lane.id, start: start.toString(), dur: dur.toString() });
  }

  /** The selected cue ids, for "select all" style actions from the app shell. */
  export function selected(): number[] {
    return [...selection];
  }

  const hoverTime = $derived(hover ? timeAtX({ ...viewport, width }, hover.x) : null);
  const hoverClip = $derived.by(() => {
    if (!hover || !drawFolder) return null;
    for (const clip of drawFolder.clips) {
      const rect = clipRect({ ...viewport, width }, layout, clip, assetDurations.get(clip.asset) ?? 0n);
      if (!rect) continue;
      if (hover.x >= rect.x && hover.x <= rect.x + rect.w && hover.y >= rect.y && hover.y <= rect.y + rect.h) {
        return clip;
      }
    }
    return null;
  });

  /** Keyboard access, so the timeline is usable without a pointer. */
  function onKeyDown(event: KeyboardEvent) {
    switch (event.key) {
      case 'ArrowLeft':
        oncommand?.({ kind: 'nudge', frames: event.shiftKey ? -10 : -1 });
        break;
      case 'ArrowRight':
        oncommand?.({ kind: 'nudge', frames: event.shiftKey ? 10 : 1 });
        break;
      case 'Home':
        oncommand?.({ kind: 'seek', position: '0' });
        break;
      case 'a':
        if (event.metaKey || event.ctrlKey) {
          event.preventDefault();
          selection = new Set((folder?.cues ?? []).map((c) => c.id));
          paint();
        }
        return;
      default:
        return;
    }
    event.preventDefault();
  }

  /** Split the selected cues at the playhead. */
  export function splitSelection(at: bigint = show.playhead.now()) {
    const ids = [...selection];
    if (ids.length === 0) return;
    oncommand?.({ kind: 'split_cues', ids, at: at.toString() });
  }

  const cursor = $derived.by(() => {
    if (keyDrag) return 'grabbing';
    if (drag) return drag.kind === 'body' ? 'grabbing' : 'ew-resize';
    return 'default';
  });

  let _ = ns;
</script>

<div class="timeline" bind:this={wrap} style="--ruler-height: {RULER_HEIGHT}px">
  <div class="gutter">
    <div class="gutterhead"></div>
    {#each baseLayout.rows as row (row.lane.id)}
      <div
        class="lane"
        class:v={row.lane.kind === 'video'}
        class:a={row.lane.kind === 'audio'}
        class:r={row.lane.kind === 'rec'}
        style="top: {row.y}px; height: {row.h}px"
      >
        <button
          class="lock"
          class:on={row.lane.locked}
          onclick={() =>
            oncommand?.({ kind: 'set_lane_lock', lane: row.lane.id, locked: !row.lane.locked })}
          title={t('timeline.locked')}
          aria-label="{t('timeline.locked')} {row.lane.name}"
          aria-pressed={row.lane.locked}
        >
          {row.lane.locked ? '🔒' : '🔓'}
        </button>
        <span class="lname">{row.lane.name}</span>
        <button
          class="rm"
          onclick={() => oncommand?.({ kind: 'remove_lane', lane: row.lane.id })}
          title={t('timeline.removeLane')}
          aria-label="{t('timeline.removeLane')} {row.lane.name}"
          disabled={(folder?.lanes.length ?? 0) <= 1}
        >
          🗑
        </button>
      </div>
    {/each}
  </div>
  <canvas
    bind:this={canvas}
    onpointerdown={onPointerDown}
    onpointermove={onPointerMove}
    onpointerup={onPointerUp}
    onpointercancel={onPointerUp}
    onwheel={onWheel}
    ondblclick={onDblClick}
    ondragover={onDragOver}
    ondrop={onDrop}
    aria-label={t('timeline.zoomHint')}
    tabindex="0"
    onkeydown={onKeyDown}
    style="cursor: {cursor}"
  ></canvas>
  {#if hover && hoverTime !== null}
    <div class="hint" style="left: {hover.x + 12}px; top: {hover.y + 12}px">
      {#if hoverClip}
        <span>{hoverClip.name}</span>
        <span class="dim">
          {timecodeOf(hoverTime - BigInt(hoverClip.start) + BigInt(hoverClip.trimIn), fps)}
        </span>
      {:else}
        {timecodeOf(hoverTime, fps)}
      {/if}
    </div>
  {/if}
  {#if marquee}
    <div
      class="marquee"
      style="left: {Math.min(marquee.x0, marquee.x1)}px; top: {Math.min(marquee.y0, marquee.y1)}px;
             width: {Math.abs(marquee.x1 - marquee.x0)}px; height: {Math.abs(marquee.y1 - marquee.y0)}px"
    ></div>
  {/if}
  {#if !folder}
    <p class="empty">{t('timeline.empty')}</p>
  {:else if folder.cues.length === 0 && folder.clips.length === 0}
    <p class="empty">{t('timeline.empty')}</p>
  {/if}
</div>

<style>
  .timeline {
    position: relative;
    overflow: hidden;
    background: var(--bg);
    flex: 1;
    min-height: 0;
  }
  canvas {
    display: block;
    touch-action: none;
    margin-left: 84px;
  }
  .gutter {
    position: absolute;
    top: 0;
    left: 0;
    width: 84px;
    height: 100%;
    border-right: 1px solid var(--line);
    background: #0c0f13;
    z-index: 2;
  }
  .lane {
    position: absolute;
    left: 0;
    right: 0;
    display: flex;
    align-items: center;
    gap: 2px;
    padding: 0 3px 0 4px;
    box-sizing: border-box;
    border-bottom: 1px solid #13181e;
    overflow: hidden;
  }
  .lname {
    font-size: 9.5px;
    flex: 0 0 auto;
    min-width: 0;
    font-weight: 800;
    letter-spacing: 0.03em;
    color: var(--text);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .lane.v .lname {
    color: var(--danger);
  }
  .lane.a .lname {
    color: var(--ok);
  }
  .lane.r .lname {
    color: var(--warn);
  }
  /* The row is tinted, not just the name, so the kind reads from across the desk. The canvas
     uses the same tints (`laneTint` in `render.ts`), so the gutter and the lane line up. */
  .lane.v {
    background: rgba(255, 79, 87, 0.042);
    border-left: 2px solid var(--danger);
  }
  .lane.a {
    background: rgba(52, 229, 160, 0.042);
    border-left: 2px solid var(--ok);
  }
  .lane.r {
    background: rgba(245, 181, 68, 0.048);
    border-left: 2px solid var(--warn);
  }
  .lock,
  .rm {
    flex: none;
    padding: 0;
    border: 0;
    background: transparent;
    color: #4c5765;
    font-size: 9px;
    line-height: 1;
    cursor: pointer;
  }
  .lock.on {
    color: var(--warn);
  }
  .rm:hover:not(:disabled) {
    color: var(--danger);
  }
  .rm:disabled {
    opacity: 0.3;
    cursor: default;
  }
  /* The top-left cell above the lanes, level with the ruler band. */
  .gutterhead {
    position: absolute;
    top: 0;
    left: 0;
    right: 0;
    height: var(--ruler-height);
    box-sizing: border-box;
    border-bottom: 1px solid var(--line);
  }
  .hint {
    position: absolute;
    pointer-events: none;
    display: flex;
    gap: 8px;
    padding: 2px 6px;
    font: 11px var(--font-mono);
    color: var(--text);
    background: rgba(20, 24, 34, 0.92);
    border: 1px solid var(--line);
    border-radius: 4px;
    white-space: nowrap;
  }
  .hint .dim {
    color: var(--muted);
  }
  .marquee {
    position: absolute;
    pointer-events: none;
    border: 1px solid var(--accent);
    background: rgba(94, 161, 255, 0.12);
  }
  .empty {
    position: absolute;
    inset: auto 0 40% 0;
    text-align: center;
    color: var(--muted);
    font-size: 13px;
    pointer-events: none;
  }
</style>
