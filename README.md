# jitterboard

How late does Linux wake a real-time thread? A public scoreboard of
worst-case scheduling latency on real boards and kernels, and the probe that
measures it.

- **`probe/`**: `jitterprobe`, a single static Rust binary. One pinned
  SCHED_FIFO thread per CPU sleeps to absolute deadlines and records how
  late each wake-up is. The method is cyclictest's (`-m -S -p99 -i200 -A 0`:
  all threads share one deadline grid, see [Validation](#validation)),
  plus a fingerprint of the board, kernel, preemption model and the boot
  options that affect latency. Built-in `cpu` and `mixed` background loads
  make boards comparable under stress. It writes one JSON file per run.
- **`site/`**: a static page (no framework, no build step) that ranks runs
  by worst case and draws every run's full latency tail on one shared log
  axis. Anyone can drop their own result file onto the page to see where it
  lands; the file never leaves the browser.
- **`tools/build-index.mjs`**: validates every result in `site/data/runs/`
  (schema, histogram totals, percentile order) and writes
  `site/data/index.json`. Runs the probe marked invalid (VMs, no
  SCHED_FIFO, under 60 s, interrupted) are left out.

## Status

| Part | State |
|---|---|
| Probe: measurement, loads, fingerprint, JSON | done; unit tests; static arm64 + x86-64 builds |
| Site: ranking table, tail strips, detail histogram, drop-your-own | done |
| Seed results from real boards | Raspberry Pi 5, 6.12.105 PREEMPT_RT / PREEMPT / PREEMPT_VOLUNTARY, idle and mixed load, probe 0.3.2 (2026-12-05); the stalled PREEMPT boot's pair (probe 0.2.0) stays on the board with notes; earlier runs in `archive/`. x86: ROG Zephyrus M16 (i9-12900H), Ubuntu 24.04 6.8.0-139-generic, voluntary and full preemption switched at runtime by `measure.sh --modes`, idle and mixed load (2026-12-07) |

**Solved: the 7-millisecond stall.** In one boot, the PREEMPT kernel stalled
one CPU for ~7.2 ms about 55 times a minute; 37 other boots never did. The
Pi's Wi-Fi had lost its access point, and while it searched, the brcmfmac
driver logged 10 error lines per scan. The kernel console is the Pi's
115200-baud debug UART, and on a non-RT kernel each line goes out there
with interrupts off: 82 characters × 87.3 µs = 7.2 ms (the UART actually
runs 0.5% slow, at about 114,600 baud, measured on the wire). A line-length
sweep reproduces it (87.28 µs per character, R² = 1.00000), the real
Wi-Fi trigger reproduces it on demand, and it vanishes with PREEMPT_RT or
with error lines kept off the console. A faster console only shrinks it,
in proportion: 0.9 ms at 921,600 baud. The driver bug behind the lines is
an early return in brcmfmac's regulatory callback. A ten-line patch
(`archive/printk-console/fix/`) keeps the firmware's channel list applied:
0 refused channels, 0 error lines and a 53 µs worst case, where the stock
driver had 60 lines and 7.17 ms.
Write-ups: [part 1, the hunt](docs/one-boot-in-eight.md) and
[part 2, the cause](docs/serial-console-stall.md).

![jitterprobe's stall catcher on the board's page: the stall was one kernel log line on the serial console](docs/img/stall-report.png)

**Live:** https://akkshar.github.io/jitterboard/

![The board: Raspberry Pi 5 runs ranked by worst case, each with its latency tail on a shared log axis](docs/img/board.png)

## Validation

jitterprobe was checked against cyclictest 2.50 on the same boots of all
three Pi 5 kernels. The runs alternated at idle and under the same load,
and both tools also ran at once through the Wi-Fi trigger of the 7 ms
stall. Every run, table and script is in
[`archive/cyclictest-xcheck/`](archive/cyclictest-xcheck/).

- **Stalls: the same.** Through the trigger both tools counted 60 wake-ups
  ≥ 1 ms on the same CPUs. The worst was 7,164 against 7,166 µs on
  PREEMPT and 7,167 against 7,188 µs on VOLUNTARY. On PREEMPT_RT neither
  saw one (worst 16 and 27 µs).
- **Idle: the same** medians, p99 and p99.9 on every kernel.
- **Under load, it depends on how far apart the CPUs wake.**
  `cyclictest -A N` starts thread k at k·N µs. On PREEMPT_RT under load,
  going from N = 0 to N ≥ 20 raised the mean from 8.5 to 13 µs and p99
  from 20 to 42 µs. Plain cyclictest starts its threads milliseconds
  apart and reads like N ≥ 20. jitterprobe up to 0.3.1 started its
  threads a few µs apart by chance, so its figures under load swung from
  run to run: 15,707 wake-ups ≥ 20 µs in one run, 109,111 in another.
  Since 0.3.2 every thread shares one first deadline, as with
  `cyclictest -A 0`. Four runs then counted 12,709 to 15,147 on
  PREEMPT_RT (cyclictest `-A 0`: 11,941 and 17,137) and 13,707 to 20,415
  on PREEMPT (14,994 and 15,254). Results under load therefore compare with
  `cyclictest -A 0`. Plain cyclictest reads 2 to 4 µs higher on the mean
  there.
- **The worst case, which the board ranks by, and the long tail beyond
  100 µs did not depend on the tool or the start:** they varied as much
  between runs of one configuration as between configurations.

## Build

```powershell
cd probe
cargo test --release
cargo build --release --target aarch64-unknown-linux-musl   # Pi, other arm64 boards
cargo build --release --target x86_64-unknown-linux-musl    # PCs, N100 boxes
```

`.cargo/config.toml` links with the `rust-lld` that ships with rustup, so
these build from Windows, macOS or Linux without a cross compiler
(`rustup target add aarch64-unknown-linux-musl x86_64-unknown-linux-musl`).

## Measure

Static binaries are on the [releases page](https://github.com/Akkshar/jitterboard/releases/latest)
(`jitterprobe-aarch64`, `jitterprobe-x86_64`, `SHA256SUMS`).

```sh
sudo ./jitterprobe-aarch64               # 5 minutes, idle
sudo ./jitterprobe-aarch64 --load mixed  # under the built-in load
./jitterprobe-aarch64 --help
```

Or let [`tools/measure.sh`](tools/measure.sh) do the download, checksum and
both runs. On a `PREEMPT_DYNAMIC` kernel (most distribution kernels: Ubuntu,
Fedora, Arch) `--modes` also measures each preemption mode, switched at
runtime through `/sys/kernel/debug/sched/preempt`, so one boot gives the
voluntary and full rows:

```sh
curl -fsSLO https://raw.githubusercontent.com/Akkshar/jitterboard/main/tools/measure.sh
sh measure.sh --modes
```

To put a result on the board, [submit it](https://github.com/Akkshar/jitterboard/issues/new?template=submit-result.yml)
or open a pull request adding the file to `site/data/runs/`; CI validates it.

Stop other work on the machine first. On a Raspberry Pi the result also
records the firmware throttle flags before and after.

## Stall catcher

```sh
sudo ./jitterprobe --duration 90 --trace-stall 1000
```

`--trace-stall US` turns jitterprobe into a diagnostic tool. Before
measuring, it enables a set of kernel trace events in ftrace's per-CPU
ring buffers:

- scheduler switches, wake-ups and migrations
- hard and soft interrupts
- high-resolution timer expiries
- workqueue items
- CPU idle states
- IPIs

It also traces kernel log lines (`printk:console`), because on a non-RT
kernel printing one to a serial console is itself a stall. It sets the
trace clock to `mono`, the clock the probe measures with.
The first measuring thread to wake more than US microseconds late writes a
marker and freezes tracing with one write to an already-open `tracing_on`,
so the buffers hold exactly what led up to the stall.

After the run, the stalled CPU's events are parsed into a report inside the
result file (`stall_trace`):

- **What ran:** every task, interrupt, softirq, timer, work item, idle
  state and kernel log line that overlapped the stall, with its time and
  share.
- **The longest silence:** the longest stretch in which that CPU logged no
  event at all. A long silence points at code running with interrupts off,
  or at the CPU being away in firmware.
- **Context:** the events just before and just after the silence.

The raw trace of that CPU is saved next to the result as
`<result>.trace.txt`, and the original ftrace settings are restored
afterwards. It needs only `CONFIG_TRACING`: no osnoise, timerlat or
irqsoff tracer. Tracing adds a little latency itself, so traced runs are
marked diagnostic and stay off the board. Drop one onto the page to see
its report.

## Site

```powershell
node tools/build-index.mjs   # site/data/runs/*.json -> site/data/index.json
node tools/serve.mjs         # http://localhost:5182/
```

## What a result contains

The latency histogram (1 µs bins), min/mean/percentiles/max per CPU and
overall, run parameters, board model, CPU, core count, kernel release and
version string, preemption model, HZ, latency-related boot options (from a
fixed allow-list), where kernel log lines go (`console=` options, enabled
consoles, console log level), how many kernel log lines were written
during the run and how many reached the console, distro, clock source, CPU
governor, AC power and firmware power profile on laptops, temperatures and
Pi throttle flags. It does **not** include the hostname, serial numbers,
the full kernel command line, or the text of kernel log lines (those can
carry addresses and serial numbers; jitterprobe shows the most frequent one
on the terminal only).
