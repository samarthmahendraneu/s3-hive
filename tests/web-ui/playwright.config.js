const { defineConfig } = require('@playwright/test');

// Each test starts its own server (see server.js), so tests never share a drive.
module.exports = defineConfig({
  testDir: '.',
  timeout: 30_000,
  fullyParallel: true,
  forbidOnly: !!process.env.CI,
  retries: process.env.CI ? 1 : 0,
  reporter: process.env.CI ? [['github'], ['list']] : 'list',
  use: { trace: 'retain-on-failure', viewport: { width: 1280, height: 820 } },
});
