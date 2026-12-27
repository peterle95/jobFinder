import { readFileSync } from 'node:fs';

// Keep existing findings visible and invalidate each exception on version change.
const known = new Set([
  'RUSTSEC-2026-0459 libsqlite3-sys@0.30.1', // rusqlite and SQLx share the SQLite links constraint.
  'RUSTSEC-2023-0071 rsa@0.9.10', // SQLx MySQL lockfile dependency, not in the Windows build.
]);
const { vulnerabilities } = JSON.parse(readFileSync('audit.json', 'utf8'));
if (!Array.isArray(vulnerabilities.list) || vulnerabilities.count !== vulnerabilities.list.length) {
  throw new Error('Invalid cargo-audit report');
}
for (const { advisory, package: pkg } of vulnerabilities.list) {
  const finding = `${advisory.id} ${pkg.name}@${pkg.version}`;
  const existing = known.has(finding);
  console.log(`::${existing ? 'warning' : 'error'}::${finding} https://rustsec.org/advisories/${advisory.id}.html`);
  if (!existing) process.exitCode = 1;
}
