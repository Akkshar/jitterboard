# The UART on the wire

Data for section 6b of [docs/serial-console-stall.md](../../../docs/serial-console-stall.md):
why the line-length sweep's slope came out 0.7% steeper than 115200 baud.

Captured 2026-12-10 on the Raspberry Pi 5 testbed, kernel 6.12.105-rt-v2+
(PREEMPT_RT), `console=ttyAMA10,115200`, `kernel.printk = 4 4 1 7`, idle.
The Raspberry Pi Debug Probe's JST-to-0.1" lead was plugged into the Pi's
3-pin UART socket and its two outer wires into two logic-analyser inputs
(fx2lafw, sigrok-cli 0.7.2, 4 MHz, 16 s); the analyser's ground was
already on the Pi's GPIO header. Only one of the two wires toggled: the Pi's TX.

- `sweep.sh`: what the Pi sent during the capture. Four lines straight to
  `/dev/ttyAMA10`, then the section 4 sweep (25, 65, 105, 145 and 185
  characters, three lines each) through `/dev/kmsg`.
- `uart_wire.py`: decodes the capture and measures it. Bit time from a fit over
  falling edges inside each character (same polarity, so threshold skew
  cancels), start-to-start character periods, wire time per line against its
  length, and the analyser's clock against the Pi's printk timestamps.
  `python uart_wire.py raw/uart-rt-v2.vcd`
- `summary-rt-v2.txt`: its output for this capture.
- `raw/`: the VCD itself, kept locally (git-ignored).

Result: 8.728 µs per bit (114,572 baud on the analyser's clock, which is good
to about 0.02%), characters back to back at exactly 10 bits, no gaps, and
**87.281 µs per character** on both paths, against 86.806 µs at 115200.
The sweep's own worst cases fit 87.284 µs per character (`node ../analyse.mjs`).
