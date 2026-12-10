# Stall against console baud

Data for section 6c of [docs/serial-console-stall.md](../../../docs/serial-console-stall.md):
does a faster serial console shrink the printk stall in proportion, and does
the UART's 0.5% clock error stay the same at every rate?

Captured 2026-12-10 on the Raspberry Pi 5 testbed, kernel 6.12.105-preempt-v2+
(full PREEMPT), `kernel.printk = 4 4 1 7`, idle. The console's rate was
set at runtime with `stty -F /dev/ttyAMA10 <rate>`, which programs the same
UART divider as `console=ttyAMA10,<rate>` at boot. The reboot back to the
RT kernel restored 115200. There were no brcmfmac errors during the runs,
and the rate was checked before and after every run.

- `baud<RATE>-len<LEN>.json`: jitterprobe 0.3.0, one minute, `--hist-max 20000`;
  from t = 5 s, one `KERN_ERR` line of LEN characters to `/dev/kmsg` each second
  (50 lines), the same as `../preempt-len*.json`. Rates 115200, 230400, 460800,
  921600, 1000000 and 2000000; lengths 25, 65, 105 and 185.
- `wire-preempt-<RATE>.txt`: the UART's transmit line on a logic analyser at
  12 MHz during a quick version of the sweep at that rate: four direct tty lines,
  then the five lengths three times each, 0.1 s apart. Decoded by
  `../wire/uart_wire.py raw/wire-preempt-<RATE>.vcd D7 --baud <RATE>`.
- `baud_table.py` -> `wire-summary.txt`: the divider the kernel picks at each rate,
  the rate on the wire in the Pi's time, and the UART clock that implies.
- `baud_stall.py` -> `stall-summary.txt`: each rate's worst wake-ups against the
  wire time of their lines.
- `registers.txt`: the PL011's divider registers at four rates, the clock the device
  tree gives the kernel, and the firmware's own measurement of that clock (44,000,244 Hz).
- `raw/`: the VCDs, kept locally (git-ignored).

Result: every rate implies a 44.000 MHz UART clock (43.997-44.001), not the
44.2368 MHz in the device tree, so the four whole-divider rates run 0.535%
slow, 1000000 runs 0.57% slow and 2000000 runs on time. The stall is the
line's wire time plus about 15 µs at every rate: the 82-character line costs
7.19 ms at 115200, 0.91 ms at 921600 and 0.40 ms at 2000000.
