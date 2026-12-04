# jitterprobe against cyclictest

Data for the Validation section of the [README](../../README.md).
Raspberry Pi 5, 6.12.105 (three preemption models), jitterprobe 0.3.1
(0.3.2 for the [recheck](#jitterprobe-032-one-shared-start)), cyclictest 2.50 (rt-tests, Ubuntu 24.04). Every run: one thread per CPU,
pinned, SCHED_FIFO 99, absolute-deadline sleeps every 200 µs, `mlockall`,
`/dev/cpu_dma_latency` held at 0, 1 µs bins, 60 s.

| Tag | Command |
|---|---|
| `jp` | `jitterprobe --duration 60 --hist-max 20000` |
| `ct` | `cyclictest -m -S -p 99 -i 200 -h 20000 -q -D 60` (the usual invocation) |
| `cta` | the same plus `-A 0`: all threads share one start time |
| `ctm`, `ctam` | `ct` and `cta` with `--mainaffinity=3` |
| `aN` | `ct` plus `-A N`: thread k starts k·N µs after the shared start |

[`xcheck.sh`](xcheck.sh) ran everything on the Pi with nothing else
running. Each phase ran in a mirrored order (`jp ct cta cta ct jp`), so a
slow drift such as warming up hits every tool alike. Under load, every run
gets its own `stress-ng --cpu 4 --cpu-load 40 --vm 2 --vm-bytes 128M --sock 1`,
started 15 s before the run.

- `<kernel>/idle-N-<tag>.json`, `<kernel>/stress-N-<tag>.json`: the six
  runs at idle and under load.
- `<kernel>/wifi-jp.json`, `<kernel>/wifi-ct.json`: both tools at once
  through the natural trigger of the [serial-console stall](../../docs/serial-console-stall.md):
  `wpa_cli disconnect`, then a scan every 10.8 s, stock brcmfmac. `wifi.cond.json`
  counts the `brcmf_set_channel` lines. On rt-v2 that boot had already
  logged 1,638 of them before the campaign and logged none during the run,
  so [`wifi-rerun/rt-v2/`](wifi-rerun/rt-v2) repeats it on a fresh boot
  (60 lines).
- `rt-v2/diag-N-<tag>.json`: cyclictest with its main thread pinned.
- `swap/voluntary-v2/`: `cta` and `jp` under load in the reverse order
  (`cta jp jp cta`).
- `offset/rt-v2/`: the `-A N` sweep under load.
- `recheck/<kernel>/`: jitterprobe 0.3.2 and `cta` under load
  (`jp cta jp jp cta jp`).
- `*.cond.json`: temperatures, Pi throttle flags and kernel log line counts
  around each cyclictest run (jitterprobe records them itself). `*.log`:
  each tool's terminal summary. No run was throttled and no kernel log
  lines were written during any run except the Wi-Fi ones.

`node analyse.mjs` prints every run and the pooled figures per tool;
`node analyse.mjs swap`, `node analyse.mjs offset`, `node analyse.mjs recheck`,
`node analyse.mjs wifi-rerun` the follow-ups. Both tools' files go through the same code: quantiles are
the smallest 1 µs bin holding the quantile, maxima are truncated to whole
µs as cyclictest reports them.

## Stalls: the same

Both tools at once, through the Wi-Fi trigger.

| Kernel | Error lines | Wake-ups ≥ 1 ms, per CPU (jp / ct) | Worst, µs (jp / ct) |
|---|---|---|---|
| PREEMPT | 60 | 20 0 40 0 / 20 0 40 0 | 7,164 / 7,166 |
| VOLUNTARY | 60 | 10 0 50 0 / 10 0 50 0 | 7,167 / 7,188 |
| PREEMPT_RT (re-run) | 60 | 0 0 0 0 / 0 0 0 0 | 16 / 27 |

Same count, same CPUs, same size: each of the 60 error lines stalled one
CPU for about 7.2 ms in both tools, and neither saw a stall on PREEMPT_RT.

## Idle: the same, once cyclictest starts its threads together

Pooled per configuration, medians (2 µs), p99 (2–3 µs) and p99.9 (3–4 µs)
are identical for all three on all three kernels. The difference is in how often a
wake-up is a few µs late. Wake-ups ≥ 6 µs per 60 s run, in run order
(about 1.2 million wake-ups per run):

| Kernel | 1 `jp` | 2 `ct` | 3 `cta` | 4 `cta` | 5 `ct` | 6 `jp` |
|---|---|---|---|---|---|---|
| PREEMPT_RT | 291 | 148 | 80 | 9 | 128 | 38 |
| PREEMPT | 296 | 135 | 148 | 11 | 92 | 16 |
| VOLUNTARY | 330 | 120 | 182 | 16 | 120 | 6 |

Whatever ran first
in a phase was noisiest: `jp` counted 291 to 330 in run 1 and 6 to 38 in
run 6, and the mirrored order is what exposes this. Once the system had
settled (runs 4 to 6), the two configurations that start their threads
together (`cta` exactly, `jp` within a few µs), counted 6 to 38 such wake-ups, and plain
cyclictest 92 to 128. Pinning cyclictest's main thread (it wakes 100 times
a second) to CPU 3 did not close the gap: in the diag phase, the unaligned
runs counted 132 and 84 and the aligned ones 534 (second run of the phase,
still settling) and 15 (`rt-v2/diag-*`).

## Under load: the default cyclictest reads higher

`jp` here is jitterprobe 0.3.1. Pooled over each tool's two runs (about 2.4 million wake-ups):

| Kernel | Tool | Mean | p99 | p99.9 | p99.99 | Worst | ≥ 20 µs | ≥ 100 µs |
|---|---|---|---|---|---|---|---|---|
| PREEMPT_RT | `jp` | 9.5 | 26 | 40 | 58 | 132 | 124,818 | 4 |
| | `cta` | 9.0 | 26 | 39 | 53 | 115 | 58,621 | 3 |
| | `ct` | 12.8 | 40 | 57 | 76 | 122 | 506,710 | 17 |
| PREEMPT | `jp` | 9.4 | 33 | 75 | 203 | 1,293 | 129,002 | 1,452 |
| | `cta` | 8.7 | 21 | 73 | 202 | 887 | 31,272 | 1,418 |
| | `ct` | 12.9 | 41 | 84 | 197 | 1,030 | 500,553 | 1,553 |
| VOLUNTARY | `jp` | 11.4 | 52 | 209 | 346 | 841 | 217,414 | 8,996 |
| | `cta` | 11.3 | 59 | 236 | 386 | 1,411 | 144,522 | 12,348 |
| | `ct` | 13.5 | 61 | 228 | 377 | 1,325 | 440,094 | 11,161 |

On every kernel the default cyclictest read 2 to 4 µs higher on the mean,
with 2 to 16 times as many wake-ups ≥ 20 µs; on PREEMPT_RT its p99 was
40 µs against 26. The long tail (≥ 100 µs,
p99.99, worst case), which comes from the kernel itself on the non-RT
kernels, was the same for all three within run-to-run spread.

jitterprobe sits between the two in the 20 µs region, and it is not
consistent: per run, its count of wake-ups ≥ 20 µs was either at `cta`'s
level or several times higher.

| Kernel | `jp` | `cta` | `ct` |
|---|---|---|---|
| PREEMPT_RT | 15,707 · 109,111 | 45,492 · 13,129 | 265,139 · 241,571 |
| PREEMPT | 113,147 · 15,855 | 13,794 · 17,478 | 238,414 · 262,139 |
| VOLUNTARY | 98,960 · 118,454 | 74,404 · 70,118 | 264,737 · 175,357 |
| VOLUNTARY, swapped order | 189,622 · 84,125 | 67,300 · 64,954 | |

On VOLUNTARY, jitterprobe also counted fewer wake-ups ≥ 100 µs than
`cta` in the first order (4,462 and 4,534 against 5,988 and 6,360). In the
swapped order the counts overlapped (6,410 and 5,423 against 7,392 and
5,906), so that difference is within run-to-run spread.

## Why: how far apart the threads wake

`cyclictest -A N` starts thread k at k·N µs past the shared start, so N
sets how far apart the four CPUs are due to wake. Under load on PREEMPT_RT,
in the order 0 2 5 10 20 50 50 20 10 5 2 0 (`offset/rt-v2/`), pooled over
the two runs of each N:

| N, µs | Mean | p99 | p99.9 | ≥ 20 µs, per run |
|---|---|---|---|---|
| 0 | 8.5 | 20 | 33 | 13,620 · 13,005 |
| 2 | 9.2 | 23 | 33 | 48,178 · 17,060 |
| 5 | 10.0 | 27 | 45 | 76,844 · 75,034 |
| 10 | 11.6 | 33 | 45 | 176,059 · 173,322 |
| 20 | 12.7 | 40 | 54 | 279,049 · 252,374 |
| 50 | 13.1 | 42 | 59 | 265,706 · 285,245 |

Each CPU wakes later the further its wake-ups are from the other CPUs',
up to about 20 µs apart, where it levels off at the default cyclictest's
figures (mean 12.8, p99 40). The default cyclictest starts each thread as
it creates it, milliseconds apart (at idle its threads' cycle counts
differ by 27 per thread, 5.4 ms), so on the 200 µs grid they land at
effectively random distances, mostly in the flat part.

jitterprobe 0.3.1 and earlier released their threads from a barrier and
let each one take its first deadline from its own clock read, so they
started a few µs apart, by chance. That puts each run somewhere between
N = 0 and N = 10, which is the swing in the per-run table above.

Why waking together is faster is not traced here. A guess, untested: the
wake-up path's code and data are shared between the CPUs, so CPUs that
wake together fetch them once, while CPUs that wake apart each fetch them
after the load has evicted them again.

## jitterprobe 0.3.2: one shared start

Since 0.3.2 the main thread picks one first deadline, 1 ms ahead, between
two passes of the start barrier, and every thread sleeps to it and then
every 200 µs after it, as with `cyclictest -A 0`. Under load, in the order
`jp cta jp jp cta jp` (`recheck/`), per run:

| Kernel | Tool | Mean | p99 | ≥ 20 µs |
|---|---|---|---|---|
| PREEMPT_RT | `jp` 0.3.2 | 7.9 · 8.1 · 8.2 · 8.2 | 20 · 20 · 20 · 20 | 12,709 · 13,984 · 15,147 · 13,927 |
| | `cta` | 9.1 · 8.4 | 21 · 19 | 17,137 · 11,941 |
| PREEMPT | `jp` 0.3.2 | 9.1 · 8.4 · 8.2 · 8.2 | 23 · 23 · 21 · 22 | 20,415 · 18,848 · 13,707 · 17,414 |
| | `cta` | 8.8 · 8.6 | 21 · 21 | 15,254 · 14,994 |

Before, under the same load, jitterprobe 0.3.1 counted 15,707 and 109,111
on PREEMPT_RT and 113,147 and 15,855 on PREEMPT. All four 0.3.2 runs on
each kernel now sit with `cyclictest -A 0`. The worst cases (484 to 1,495 µs
for `jp` and 563 to 570 µs for `cta` on PREEMPT) vary between runs of
one tool as much as they did in every phase before, and wake-ups ≥ 100 µs
(552 to 778 per run for `jp`, 676 and 696 for `cta`) match.
