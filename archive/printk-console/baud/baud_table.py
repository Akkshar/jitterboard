"""Wire rate at each console baud, against the PL011 divisor the kernel picks.

usage: python baud_table.py   (reads raw/wire-preempt-<rate>.vcd)
The kernel computes quot = round(4 * uartclk / baud) with uartclk from the device
tree (44,236,800 Hz), so the divisor is quot / 64 (integer part IBRD, fraction
FBRD / 64) and it believes the rate is uartclk / (16 * quot / 64). The analyser's
times are put on the Pi's clock with the printk timestamps in each capture.
"""
import contextlib
import io
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent / "wire"))
import uart_wire  # noqa: E402

DT_CLK = 44_236_800
RATES = [115200, 230400, 460800, 921600, 1000000, 2000000]

print("| Console rate | Divisor (IBRD + FBRD/64) | Kernel thinks | On the wire (Pi time) | Error | Implied UART clock |")
print("|---|---|---|---|---|---|")
for rate in RATES:
    with contextlib.redirect_stdout(io.StringIO()):
        r = uart_wire.main(str(HERE / "raw" / f"wire-preempt-{rate}.vcd"), "D7", rate)
    quot = round(4 * DT_CLK / rate)
    div = quot / 64
    kernel = DT_CLK / (16 * div)
    bit_pi = r["bit"] / (1 + r["ppm"] / 1e6)  # analyser seconds -> Pi seconds
    wire = 1 / bit_pi
    clk = wire * 16 * div
    print(f"| {rate:,} | {quot >> 6} + {quot & 63}/64 = {div:.6g} | {kernel:,.0f} | {wire:,.0f} "
          f"| {(wire / rate - 1) * 100:+.3f} % | {clk / 1e6:.4f} MHz |")
    sys.stderr.write(f"{rate}: analyser {1 / r['bit']:,.1f} baud, {r['ppm']:+.1f} +/- {r['ppm_se']:.1f} ppm, "
                     f"{r['chars']} chars, {10 * bit_pi * 1e6:.4f} us/char\n")
