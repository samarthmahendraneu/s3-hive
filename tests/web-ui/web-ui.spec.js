const { test, expect, textFile } = require('./server');
const fs = require('node:fs');

const pick = (page, files) => page.setInputFiles('#hidden-file-input', files);
const rows = page => page.locator('.ev-row');
const toast = page => page.locator('#ev-float-toast');
const nav = (page, name) => page.locator('#rail-nav').getByRole('button', { name, exact: true }).click();

/** A real picture of one colour, made in the page. */
async function picture(page, name, colour) {
  const url = await page.evaluate(c => {
    const el = Object.assign(document.createElement('canvas'), { width: 64, height: 48 });
    const ctx = el.getContext('2d');
    ctx.fillStyle = c;
    ctx.fillRect(0, 0, 64, 48);
    return el.toDataURL('image/png');
  }, colour);
  return { name, mimeType: 'image/png', buffer: Buffer.from(url.split(',')[1], 'base64') };
}

async function openDrive(page, hive) {
  await hive.api('/_fly/groups', { name: 'Family' });
  await page.goto(`${hive.url}/ui`);
  await expect(page.getByText('This folder is empty')).toBeVisible();
}

test('first run explains what to do and creates a drive', async ({ page, hive }) => {
  await page.goto(`${hive.url}/ui`);
  await expect(page.getByRole('heading', { name: 'Set up your drive' })).toBeVisible();
  await page.getByRole('textbox', { name: 'Drive name' }).fill('Trip Photos');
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
  await page.getByRole('button', { name: 'Private' }).click();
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
    await expect(page.getByRole('dialog', { name })).toBeVisible();
    await expect(page.locator('.preview-box')).toHaveText(`inside ${name}`);
    await page.keyboard.press('Escape');
  }
  await page.getByRole('button', { name: 'Grid' }).click();
  await page.locator('.tile').filter({ hasText: names[1] }).click();
  await expect(page.locator('.preview-box')).toHaveText(`inside ${names[1]}`);
  await page.keyboard.press('Escape');
  await page.keyboard.press('Control+k');
  await page.locator('#search-input').fill('pwned');
  await page.locator('.search-hit').filter({ hasText: names[1] }).click();
  await expect(page.locator('.preview-box')).toHaveText(`inside ${names[1]}`);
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
  await nav(page, 'Backup');
  await expect(page.getByText('16 recovery words, hidden')).toBeVisible();
  await expect(page.locator('.ev-word-pill')).toHaveCount(0);
  await page.getByRole('button', { name: 'Show words' }).click();
  await expect(page.locator('.ev-word-pill').first()).toContainText(first);
});

test('pictures show as pictures, and the arrow keys step through them', async ({ page, hive }) => {
  await openDrive(page, hive);
  await pick(page, [await picture(page, 'blue.png', '#2040ff'), await picture(page, 'red.png', '#ff2020'), textFile('zebra.txt')]);
  await expect(page.locator('.ev-row .thumb canvas, .ev-row .thumb img')).toHaveCount(2);
  await page.getByRole('button', { name: 'Grid' }).click();
  await expect(page.locator('.tile')).toHaveCount(3);
  await page.locator('.tile').filter({ hasText: 'blue.png' }).click();
  await expect(page.locator('.preview-box img')).toHaveAttribute('alt', 'blue.png');
  await page.keyboard.press('ArrowRight');
  await expect(page.locator('.preview-box img')).toHaveAttribute('alt', 'red.png');
  await page.keyboard.press('ArrowRight');
  await expect(page.locator('.preview-box')).toHaveText('zebra.txt');
  await page.keyboard.press('Escape');
  await expect(page.locator('#modal-viewer')).toBeHidden();

  await nav(page, 'Photos');
  await expect(page.locator('.photo')).toHaveCount(2);
});

test('sorting by size and back works', async ({ page, hive }) => {
  await openDrive(page, hive);
  await pick(page, [textFile('a.txt', 'x'.repeat(50)), textFile('b.txt', 'x')]);
  await expect(rows(page).first()).toContainText('a.txt');
  await page.getByRole('button', { name: 'Size' }).click();
  const first = await rows(page).first().innerText();
  await page.getByRole('button', { name: 'Size' }).click();
  await expect(rows(page).first()).not.toHaveText(first);
});

