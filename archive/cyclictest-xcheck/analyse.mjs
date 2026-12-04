// Compare jitterprobe and cyclictest runs from xcheck.sh.
//   node analyse.mjs [DIR]          DIR holds rt-v2/, preempt-v2/, voluntary-v2/
//   node analyse.mjs [DIR] --json   machine-readable summary
// Every file goes through the same code: 1 µs bins, quantiles as the
// smallest bin holding the q-quantile (jitterprobe's and cyclictest's
// convention), maximum truncated to whole µs (cyclictest reports integers).
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const args = process.argv.slice(2);
const asJson = args.includes('--json');
const dir = args.find(a => !a.startsWith('--')) ?? path.dirname(fileURLToPath(import.meta.url));

export const CONFIGS = {
  jp: 'jitterprobe',
  ct: 'cyclictest',
  cta: 'cyclictest -A 0',
  ctm: 'cyclictest --mainaffinity=3',
  ctam: 'cyclictest -A 0 --mainaffinity=3',
};

// Either tool's file as { tool, valid, temp, cpus: [{ cpu, bins: Map<us,count>, n, over, max }] }
function load(file) {
  const r = JSON.parse(fs.readFileSync(file, 'utf8'));
  if (r.schema?.startsWith('jitterboard/')) {
    return {
      tool: `jitterprobe ${r.tool.version}`,
      valid: r.run.valid,
      problems: r.run.problems,
      temp: [r.conditions.temp_c_start, r.conditions.temp_c_end],
      throttled: [r.conditions.pi_throttled_start, r.conditions.pi_throttled_end],
      klog: r.conditions.kernel_log?.lines ?? null,
      cpus: r.per_cpu.map(c => ({
        cpu: c.cpu,
        bins: new Map(c.hist.map(([us, n]) => [us, n])),
        n: c.samples,
        over: c.overflow,
        max: Math.floor(c.max_us),
      })),
    };
  }
  if (r['rt_test_version:']) {
    const cf = file.replace(/\.json$/, '.cond.json');
    const cond = fs.existsSync(cf) ? JSON.parse(fs.readFileSync(cf, 'utf8').trim()) : { rc: 0 };
    return {
      tool: `cyclictest ${r['rt_test_version:']}`,
      valid: r.return_code === 0 && cond.rc === 0,
      problems: [],
      temp: [cond.temp_c_start, cond.temp_c_end],
      throttled: [cond.pi_throttled_start, cond.pi_throttled_end],
      klog: cond.kernel_log_lines ?? null,
      cpus: Object.values(r.thread).map(t => {
        const bins = new Map(Object.entries(t.histogram).map(([us, n]) => [Number(us), n]));
        const inBins = [...bins.values()].reduce((a, b) => a + b, 0);
        return { cpu: t.cpu, bins, n: t.cycles, over: t.cycles - inBins, max: t.max };
      }),
    };
  }
  throw new Error(`${file}: not a jitterprobe or cyclictest result`);
}

function merge(hs) {
  const bins = new Map();
  let n = 0, over = 0, max = 0;
  for (const h of hs) {
    for (const [us, k] of h.bins) bins.set(us, (bins.get(us) ?? 0) + k);
    n += h.n; over += h.over; max = Math.max(max, h.max);
  }
  return { bins, n, over, max };
}

function stats(h) {
  const keys = [...h.bins.keys()].sort((a, b) => a - b);
  const q = p => {
    const target = Math.max(1, Math.ceil(p * h.n));
    let cum = 0;
    for (const k of keys) { cum += h.bins.get(k); if (cum >= target) return k; }
    return h.max;
  };
  let sum = 0;
  for (const k of keys) sum += k * h.bins.get(k);
  const atLeast = t => keys.filter(k => k >= t).reduce((a, k) => a + h.bins.get(k), 0) + h.over;
  return {
    n: h.n,
    mean: sum / (h.n - h.over),
    p50: q(0.5), p99: q(0.99), p999: q(0.999), p9999: q(0.9999),
    max: h.max,
    ge6: atLeast(6), ge10: atLeast(10), ge20: atLeast(20), ge50: atLeast(50), ge100: atLeast(100), ge1000: atLeast(1000),
  };
}

