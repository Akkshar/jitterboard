#!/bin/sh
# Cross-check jitterprobe against cyclictest on the running kernel.
#   sudo sh xcheck.sh "PHASES" [SECONDS]     PHASES: any of idle stress diag swap offset recheck wifi
# idle, stress: six runs in the order jp ct cta cta ct jp (SECONDS each,
#   default 60), so slow drift such as warming up hits every tool alike.
#   stress runs them all under the same stress-ng load.
#     jp   jitterprobe
#     ct   cyclictest -m -S -p 99 -i 200 -h 20000 -q   (the usual invocation)
#     cta  the same with -A 0: all threads start on one shared deadline, as
#          jitterprobe's do
# diag: cyclictest with its main thread pinned to CPU 3 (ctm), and pinned
#   plus aligned (ctam), in the order ctm ctam ctam ctm, at idle.
# swap: jitterprobe and cyclictest -A 0 under the stress load in the order
#   cta jp jp cta, the reverse of their places in the stress phase, so a
#   difference between the two can be told apart from one between run places.
# offset: cyclictest -A N under the stress load, which starts thread k at
#   k*N us past the shared start, for N = 0 2 5 10 20 50 and back down.
# recheck: jitterprobe and cyclictest -A 0 under the stress load in the
#   order jp cta jp jp cta jp (for jitterprobe 0.3.2, whose threads share
#   one start; set JP to its path).
# wifi: jitterprobe and cyclictest at the same time through the natural
#   trigger of the serial-console stall (wpa_cli disconnect, then a scan every
#   10.8 s), so both measure the same stalls. Needs the stock brcmfmac and an AP.
# Every tool: one thread per CPU, pinned, SCHED_FIFO 99, absolute-deadline
# sleeps every 200 us, mlockall, /dev/cpu_dma_latency held at 0, 1 us bins.
set -u
H=$(dirname "$(readlink -f "$0")")
DUR=${2:-60}
K=$(uname -r | sed -E 's/^[0-9.]+-//; s/\+$//')       # rt-v2, preempt-v2, voluntary-v2
D=${RES:-$H/results}/$K; mkdir -p "$D"
JP=${JP:-$H/jitterprobe}                               # jitterprobe 0.3.1 (recheck: 0.3.2)
CT="cyclictest -m -S -p 99 -i 200 -h 20000 -q"
LOAD="stress-ng --cpu 4 --cpu-load 40 --vm 2 --vm-bytes 128M --sock 1"

temp() { awk '{printf "%.1f", $1/1000}' /sys/class/thermal/thermal_zone0/temp; }
thr() { vcgencmd get_throttled 2>/dev/null | sed 's/.*=//'; }
klines() { dmesg | wc -l; }
brcmf() { dmesg | grep -c brcmf_set_channel; }
link() { iw dev wlan0 link | head -1 | sed -E 's/[0-9a-f]{2}(:[0-9a-f]{2}){5}/AP/'; }   # no BSSID in the files

