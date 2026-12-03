# The 7-millisecond stall was a Wi-Fi driver talking to a serial console

*2026-12-03 · [jitterboard](https://akkshar.github.io/jitterboard/) ·
follows [A 7-millisecond stall that only one boot in eight had](one-boot-in-eight.md)*

Earlier today one boot of a full-PREEMPT kernel on a Raspberry Pi 5 stalled
a CPU for about 7.2 ms, roughly once a second, for as long as it was up.
Seven other boots of the same kernel never did. The probe and the kernel's
thermal polling were ruled out. This is how the cause was found, and the
experiment that proves it.

**Short version:** the Pi's Wi-Fi lost its access point. While it searched
for it, the brcmfmac driver logged 10 error lines every 10.8 seconds. The
kernel console is the Pi's debug UART at 115200 baud, and on a kernel that
isn't PREEMPT_RT, printing a log line to a serial console happens right
there, with interrupts off, until the UART has shifted out the last bit.
Ten bits per character at 115200 baud is 86.8 µs. The error line is 82
characters on the wire. 82 × 86.8 µs = **7.12 ms**.

## 1. A trap that never sprang

jitterprobe 0.3.0 has a stall catcher (`--trace-stall`): it records kernel
trace events into ftrace's ring buffers and freezes them the moment a
wake-up is later than a threshold. I booted the PREEMPT kernel 30 more
times, unattended, and armed it at 1 ms on every boot.

Nothing. Over 30 boots the worst wake-up ranged from 27.9 to 87.2 µs (with
tracing on), and not one wake-up was more than 2 ms late. That made it 1 bad
boot in 38.

## 2. The logs had kept the bad boot

The kernel's own log of the bad boot (08:04:31 UTC) was still in
`/var/log/kern.log`. Compared with a clean boot of the same kernel it had
about 2,000 extra lines, and almost all of them were this one:

```
brcmfmac: brcmf_set_channel: set chanspec 0xd022 fail, reason -52
```

1,980 of them, in 198 bursts of exactly 10, one burst every 10.8 seconds,
from 08:08:20 until the reboot. The clean boot had none. And just before
the first burst, wpa_supplicant:

```
08:08:16  wlan0: CTRL-EVENT-DISCONNECTED bssid=… reason=2
08:08:43  wlan0: Failed to initiate sched scan
08:09:37  wlan0: Failed to initiate sched scan   (every ~10.8 s from here on)
```

The Pi had joined a phone's hotspot at boot, and four minutes later the
hotspot went away. From then on wpa_supplicant scanned every 10.8 s, and
after each scan it asked the driver for per-channel survey data. On 10
channels the Wi-Fi firmware refused the channel change, and the driver
logged each refusal at error level.

The rates match:

| | per minute | per 5-minute run |
|---|---|---|
| driver error lines (10 per scan, every 10.8 s) | 55.6 | 278 |
| stalls measured on that boot | 54 and 60 (A/B runs) | 280 |

## 3. Why a log line stalls a CPU

The Pi boots with `console=ttyAMA10,115200`: kernel messages go to the
debug UART. With Ubuntu's default `kernel.printk = 4 4 1 7`, every message
more urgent than level 4 is printed there, and `KERN_ERR` is level 3.

On a kernel without PREEMPT_RT, printk writes to such a console from the
context that logged the message. It disables interrupts for each record so
the console can be handed to another CPU safely, and the PL011 driver's
console write doesn't return until the UART reports it is no longer busy,
that is, until the whole line is on the wire. For that time the CPU takes
no interrupts, including the timer interrupt that would wake jitterprobe's
thread.

The stalled run's histogram agrees. Its 280 long wake-ups skipped 9,777 of
the 200 µs periods between them: 34.9 periods each, about 7.0 ms apiece.
They were not spread between 2 and 7 ms; they were all one length, the
length of one line.

PREEMPT_RT moves console printing into a kernel thread, which a SCHED_FIFO
99 thread simply preempts. If that's the whole story, the RT kernel should
shrug the same lines off (section 5b).

## 4. The experiment

If this is right, the stall should be the line length times 86.8 µs, plus
the console's own 17 characters (the `[ 1234.567890] ` timestamp and CR LF).
I wrote one `KERN_ERR` line per second to `/dev/kmsg`, 50 lines per
one-minute run, and changed only the length.

Full PREEMPT kernel, idle, one-minute runs, 1 µs histogram up to 20 ms:

| Line written each second | On the wire | Predicted | Measured: median (range) | Lines → stalls over 1 ms |
|---|---|---|---|---|
| nothing | – | – | worst wake-up 45 µs | 0 → 0 |
| 25 characters | 42 | 3.65 ms | 3.61 ms (3.49–3.68) | 50 → 50 |
| **65 characters, the brcmfmac line's length** | **82** | **7.12 ms** | **7.09 ms (6.99–7.18)** | **50 → 50** |
| 105 characters | 122 | 10.59 ms | 10.60 ms (10.49–10.66) | 50 → 50 |
| 145 characters | 162 | 14.06 ms | 14.09 ms (13.97–14.17) | 50 → 50 |
| 185 characters | 202 | 17.54 ms | 17.58 ms (17.47–17.65) | 50 → 50 |
| 65 characters, console log level 3 | not sent | – | worst wake-up 66 µs | 50 → 0 |

Every line produced exactly one stall, and each stall was as long as its line.
A straight line through the five medians gives **87.4 µs per character**
(R² = 1.00000), which is 114,400 baud, within 0.7% of the configured 115200.
The 65-character line reproduces the original ghost: 7.09 ms against the
bad boot's 7.17 ms worst case. And when the same line is kept off the
console (`dmesg -n 3`, so only levels 0–2 are printed there), it still goes
to the kernel log, and the stall is gone.

The spread inside each row is about 0.2 ms, the probe's 200 µs period: the
thread's next deadline lands somewhere in the first period of the stall,
so it waits out the rest of the line.

## 5. The real trigger, on demand

Why only after the hotspot vanished? At boot, brcmfmac asks the Wi-Fi
firmware which channels it supports and marks the other ten disabled:
channels 34, 38, 42 and 46 (the old Japan-only 5 GHz set) and 144 to 165.
On a disconnect the kernel's wireless core resets the regulatory domain
(the log shows `REGDOM-CHANGE … type=WORLD`, then back to `IN`). That
recomputes the channel flags from the regulatory database and re-enables
all ten. From then on, every survey asks the firmware for channels it
refuses, and the driver logs each refusal at error level.

The driver bug itself is known. [raspberrypi/linux#6049](https://github.com/raspberrypi/linux/issues/6049)
has tracked these error lines since 2024. A contributor there traced them
with a debugger ([LP: #2063365](https://bugs.launchpad.net/ubuntu/+source/linux-raspi/+bug/2063365)):
the regulatory restore wipes the flags `brcmf_setup_wiphybands` set at
start-up. Raspberry Pi OS ships a workaround,
`brcmfmac feature_disable=0x282000` in `/usr/lib/modprobe.d/rpi-brcmfmac.conf`,
that turns off the survey dump among other features. Ubuntu doesn't ship
it. The messages are rate-limited (`net_ratelimit()`, 10 per 5 s), but that
still lets all ten of each scan through. What these measurements add is the
cost: on a kernel without PREEMPT_RT, with a serial console, every one of
those lines stalls a CPU for 7 ms. I've [posted these measurements on the
issue](https://github.com/raspberrypi/linux/issues/6049#issuecomment-7386645234).

It also explains the 37 clean boots. The hotspot never came back, so every
later boot searched for it without ever connecting: scans, but no
disconnect, no reset, and the ten channels stayed disabled. Searching alone
is harmless. It took a connection that was then lost.

The same reset can be done by hand: `iw reg set 00`, then `iw reg set IN`. Before, the
ten channels showed as disabled and a survey dump logged nothing. After,
they were enabled and one survey dump logged the same ten errors, for the
same channels, in the same order as on the bad boot. wpa_supplicant's own
scans then kept logging them every 10.8 s.

Two-minute runs on the PREEMPT kernel while that happened:

| Console | Driver error lines | Stalls over 1 ms | Median | Worst |
|---|---|---|---|---|
| as configured (log level 4) | 110 | **110** | 7.05 ms | **7.17 ms** |
| `dmesg -n 3` | 110 | **0** | – | 40.6 µs |

The worst case is the bad boot's, to 3 µs: 7,170 against 7,168. The
same 110 lines with the console quiet cost nothing.

The natural trigger works without `iw` as well. On a fresh PREEMPT boot,
with the Wi-Fi connected, I disconnected it with `wpa_cli disconnect` and
asked for a scan every 10.8 s for a minute. The result: 60 error lines, 60
stalls, worst 7,168.18 µs, the bad boot's 7,168 to within a microsecond.

## 5b. Every kernel without PREEMPT_RT

The same two tests on all three kernels, same board, same boot options
(one-minute runs for the injected lines, one or two minutes of real Wi-Fi
errors):

| Kernel | Nothing written | 65-character line each second | Real Wi-Fi errors |
|---|---|---|---|
| PREEMPT | worst 45 µs | 50 lines → 50 stalls, median 7.09 ms | 110 → 110, worst 7.17 ms |
| PREEMPT_VOLUNTARY | worst 46 µs | 50 → 50, median 7.11 ms | 60 → 60, worst 7.17 ms |
| PREEMPT_RT | worst 12.9 µs | 50 → **0**, worst 12.3 µs | 110 → **0**, worst 13.6 µs |

On PREEMPT_RT even a 185-character line every second left the worst case
at 12.2 µs. Part 1 noted that the stall never showed up on the voluntary
kernel. That boot just never lost the hotspot: voluntary is exactly as
exposed as full PREEMPT.

## 6. Caught in the act

With the Wi-Fi still searching, I ran jitterprobe with the stall catcher
armed at 3 ms. The first stall froze the trace, and the report in the
result file reads:

```
CPU 0 woke 7,132.8 µs late
longest silence 7,118.0 µs (99.8% of the stall)

task     7,131.0 µs  wpa_supplicant (pid 366)
printk   7,118.0 µs  brcmfmac: brcmf_set_channel: set chanspec 0xd02a fail, reason -52
irq          9.0 µs  irq 13 arch_timer
hrtimer      5.0 µs  tick_nohz_handler
softirq      2.0 µs  SCHED
hrtimer      1.0 µs  hrtimer_wakeup

before the silence:  wpa_supplicant-366 [000] d.... 1861.403161: console: brcmfmac: …
after the silence:   wpa_supplicant-366 [000] d.h1. 1861.410331: irq_handler_entry: irq=13 name=arch_timer
```

wpa_supplicant, inside the driver, handed one line to the console. CPU 0
then logged nothing for 7,118.0 µs. That is 82 characters at 115200 baud
(82 × 86.806 µs = 7,118.1 µs) to within a tenth of a microsecond. The
first thing to happen once interrupts came back on was the overdue timer
interrupt, which woke the probe's thread.

Dropped onto the board's page, the same result file reads like this:

![The site's view of the traced run: a histogram whose worst case sits at 7.16 ms, and a stall report naming the brcmfmac line as 100% of the stall](img/stall-report.png)

(The sweep's slope, 87.4 µs per character, is 0.7% steeper than this. I
don't know why yet. The traced real line matches 115200 baud exactly.)

## 7. What changes

- **The probe records the console.** jitterprobe 0.3.0 adds a `console`
  section to every result: the `console=` boot options, the enabled
  consoles, and the console log level. The site shows it, and on a non-RT
  kernel with a serial console it says how much each character costs.
- **The probe counts log lines and warns.** jitterprobe 0.3.1 counts the
  kernel log lines written during each run, and how many reached the
  console. It names the most frequent one on the terminal and warns before
  the run when a serial console can stall the kernel. A five-minute run on
  the bad boot would have reported about 278 lines sent to `ttyAMA10` next
  to its 7 ms worst case.
- **The stall catcher reads log lines.** It now traces `printk:console`, so
  a stall like this one is reported as "printk: brcmfmac: …, 7.1 ms"
  rather than as an unexplained silence.
- **For anyone measuring latency on a Pi (or any board with a serial
  console):** use PREEMPT_RT, or keep error messages off the serial console
  (`loglevel=3` on the kernel command line, or `dmesg -n 3` after boot;
  `quiet` is not enough, since it still prints errors), or drop the serial
  console when you don't need it. A faster baud rate shrinks the stall in
  proportion but doesn't remove it.
- **Or stop the driver from asking.** `brcmfmac.feature_disable=0x200000`
  turns off only the survey dump (feature bit 21, DUMP_OBSS, on 6.12
  kernels), the code path that asks for the refused channels. I reloaded
  the driver with it and repeated the disconnect and six scans: no error
  lines, no stalls, worst wake-up 22.4 µs. With the option set, the Wi-Fi
  associated with the access point as usual. Raspberry Pi OS's `0x282000` also turns this bit off, along
  with the firmware supplicant and SAE.
- **A run is a sample of a boot, and a boot is a sample of its
  surroundings.** Nothing about the kernel changed between the bad boot and
  the 37 good ones. A phone's hotspot turned off.

The raw results are in `archive/preempt-stall-hunt/` and
`archive/printk-console/`, with the script that produces the table above.
