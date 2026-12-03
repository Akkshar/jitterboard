import { check, summarise } from './check.js';

const $ = (s) => document.querySelector(s);
const NS = 'http://www.w3.org/2000/svg';
const STRIP_W = 240;
const STRIP_H = 30;
const KCOLOR = { rt: '#2a78d6', full: '#eb6834', other: '#1baf7a' };

const state = { runs: [], mine: [], open: null, xmax: 1000 };

// ---- helpers ------------------------------------------------------------

export function kclass(preempt) {
  if (/PREEMPT_RT/.test(preempt)) return 'rt';
  if (preempt === 'PREEMPT' || /\bfull\b/.test(preempt)) return 'full';
  return 'other';
}

const fmtInt = (n) => Math.round(n).toLocaleString('en-US');

function fmtUs(us) {
  if (us >= 1000) return `${+(us / 1000).toPrecision(3)} ms`;
  return `${us < 100 ? +us.toFixed(1) : Math.round(us)} µs`;
}

function numCell(us, cls = '') {
  const td = document.createElement('td');
  td.className = `num ${cls}`.trim();
  if (us >= 1000) {
    td.innerHTML = `${+(us / 1000).toPrecision(3)}<span class="u">ms</span>`;
  } else {
    td.innerHTML = `${us < 100 ? +us.toFixed(1) : Math.round(us)}<span class="u">µs</span>`;
  }
  return td;
}

/** Smallest power of ten >= v (at least 100 µs). */
const decadeCeil = (v) => Math.max(100, 10 ** Math.ceil(Math.log10(Math.max(v, 1)) - 1e-9));

function el(tag, attrs = {}, parent) {
  const e = document.createElementNS(NS, tag);
  for (const [k, v] of Object.entries(attrs)) e.setAttribute(k, v);
  parent?.append(e);
  return e;
}

const tip = $('#tip');
function showTip(text, x, y) {
  tip.textContent = text;
  tip.hidden = false;
  const r = tip.getBoundingClientRect();
  tip.style.left = `${Math.min(window.innerWidth - r.width - 8, x + 14)}px`;
  tip.style.top = `${y - r.height - 10}px`;
}
const hideTip = () => {
  tip.hidden = true;
};

/** Wake-ups at or above each latency, for tail tooltips. */
function tailCounter(run) {
  const bins = [...run.hist].sort((a, b) => a[0] - b[0]);
  const total = run.stats.samples;
  return (us) => {
    let n = run.stats.overflow;
    for (let i = bins.length - 1; i >= 0 && bins[i][0] >= Math.floor(us); i--) n += bins[i][1];
    return { n, total };
  };
}

function tailText(us, run, count) {
  const { n, total } = count(us);
  const pct = (100 * n) / total;
  const p = pct === 0 ? '0' : pct < 0.001 ? pct.toExponential(1) : +pct.toPrecision(2);
  return `late by ≥ ${fmtUs(Math.floor(us))}: ${fmtInt(n)} of ${fmtInt(total)} wake-ups (${p} %)`;
}

// ---- tail strip ---------------------------------------------------------

