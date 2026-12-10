"""Stall against console baud: jitterprobe runs on the PREEMPT kernel, one KERN_ERR
line of LEN characters per second to /dev/kmsg (50 lines), console UART set with stty.

usage: python baud_stall.py   (reads baud<RATE>-len<LEN>.json next to this file)
For each rate, the worst wake-up of each run (a deadline right at the start of a
stall, so the whole stall) is fitted against the characters on the wire (LEN + 17:
the "[ 1234.567890] " timestamp and CR LF), and the slope is compared with the wire's
own time per character from baud_table.py (Pi time).
"""
import json
import re
import statistics as st
from pathlib import Path

HERE = Path(__file__).resolve().parent
OVERHEAD = 17
# Wire time per character in Pi time, from the captures (baud_table.py stderr).
WIRE_US = {115200: 87.2728, 230400: 43.6374, 460800: 21.8177, 921600: 10.9098,
           1000000: 10.0573, 2000000: 4.9999}

runs = {}
for f in sorted(HERE.glob("baud*-len*.json")):
    m = re.match(r"baud(\d+)-len(\d+)\.json", f.name)
    rate, length = int(m.group(1)), int(m.group(2))
    r = json.loads(f.read_text(encoding="utf-8"))
    runs.setdefault(rate, []).append((length, r))


def fit(xs, ys):
    mx, my = st.mean(xs), st.mean(ys)
    sxx = sum((x - mx) ** 2 for x in xs)
    s = sum((x - mx) * (y - my) for x, y in zip(xs, ys)) / sxx
    return s, my - s * mx


print("| Console rate | Wire, µs/char | Worst-case fit, µs/char | Fixed part | 82-char line (the brcmfmac one) | Stalls / lines |")
print("|---|---|---|---|---|---|")
for rate in sorted(runs):
    rows = sorted(runs[rate], key=lambda x: x[0])
    xs = [length + OVERHEAD for length, _ in rows]
    worst = [r["all"]["max_us"] for _, r in rows]
    slope, icpt = fit(xs, worst)
    w82 = next((r["all"]["max_us"] for length, r in rows if length == 65), None)
    counts = []
    for (length, r), x in zip(rows, xs):
        expect = x * WIRE_US[rate]
        thr = max(100.0, 0.5 * expect)
        counts.append(sum(n for us, n in r["all"]["hist"] if us >= thr) + r["all"]["overflow"])
    print(f"| {rate:,} | {WIRE_US[rate]:.3f} | {slope:.3f} | {icpt:+.1f} µs | "
          f"{w82 / 1000:.3f} ms | {'/'.join(str(c) for c in counts)} of 50 each |")
    for (length, r), x in zip(rows, xs):
        a = r["all"]
        print(f"    len {length:3d} ({x} on the wire): worst {a['max_us']:9.1f} µs, "
              f"wire {x * WIRE_US[rate]:9.1f} µs, worst - wire {a['max_us'] - x * WIRE_US[rate]:+6.1f} µs, "
              f"p99.99 {a['p9999_us']} µs, kernel {r['system']['kernel']['release']}")
