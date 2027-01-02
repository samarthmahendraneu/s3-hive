const { test: base, expect } = require('@playwright/test');
const { spawn } = require('node:child_process');
const fs = require('node:fs');
const net = require('node:net');
const os = require('node:os');
const path = require('node:path');

const BIN = process.env.S3_HIVE_BIN || path.join(__dirname, '../../target/debug/s3-hive');

function freePort() {
  return new Promise((resolve, reject) => {
    const s = net.createServer().once('error', reject).listen(0, '127.0.0.1', () => {
      const { port } = s.address();
      s.close(() => resolve(port));
    });
  });
}

/** `hive` is a running server with an empty data folder. `hive.stop()` simulates it going away. */
const test = base.extend({
  virtualPeers: [0, { option: true }],
  hive: async ({ virtualPeers, page }, use) => {
    const dir = fs.mkdtempSync(path.join(os.tmpdir(), 's3hive-ui-'));
    const port = await freePort();
    const url = `http://127.0.0.1:${port}`;
    const proc = spawn(BIN, ['--bind', `127.0.0.1:${port}`, '--data-dir', dir, '--disable-iroh',
      '--virtual-peers', String(virtualPeers)], { stdio: 'ignore' });
    const exited = new Promise(r => proc.once('exit', r));
    const pageErrors = [];
    page.on('pageerror', e => pageErrors.push(e.message));
    try {
      await expect.poll(() => fetch(`${url}/_fly/status`).then(r => r.status, () => 0), { timeout: 15_000 }).toBe(200);
      await use({
        url,
        stop: () => { proc.kill(); return exited; },
        api: (p, body) => fetch(url + p, {
          method: body ? 'POST' : 'GET',
          headers: body ? { 'content-type': 'application/json' } : {},
          body: body && JSON.stringify(body),
        }).then(r => r.json()),
      });
      expect(pageErrors, 'uncaught errors in the page').toEqual([]);
    } finally {
      proc.kill();
      await exited;
      fs.rmSync(dir, { recursive: true, force: true });
    }
  },
});

const textFile = (name, text = name) => ({ name, mimeType: 'text/plain', buffer: Buffer.from(text) });

module.exports = { test, expect, textFile };
