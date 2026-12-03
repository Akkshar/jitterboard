# A fix for the brcmfmac error lines

Data and patches for section 8 of
[docs/serial-console-stall.md](../../../docs/serial-console-stall.md).

Raspberry Pi 5, 6.12.105 from `rpi-6.12.y` @ 73b1c78 built with
PREEMPT_VOLUNTARY (`6.12.105-voluntary-v2+`), `console=ttyAMA10,115200`,
`kernel.printk = 4 4 1 7`, brcmfmac with the stock feature flags, jitterprobe
0.3.1 with `--hist-max 20000`. Each run reloads brcmfmac (the stock module, or
a patched one from `/lib/modules/…/updates/`) and connects to the hotspot.
Then it disconnects (`wpa_cli disconnect`) and asks for a scan every 10.8 s
for 60 s while jitterprobe runs.

Kprobes on `brcmf_fil_iovar_data_set` (entry and return) count the
`chanspec` iovars the firmware refused, so a refusal is counted even when the
driver doesn't log it. A kprobe on `brcmf_setup_wiphybands` counts how often
the firmware's channel list was applied.

| Run | brcmfmac | Ten channels after connecting | Refused by the firmware | `brcmf_setup_wiphybands` calls | Error lines | Stalls over 1 ms | Worst wake-up |
|---|---|---|---|---|---|---|---|
| `vol-stock` | stock | enabled | 60 | 0 | 60, all 60 on the console | 60 (median 7.04 ms) | 7,169.7 µs |
| `vol-B` | patch B, reloaded | disabled | 0 | 1 | 0 | 0 | 53.4 µs |
| `vol-B-boot` | patch B, loaded at boot | disabled | 0 | 1 | 0 | 0 | 51.1 µs |
| `vol-A` | patch A, reloaded | enabled | 60 | 0 | 0 | 0 | 50.5 µs |

The probe counts cover the disconnect and the minute of scanning. The
`brcmf_setup_wiphybands` call in the patched runs is the disconnect's
regulatory restore taking the new path. Wi-Fi reconnected after every run.

- `vol-stock.json`: the deployed module.
- `vol-B.json`: patch B, [`0001-…`](0001-wifi-brcmfmac-re-apply-firmware-channels-when-the-co.patch).
  The regulatory notifier applies the firmware channel list again when the
  country is unchanged.
- `vol-B-boot.json`: patch B installed in `updates/` and the board rebooted,
  so the module was loaded at boot rather than reloaded.
- `vol-A.json`: patch A, [`0002-…`](0002-wifi-brcmfmac-log-refused-survey-channels-at-debug-l.patch).
  The refusal is logged at debug level. The firmware still refuses the ten
  channels; the lines just don't reach the log.

The patches are against `rpi-6.12.y` and apply unchanged to `rpi-6.18.y`.
[`mainline/0001-…`](mainline/0001-wifi-brcmfmac-re-apply-firmware-channels-when-the-co.patch)
is patch B for mainline, where the notifier passes `req->alpha2` directly.
It applies to mainline but was only built and tested on `rpi-6.12.y`. All
three pass `checkpatch.pl --strict`. The tested modules were built against
the deployed kernel's own build tree, and a stock module built the same way
had the same code as the deployed one. Patch B's code comment was reworded
after the runs, over the same lines, and it compiles to identical code. The
patches carry no `Signed-off-by:`. That line is the submitter's own
certification ([DCO](https://developercertificate.org/)) and is added when
the patches are sent.

How the channels come back, from a fresh driver load with brcmfmac's TRACE
messages in the kernel log: disabled after `modprobe`; all ten enabled
after connecting, with the notifier logging `Enter: initiator=3, alpha=IN`
(the hotspot's country IE) and then `Country code already set`; the same
again with `initiator=1` on `wpa_cli disconnect`.

`run.sh` is the test script: the reload, the probes, the trigger and the
counts. It expects Ubuntu's `netplan-wpa-wlan0` service, with the patched
modules as `A.ko` and `B.ko` next to it. `node ../analyse.mjs fix` prints the
latency side of the table.
