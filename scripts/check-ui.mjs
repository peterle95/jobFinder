import { mkdir, readFile, writeFile } from 'node:fs/promises';
import { chromium } from 'playwright';
import AxeBuilder from '@axe-core/playwright';
import { preview } from 'vite';
import { PNG } from 'pngjs';
import pixelmatch from 'pixelmatch';

const update = process.argv.includes('--update');
if (update && process.env.CI) throw new Error('Review baseline changes locally.');
const baseline = new URL('../tests/visual/', import.meta.url);
const output = new URL('../test-results/ui/', import.meta.url);
await mkdir(output, { recursive: true });
if (update) await mkdir(baseline, { recursive: true });
const server = await preview({ preview: { host: '127.0.0.1', port: 0 } });
let browser;
try {
  browser = await chromium.launch();
  for (const width of [1180, 390]) {
    const context = await browser.newContext({ viewport: { width, height: 900 }, reducedMotion: 'reduce', locale: 'en-US' });
    const page = await context.newPage();
    page.on('pageerror', error => { console.error(error); process.exitCode = 1; });
    await page.goto(server.resolvedUrls.local[0]);
    for (const screen of ['application', 'settings']) {
      if (screen === 'settings') await page.getByRole('button', { name: 'Settings', exact: true }).click();
      await page.getByRole('heading', { level: 1 }).first().waitFor();
      await page.evaluate(() => document.fonts.ready);
      const name = `${screen}-${width}`;
      const { violations } = await new AxeBuilder({ page }).analyze();
      for (const issue of violations) {
        console.error(name, issue.id, issue.helpUrl, issue.nodes.map(node => node.target));
        process.exitCode = 1;
      }
      if (await page.evaluate(() => document.documentElement.scrollWidth > innerWidth)) {
        console.error(`${name}: horizontal overflow`);
        process.exitCode = 1;
      }
      const image = await page.screenshot({ animations: 'disabled', fullPage: true });
      const file = new URL(`${name}.png`, baseline);
      if (update) await writeFile(file, image);
      const expected = PNG.sync.read(await readFile(file));
      const actual = PNG.sync.read(image);
      const diff = new PNG({ width: actual.width, height: actual.height });
      const sameSize = expected.width === actual.width && expected.height === actual.height;
      const pixels = sameSize && pixelmatch(expected.data, actual.data, diff.data, actual.width, actual.height);
      console.log(`${name}: ${sameSize ? `${pixels} changed pixels` : 'dimensions changed'}, ${violations.length} axe violations`);
      if (!sameSize || pixels > actual.width * actual.height * 0.001) {
        await writeFile(new URL(`${name}-actual.png`, output), image);
        if (sameSize) await writeFile(new URL(`${name}-diff.png`, output), PNG.sync.write(diff));
        process.exitCode = 1;
      }
    }
    await context.close();
  }
} finally {
  await browser?.close();
  await server.close();
}
