# A 7-millisecond stall that only one boot in eight had

*2026-12-03 · [jitterboard](https://akkshar.github.io/jitterboard/)*

> **Solved, later the same day.** The Pi's Wi-Fi had lost its access point on
> that boot, and the driver's error lines were going out on a 115200-baud
> serial console with interrupts off, 7.1 ms per line. Part 2:
> [The 7-millisecond stall was a Wi-Fi driver talking to a serial
> console](serial-console-stall.md). This page is the hunt as it stood
> before that.

jitterboard ranks Linux boards and kernels by how late they wake a real-time
thread. Its probe, jitterprobe, does what cyclictest does: one thread per
CPU, pinned, at SCHED_FIFO priority 99, sleeping to an absolute deadline
every 200 µs and recording how late it woke. Five minutes gives 1.5 million
wake-ups per CPU. The board ranks by the worst one.

The first boards were a Raspberry Pi 5 running three builds of the same
6.12.105 kernel: PREEMPT_RT, full PREEMPT, and PREEMPT_VOLUNTARY. Five of the
six results looked like the textbook. Idle, PREEMPT_RT's worst wake-up was
12.3 µs; voluntary's was 116 µs. The sixth result was strange.

## The stall

Full PREEMPT, idle, reported a worst case of **7,168 µs**. That isn't a long
tail. There were 280 wake-ups more than 2 ms late in five minutes, roughly
one a second, and nearly all of them were about 7.2 ms late. Each one hit a
single CPU, and which CPU it hit changed from run to run. Under load, the
same: 7,270 µs, 280 events.

## Suspect 1: the probe itself

Once a second, jitterprobe's main thread read the temperature sensors and
wrote a progress line to its log. A once-a-second disturbance is exactly
what that would cause, and on a non-RT kernel a slow sensor read can hold a
CPU.

I ran four one-minute runs, alternating temperature reads on and off, with
no progress output in either case. The stalls happened at the same rate
both ways: 60 a minute with the reads, 54 without. It wasn't the probe.

jitterprobe 0.2.0 now does nothing at all while measuring except sleep:
sensors are read before and after, and progress goes to a terminal only.
Every result on the board was re-measured with it.

## Suspect 2: the kernel's thermal polling

The kernel polls the CPU temperature once a second to drive the fan.
Turning the thermal zone off is a common step in latency studies, and my
runs had it on. I rebooted into the same PREEMPT kernel and ran
four more one-minute runs, zone off, zone on, off, on.

All four were clean. Worst cases: 22, 24, 19 and 18 µs. No stalls with the
zone off, and **no stalls with it on either**. Thermal polling was not the
cause. And on this second boot, a full five-minute run peaked at 24.9 µs
idle and 204.8 µs under load. The kernel was fine. The first boot wasn't.

## How often?

One bad boot is a story; a rate is a result. I booted the PREEMPT kernel six
more times and took a one-minute idle run on each, enough to catch a stall
that happens once a second.

| Boot | Worst wake-up | Wake-ups > 2 ms late |
|---|---|---|
| first boot of the day | 7,168 µs | 280 in 5 min |
| second boot | 24.9 µs | 0 |
| reboot study 1–6 | 10.1, 10.1, 14.1, 23.6, 24.1, 31.6 µs | 0 |

**One boot in eight.** Same kernel, same board, same cooling, same idle
system, run by the same probe.

## What I take from it

- **A run is a sample of a boot, not of a kernel.** Latency papers and
  forum posts usually report one boot per configuration. Here that boot
  would have made full PREEMPT look nearly 600 times worse than PREEMPT_RT
  when idle (7,168 µs against 12.3 µs). On the other seven boots its idle
  worst case was 10 to 32 µs, within about 3 times PREEMPT_RT's.
- **The board keeps both boots.** jitterboard ranks runs, not kernels, so the
  bad boot and the good boot sit side by side, and the bad one carries a
  note saying what was ruled out.
- **The cause is still open.** It isn't the probe and it isn't thermal
  polling. It is periodic (~1 Hz), lasts about 7.2 ms, lands on one CPU at a
  time, and didn't happen on PREEMPT_RT or voluntary. Catching it again
  would mean tracing with ftrace or `osnoise` from the very first minute of
  every boot, so the next bad one is recorded.

The raw results for every run mentioned here are in the repository's
`archive/` folder.
