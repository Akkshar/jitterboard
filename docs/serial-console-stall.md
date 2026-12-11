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
A straight line through the five medians gives 87.4 µs per character
(R² = 1.00000), 0.7% more than the 86.8 µs that 115200 baud allows. Through
the five worst cases it gives **87.28 µs per character**, and that one is
right: the Pi's debug UART really runs about 0.5% slow, and the medians
scatter by a few tens of µs (section 6b).
The 65-character line reproduces the original ghost: 7.09 ms against the
bad boot's 7.17 ms worst case. And when the same line is kept off the
console (`dmesg -n 3`, so only levels 0–2 are printed there), it still goes
to the kernel log, and the stall is gone.

The spread inside each row is about 0.2 ms, the probe's 200 µs period: the
thread's next deadline lands somewhere in the first period of the stall,
so it waits out the rest of the line.

## 5. The real trigger, on demand

Why only after the hotspot vanished? When the driver loads, brcmfmac asks
the Wi-Fi firmware which channels it supports and marks the other ten
disabled: channels 34, 38, 42 and 46 (the old Japan-only 5 GHz set) and 144
to 165. The first connection undoes that. The hotspot's beacons carry a
country element (IN), so the kernel's wireless core rebuilds every
channel's flags from the regulatory database. Then it calls the driver's
regulatory callback, which sees that the firmware already has country IN
and returns without applying its own list again. From then on all ten are
enabled. Nothing shows while the board stays connected, because the driver
only runs its survey dump while disconnected. Once the connection is lost,
every scan's survey asks the firmware for the ten channels it refuses, and
the driver logs each refusal at error level. (A disconnect also resets the
regulatory domain, and the log shows `REGDOM-CHANGE … type=WORLD`, then back
to `IN`. That rebuild takes the same early return.)

I first blamed the reset alone. A trace of the callback on a fresh driver
load showed the ten channels disabled before the first connection and
enabled right after it, with `Country code already set` logged each time.
Section 8 has the fix.