function strip(run, xmax, w = STRIP_W, h = STRIP_H) {
  const svg = el('svg', { viewBox: `0 0 ${w} ${h}`, class: 'tail', role: 'img' });
  svg.setAttribute(
    'aria-label',
    `Latency distribution: p99 ${fmtUs(run.stats.p99)}, p99.99 ${fmtUs(run.stats.p9999)}, max ${fmtUs(run.stats.max)}`,
  );
  const L = Math.log10(xmax);
  const sx = (us) => (Math.log10(Math.max(us, 1)) / L) * w;
  const cols = new Float64Array(w);
  for (const [us, c] of run.hist) {
    const a = Math.floor(sx(us));
    const b = Math.max(a, Math.ceil(sx(us + 1)) - 1);
    for (let x = Math.max(0, a); x <= Math.min(w - 1, b); x++) cols[x] = Math.max(cols[x], c);
  }
  const peak = Math.log10(Math.max(...cols) + 1);
  const plot = h - 3;
  let d = '';
  for (let x = 0; x < w; x++) {
    if (!cols[x]) continue;
    const hh = Math.max(1.5, (plot * Math.log10(cols[x] + 1)) / peak);
    d += `M${x},${h - 1}v${-hh}h1v${hh}z`;
  }
  el('line', { x1: 0, x2: w, y1: h - 0.5, y2: h - 0.5, stroke: '#dde3ea' }, svg);
  el('path', { d, fill: KCOLOR[kclass(run.preempt)] }, svg);
  const mx = Math.min(w - 1, sx(run.stats.max));
  el('line', { x1: mx, x2: mx, y1: 0, y2: h, stroke: '#0b1320', 'stroke-width': 1.5 }, svg);

  const count = tailCounter(run);
  svg.addEventListener('pointermove', (e) => {
    const r = svg.getBoundingClientRect();
    const us = 10 ** (((e.clientX - r.left) / r.width) * L);
    showTip(tailText(us, run, count), e.clientX, e.clientY);
  });
  svg.addEventListener('pointerleave', hideTip);
  return svg;
}

function drawAxis(xmax) {
  const svg = $('#tail-axis');
  svg.replaceChildren();
  svg.setAttribute('viewBox', `0 0 ${STRIP_W} 18`);
  const L = Math.log10(xmax);
  let freeFrom = -Infinity; // labels never overlap: skip one that would
  for (let us = 1; us <= xmax; us *= 10) {
    const x = (Math.log10(us) / L) * STRIP_W;
    el('line', { x1: x, x2: x, y1: 13, y2: 18, stroke: '#7d8796' }, svg);
    const text = us >= 1000 ? `${us / 1000} ms` : us === 1 ? '1 µs' : `${us}`;
    const width = text.length * 6;
    const last = x > STRIP_W - width;
    const left = last ? STRIP_W - width : x + 2;
    if (left < freeFrom + 4) continue;
    const t = el('text', { x: last ? STRIP_W : left, y: 10, 'font-size': 10, fill: '#7d8796', 'text-anchor': last ? 'end' : 'start' }, svg);
    t.textContent = text;
    freeFrom = left + width;
  }
}

// ---- detail chart -------------------------------------------------------

