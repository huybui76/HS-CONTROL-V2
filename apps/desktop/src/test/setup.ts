/**
 * Test setup.
 *
 * jsdom has no layout engine, so the pieces the timeline needs at mount time are stubbed:
 * a `ResizeObserver` that never fires, and a canvas that reports no 2D context. The drawing
 * code already treats a missing context as "nothing to paint", which keeps component tests
 * about the DOM rather than about pixels.
 */

import { afterEach, vi } from 'vitest';
import { cleanup } from '@testing-library/svelte';

// Vitest runs without globals here, so Testing Library cannot register its own cleanup:
// without this every render leaves its DOM behind and the queries find two of everything.
afterEach(() => cleanup());

class NoopResizeObserver implements ResizeObserver {
  observe(): void {}
  unobserve(): void {}
  disconnect(): void {}
}

if (!('ResizeObserver' in globalThis)) {
  Object.defineProperty(globalThis, 'ResizeObserver', {
    value: NoopResizeObserver,
    writable: true,
  });
}

const contexts = new WeakMap<HTMLCanvasElement, null>();

HTMLCanvasElement.prototype.getContext = vi.fn(function (
  this: HTMLCanvasElement,
  _contextId: string,
): null {
  contexts.set(this, null);
  return null;
}) as unknown as HTMLCanvasElement['getContext'];

HTMLCanvasElement.prototype.getBoundingClientRect = function (): DOMRect {
  return {
    x: 0,
    y: 0,
    top: 0,
    left: 0,
    right: 1000,
    bottom: 400,
    width: 1000,
    height: 400,
    toJSON: () => ({}),
  } as DOMRect;
};

const proto = HTMLElement.prototype as unknown as Record<string, unknown>;
if (!('setPointerCapture' in proto)) {
  proto.setPointerCapture = () => {};
  proto.releasePointerCapture = () => {};
  proto.hasPointerCapture = () => false;
}
