# PREEMPT stall hunt

30 boots of the 6.12.105 full-PREEMPT kernel on the Raspberry Pi 5,
2026-12-03 10:45–12:19 UTC. On each: 30 s after boot, 90 s of jitterprobe
0.3.0 with `--trace-stall 1000` (ftrace armed to freeze on the first wake-up
more than 1 ms late). No boot stalled: worst wake-ups 27.9–87.2 µs, none
over 2 ms. These runs have tracing on, so they are marked diagnostic.

In hindsight that was expected. The hotspot the Pi had joined on the bad
boot never came back, so on every one of these boots the Wi-Fi searched
without ever connecting. With no disconnect there was no regulatory reset,
the ten channels the firmware refuses stayed disabled, and the driver logged
nothing. See [docs/serial-console-stall.md](../../docs/serial-console-stall.md).
dmesg and `/proc/interrupts` were saved per boot too but stay out of the
repository (they carry hardware identifiers).