function histogram(run) {
  const W = 640;
  const H = 250;
  const m = { l: 52, r: 18, t: 46, b: 36 };
  const pw = W - m.l - m.r;
  const ph = H - m.t - m.b;
  const xmax = decadeCeil(run.stats.max + 1);
  const cmax = Math.max(...run.hist.map((b) => b[1]), 1);
  const ymax = 10 ** Math.ceil(Math.log10(cmax + 1));
  const LX = Math.log10(xmax);
  const LY = Math.log10(ymax);
  const sx = (us) => m.l + (Math.log10(Math.max(us, 1)) / LX) * pw;
  const sy = (c) => m.t + ph - (Math.log10(Math.max(c, 1)) / LY) * ph;

  const svg = el('svg', { viewBox: `0 0 ${W} ${H}`, role: 'img' });
  svg.setAttribute('aria-label', `Histogram of wake-up latency for ${run.model}, log-log`);
  const g = el('g', { 'font-size': 11, fill: '#7d8796' }, svg);

  for (let c = 1; c <= ymax; c *= 10) {
    const y = sy(c);
    el('line', { x1: m.l, x2: W - m.r, y1: y, y2: y, stroke: '#edf1f5' }, g);
    const t = el('text', { x: m.l - 8, y: y + 4, 'text-anchor': 'end' }, g);
    t.textContent = c >= 1e6 ? `${c / 1e6}M` : c >= 1e3 ? `${c / 1e3}k` : String(c);
  }
  for (let us = 1; us <= xmax; us *= 10) {
    const x = sx(us);
    el('line', { x1: x, x2: x, y1: m.t, y2: m.t + ph, stroke: '#edf1f5' }, g);
    const t = el('text', { x, y: H - m.b + 16, 'text-anchor': 'middle' }, g);
    t.textContent = us >= 1000 ? `${us / 1000} ms` : `${us} µs`;
  }
  const xl = el('text', { x: W - m.r, y: H - 4, 'text-anchor': 'end' }, g);
  xl.textContent = 'wake-up latency (log)';
  const yl = el('text', { x: 4, y: m.t - 30 }, g);
  yl.textContent = 'wake-ups (log)';

  let d = '';
  for (const [us, c] of run.hist) {
    const x0 = sx(us);
    const wdt = Math.max(1, sx(us + 1) - x0 - (sx(us + 1) - x0 > 4 ? 1 : 0));
    const y = sy(c);
    d += `M${x0.toFixed(2)},${m.t + ph}V${y.toFixed(2)}h${wdt.toFixed(2)}V${m.t + ph}z`;
  }
  el('path', { d, fill: KCOLOR[kclass(run.preempt)] }, svg);
  el('line', { x1: m.l, x2: W - m.r, y1: m.t + ph + 0.5, y2: m.t + ph + 0.5, stroke: '#c3c9d1' }, svg);

  // Reference rules with direct labels, staggered so they never collide.
  const marks = [
    ['p99', run.stats.p99, '#7d8796', '3 3'],
    ['p99.99', run.stats.p9999, '#4a5566', '3 3'],
    ['max', run.stats.max, '#0b1320', ''],
  ];
  let lastX = -Infinity;
  let row = 0;
  for (const [name, v, color, dash] of marks) {
    const x = sx(v);
    el('line', { x1: x, x2: x, y1: m.t - 4, y2: m.t + ph, stroke: color, 'stroke-width': name === 'max' ? 1.5 : 1, 'stroke-dasharray': dash }, svg);
    row = x - lastX < 90 ? row + 1 : 0;
    // Labels near the right edge sit to the left of their rule.
    const nearEdge = x > W - m.r - 80;
    const t = el(
      'text',
      { x: nearEdge ? x - 4 : x + 4, y: m.t - 8 - row * 13, 'font-size': 11.5, fill: '#0b1320', 'font-weight': name === 'max' ? 700 : 500, 'text-anchor': nearEdge ? 'end' : 'start' },
      svg,
    );
    t.textContent = `${name} ${fmtUs(v)}`;
    lastX = x;
  }

  const cross = el('line', { y1: m.t, y2: m.t + ph, stroke: '#0b1320', 'stroke-opacity': 0.35, visibility: 'hidden' }, svg);
  const hit = el('rect', { x: m.l, y: m.t, width: pw, height: ph, fill: 'transparent' }, svg);
  const count = tailCounter(run);
  const byUs = new Map(run.hist);
  hit.addEventListener('pointermove', (e) => {
    const r = svg.getBoundingClientRect();
    const vx = ((e.clientX - r.left) / r.width) * W;
    const us = Math.floor(10 ** (((vx - m.l) / pw) * LX));
    cross.setAttribute('x1', vx);
    cross.setAttribute('x2', vx);
    cross.setAttribute('visibility', 'visible');
    const n = byUs.get(us) ?? 0;
    showTip(`${us}–${us + 1} µs: ${fmtInt(n)} wake-ups · ${tailText(us, run, count)}`, e.clientX, e.clientY);
  });
  hit.addEventListener('pointerleave', () => {
    cross.setAttribute('visibility', 'hidden');
    hideTip();
  });
  return svg;
}

// Probe 0.3.0+ records where kernel log lines go. On a kernel that is not
// PREEMPT_RT, a line sent to a serial console holds a CPU with interrupts off
// until the UART has sent it: ~87 µs per character at 115200 baud.
function consoleText(run) {
  const c = run.console;
  const boot = c.boot?.length ? c.boot.join(', ') : 'none set at boot';
  const lvl = c.loglevel != null ? ` · log level ${c.loglevel}` : '';
  // Serial ports have letters in the name (ttyS0, ttyAMA10); tty1 is a VT.
  const serial = (c.boot ?? []).map((b) => /^tty[A-Za-z]+\d*,(\d+)/.exec(b)).find(Boolean);
  const warn =
    serial && !/RT/.test(run.preempt) && (c.loglevel ?? 0) > 3
      ? ` — error lines go out on a ${serial[1]}-baud serial console with interrupts off (about ${Math.round(1e7 / serial[1])} µs per character on this kernel)`
      : '';
  const k = run.conditions?.kernel_log;
  const sent = warn && k?.to_console ? `; ${fmtInt(k.to_console)} line(s) went out during this run` : '';
  return boot + lvl + warn + sent;
}

