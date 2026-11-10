/**
 * The remote, in a real browser, against a real server.
 *
 * The DoD asks for this specifically: "playwright runs the remote page against the real
 * server in the test: press play → the engine receives it". A jsdom test would prove the DOM
 * wires up; only a browser proves that the page, the WebSocket and the server agree.
 *
 * The server is `hs-remote` itself, started by a tiny Rust helper (`tools/remote-fixture`), and
 * the fake host records commands so the assertion is about what the *core* would have seen,
 * not about what the page thinks it sent.
 *
 * The browser is the system Edge: Playwright's bundled Chromium would have to be downloaded,
 * and a show machine always has a browser.
 */

import { expect, test } from '@playwright/test';

const BASE = process.env.HS_REMOTE_URL ?? 'http://127.0.0.1:18080';
/** The fixture's control port: the commands the fake core has been given. */
const CONTROL = process.env.HS_REMOTE_CONTROL ?? 'http://127.0.0.1:18081';

test.describe.configure({ mode: 'serial' });

test('the page loads with the cue list and a live clock', async ({ page }) => {
  await page.goto(BASE);

  await expect(page.locator('#project')).toHaveText('Fixture show');
  await expect(page.locator('#now')).toBeVisible();
  // The link light turns green only after the socket is open and a message has arrived.
  await expect(page.locator('#link')).toHaveClass(/live/, { timeout: 5000 });
  await expect(page.locator('.cue')).toHaveCount(3);
  await expect(page.locator('.cue .name').first()).toHaveText('Intro');
});

test('pressing play reaches the core', async ({ page, request }) => {
  await page.goto(BASE);
  await expect(page.locator('#link')).toHaveClass(/live/);

  await page.locator('[data-cmd="play"]').click();

  // What the fake host recorded is the truth: the page saying "ok" is not enough.
  await expect
    .poll(async () => {
      const response = await request.get(`${CONTROL}/__applied`);
      return (await response.json()) as string[];
    }, { timeout: 5000 })
    .toContain('play');

  await expect(page.locator('#state')).toHaveText('đang chạy');
});

test('the other transport buttons all reach the core', async ({ page, request }) => {
  await page.goto(BASE);
  await expect(page.locator('#link')).toHaveClass(/live/);
  await request.post(`${CONTROL}/__reset`);

  for (const cmd of ['pause', 'stop', 'return_to_start', 'next_cue']) {
    await page.locator(`[data-cmd="${cmd}"]`).click();
  }

  await expect
    .poll(async () => {
      const response = await request.get(`${CONTROL}/__applied`);
      return (await response.json()) as string[];
    }, { timeout: 8000 })
    .toEqual(['pause', 'stop', 'return_to_start', 'next_cue']);
});

test('a cue button triggers that cue', async ({ page, request }) => {
  await page.goto(BASE);
  await expect(page.locator('#link')).toHaveClass(/live/);
  await request.post(`${CONTROL}/__reset`);

  await page.locator('.cue').nth(1).click();

  await expect
    .poll(async () => {
      const response = await request.get(`${CONTROL}/__applied`);
      return (await response.json()) as string[];
    }, { timeout: 5000 })
    .toContain('trigger_cue:11');
});

test('the review page has no controls at all', async ({ page }) => {
  await page.goto(`${BASE}/review`);
  await expect(page.locator('#now')).toBeVisible();
  // Removed from the DOM, not merely disabled: a mis-tap on a confidence monitor must be
  // unable to fire a cue.
  await expect(page.locator('#transport')).toHaveCount(0);
  await expect(page.locator('#cues')).toHaveCount(0);
});

test('the clock keeps ticking while the show plays', async ({ page }) => {
  await page.goto(BASE);
  await expect(page.locator('#link')).toHaveClass(/live/);
  await page.locator('[data-cmd="play"]').click();

  const read = () => page.locator('#now').textContent();
  const first = await read();
  await expect.poll(read, { timeout: 5000 }).not.toBe(first);
});

test('a dropped socket reconnects on its own', async ({ page }) => {
  // The flag exposes a `drop()` the page has no other way to be given: cutting the socket the
  // way a tablet loses Wi-Fi. Reloading would start a fresh page and prove nothing about the
  // reconnect path.
  await page.goto(`${BASE}/?test=1`);
  await expect(page.locator('#link')).toHaveClass(/live/);
  const before = await page.evaluate(() => window.__hsRemote.connections());

  await page.evaluate(() => window.__hsRemote.drop());

  // A second connection is opened without anyone touching the page. The green light may never
  // be seen going out: the reconnect is immediate on a loopback link, which is the point.
  await expect
    .poll(async () => page.evaluate(() => window.__hsRemote.connections()), { timeout: 10_000 })
    .toBeGreaterThan(before);
  await expect(page.locator('#link')).toHaveClass(/live/, { timeout: 10_000 });
});
