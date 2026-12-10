"""Measure a 115200 8N1 UART line from a sigrok VCD capture: bit time, character
period, gaps between characters, wire time per line against its length, and (when
the lines carry printk timestamps) the analyser's clock against the Pi's.

usage: python uart_wire.py CAPTURE.vcd [CHANNEL] [--baud NOMINAL]
CHANNEL defaults to the channel with the most level changes; NOMINAL to 115200.
"""
import bisect
import re
import statistics as st
import sys

NOMINAL_BAUD = 115200
NOMINAL_T = 1 / NOMINAL_BAUD
LINE_GAP_S = 2e-3  # idle longer than this ends a line
UNITS = {"s": 1, "ms": 1e-3, "us": 1e-6, "ns": 1e-9, "ps": 1e-12}


def parse_vcd(path):
    """{channel name: [(time_s, value), ...]} from a sigrok VCD file."""
    ids, timescale, t, edges = {}, None, 0, {}
    with open(path, encoding="ascii", errors="replace") as f:
        tokens = f.read().split()
    i = 0
    while i < len(tokens):
        tok = tokens[i]
        if tok == "$timescale":
            j = tokens.index("$end", i)
            spec = "".join(tokens[i + 1:j])
            num = "".join(c for c in spec if c.isdigit()) or "1"
            timescale = int(num) * UNITS[spec[len(num):]]
            i = j
        elif tok == "$var":
            ids[tokens[i + 3]] = tokens[i + 4]
            i += 5
            continue
        elif tok.startswith("#"):
            t = int(tok[1:]) * timescale
        elif tok[0] in "01" and tok[1:] in ids:
            edges.setdefault(ids[tok[1:]], []).append((t, int(tok[0])))
        i += 1
    return edges


def changes(series):
    out, last = [], None
    for t, v in series:
        if v != last:
            out.append((t, v))
            last = v
    return out


def fit(xs, ys):
    mx, my = st.mean(xs), st.mean(ys)
    sxx = sum((x - mx) ** 2 for x in xs)
    slope = sum((x - mx) * (y - my) for x, y in zip(xs, ys)) / sxx
    icpt = my - slope * mx
    ss = sum((y - icpt - slope * x) ** 2 for x, y in zip(xs, ys))
    tot = sum((y - my) ** 2 for y in ys)
    return slope, icpt, 1 - ss / tot, (ss / max(len(xs) - 2, 1) / sxx) ** 0.5


def decode(ch):
    times = [t for t, _ in ch]
    vals = [v for _, v in ch]

    def level(t):
        return vals[max(bisect.bisect_right(times, t) - 1, 0)]

    falls = [t for t, v in ch if v == 0]
    chars, i = [], 0
    while i < len(falls):
        t0 = falls[i]
        if level(t0 + 0.5 * NOMINAL_T) != 0:  # a glitch, not a start bit
            i += 1
            continue
        byte = sum(level(t0 + (k + 1.5) * NOMINAL_T) << k for k in range(8))
        stop_ok = level(t0 + 9.5 * NOMINAL_T) == 1
        j, inner = i + 1, []
        while j < len(falls) and falls[j] < t0 + 9.5 * NOMINAL_T:
            inner.append(falls[j] - t0)
            j += 1
        chars.append((t0, byte, inner, stop_ok))
        i = j
    return chars


def main(path, chan=None, baud=115200):
    global NOMINAL_BAUD, NOMINAL_T
    NOMINAL_BAUD, NOMINAL_T = baud, 1 / baud
    edges = {c: changes(s) for c, s in parse_vcd(path).items()}
    if chan is None:
        chan = max(edges, key=lambda c: len(edges[c]))
    print(f"{path}: channel {chan}, {len(edges[chan])} level changes")
    chars = decode(edges[chan])

    # Bit time: falling edges inside a character are a whole number of bits after
    # its start edge. Same-polarity edges, so rise/fall threshold skew cancels.
    num = den = 0.0
    n_edges = 0
    for _, _, inner, _ in chars:
        for dt in inner:
            k = round(dt / NOMINAL_T)
            num, den, n_edges = num + k * dt, den + k * k, n_edges + 1
    bit = num / den

    lines, cur = [], []
    for c in chars:
        if cur and c[0] - cur[-1][0] > LINE_GAP_S:
            lines.append(cur)
            cur = []
        cur.append(c)
    lines.append(cur)
    periods = sorted(b[0] - a[0] for ln in lines for a, b in zip(ln, ln[1:]))

    print(f"characters: {len(chars)} in {len(lines)} lines, "
          f"stop-bit errors {sum(1 for c in chars if not c[3])}")
    print(f"bit time: {bit * 1e6:.4f} us = {1 / bit:,.0f} baud "
          f"({(1 / bit / NOMINAL_BAUD - 1) * 100:+.3f} % against {NOMINAL_BAUD}), from {n_edges} edges")
    print(f"character period, start bit to start bit: median {st.median(periods) * 1e6:.3f} us "
          f"= {st.median(periods) / bit:.3f} bits, range {periods[0] * 1e6:.2f}-{periods[-1] * 1e6:.2f} us, "
          f"longer than 10.5 bits: {sum(1 for p in periods if p > 10.5 * bit)}")
    print(f"mean gap after the stop bit: {(st.mean(periods) - 10 * bit) * 1e6:+.3f} us")

    rows = []
    print("\nline  chars  wire ms   us/char  text")
    for n, ln in enumerate(lines):
        text = bytes(c[1] for c in ln)
        dur = ln[-1][0] + 10 * bit - ln[0][0]
        rows.append((len(ln), dur, text, ln[0][0]))
        shown = text.decode("ascii", "replace").replace("\r", "\\r").replace("\n", "\\n")
        if len(shown) > 60:
            shown = shown[:40] + "..." + shown[-15:]
        print(f"{n:4d}  {len(ln):5d}  {dur * 1e3:7.3f}  {dur / len(ln) * 1e6:8.3f}  {shown}")
    s, c, r2, se = fit([r[0] for r in rows], [r[1] for r in rows])
    print(f"\nwire time = {s * 1e6:.3f} us/char (+/- {se * 1e6:.3f}) x chars + {c * 1e6:.1f} us, "
          f"R^2 {r2:.6f}; {NOMINAL_BAUD} 8N1 = {10e6 / NOMINAL_BAUD:.3f} us/char")

    # Analyser clock against the Pi's: printk timestamps vs the lines' start edges.
    pts = []
    for _, _, text, t in rows:
        m = re.match(rb"\[\s*(\d+\.\d+)\]", text)
        if m:
            pts.append((float(m.group(1)), t))
    ppm = ppm_se = None
    if len(pts) >= 3 and len({p for p, _ in pts}) > 1:
        b, _, _, se = fit([p for p, _ in pts], [a for _, a in pts])
        ppm, ppm_se = (b - 1) * 1e6, se * 1e6
        print(f"analyser vs Pi clock, {len(pts)} printk timestamps over "
              f"{pts[-1][0] - pts[0][0]:.1f} s: {(b - 1) * 1e6:+.0f} +/- {se * 1e6:.0f} ppm "
              f"(console output lags its timestamp by a varying amount)")

    return {"bit": bit, "ppm": ppm, "ppm_se": ppm_se, "rows": rows, "chars": len(chars)}


if __name__ == "__main__":
    args = sys.argv[1:]
    baud = 115200
    if "--baud" in args:
        i = args.index("--baud")
        baud = int(args[i + 1])
        del args[i:i + 2]
    main(args[0], args[1] if len(args) > 1 else None, baud)
