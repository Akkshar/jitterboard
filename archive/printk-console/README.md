# printk to a serial console

Data for [docs/serial-console-stall.md](../../docs/serial-console-stall.md).
Raspberry Pi 5, 6.12.105 (three preemption models), `console=ttyAMA10,115200`,
`kernel.printk = 4 4 1 7`, jitterprobe 0.3.0 with `--hist-max 20000`.

- `<kernel>-base.json`: one minute, nothing written.
- `<kernel>-lenN.json`: one minute; from t = 5 s, one `KERN_ERR` line of N
  characters written to `/dev/kmsg` each second (50 lines).
- `preempt-len65-lvl3.json`: as `len65`, with the console log level at 3
  (`dmesg -n 3`) so the lines reach the kernel log but not the console.
- `wifi/<kernel>-wifi.json`: the real trigger. After `iw reg set 00; iw reg set IN`
  re-enabled ten channels the Wi-Fi firmware refuses, wpa_supplicant's scans
  made brcmfmac log 10 `brcmf_set_channel … fail` errors every 10.8 s.
- `wifi/preempt-wifi-lvl3.json`: the same, console log level 3.
- `wifi/preempt-wifi-trace.json`: the same, with `--trace-stall 3000`; its
  `stall_trace` names the log line behind the stall.

- `workaround/preempt-disconnect-stock.json`: the natural trigger, no `iw`
  tricks. `wpa_cli disconnect` (the kernel then resets the regulatory
  domain), a scan every 10.8 s for 60 s, stock driver: 60 error lines.
- `workaround/preempt-disconnect-no-dump-obss.json`: the same after
  reloading brcmfmac with `feature_disable=0x200000` (DUMP_OBSS only, the
  survey dump): 0 error lines.
- `fix/`: two brcmfmac patches and their A/B runs on the voluntary kernel.
  Patch B keeps the ten channels disabled (0 refusals, 0 error lines, worst
  53 µs, against 60 lines and 7,170 µs for the stock driver). See
  [fix/README.md](fix/README.md).
- `wire/`: the UART's transmit line on a logic analyser during the same
  sweep (2026-12-10). The UART runs 0.5% slow, 87.281 µs per character, which
  is why the sweep's slope is not 86.8 µs. See [wire/README.md](wire/README.md).
- `baud/`: the same runs and wire captures at six console rates, 115200 to
  2000000, on the PREEMPT kernel. The stall shrinks with the wire time, and
  every rate runs off the same 44.000 MHz clock. See [baud/README.md](baud/README.md).

`node analyse.mjs` prints the summary table and the line-length fit;
`node analyse.mjs wifi` the Wi-Fi runs. The run label in each file says what
was written.