function facts(run) {
  const wrap = document.createElement('div');
  wrap.className = 'facts';
  const r = run.run;
  const c = run.conditions;
  const boot = Object.entries(run.cmdline)
    .map(([k, v]) => (v === true ? k : `${k}=${v}`))
    .join(' ');
  const rows = [
    ['Board', run.model],
    ['CPU', `${run.cpu ?? 'unknown'} · ${run.cpus_online} online · ${run.arch}`],
    ['Kernel', `${run.release} · ${run.preempt}${run.hz ? ` · HZ ${run.hz}` : ''}`],
    ['Boot options', boot || 'none of the tracked ones'],
    ['Distro', run.distro ?? '–'],
    ['Measured', `${r.started_utc} · ${Math.round(r.duration_s)} s · every ${r.interval_us} µs · ${r.policy} ${r.priority || ''}`.trim()],
    ['Wake-ups', fmtInt(run.stats.samples)],
    ['Load', r.load + (r.load_note ? ` (${r.load_note})` : '')],
    [
      'Temperature',
      c.temp_c_start == null
        ? '–'
        : c.temp_c_max != null
          ? `${c.temp_c_start.toFixed(1)} → max ${c.temp_c_max.toFixed(1)} °C`
          : `${c.temp_c_start.toFixed(1)} at start, ${c.temp_c_end?.toFixed(1) ?? '–'} at end °C (not read during the run)`,
    ],
  ];
  if (c.pi_throttled_end != null) {
    const limit = c.pi_temp_limit_c != null ? ` · soft limit ${c.pi_temp_limit_c} °C${c.pi_temp_limit_c !== 85 ? ' (default 85)' : ''}` : '';
    rows.push(['Pi firmware', `throttle flags ${c.pi_throttled_start} → ${c.pi_throttled_end}${limit}`]);
  }
  if (run.console) rows.push(['Kernel console', consoleText(run)]);
  // Probe 0.3.1+: kernel log lines written during the run (counts only).
  if (c.kernel_log) {
    const k = c.kernel_log;
    const shown = k.to_console != null ? `, ${fmtInt(k.to_console)} at a level the console prints` : '';
    rows.push(['Kernel log', `${fmtInt(k.lines)} line(s) during the run${shown}${k.overflowed ? ' (log overflowed; more were written)' : ''}`]);
  }
  if (run.power) {
    const p = run.power;
    const parts = [p.on_ac == null ? null : p.on_ac ? 'on AC power' : 'on battery', p.platform_profile ? `${p.platform_profile} profile` : null];
    rows.push(['Power', parts.filter(Boolean).join(' · ')]);
  }
  if (run.clocksource) rows.push(['Clock source', run.clocksource]);
  if (run.governors?.length) rows.push(['CPU governor', run.governors.join(', ')]);
  if (r.label) rows.push(['Label', r.label]);
  if (run.note) rows.push(['Board note', run.note]);
  if (!r.valid) rows.push(['Not valid', r.problems.join(', ')]);

  const h = document.createElement('h3');
  h.textContent = 'Run';
  const dl = document.createElement('dl');
  for (const [k, v] of rows) {
    const dt = document.createElement('dt');
    dt.textContent = k;
    const dd = document.createElement('dd');
    dd.textContent = v;
    dl.append(dt, dd);
  }
  const h2 = document.createElement('h3');
  h2.textContent = 'Per CPU';
  const t = document.createElement('table');
  t.className = 'percpu mono';
  t.innerHTML = '<thead><tr><th>CPU</th><th>wake-ups</th><th>p99</th><th>p99.99</th><th>max</th></tr></thead>';
  const tb = document.createElement('tbody');
  for (const p of run.per_cpu) {
    const tr = document.createElement('tr');
    for (const v of [p.cpu, fmtInt(p.samples), fmtUs(p.p99), fmtUs(p.p9999), fmtUs(p.max)]) {
      const td = document.createElement('td');
      td.textContent = v;
      tr.append(td);
    }
    tb.append(tr);
  }
  t.append(tb);
  wrap.append(h, dl, h2, t);
  return wrap;
}

