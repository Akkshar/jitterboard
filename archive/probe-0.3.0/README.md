# Board runs made with jitterprobe 0.3.0

The board's Raspberry Pi 5 rows from the evening of 2026-12-03 (RT,
PREEMPT and voluntary, idle and mixed load), measured with probe 0.3.0.
They were replaced on the board on 2026-12-05 by the same runs with probe
0.3.2, whose threads all sleep to one shared first deadline (see
Validation in the top-level README). Same board, kernels, settings and
load, each kernel on a fresh boot; the Wi-Fi was associated for all of
them, and no Wi-Fi driver error lines were logged during any of the runs.

| Kernel | Load | 0.3.0: mean / p99 / p99.99 / max (µs) | 0.3.2: mean / p99 / p99.99 / max (µs) |
|---|---|---|---|
| PREEMPT_RT | idle | 2.1 / 2 / 3 / 10.9 | 2.2 / 2 / 5 / 17.1 |
| PREEMPT_RT | mixed | 8.2 / 14 / 23 / 57.2 | 7.7 / 13 / 20 / 41.7 |
| PREEMPT | idle | 2.2 / 3 / 5 / 29.7 | 2.3 / 4 / 7 / 56.7 |
| PREEMPT | mixed | 9.8 / 18 / 39 / 167.0 | 9.0 / 18 / 38 / 219.9 |
| voluntary | idle | 2.1 / 2 / 4 / 37.9 | 2.2 / 3 / 5 / 37.3 |
| voluntary | mixed | 9.0 / 26 / 101 / 210.1 | 8.0 / 24 / 99 / 399.3 |

Under load the means came out 0.5 to 1 µs lower with 0.3.2 and p99 the
same or 1 to 2 µs lower. Idle runs agree to within a microsecond up to
p99. The maxima moved both ways. The voluntary mixed maximum of 399.3 µs
is a single wake-up on one CPU; the next highest in that run was 257 µs,
and it had 592 wake-ups at 100 µs or more against 665 with 0.3.0. As the
[cyclictest cross-check](../cyclictest-xcheck/) found, the tail beyond 100 µs varies between runs
of one configuration about as much as between configurations.