const kernels = ['rt-v2', 'preempt-v2', 'voluntary-v2'].filter(k => fs.existsSync(path.join(dir, k)));
const out = {};
for (const k of kernels) {
  const kd = path.join(dir, k);
  out[k] = {};
  const files = fs.readdirSync(kd).filter(f => /^(idle|stress|diag|swap|offset|recheck)-\d+-[a-z0-9]+\.json$/.test(f));
  for (const m of ['idle', 'stress', 'diag', 'swap', 'offset', 'recheck']) {
    const runs = files.filter(f => f.startsWith(m + '-'))
      .map(f => { const [, i, c] = f.match(/-(\d+)-([a-z0-9]+)\.json$/); return { i: +i, c, f }; })
      .sort((a, b) => a.i - b.i)
      .map(({ i, c, f }) => {
        const r = load(path.join(kd, f));
        const h = merge(r.cpus);
        return { run: i, config: c, file: f, tool: r.tool, valid: r.valid, problems: r.problems, temp: r.temp,
          throttled: r.throttled, kernel_log_lines: r.klog, ...stats(h),
          per_cpu: r.cpus.map(c => ({ cpu: c.cpu, ...stats(c) })), _cpus: r.cpus };
      });
    if (!runs.length) continue;
    const pooled = {};
    for (const c of [...new Set(runs.map(r => r.config))]) {
      const rs = runs.filter(r => r.config === c);
      pooled[c] = { runs: rs.length, ...stats(merge(rs.flatMap(r => r._cpus))) };
    }
    out[k][m] = { runs: runs.map(({ _cpus, ...r }) => r), pooled };
  }
  const wj = path.join(kd, 'wifi-jp.json'), wc = path.join(kd, 'wifi-ct.json');
  if (fs.existsSync(wj) && fs.existsSync(wc)) {
    const cond = JSON.parse(fs.readFileSync(path.join(kd, 'wifi.cond.json'), 'utf8').trim());
    const one = f => { const r = load(f); return { tool: r.tool, ...stats(merge(r.cpus)), per_cpu: r.cpus.map(c => ({ cpu: c.cpu, ge1000: stats(c).ge1000, max: c.max })) }; };
    out[k].wifi = { brcmf_lines: cond.brcmf_lines, before: cond.before, after: cond.after, jp: one(wj), ct: one(wc) };
  }
}

if (asJson) { console.log(JSON.stringify(out, null, 1)); process.exit(0); }

const pad = (s, n) => String(s).padStart(n);
const row = s => `${pad(s.mean.toFixed(2), 6)} ${pad(s.p50, 4)} ${pad(s.p99, 4)} ${pad(s.p999, 5)} ${pad(s.p9999, 6)} ${pad(s.max, 6)} ${pad(s.ge6, 7)} ${pad(s.ge10, 7)} ${pad(s.ge20, 7)} ${pad(s.ge100, 6)}`;
const head = '   mean  p50  p99 p99.9 p99.99    max     >=6    >=10    >=20  >=100';
for (const k of kernels) {
  console.log(`\n== ${k}`);
  for (const m of ['idle', 'stress', 'diag', 'swap', 'offset', 'recheck']) {
    const o = out[k][m];
    if (!o) continue;
    console.log(`  ${m.padEnd(7)}run config${head}   temp C        valid`);
    for (const r of o.runs) {
      const cpu6 = ['stress', 'swap', 'offset', 'recheck'].includes(m) ? '' : `  >=6 per CPU ${r.per_cpu.map(c => c.ge6).join(' ')}`;
      console.log(`         ${r.run}  ${r.config.padEnd(5)}${row(r)}   ${r.temp.join('-').padEnd(12)}  ${r.valid}${r.problems?.length ? ' ' + r.problems.join('; ') : ''}${cpu6}`);
    }
    console.log(`         pooled`);
    for (const [c, s] of Object.entries(o.pooled)) console.log(`            ${c.padEnd(5)}${row(s)}`);
  }
  const w = out[k].wifi;
  if (w) {
    console.log(`  wifi: ${w.brcmf_lines} brcmf lines; after: ${w.after}`);
    for (const t of ['jp', 'ct']) {
      console.log(`         ${t}: >=1 ms ${w[t].ge1000} [per CPU ${w[t].per_cpu.map(c => c.ge1000).join(' ')}], max ${w[t].max} µs [${w[t].per_cpu.map(c => c.max).join(' ')}], p99.99 ${w[t].p9999}`);
    }
  }
}