test('files dropped anywhere on the page are added', async ({ page, hive }) => {
  await openDrive(page, hive);
  const drag = type => page.evaluate(t => {
    const data = new DataTransfer();
    data.items.add(new File(['hello'], 'dropped.txt', { type: 'text/plain' }));
    document.querySelector('.rail').dispatchEvent(new DragEvent(t, { dataTransfer: data, bubbles: true, cancelable: true }));
  }, type);
  await drag('dragenter');
  await expect(page.getByText('Drop to add to Family')).toBeVisible();
  await drag('drop');
  await expect(page.getByText('Drop to add to Family')).toBeHidden();
  await expect(rows(page).filter({ hasText: 'dropped.txt' })).toBeVisible();
});

test('a guest link shows shared files only', async ({ page, hive }) => {
  await openDrive(page, hive);
  await pick(page, [textFile('shared.txt')]);
  await expect(rows(page)).toHaveCount(1);
  await nav(page, 'Sharing');
  await page.getByLabel('Guest’s name').fill('Grandma');
  await page.getByRole('button', { name: 'Create link' }).click();
  await expect(page.locator('#stage')).toContainText('Grandma');
  const [pass] = await hive.api('/_fly/pollinators');
  await page.goto(`${hive.url}/ui?pass=${pass.pass_id}`);
  await expect(page.getByText('Welcome, Grandma. These files were shared with you.')).toBeVisible();
  await expect(rows(page)).toHaveCount(1);
  await expect(page.locator('#rail-nav button')).toHaveText(['Files', 'Photos']);
});

test('the theme follows the device until one is chosen', async ({ page, hive }) => {
  await page.emulateMedia({ colorScheme: 'dark' });
  await openDrive(page, hive);
  await expect(page.locator('body')).toHaveClass(/theme-dark/);
  await page.emulateMedia({ colorScheme: 'light' });
  await expect(page.locator('body')).not.toHaveClass(/theme-dark/);
  await nav(page, 'Settings');
  await page.getByRole('button', { name: 'Dark', exact: true }).click();
  await page.reload();
  await expect(page.locator('body')).toHaveClass(/theme-dark/);
});

test('engineering pages stay out of the way until switched on', async ({ page, hive }) => {
  await openDrive(page, hive);
  await expect(page.locator('#rail-nav button')).toHaveText(['Files', 'Photos', 'Sharing', 'Backup', 'Settings']);
  await nav(page, 'Settings');
  await page.getByRole('switch', { name: 'Advanced tools' }).click();
  await nav(page, 'Device map');
  await expect(page.getByRole('heading', { name: 'Device map' })).toBeVisible();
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
    await nav(page, 'Backup');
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
    await page.evaluate(axe);
    const problems = [];
    const check = async where => {
      const found = await page.evaluate(() => axe.run(document, { resultTypes: ['violations'] }));
      for (const v of found.violations.filter(v => ['serious', 'critical'].includes(v.impact))) {
        problems.push(`${where}: ${v.id} ×${v.nodes.length}, e.g. ${v.nodes[0].target} ${v.nodes[0].any[0]?.message || ''}`);
      }
    };
    await page.evaluate(() => setAdvanced(true));
    const tabs = await page.evaluate(() => visibleTabs().map(t => t[0]));
    expect(tabs).toHaveLength(11);
    for (const tab of tabs) {
      await page.evaluate(t => setTab(t), tab);
      await check(tab);
    }
    await page.evaluate(() => { setTab('files'); setFileView('grid'); });
    await check('grid');
    for (const open of ['openSearch()', "openCreateGroupModal('create')", 'openCreateSpaceModal()', 'S.browse && selectFile(S.browse.files[0].key)']) {
      await page.evaluate(open);
      await expect(page.locator('.modal-backdrop.open')).toBeVisible();
      await check(open);
      await page.keyboard.press('Escape');
    }
    expect(problems).toEqual([]);
  });
}