/** The stall catcher's report (jitterprobe --trace-stall). */
function stallTrace(st) {
  const box = document.createElement('div');
  box.className = 'stall';
  const h = document.createElement('h3');
  h.textContent = `Stall trace: CPU ${st.cpu} woke ${fmtUs(st.late_us)} late`;
  const p = document.createElement('p');
  p.className = 'note';
  const silent = `${fmtUs(st.silent_us)} (${Math.round(st.silent_share * 100)} % of the stall)`;
  p.textContent = `${st.events_in_stall} kernel events on that CPU during the stall. Longest stretch with no event at all: ${silent}. A long silence means the CPU was doing something that emits no trace events: interrupts disabled, or time spent in firmware.`;
  const pk = (st.activities ?? []).find((a) => a.kind === 'printk');
  if (pk && pk.share > 0.5) {
    p.textContent += ` Here ${Math.round(pk.share * 100)} % of it went on printing one kernel log line to the console. On a kernel without PREEMPT_RT a serial console prints with interrupts off, about 87 µs per character at 115200 baud.`;
  }
  const t = document.createElement('table');
  t.className = 'percpu mono';
  t.innerHTML = '<thead><tr><th>What ran during the stall</th><th>kind</th><th>time</th><th>share</th></tr></thead>';
  const tb = document.createElement('tbody');
  for (const a of st.activities ?? []) {
    const tr = document.createElement('tr');
    for (const v of [a.name.replace(/^action=/, ''), a.kind, fmtUs(a.us), `${Math.round(a.share * 100)} %`]) {
      const td = document.createElement('td');
      td.textContent = v;
      tr.append(td);
    }
    tb.append(tr);
  }
  t.append(tb);
  const pre = document.createElement('pre');
  pre.className = 'trace';
  pre.textContent = [
    'last event before the silence:',
    st.before_silence ?? '(none)',
    'first event after it:',
    st.after_silence ?? '(none)',
  ].join('\n');
  box.append(h, p, t, pre);
  return box;
}

function detailRow(run) {
  const tr = document.createElement('tr');
  tr.className = 'detail';
  const td = document.createElement('td');
  td.colSpan = 7;
  const grid = document.createElement('div');
  grid.className = 'detail__grid';
  const chart = document.createElement('div');
  chart.className = 'chart';
  const h = document.createElement('h3');
  h.textContent = 'Every wake-up, binned per microsecond';
  const note = document.createElement('p');
  note.className = 'note';
  note.textContent = run.stats.overflow
    ? `${fmtInt(run.stats.overflow)} wake-ups were later than the histogram range (${run.run.hist_max_us} µs); only the maximum is known for those.`
    : 'Hover the bars to read how many wake-ups were at least that late.';
  chart.append(h, histogram(run), note);
  const st = run.stall_trace;
  if (st && st.late_us != null) chart.append(stallTrace(st));
  grid.append(chart, facts(run));
  td.append(grid);
  tr.append(td);
  return tr;
}

// ---- table --------------------------------------------------------------

function visible() {
  const load = $('#f-load').value;
  const kernel = $('#f-kernel').value;
  const key = $('#f-sort').value;
  return [...state.runs, ...state.mine]
    .filter((r) => load === 'all' || r.run.load === load)
    .filter((r) => kernel === 'all' || kclass(r.preempt) === kernel)
    .sort((a, b) => a.stats[key] - b.stats[key] || a.stats.max - b.stats.max);
}

