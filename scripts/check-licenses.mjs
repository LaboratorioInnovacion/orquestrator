import {readFileSync} from 'node:fs';

const lock = JSON.parse(readFileSync(new URL('../package-lock.json', import.meta.url)));
const reviewed = new Set(['MIT', 'Apache-2.0', 'BSD-3-Clause', 'ISC']);
const counts = new Map();
for (const [path, pkg] of Object.entries(lock.packages)) {
  if (!path) continue;
  const license = pkg.license ?? 'sin licencia declarada';
  counts.set(license, (counts.get(license) ?? 0) + 1);
  if (!reviewed.has(license)) {
    console.error('Revisar licencia de', path, pkg.version, license);
    process.exitCode = 1;
  }
}
console.table(Object.fromEntries(counts));
