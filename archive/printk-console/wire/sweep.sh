#!/bin/sh
# Lines for the UART capture, run on the Pi while the analyser records its TX.
# usage: sh sweep.sh          (asks sudo for /dev/kmsg; the tty writes need the dialout group)
# 1. Four lines written straight to the UART (the tty driver's interrupt path).
# 2. The console sweep of section 4: KERN_ERR lines of 25..185 characters to
#    /dev/kmsg, three of each, half a second apart (printk's console path).
set -eu
mk() { t=$(printf "$1" "$2"); while [ ${#t} -lt "$2" ]; do t="${t}y"; done; printf '%s' "$t"; }
for L in 40 200 40 200; do
  printf '%s\r\n' "$(mk 'tty-direct len=%03d ' "$L")" > /dev/ttyAMA10
  sleep 0.3
done
sleep 0.5
sudo sh -c '
for L in 25 65 105 145 185; do
  TXT=$(printf "jp-printk len=%03d " $L); while [ ${#TXT} -lt $L ]; do TXT="${TXT}x"; done
  for i in 1 2 3; do printf "<3>%s\n" "$TXT" > /dev/kmsg; sleep 0.5; done
done'
echo "sweep done $(uname -r) printk=$(tr '\t' ' ' < /proc/sys/kernel/printk)"
