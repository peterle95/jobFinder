// npm run design:check. First use: npx playwright install chromium.
import { chromium } from 'playwright';
import { PNG } from 'pngjs';
import pixelmatch from 'pixelmatch';
import { mkdir, writeFile } from 'node:fs/promises';
import assert from 'node:assert/strict';
import { fileURLToPath } from 'node:url';
import { createServer } from 'vite';

const base = process.env.DESIGN_URL ?? 'http://127.0.0.1:1420';
const output = new URL('../test-results/new-design/', import.meta.url);
await mkdir(output, { recursive: true });
let server;
try { await fetch(base, { signal: AbortSignal.timeout(5000) }); }
catch {
  if (process.env.DESIGN_URL) throw new Error(`Design server unavailable: ${base}`);
  server = await createServer({ server: { host: '127.0.0.1', port: 1420, strictPort: true } });
  await server.listen();
}
let browser;
const results = [];
try {
  browser = await chromium.launch();
  for (const viewport of [{ width: 1440, height: 1000 }, { width: 780, height: 1000 }, { width: 390, height: 844 }]) {
    for (const [screen, file] of [['index', 'index'], ['start', 'evaluation-start'], ['review', 'requirements-review'], ['breakdown', 'match-breakdown'], ['evidence', 'match-evidence']]) {
      const context = await browser.newContext({ viewport, deviceScaleFactor: 1, reducedMotion: 'reduce' });
      const reference = await context.newPage();
      const actual = await context.newPage();
      const errors = [];
      actual.on('pageerror', error => errors.push(error.message));
      await reference.goto(`${base}/prototypes/new-design/${file}.html`);
      // The reference has an accidental fixed width that overflows on mobile.
      // Constrain only that broken mobile width; desktop reference is untouched.
      if (screen === 'evidence' && viewport.width <= 800) await reference.addStyleTag({ content: '.panel { width: 100% !important; }' });
      await actual.goto(`${base}/?design=${screen}`);
      await actual.locator('.design-shell h1').waitFor();
      await actual.evaluate(() => document.fonts.ready);
      await reference.evaluate(() => document.fonts.ready);
      const name = `${screen}-${viewport.width}`;
      const expected = PNG.sync.read(await reference.screenshot({ path: fileURLToPath(new URL(`${name}-reference.png`, output)), fullPage: true }));
      const received = PNG.sync.read(await actual.screenshot({ path: fileURLToPath(new URL(`${name}-actual.png`, output)), fullPage: true }));
      let pixels = null;
      if (expected.width === received.width && expected.height === received.height) {
        const diff = new PNG({ width: expected.width, height: expected.height });
        pixels = pixelmatch(expected.data, received.data, diff.data, expected.width, expected.height, { threshold: 0, includeAA: true });
        await writeFile(new URL(`${name}-diff.png`, output), PNG.sync.write(diff));
      }
      const overflow = await actual.evaluate(() => document.documentElement.scrollWidth > window.innerWidth);
      const result = { name, pixels, expected: [expected.width, expected.height], actual: [received.width, received.height], overflow, errors };
      results.push(result);
      console.log(JSON.stringify(result));
      const measure = async page => page.evaluate(() => [...document.querySelectorAll('h1,header,.top,.intro,.layout,.panel,.posting,.side,.score,.method,.screens,footer,.requirement,.choices,.evidence')].map(el => {
        const r = el.getBoundingClientRect(), s = getComputedStyle(el);
        return { tag: el.tagName, class: el.className, box: [r.x,r.y,r.width,r.height], font: s.font, margin: s.margin, padding: s.padding };
      }));
      await writeFile(new URL(`${name}-layout.json`, output), JSON.stringify({ expected: await measure(reference), actual: await measure(actual) }, null, 2));
      await context.close();
    }
  }
  await writeFile(new URL('results.json', output), JSON.stringify(results, null, 2));
  assert(results.every(result => result.pixels === 0 && !result.overflow && !result.errors.length), 'Visual differences remain. Inspect test-results/new-design.');
  console.log('PASS: all five screens pixel-identical at desktop, tablet and mobile sizes (reference mobile overflow corrected).');

  const page = await browser.newPage();
  const errors = [];
  page.on('pageerror', error => errors.push(error.message));
  await page.goto(`${base}/?design=start`);
  const start = page.getByRole('button', { name: 'Start Evaluation' });
  assert(await start.isDisabled());
  await page.getByRole('textbox').fill('   ');
  assert(await start.isDisabled());
  await page.getByRole('button', { name: 'Settings', exact: true }).click();
  await page.getByRole('checkbox').check();
  assert.equal(await page.locator('header').evaluate(el => getComputedStyle(el).backdropFilter), 'none');
  await page.getByRole('button', { name: 'Done' }).click();
  await page.getByRole('textbox').fill('A supplied job posting');
  await start.click();
  await page.getByRole('heading', { name: 'Your experience, in focus.' }).waitFor();
  await page.getByRole('button', { name: 'I partially have this', exact: true }).first().click();
  await page.getByText('1 of 9 reviewed').waitFor();
  await page.getByRole('link', { name: /Requirements & why they match/ }).click();
  await page.getByRole('button', { name: 'Meets · 2', exact: true }).click();
  assert.equal(await page.locator('.row:visible').count(), 2);
  await page.getByRole('button', { name: 'Expand all shown' }).click();
  assert.equal(await page.locator('.row[open]:visible').count(), 2);
  assert.equal(await page.locator('.row[open][hidden]').count(), 0);
  await page.locator('.row:visible summary').first().click();
  await page.getByRole('button', { name: 'Expand all shown' }).waitFor();
  await page.getByRole('button', { name: 'All shown · 6' }).click();
  await page.getByRole('button', { name: 'Expand all shown' }).click();
  assert.equal(await page.locator('.row[open]').count(), 6);
  await page.getByRole('button', { name: 'Collapse all shown' }).click();
  assert.equal(await page.locator('.row[open]').count(), 0);
  await page.locator('.row summary').first().click();
  await page.getByRole('link', { name: 'Review saved evidence ↗' }).click();
  assert.equal(await page.getByRole('button', { name: 'I partially have this', exact: true }).getAttribute('aria-pressed'), 'true');
  await page.getByRole('button', { name: 'I have this', exact: true }).click();
  await page.reload();
  assert.equal(await page.getByRole('button', { name: 'I have this', exact: true }).getAttribute('aria-pressed'), 'true');
  await page.goBack();
  await page.getByRole('heading', { name: 'Requirements & why they match', exact: true }).waitFor();
  assert.deepEqual(errors, []);
  await page.close();

  const blocked = await browser.newPage();
  await blocked.addInitScript(() => {
    Storage.prototype.getItem = () => { throw new Error('Storage blocked'); };
    Storage.prototype.setItem = () => { throw new Error('Storage blocked'); };
  });
  await blocked.goto(`${base}/?design=evidence`);
  await blocked.getByRole('button', { name: 'I have this', exact: true }).click();
  assert.match(await blocked.getByRole('status').textContent(), /Storage unavailable/);
  await blocked.close();
  console.log('PASS: posting validation, settings, navigation, shared answers, reload, verdict filters, expansion and blocked-storage fallback.');
} finally { await browser?.close(); await server?.close(); }
