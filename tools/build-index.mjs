// Validate every result in site/data/runs/ and write site/data/index.json,
// the one file the page loads. Results that jitterprobe itself marked as
// not valid (VMs, --no-rt, < 60 s, interrupted) are left out unless
// --include-invalid is given (local development only).
//
// usage: node tools/build-index.mjs [--include-invalid]
import { readdir, readFile, writeFile } from 'node:fs/promises';
import { check, summarise } from '../site/check.js';

const runsDir = new URL('../site/data/runs/', import.meta.url);
const out = new URL('../site/data/index.json', import.meta.url);
const includeInvalid = process.argv.includes('--include-invalid');

const notes = JSON.parse(await readFile(new URL('../site/data/notes.json', import.meta.url), 'utf8').catch(() => '{}'));
const files = (await readdir(runsDir)).filter((f) => f.endsWith('.json')).sort();
const runs = [];
let bad = 0;
for (const f of files) {
  let r;
  try {
    r = JSON.parse(await readFile(new URL(f, runsDir), 'utf8'));
  } catch (e) {
    console.error(`${f}: not JSON (${e.message})`);
    bad++;
    continue;
  }
  const problems = check(r);
  if (problems.length) {
    console.error(`${f}: ${problems.join('; ')}`);
    bad++;
    continue;
  }
  if (!r.run.valid && !includeInvalid) {
    console.log(`skip ${f}: ${r.run.problems.join(', ')}`);
    continue;
  }
  const id = f.replace(/\.json$/, '');
  runs.push({ ...summarise(id, r), note: notes[id] ?? null });
}
for (const id of Object.keys(notes)) {
  if (!id.startsWith('_') && !runs.some((r) => r.id === id)) console.error(`notes.json: no run "${id}"`);
}
await writeFile(out, JSON.stringify({ generated: new Date().toISOString(), runs }));
console.log(`index.json: ${runs.length} run(s)${bad ? `, ${bad} rejected` : ''}`);
if (bad) process.exitCode = 1;