function render() {
  const runs = visible();
  state.xmax = decadeCeil(Math.max(1000, ...runs.map((r) => r.stats.max + 1)));
  drawAxis(state.xmax);
  const body = $('#rows');
  body.replaceChildren();
  const empty = $('#empty');
  empty.hidden = runs.length > 0;
  if (!runs.length) {
    empty.textContent = state.runs.length + state.mine.length
      ? 'No results match these filters.'
      : 'No results yet. Measure a board with jitterprobe and drop the file below to see it here.';
  }
  runs.forEach((run, i) => {
    const tr = document.createElement('tr');
    tr.className = `run${run.mine ? ' is-mine' : ''}${state.open === run.id ? ' is-open' : ''}`;
    tr.tabIndex = 0;
    tr.setAttribute('aria-expanded', String(state.open === run.id));

    const rank = document.createElement('td');
    rank.className = 'num rank';
    rank.textContent = i + 1;

    const board = document.createElement('td');
    board.className = 'board-cell';
    const b = document.createElement('b');
    b.textContent = run.model;
    if (run.mine) b.insertAdjacentHTML('beforeend', '<span class="badge">your file</span>');
    if (!run.run.valid) {
      const s = document.createElement('span');
      s.className = 'badge badge--warn';
      s.textContent = 'not valid';
      s.title = run.run.problems.join(', ');
      b.append(s);
    }
    const sub = document.createElement('span');
    sub.className = 'sub';
    sub.textContent = [run.cpu, `${run.cpus_online} CPUs`].filter(Boolean).join(' · ');
    board.append(b, sub);

    const kernel = document.createElement('td');
    const k = kclass(run.preempt);
    kernel.innerHTML = `<span class="kernel"><i class="kdot k-${k}"></i><span></span></span><span class="sub mono"></span>`;
    kernel.querySelector('.kernel span').textContent = run.preempt;
    kernel.querySelector('.sub').textContent = run.release;

    const load = document.createElement('td');
    load.textContent = run.run.load === 'none' ? 'idle' : run.run.load;
    if (run.run.load_note) load.title = run.run.load_note;

    const tail = document.createElement('td');
    tail.append(strip(run, state.xmax));

    tr.append(rank, board, kernel, load, numCell(run.stats.p9999), numCell(run.stats.max, 'max'), tail);
    const toggle = () => {
      state.open = state.open === run.id ? null : run.id;
      render();
      document.querySelector(`tr.run.is-open`)?.focus();
    };
    tr.addEventListener('click', toggle);
    tr.addEventListener('keydown', (e) => {
      if (e.key === 'Enter' || e.key === ' ') {
        e.preventDefault();
        toggle();
      }
    });
    body.append(tr);
    if (state.open === run.id) body.append(detailRow(run));
  });
}

// ---- your own file ------------------------------------------------------

async function addFiles(files) {
  const msg = $('#drop-msg');
  msg.textContent = '';
  const errors = [];
  for (const f of files) {
    try {
      const r = JSON.parse(await f.text());
      const problems = check(r);
      if (problems.length) {
        errors.push(`${f.name}: ${problems[0]}`);
        continue;
      }
      const run = summarise(`mine-${state.mine.length}-${f.name}`, r);
      run.mine = true;
      state.mine.push(run);
      state.open = run.id;
    } catch {
      errors.push(`${f.name}: not a JSON file`);
    }
  }
  msg.textContent = errors.join(' · ');
  render();
}

function wire() {
  for (const id of ['#f-load', '#f-kernel', '#f-sort']) $(id).addEventListener('change', render);
  const drop = $('#drop');
  $('#mine').addEventListener('change', (e) => addFiles([...e.target.files]));
  drop.addEventListener('dragover', (e) => {
    e.preventDefault();
    drop.classList.add('is-over');
  });
  drop.addEventListener('dragleave', () => drop.classList.remove('is-over'));
  drop.addEventListener('drop', (e) => {
    e.preventDefault();
    drop.classList.remove('is-over');
    addFiles([...e.dataTransfer.files]);
  });
}

async function main() {
  wire();
  try {
    const res = await fetch('data/index.json', { cache: 'no-store' });
    if (res.ok) state.runs = (await res.json()).runs;
  } catch {
    /* no index yet: the empty state explains what to do */
  }
  render();
}

main();
