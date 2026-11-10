/**
 * Playwright, pointed at the system Edge.
 *
 * The bundled Chromium would have to be downloaded; a show machine always has a browser and
 * the budget for this project does not run to shipping one inside the test harness.
 */

import { defineConfig } from '@playwright/test';

export default defineConfig({
  testDir: './e2e',
  timeout: 30_000,
  fullyParallel: false,
  workers: 1,
  reporter: [['list']],
  use: {
    baseURL: process.env.HS_REMOTE_URL ?? 'http://127.0.0.1:18080',
    channel: 'msedge',
    headless: true,
  },
});
