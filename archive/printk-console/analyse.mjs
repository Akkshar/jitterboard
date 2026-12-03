// Summarise the printk-to-serial-console runs and fit stall length against
// line length. usage: node analyse.mjs [dir]   (default: this folder)
//
// Each run wrote one KERN_ERR line of LEN characters to /dev/kmsg every
// second (50 lines). On the wire the console adds the "[ 1234.567890] "
// timestamp (15 characters) and turns the trailing newline into CR LF, so a
// line is LEN + 17 characters. At 115200 baud, 8N1, a character is 10 bits:
// 86.8 µs.

import { readFileSync, readdirSync } from 'node:fs';
import { join, dirname } from 'node:path';
import { fileURLToPath } from 'node:url';

const dir = process.argv[2] ?? dirname(fileURLToPath(import.meta.url));
const CHAR_US = 1e6 / 11520;
const OVERHEAD = 17;

function stalls(hist, fromUs) {
  const out = [];
  for (const [us, n] of hist) if (us >= fromUs) for (let i = 0; i < n; i++) out.push(us);
  return out;
}
const q = (a, p) => a[Math.min(a.length - 1, Math.floor(p * a.length))];

const rows = [];
for (const f of readdirSync(dir).filter((f) => f.endsWith('.json')).sort()) {
  const r = JSON.parse(readFileSync(join(dir, f), 'utf8'));
  const m = /(\d+)-char/.exec(r.run.label ?? '');
  const len = m ? Number(m[1]) : 0;
  const lvl = /console loglevel (\w+)/.exec(r.run.label ?? '')?.[1];
  const s = stalls(r.all.hist, 1000);
  rows.push({
    file: f,
    kernel: r.system?.kernel?.preempt ?? '?',
    len,
    wire: len ? len + OVERHEAD : 0,
    loglevel: lvl,
    predicted_us: len ? Math.round((len + OVERHEAD) * CHAR_US) : null,
    over_1ms: s.length,
    min_us: s.length ? s[0] : null,
    p50_us: s.length ? q(s, 0.5) : null,
    max_us: r.all.max_us,
    overflow: r.all.overflow,
  });
}

console.table(rows.map(({ file, ...x }) => ({ run: file.replace(/\.json$/, ''), ...x })));

// Least-squares fit of the median stall against characters on the wire,
// over the PREEMPT line-length sweep (the runs that printed to the console).
const pts = rows
  .filter((r) => r.file.startsWith('preempt-') && r.len && r.over_1ms >= 25)
  .map((r) => [r.wire, r.p50_us]);
if (pts.length >= 2) {
  const n = pts.length;
  const sx = pts.reduce((a, [x]) => a + x, 0);
  const sy = pts.reduce((a, [, y]) => a + y, 0);
  const sxx = pts.reduce((a, [x]) => a + x * x, 0);
  const sxy = pts.reduce((a, [x, y]) => a + x * y, 0);
  const slope = (n * sxy - sx * sy) / (n * sxx - sx * sx);
  const icpt = (sy - slope * sx) / n;
  const my = sy / n;
  const ssr = pts.reduce((a, [x, y]) => a + (y - (icpt + slope * x)) ** 2, 0);
  const sst = pts.reduce((a, [, y]) => a + (y - my) ** 2, 0);
  console.log(
    `fit over ${n} runs: stall = ${slope.toFixed(2)} µs/char × chars ${icpt >= 0 ? '+' : '−'} ${Math.abs(icpt).toFixed(0)} µs` +
      `   (R² = ${(1 - ssr / sst).toFixed(5)}; 115200 baud predicts ${CHAR_US.toFixed(2)} µs/char = ${((1e6 / slope) * 10).toFixed(0)} baud measured)`,
  );
}
