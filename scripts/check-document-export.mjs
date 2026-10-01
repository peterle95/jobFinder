// Real PDF acceptance: uses the production renderer/CSS and Rust-generated structures.
// node scripts/check-document-export.mjs <fixture.json> <output-directory> <chrome.exe>
// Requires Python with pypdf; keeps generated artifacts outside the repository.
import { readFile, writeFile } from 'node:fs/promises';
import { resolve, join } from 'node:path';
import { spawnSync } from 'node:child_process';
import { pathToFileURL } from 'node:url';
import { transformWithEsbuild } from 'vite';
import { createElement } from 'react';
import { renderToStaticMarkup } from 'react-dom/server';

const [fixture, output, chrome] = process.argv.slice(2);
if (!fixture || !output || !chrome) throw new Error('Pass fixture JSON, existing output directory, and Chrome executable.');
const documents = JSON.parse(await readFile(fixture, 'utf8'));
const css = await readFile(new URL('../src/CvPreview.css', import.meta.url), 'utf8');
const source = (await readFile(new URL('../src/CvPreview.tsx', import.meta.url), 'utf8')).replace("import './CvPreview.css';", '');
const compiled = await transformWithEsbuild(source, 'CvPreview.tsx', { jsx: 'automatic', format: 'esm' });
const modulePath = resolve(output, 'document-renderer.mjs');
await writeFile(modulePath, compiled.code.replace(/from "([^"]+)"/g, (_, specifier) => `from ${JSON.stringify(import.meta.resolve(specifier))}`));
const { CvPaper } = await import(pathToFileURL(modulePath).href);
  for (const document of documents) {
    const html = resolve(output, `${document.kind}.html`);
    const pdf = resolve(output, `${document.kind}.pdf`);
    await writeFile(html, `<!doctype html><meta charset="utf-8"><style>${css}</style><div class="cv-print-sheet">${renderToStaticMarkup(createElement(CvPaper, { markdown: document.content }))}</div>`);
    const printed = spawnSync(chrome, ['--headless', '--disable-gpu', '--no-first-run', '--no-pdf-header-footer', `--user-data-dir=${join(resolve(output), 'chrome-profile')}`, `--print-to-pdf=${pdf}`, pathToFileURL(html).href], { timeout: 60000, encoding: 'utf8' });
    if (printed.status !== 0) throw new Error(`Chrome PDF export failed: ${printed.error ?? printed.stderr}`);
    const expected = document.sections.flatMap(s => [s.heading, ...s.paragraphs, ...s.bullets]).filter(Boolean);
    const checked = spawnSync('python', ['-c', `
import json, re, sys
from pypdf import PdfReader
text = re.sub(r'\\s+', ' ', ' '.join(page.extract_text() for page in PdfReader(sys.argv[1]).pages))
cursor = 0
for expected in json.loads(sys.argv[2]):
    expected = re.sub(r'\\s+', ' ', expected)
    found = text.find(expected, cursor)
    assert found >= cursor, repr(expected) + ' missing or out of order in exported PDF: ' + repr(text)
    cursor = found + len(expected)
print('PASS: ' + sys.argv[1] + ' — all structured text extracted in reading order')
`, pdf, JSON.stringify(expected)], { encoding: 'utf8' });
    if (checked.status !== 0) throw new Error(checked.stderr);
    console.log(checked.stdout.trim());
  }
