const { test, expect, textFile } = require('./server');
const fs = require('node:fs');

const pick = (page, files) => page.setInputFiles('#hidden-file-input', files);
const rows = page => page.locator('.ev-row');
const toast = page => page.locator('#ev-float-toast');

async function openDrive(page, hive) {
  await hive.api('/_fly/groups', { name: 'Family' });
  await page.goto(`${hive.url}/ui`);
  await expect(page.getByText('This folder is empty')).toBeVisible();
}

test('first run explains what to do and creates a drive', async ({ page, hive }) => {
  await page.goto(`${hive.url}/ui`);
  await expect(page.getByRole('heading', { name: 'Set up your drive' })).toBeVisible();
  await page.getByLabel('Drive name').fill('Trip Photos');
  await page.getByRole('button', { name: 'Create drive' }).click();
  await expect(page.locator('.page-title')).toContainText('Trip Photos');
});

test('uploading before a drive exists creates one instead of dropping the file', async ({ page, hive }) => {
  await page.goto(`${hive.url}/ui`);
  await expect(page.getByRole('heading', { name: 'Set up your drive' })).toBeVisible();
  await pick(page, [textFile('first.txt')]);
  await expect(rows(page).filter({ hasText: 'first.txt' })).toBeVisible();
});

test('every file in a multi-file upload is stored', async ({ page, hive }) => {
  await openDrive(page, hive);
  const names = Array.from({ length: 6 }, (_, i) => `photo-${i + 1}.txt`);
  await pick(page, names.map(n => textFile(n)));
  await expect(toast(page)).toHaveText('Added 6 files');
  await expect(rows(page)).toHaveCount(6);
});

test('files keep the folder they were dropped on when you navigate mid-upload', async ({ page, hive }) => {
  await openDrive(page, hive);
  await page.route('**/_fly/objects/**', async r => { await new Promise(ok => setTimeout(ok, 250)); await r.continue(); });
  await pick(page, [textFile('a.txt'), textFile('b.txt'), textFile('c.txt')]);
  await page.locator('#rail-everyday-list').getByText('Private Lockbox').click();
  await expect(toast(page)).toHaveText('Added 3 files');
  const { files } = await hive.api('/_fly/browse/family?scope=common');
  expect(files.map(f => f.name).sort()).toEqual(['a.txt', 'b.txt', 'c.txt']);
});

test('names with quotes open, and cannot run script', async ({ page, hive }) => {
  await openDrive(page, hive);
  const names = [`Mom's birthday.txt`, `x');window.pwned=1;('.txt`, `"quoted" & <b>bold.txt`];
  await pick(page, names.map(n => textFile(n, `inside ${n}`)));
  await expect(rows(page)).toHaveCount(3);
  for (const name of names) {
    await rows(page).filter({ hasText: name }).click();
    await expect(page.locator('.preview-box')).toHaveText(`inside ${name}`);
  }
  expect(await page.evaluate(() => window.pwned)).toBeUndefined();
});

test('failed uploads are named, not reported as success', async ({ page, hive }) => {
  await openDrive(page, hive);
  await page.route('**/bad.txt', r => r.fulfill({ status: 507, contentType: 'application/xml', body: '<Error><Message>disk is full</Message></Error>' }));
  await pick(page, [textFile('good.txt'), textFile('bad.txt')]);
  await expect(page.getByRole('alert')).toContainText('bad.txt: disk is full');
  await expect(rows(page)).toHaveCount(1);
});

test('delete asks first, can be cancelled, and reports a failure', async ({ page, hive }) => {
  await openDrive(page, hive);
  await pick(page, [textFile('keep.txt')]);
  const remove = page.getByRole('button', { name: 'Delete keep.txt', exact: true });
  await remove.click();
  await expect(page.getByRole('dialog', { name: 'Delete “keep.txt”?' })).toBeVisible();
  await page.keyboard.press('Escape');
  await expect(rows(page)).toHaveCount(1);

  await page.route('**/_fly/objects/**', r => (r.request().method() === 'DELETE' ? r.fulfill({ status: 500, body: '' }) : r.continue()));
  await remove.click();
  await page.locator('#ask-ok').click();
  await expect(toast(page)).toContainText('Couldn’t delete “keep.txt”');
  await expect(rows(page)).toHaveCount(1);

  await page.unroute('**/_fly/objects/**');
  await remove.click();
  await page.locator('#ask-ok').click();
  await expect(page.getByText('This folder is empty')).toBeVisible();
});

test('recovery words stay hidden until asked for', async ({ page, hive }) => {
  await openDrive(page, hive);
  const first = (await hive.api('/_fly/vault')).recovery_phrase.split(/[\s-]+/)[0];
  await page.locator('#rail-everyday-list').getByText('Backup & Safety').click();
  await expect(page.getByText('16 recovery words, hidden')).toBeVisible();
  await expect(page.locator('.ev-word-pill')).toHaveCount(0);
  await page.getByRole('button', { name: 'Show words' }).click();
  await expect(page.locator('.ev-word-pill').first()).toContainText(first);
});

test('losing the server shows one banner', async ({ page, hive }) => {
  await openDrive(page, hive);
  await hive.stop();
  await expect(page.locator('#offline-banner')).toBeVisible({ timeout: 12_000 });
});

test.describe('with simulated devices', () => {
  test.use({ virtualPeers: 9 });
  test('copies on one computer are never called a backup', async ({ page, hive }) => {
    await openDrive(page, hive);
    await expect(page.locator('#rail-status-card')).toContainText('Only on this computer');
    await page.locator('#rail-everyday-list').getByText('Backup & Safety').click();
    await expect(page.locator('#stage')).toContainText('9 simulated devices');
    await expect(page.locator('#stage')).not.toContainText(/safely backed up|Survives \d/);
  });
});

test.describe('on a phone', () => {
  test.use({ viewport: { width: 390, height: 844 }, hasTouch: true, isMobile: true });
  test('the top bar fits and Upload is reachable', async ({ page, hive }) => {
    await openDrive(page, hive);
    for (const id of ['#top-cta', '#top-search-btn', '#theme-toggle-btn']) {
      const box = await page.locator(id).boundingBox();
      expect(box, id).not.toBeNull();
      expect(box.x + box.width, id).toBeLessThanOrEqual(390);
      expect(box.y + box.height, id).toBeLessThanOrEqual(52);
    }
  });
});

for (const dark of [false, true]) {
  test(`no serious accessibility problems (${dark ? 'dark' : 'light'})`, async ({ page, hive }) => {
    await page.addInitScript(d => localStorage.setItem('s3hive_theme', d ? 'dark' : 'light'), dark);
    await openDrive(page, hive);
    await pick(page, [textFile('notes.txt')]);
    await expect(rows(page)).toHaveCount(1);
    const axe = fs.readFileSync(require.resolve('axe-core/axe.min.js'), 'utf8');
    const problems = [];
    for (const [mode, tabs] of [['everyday', ['files', 'groups', 'settings']], ['standard', ['files', 'groups', 'hive', 'settings']]]) {
      for (const tab of tabs) {
        await page.evaluate(([m, t]) => { setMode(m); setTab(t); }, [mode, tab]);
        await page.evaluate(axe);
        const found = await page.evaluate(() => axe.run(document, { resultTypes: ['violations'] }));
        for (const v of found.violations.filter(v => ['serious', 'critical'].includes(v.impact))) {
          problems.push(`${mode}/${tab}: ${v.id} ×${v.nodes.length}, e.g. ${v.nodes[0].target} ${v.nodes[0].any[0]?.message || ''}`);
        }
      }
    }
    expect(problems).toEqual([]);
  });
}
