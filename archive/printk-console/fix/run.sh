#!/bin/sh
# A/B test of the brcmfmac patches for raspberrypi/linux#6049, on a non-RT kernel.
#   sudo sh run.sh TAG stock|A|B|C [reg00]
#                                   reload brcmfmac (stock, or A/B/C from updates/),
#                                   connect, then the natural trigger: disconnect
#                                   and scan every 10.8 s for 60 s under jitterprobe.
#                                   reg00: set the world domain ("iw reg set 00")
#                                   after connecting, and IN again at the end
#   sudo sh run.sh cleanup          remove the patched module, reload stock, reconnect
#   sudo sh run.sh selftest         check the trace probes on the running module
#   sudo sh run.sh install          put B.ko in updates/ so the next boot loads it
#   sudo sh run.sh TAG asis         as TAG, with the module the board booted with
# Kprobes on brcmf_fil_iovar_data_set count the chanspec iovars the firmware
# refuses (a patched driver may refuse silently), and one on
# brcmf_setup_wiphybands counts how often the firmware channel list is applied.
set -u
H=$(dirname "$(readlink -f "$0")"); D=$H/results; mkdir -p "$D"   # A.ko, B.ko next to this script
T=/sys/kernel/tracing
U=/lib/modules/$(uname -r)/updates
JP=${JP:-$H/jitterprobe}   # jitterprobe 0.3.1 or later
CH=" 34 38 42 46 144 149 153 157 161 165 "

probe_off() {
  [ -d $T/events/brcmfix ] || return 0
  echo 0 > $T/events/brcmfix/enable
  # return probes are listed with their maxactive, e.g. "r16:brcmfix/iovret"
  grep -E '^[pr][0-9]*:brcmfix/' $T/kprobe_events | sed -E 's/^[pr][0-9]*:([^ ]*).*/-:\1/' |
    while read -r e; do echo "$e" >> $T/kprobe_events; done
}
probe_on() {
  probe_off
  echo 'p:brcmfix/iov brcmfmac:brcmf_fil_iovar_data_set name=+0($arg2):string data=+0($arg3):x32' >> $T/kprobe_events &&
  echo 'r:brcmfix/iovret brcmfmac:brcmf_fil_iovar_data_set ret=$retval:s32' >> $T/kprobe_events &&
  echo 'p:brcmfix/bands brcmfmac:brcmf_setup_wiphybands' >> $T/kprobe_events || { echo "probe setup failed"; tail -3 $T/error_log; exit 1; }
  echo > $T/trace
  echo 1 > $T/events/brcmfix/enable
}
# refused chanspec iovars in a saved trace: pair each return with the last entry of the same task
refused() {
  awk '/ iov: /    { t=$1; n=$0; sub(/.*name="/, "", n); sub(/".*/, "", n); d=$0; sub(/.*data=/, "", d); sub(/ .*/, "", d); last[t]=n; dat[t]=d; next }
       / iovret: / { t=$1; r=$0; sub(/.*ret=/, "", r); if (last[t]=="chanspec" && r+0<0) { c++; u[dat[t]]=1 } last[t]="" }
       END { s=""; for (k in u) s=s k " "; printf "%d [%s]", c, s }' "$1"
}
# which of the ten channels the firmware refuses are enabled in cfg80211
enabled() {
  iw phy | awk -v want="$CH" '/MHz \[[0-9]+\]/ { match($0, /\[[0-9]+\]/); c=substr($0, RSTART+1, RLENGTH-2);
    if (index(want, " " c " ") && $0 !~ /disabled/) printf "%s ", c }'
}
connect() {
  # modprobe returns before the firmware is up and wlan0 exists; wpa_supplicant
  # started before that exits with "No such device"
  i=0; until iw dev wlan0 info > /dev/null 2>&1 || [ $i -ge 30 ]; do sleep 1; i=$((i+1)); done
  sleep 2
  for try in 1 2; do
    systemctl restart netplan-wpa-wlan0.service 2>/dev/null
    i=0; until iw dev wlan0 link 2>/dev/null | grep -q '^Connected' || [ $i -ge 60 ]; do sleep 2; i=$((i+2)); done
    iw dev wlan0 link | grep -q '^Connected' && return 0
    echo "connect try $try failed: $(systemctl is-active netplan-wpa-wlan0.service)"
  done
}
load() {   # stock | A | B | asis (keep the module the board booted with)
  probe_off
  if [ "$1" = asis ]; then
    f=$(modinfo -n brcmfmac)
    echo "module as booted: $f srcversion file=$(modinfo -F srcversion "$f") loaded=$(cat /sys/module/brcmfmac/srcversion)"
    return
  fi
  mkdir -p $U
  if [ "$1" = stock ]; then rm -f $U/brcmfmac.ko; else cp "$H/$1.ko" $U/brcmfmac.ko; fi
  depmod -a
  modprobe -r brcmfmac_wcc brcmfmac || { echo "unload failed"; exit 1; }
  modprobe brcmfmac || { echo "load failed"; exit 1; }
  f=$(modinfo -n brcmfmac)
  echo "module $1: $f srcversion file=$(modinfo -F srcversion "$f") loaded=$(cat /sys/module/brcmfmac/srcversion)"
}
link() { iw dev wlan0 link | head -1; }