The driver bug itself is known. [raspberrypi/linux#6049](https://github.com/raspberrypi/linux/issues/6049)
has tracked these error lines since 2024. A contributor there traced them
with a debugger ([LP: #2063365](https://bugs.launchpad.net/ubuntu/+source/linux-raspi/+bug/2063365)):
the regulatory restore wipes the flags `brcmf_setup_wiphybands` set at
start-up. Raspberry Pi OS ships a workaround,
`brcmfmac feature_disable=0x282000` in `/usr/lib/modprobe.d/rpi-brcmfmac.conf`,
that turns off the survey dump among other features. Ubuntu doesn't ship
it. Nothing limits the messages either. The Raspberry Pi kernel config sets
`CONFIG_BRCMDBG`, which takes the rate limit off `brcmf_err` entirely, and
without it `net_ratelimit()` (10 per 5 s) would still let all ten of each
scan through. What these measurements add is the
cost: on a kernel without PREEMPT_RT, with a serial console, every one of
those lines stalls a CPU for 7 ms. I've [posted these measurements on the
issue](https://github.com/raspberrypi/linux/issues/6049#issuecomment-7386645234).

It also explains the 37 clean boots. The hotspot never came back, so every
later boot searched for it without ever connecting: scans, but no
country element and no reset, so the ten channels stayed disabled.
Searching alone is harmless. It took a connection that was then lost.

The same rebuild can be done by hand: `iw reg set 00`, then `iw reg set IN`. Before,
on a board that was searching and had not connected, the ten channels showed
as disabled and a survey dump logged nothing. After,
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
then logged nothing until the timer interrupt 7,170 µs later: 82
characters at the UART's real 87.28 µs each (7,157 µs, section 6b), plus
13 µs. The first thing to happen once interrupts came back on was the
overdue timer interrupt, which woke the probe's thread.

The report's 7,118.0 µs is shorter because the catcher measures silence
only from the thread's deadline, and the deadline came 52 µs after the
console event. An earlier version of this page read 7,118.0 µs as "82
characters at exactly 115200 baud (82 × 86.806 µs = 7,118.1 µs)". That
match was a coincidence.

Dropped onto the board's page, the same result file reads like this:

![The site's view of the traced run: a histogram whose worst case sits at 7.16 ms, and a stall report naming the brcmfmac line as 100% of the stall](img/stall-report.png)

## 6b. The missing 0.7%

Section 4's slope came out 0.7% steeper than 115200 baud allows, and for a
week I couldn't say why. Then a Raspberry Pi Debug Probe arrived. Its kit
has a lead from the Pi's 3-pin UART socket to 0.1" pins, which put a logic
analyser on the UART's transmit line (4 MHz sampling). While it recorded,
the Pi sent the same `jp-printk` lines as section 4 through `/dev/kmsg`,
three of each length, and four lines written straight to `/dev/ttyAMA10`.
This was on the PREEMPT_RT kernel. The wire doesn't care which kernel sent
the bytes.

| 19 lines, 2,337 characters | Measured on the wire | At 115200 baud |
|---|---|---|
| one bit (fit over 3,408 edges) | 8.728 µs | 8.681 µs |
| rate | 114,572 baud | 115,200 baud |
| one character, start bit to next start bit | 87.25–87.50 µs, exactly 10 bits: no gaps | 86.81 µs |
| wire time per character, fit across the line lengths | **87.281 µs** (R² = 1.000000) | 86.806 µs |

So the UART itself is about 0.5% slow. The characters follow each other
with no gaps, and console lines and direct writes run at the same rate.
(The analyser's own crystal isn't perfect either. Timed against the Pi's
printk timestamps it ran 181 ± 124 ppm fast, at most 0.02%, far too
little to matter here.)

Where would 0.5% come from? The bootloader tells the kernel, through the
device tree, that the UART's clock runs at 44,236,800 Hz. That is exactly
384 × 115200, so the kernel sets the divider to 24 (with 16× oversampling)
and believes it is sending 115200 baud. The registers agree: read through
`/dev/mem`, the PL011's IBRD is 24 and its FBRD is 0. But 384 times the
measured rate is 44.00 MHz, and the firmware's own clock counter
(`vcgencmd measure_clock uart`) reads 44,000,244 Hz. So the clock really
feeding the UART is 44 MHz, and the device tree overstates it by 0.54%.
Six console rates with six different dividers all point to the same
44.000 MHz (section 6c). Serial links tolerate a few percent, so nobody
notices 0.5%. You only see it if you time the console. (This is bootloader
firmware dated 2024-09-23. Raspberry Pi
[replied](https://github.com/raspberrypi/rpi-eeprom/issues/936#issuecomment-7615976953)
that a rounding issue set a 44 MHz clock instead of the 44.2368 MHz it
reports, fixed on 2026-10-19 and expected in the 2026-12-02 release. I haven't
tested a newer bootloader: this Pi keeps its own until a study that uses it ends.)

The rest of the gap, 87.28 against the sweep's 87.4, is the medians. A
median is the stall minus how far into it the thread's deadline fell,
somewhere in the first 200 µs period, so it scatters by tens of µs.
Against 87.28 µs per character, the five medians sit 47 to 68 µs low,
enough to tilt the fit by 0.12 µs per character. A run's worst case is the
wake-up whose deadline fell right at the start of a stall, so it is the
whole stall. The five worst cases fit **87.284 µs per character + 20 µs**:
the wire, plus 20 µs of fixed cost around each line.

Data, the Pi-side script and the decoder are in `archive/printk-console/wire/`.

## 6c. A faster console

If the stall is one line's time on the wire, a faster console should shrink
it in proportion. Back on the full PREEMPT kernel, I set the console's rate
at runtime with `stty -F /dev/ttyAMA10 <rate>`. That sets the same UART
divider a `console=ttyAMA10,<rate>` boot option would, and the next reboot
puts it back. At each rate I repeated section 4's runs at four line
lengths (one minute, 50 lines each) and captured the wire at 12 MHz.

| Console rate | Divider (×16) | On the wire | One character | The 82-character line: worst stall |
|---|---|---|---|---|
| 115,200 | 24 | 114,583 baud (−0.535%) | 87.27 µs | **7.19 ms** |
| 230,400 | 12 | 229,161 (−0.538%) | 43.64 µs | 3.59 ms |
| 460,800 | 6 | 458,344 (−0.533%) | 21.82 µs | 1.81 ms |
| 921,600 | 3 | 916,611 (−0.541%) | 10.91 µs | 0.91 ms |
| 1,000,000 | 2 + 49/64 | 994,307 (−0.569%) | 10.06 µs | 0.80 ms |
| 2,000,000 | 1 + 24/64 | 2,000,059 (+0.003%) | 5.00 µs | **0.40 ms** |

The stall shrinks exactly as the wire does. At every rate and every
length, a run's worst wake-up is the line's wire time plus about 15 µs
(between −30 and +31 µs over the 24 runs). Every line still costs a stall:
50 lines gave 50 stalls in 23 of the 24 runs. In the other, at 2,000,000
baud, a 42-character line holds the CPU for about one of the probe's
200 µs periods, and two of the 50 fell between its deadlines.

The divider explains the clock error. The kernel divides what it believes
is a 44,236,800 Hz clock, and the registers hold exactly the divider it
computes (IBRD 2 and FBRD 49 at 1,000,000; 1 and 24 at 2,000,000). At the
four standard rates the divider is a whole
number, and all four run about 0.535% slow: one 44.000 MHz clock (the six rates
give 43.997–44.001 MHz once the analyser is put on the Pi's time, which
the printk timestamps in each capture allow). At 1,000,000 the divider's
fraction (in 1/64 steps) adds its own −0.03%. At 2,000,000 it rounds up by
+0.54%, which happens to cancel the clock error.

So a faster console helps in proportion and no more. At 921,600, the
fastest of the usual rates, the brcmfmac line still holds a CPU for
0.9 ms with interrupts off. At 2,000,000 it's 0.4 ms. On a non-RT kernel
that's still far beyond a 200 µs control loop's budget. Section 7's
other fixes stand.

One thing to watch when you plug a lead into a live serial console: doing
it sent the Pi a serial break and a stray byte, and the kernel answered
with two `sysrq: HELP` lines. Ubuntu's default `kernel.sysrq = 176` lets the
serial console sync, remount read-only, reboot and power off. So the wrong
stray byte would have rebooted the board. Plug in with the board off, or
set `kernel.sysrq` to 0 while you do it.

Data: `archive/printk-console/baud/` (24 runs, six wire summaries, and the
two scripts that make the tables).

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
  proportion but doesn't remove it: the 82-character line still costs
  0.9 ms at 921,600 baud and 0.4 ms at 2,000,000 (section 6c).
- **Or stop the driver from asking.** `brcmfmac.feature_disable=0x200000`
  turns off only the survey dump (feature bit 21, DUMP_OBSS, on 6.12
  kernels), the code path that asks for the refused channels. I reloaded
  the driver with it and repeated the disconnect and six scans: no error
  lines, no stalls, worst wake-up 22.4 µs. With the option set, the Wi-Fi
  associated with the access point as usual. Raspberry Pi OS's `0x282000` also turns this bit off, along
  with the firmware supplicant and SAE.
- **Or fix the driver.** A ten-line patch keeps the ten channels disabled,
  so the survey never asks for them. Section 8.
- **A run is a sample of a boot, and a boot is a sample of its
  surroundings.** Nothing about the kernel changed between the bad boot and
  the 37 good ones. A phone's hotspot turned off.

The raw results are in `archive/preempt-stall-hunt/` and
`archive/printk-console/`, with the script that produces the table above,
and the UART capture is in `archive/printk-console/wire/`.

## 8. Fixing the driver

Section 5 ended at an early return. It's in `brcmf_cfg80211_reg_notifier()`,
the callback the wireless core runs after it rebuilds the channel flags
(comments added):

```c
err = brcmf_translate_country_code(ifp->drvr, alpha2, &ccreq);
if (err)                        /* -EAGAIN: "Country code already set" */
        return;

err = brcmf_fil_iovar_data_set(ifp, "country", &ccreq, sizeof(ccreq));
if (err) {
        bphy_err(drvr, "Firmware rejected country setting\n");
        return;
}
brcmf_setup_wiphybands(cfg);    /* only reached for a new country */
```

`brcmf_setup_wiphybands()` asks the firmware for its channel list and
disables the rest. It only runs when the country changes, and on this
board the country never changes: the firmware starts with IN, and the
hotspot's country element says IN. So every rebuild loses the list, and
nothing puts it back.

The fix is ten lines: on `-EAGAIN`, apply the firmware's list again before
returning. A second, smaller patch logs the refusal itself at debug level
instead of as an error. That one treats the symptom, not the cause, but it
would also cover any other reason the firmware refuses a survey channel.

I built both as modules against the voluntary kernel's own build tree. A
stock module built the same way has the same code as the deployed one. Then
I ran the natural trigger on each: reload the driver, connect, disconnect,
then a scan every 10.8 s for a minute. Kprobes on the driver's iovar function
counted the channel requests the firmware refused, so a refusal is counted
even when nothing is logged.

| brcmfmac | Ten channels after connecting | Refused by the firmware | Error lines | Stalls over 1 ms | Worst wake-up |
|---|---|---|---|---|---|
| stock | enabled | 60 | 60 | 60 | 7,169.7 µs |
| patch B: apply the list again | disabled | 0 | 0 | 0 | **53.4 µs** |
| patch B, loaded at boot | disabled | 0 | 0 | 0 | 51.1 µs |
| patch A: debug level | enabled | 60 | 0 | 0 | 50.5 µs |

Patch B removes the cause. The ten channels stay disabled, the survey never
asks for them, and the firmware has nothing to refuse. Patch A only keeps
the lines out of the log. The firmware refused the same 60 requests, but
nothing reached the console, so the stalls went too. Wi-Fi reconnected
normally after every run, with either patch.

A Raspberry Pi kernel maintainer reviewed both patches on the issue and
pointed out a second early return of the same kind. When the wireless core
passes the world domain "00" and the firmware already holds a valid country,
the Raspberry Pi notifier returns early too, again without applying the
list. His suggestion sends both early returns to one place that applies it.
I folded that into patch B and repeated the trigger, once as before and once
after `iw reg set 00`:

| brcmfmac | Trigger | Refused by the firmware | Error lines | Stalls over 1 ms | Worst wake-up |
|---|---|---|---|---|---|
| stock | natural | 60 | 60 | 60 | 7,175.1 µs |
| patch B, revised | natural | 0 | 0 | 0 | 50.9 µs |
| stock | after `iw reg set 00` | 66 | 66 | 66 | 7,170.6 µs |
| patch B, first version | after `iw reg set 00` | 66 | 66 | 66 | 7,174.6 µs |
| patch B, revised | after `iw reg set 00` | 0 | 0 | 0 | 51.7 µs |

With "00" set, the firmware also refuses 2.4 GHz channel 14, which the world
domain allows. The first version of patch B didn't help there; the revised
one does.

The patches, the runs and the probe setup are in
[`archive/printk-console/fix/`](../archive/printk-console/fix/README.md).
Both apply unchanged to `rpi-6.18.y`, the current Raspberry Pi branch, and
patch B applies to mainline with one identifier changed. I've [posted the
cause and the patch on the issue](https://github.com/raspberrypi/linux/issues/6049#issuecomment-7390548335),
with two corrections to my first comment. The revised series, with patch A
as an optional second commit, was merged into `rpi-6.18.y` on 2026-12-11 as
[raspberrypi/linux#7824](https://github.com/raspberrypi/linux/pull/7824),
both commits.
