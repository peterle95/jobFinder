// npm run comments:check (also part of npm test). Comments state why,
// in at most 8 consecutive lines; longer rationale belongs in docs/ or an ADR.
import { readdir, readFile } from 'node:fs/promises';
import { join, relative } from 'node:path';
import { fileURLToPath } from 'node:url';

const MAX_BLOCK = 8;
const root = fileURLToPath(new URL('..', import.meta.url));
const scopes = [
  { dir: join(root, 'src'), ext: /\.(ts|tsx)$/ },
  { dir: join(root, 'src-tauri', 'src'), ext: /\.rs$/ },
];

async function files(dir, ext) {
  const out = [];
  for (const entry of await readdir(dir, { withFileTypes: true })) {
    const path = join(dir, entry.name);
    if (entry.isDirectory()) out.push(...await files(path, ext));
    else if (ext.test(entry.name)) out.push(path);
  }
  return out;
}

const isComment = line => /^\s*(\/\/|\/\*|\*)/.test(line);
const violations = [];
for (const { dir, ext } of scopes) {
  for (const file of await files(dir, ext)) {
    const lines = (await readFile(file, 'utf8')).split(/\r?\n/);
    let start = 0;
    lines.forEach((line, i) => {
      if (isComment(line)) { if (!start) start = i + 1; return; }
      if (start && i + 1 - start > MAX_BLOCK) violations.push(`${relative(root, file)}:${start} (${i + 1 - start} lines)`);
      start = 0;
    });
    if (start && lines.length + 1 - start > MAX_BLOCK) violations.push(`${relative(root, file)}:${start} (${lines.length + 1 - start} lines)`);
  }
}

if (violations.length) {
  console.error(`Comment blocks over ${MAX_BLOCK} consecutive lines; shorten each to its why, move longer rationale to docs/ or an ADR:`);
  for (const v of violations) console.error(`  ${v}`);
  process.exit(1);
}
console.log(`PASS: no comment block over ${MAX_BLOCK} consecutive lines in src/ or src-tauri/src/.`);