case "$1" in
selftest)
  probe_on; wpa_cli -i wlan0 scan > /dev/null; sleep 6
  echo 0 > $T/events/brcmfix/enable; cp $T/trace "$D/selftest.trace"
  echo "events: $(grep -c ' iov: ' "$D/selftest.trace") iov, $(grep -c ' iovret: ' "$D/selftest.trace") iovret; refused chanspec: $(refused "$D/selftest.trace")"
  grep ' iov: ' "$D/selftest.trace" | head -2; grep ' iovret: ' "$D/selftest.trace" | head -1
  probe_off; echo "enabled of the ten: [$(enabled)]"
  exit 0 ;;
install)   # put B in updates/ so the next boot loads it
  mkdir -p $U; cp "$H/B.ko" $U/brcmfmac.ko; depmod -a
  echo "installed: $(modinfo -n brcmfmac) srcversion=$(modinfo -F srcversion "$(modinfo -n brcmfmac)")"
  exit 0 ;;
cleanup)
  load stock; connect
  echo "cleanup: $(link); updates/ now: $(ls $U 2>/dev/null | tr '\n' ' ')"
  exit 0 ;;
esac

TAG=$1; MOD=$2; SCEN=${3:-}
load "$MOD"
if [ "$MOD" = asis ]; then
  i=0; until iw dev wlan0 link 2>/dev/null | grep -q '^Connected' || [ $i -ge 90 ]; do sleep 2; i=$((i+2)); done
else
  connect
fi
echo "$TAG printk=$(cat /proc/sys/kernel/printk | tr '\t' ' ') console=$(cat /proc/consoles | awk '{print $1}' | tr '\n' ' ')"
echo "$TAG before: $(link); enabled of the ten: [$(enabled)]; $(iw reg get | grep -m1 country)"
n() { dmesg | grep -c brcmf_set_channel; }
a=$(n)
probe_on
if [ "$SCEN" = reg00 ]; then
  iw reg set 00; sleep 3
  echo "$TAG after iw reg set 00: $(link); enabled of the ten: [$(enabled)]; $(iw reg get | grep -m1 country)"
fi
wpa_cli -i wlan0 disconnect > /dev/null
sleep 3
$JP --duration 60 --hist-max 20000 \
  --label "Wi-Fi disconnected and scanning every 10.8 s; brcmfmac $MOD ($TAG)" \
  --out "$D/$TAG.json" > "$D/$TAG.log" 2>&1 &
P=$!
k=0; while [ $k -lt 6 ]; do wpa_cli -i wlan0 scan > /dev/null; sleep 10.8; k=$((k+1)); done
wait $P
after=$(enabled)
echo 0 > $T/events/brcmfix/enable; cp $T/trace "$D/$TAG.trace"
b=$(n)
[ "$SCEN" = reg00 ] && { iw reg set IN; sleep 2; }
wpa_cli -i wlan0 reconnect > /dev/null
i=0; until iw dev wlan0 link 2>/dev/null | grep -q '^Connected' || [ $i -ge 60 ]; do sleep 2; i=$((i+2)); done
echo "$TAG RESULT module=$MOD scenario=${SCEN:-natural} error_lines=$((b-a)) refused_chanspec=$(refused "$D/$TAG.trace") setup_wiphybands=$(grep -c ' bands: ' "$D/$TAG.trace") enabled_after=[$after] reconnect=[$(link)]"
probe_off
[ -n "${SUDO_USER:-}" ] && chown -R "$SUDO_USER" "$D"