# cyclictest's own JSON, plus the conditions jitterprobe records for itself.
# Its stdout is the whole histogram; keep only the summary lines.
ct() {   # TAG SECONDS NOTE [extra cyclictest options]
  tag=$1; s=$2; note=$3; shift 3
  t0=$(temp); h0=$(thr); k0=$(klines); b0=$(brcmf)
  $CT "$@" -D "$s" --json="$D/$tag.json" > "$D/$tag.out" 2>&1
  rc=$?
  grep -v -E '^[0-9]{6} ' "$D/$tag.out" > "$D/$tag.log"; rm -f "$D/$tag.out"
  printf '{"tag":"%s","rc":%d,"options":"%s","note":"%s","temp_c_start":%s,"temp_c_end":%s,"pi_throttled_start":"%s","pi_throttled_end":"%s","kernel_log_lines":%d,"brcmf_lines":%d}\n' \
    "$tag" $rc "$*" "$note" "$t0" "$(temp)" "$h0" "$(thr)" $(($(klines)-k0)) $(($(brcmf)-b0)) > "$D/$tag.cond.json"
}
jp() {   # TAG SECONDS LABEL [jitterprobe options]
  tag=$1; s=$2; lab=$3; shift 3
  $JP --duration "$s" --hist-max 20000 --label "$lab" "$@" --out "$D/$tag.json" > "$D/$tag.log" 2>&1
}
loaded() { case $m in stress|swap|offset|recheck) return 0 ;; esac; return 1; }
one() {   # MODE INDEX CONFIG
  m=$1; tag=$m-$2-$3
  lab="cyclictest cross-check: $m, run $2 ($3)"
  if loaded; then
    $LOAD --timeout $((DUR+25))s > "$D/$tag.load.log" 2>&1 &
    L=$!; sleep 15
  fi
  case $3 in
  jp)   if loaded; then jp $tag $DUR "$lab" --load external --load-note "$LOAD"; else jp $tag $DUR "$lab"; fi ;;
  ct)   ct $tag $DUR "$lab" ;;
  cta)  ct $tag $DUR "$lab" -A 0 ;;
  ctm)  ct $tag $DUR "$lab" --mainaffinity=3 ;;
  ctam) ct $tag $DUR "$lab" -A 0 --mainaffinity=3 ;;
  a[0-9]*) ct $tag $DUR "$lab" -A "${3#a}" ;;
  esac
  if loaded; then wait $L; sleep 30; else sleep 20; fi
  echo "$(date -u +%H:%M:%S) $K $tag done, $(temp) C"
}
six() { i=0; for c in jp ct cta cta ct jp; do i=$((i+1)); one $1 $i $c; done; }

wifi() {
  i=0; until iw dev wlan0 link 2>/dev/null | grep -q '^Connected' || [ $i -ge 120 ]; do sleep 2; i=$((i+2)); done
  before=$(link)
  b0=$(brcmf)
  lab="cyclictest cross-check: Wi-Fi disconnected and scanning every 10.8 s, cyclictest running at the same time"
  ct wifi-ct 75 "$lab" &
  C=$!
  jp wifi-jp 75 "$lab" &
  P=$!
  sleep 2
  wpa_cli -i wlan0 disconnect > /dev/null
  sleep 3
  k=0; while [ $k -lt 6 ]; do wpa_cli -i wlan0 scan > /dev/null; sleep 10.8; k=$((k+1)); done
  wait $P; wait $C
  lines=$(($(brcmf)-b0))
  wpa_cli -i wlan0 reconnect > /dev/null
  i=0; until iw dev wlan0 link 2>/dev/null | grep -q '^Connected' || [ $i -ge 90 ]; do sleep 2; i=$((i+2)); done
  printf '{"tag":"wifi","brcmf_lines":%d,"before":"%s","after":"%s"}\n' $lines "$before" "$(link)" > "$D/wifi.cond.json"
  echo "$(date -u +%H:%M:%S) $K wifi done, brcmf lines $lines, $(link)"
}

rm -f "$D/DONE"
for ph in $1; do
  case $ph in
  idle|stress) six $ph ;;
  diag) i=0; for c in ctm ctam ctam ctm; do i=$((i+1)); one diag $i $c; done ;;
  swap) i=0; for c in cta jp jp cta; do i=$((i+1)); one swap $i $c; done ;;
  recheck) i=0; for c in jp cta jp jp cta jp; do i=$((i+1)); one recheck $i $c; done ;;
  offset) i=0; for c in a0 a2 a5 a10 a20 a50 a50 a20 a10 a5 a2 a0; do i=$((i+1)); one offset $i $c; done ;;
  wifi) wifi ;;
  *) echo "unknown phase $ph; phases: idle stress diag swap offset recheck wifi"; exit 2 ;;
  esac
  sleep 30
done
touch "$D/DONE"
[ -n "${SUDO_USER:-}" ] && chown -R "$SUDO_USER" "$(dirname "$D")"
