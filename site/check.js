// Shared by the page (for dropped files) and tools/build-index.mjs.

const isNum = (v) => typeof v === 'number' && Number.isFinite(v);

/** Problems with a jitterprobe result file; empty when it looks sound. */
export function check(r) {
  const p = [];
  if (r?.schema !== 'jitterboard/1') p.push('this is not a jitterprobe result (schema jitterboard/1)');
  for (const k of ['run', 'system', 'all', 'per_cpu']) if (!r?.[k]) p.push(`missing "${k}"`);
  if (p.length) return p;
  const a = r.all;
  for (const k of ['samples', 'min_us', 'p50_us', 'p99_us', 'p999_us', 'p9999_us', 'max_us', 'overflow']) {
    if (!isNum(a[k])) p.push(`all.${k} is not a number`);
  }
  if (!Array.isArray(a.hist) || a.hist.some((b) => !Array.isArray(b) || b.length !== 2 || !isNum(b[0]) || !isNum(b[1]))) {
    p.push('all.hist must be [[us, count], ...]');
  } else {
    const total = a.hist.reduce((s, [, c]) => s + c, 0) + a.overflow;
    if (total !== a.samples) p.push(`the histogram holds ${total} wake-ups but samples says ${a.samples}`);
  }
  // Percentiles are whole-µs bin floors (truncated like cyclictest), while
  // min and max are exact, so compare against the floored extremes.
  if (!(Math.floor(a.min_us) <= a.p50_us && a.p50_us <= a.p99_us && a.p99_us <= a.p9999_us && a.p9999_us <= Math.floor(a.max_us))) {
    p.push('percentiles are out of order');
  }
  if (!isNum(r.run.duration_s) || !isNum(r.run.interval_us)) p.push('run.duration_s or run.interval_us is missing');
  return p;
}

/** The fields the page needs from one result file. */
export function summarise(id, r) {
  const s = r.system;
  const a = r.all;
  return {
    id,
    model: s.model ?? 'Unknown machine',
    cpu: s.cpu ?? null,
    arch: s.arch,
    cpus_online: s.cpus_online,
    preempt: s.kernel?.preempt ?? 'unknown',
    release: s.kernel?.release ?? '',
    version: s.kernel?.version ?? '',
    hz: s.kernel?.hz ?? null,
    cmdline: s.kernel?.cmdline ?? {},
    console: s.kernel?.console ?? null,
    distro: s.distro ?? null,
    clocksource: s.clocksource ?? null,
    governors: s.governors ?? [],
    freq: s.freq ?? null,
    power: s.power ?? null,
    virtualized: !!s.virtualized,
    run: r.run,
    conditions: r.conditions ?? {},
    stats: {
      samples: a.samples,
      min: a.min_us,
      mean: a.mean_us,
      p50: a.p50_us,
      p99: a.p99_us,
      p999: a.p999_us,
      p9999: a.p9999_us,
      max: a.max_us,
      overflow: a.overflow,
      overruns: a.overruns,
    },
    hist: a.hist,
    per_cpu: r.per_cpu.map((c) => ({ cpu: c.cpu, samples: c.samples, p99: c.p99_us, p9999: c.p9999_us, max: c.max_us })),
    stall_trace: r.stall_trace ?? null,
  };
}
