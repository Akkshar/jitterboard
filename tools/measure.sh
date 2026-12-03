#!/bin/sh
# Measure this Linux machine for jitterboard.
#
#   curl -fsSLO https://raw.githubusercontent.com/Akkshar/jitterboard/main/tools/measure.sh
#   sh measure.sh                 # 5 min idle + 5 min mixed load, about 12 minutes
#   sh measure.sh --modes         # also each preemption mode of a PREEMPT_DYNAMIC kernel
#   sh measure.sh --modes "voluntary full" --label "fans on max"
#
# Downloads the latest jitterprobe release, checks it against SHA256SUMS and
# runs it with sudo. CURL_FLAGS=-4 forces IPv4 for the downloads (for
# networks whose IPv6/NAT64 route doesn't work). Results land in ./jitterboard-results/. Options after
# the script's own are passed to jitterprobe.
#
# --modes [LIST]: most distribution kernels (Ubuntu, Fedora, Arch, Debian 13)
# are built with PREEMPT_DYNAMIC, which picks the preemption model at boot and
# can change it at runtime through /sys/kernel/debug/sched/preempt. With
# --modes the script measures idle and mixed load in each mode (default: every
# mode the kernel offers except "none"), then puts the original mode back. No
# reboot is needed; jitterprobe records the mode in every result.
set -eu

modes=""
if [ "${1:-}" = "--modes" ]; then
  shift
  case "${1:-}" in -*|"") modes=all ;; *) modes=$1; shift ;; esac
fi

say() { printf '\n== %s\n' "$*"; }
die() { printf 'measure.sh: %s\n' "$*" >&2; exit 1; }

[ "$(uname -s)" = Linux ] || die "jitterprobe runs on Linux only"
case "$(uname -m)" in
  aarch64|arm64) arch=aarch64 ;;
  x86_64|amd64) arch=x86_64 ;;
  *) die "no jitterprobe build for $(uname -m) yet" ;;
esac
for t in curl sha256sum sudo; do command -v $t >/dev/null || die "needs $t"; done

# Laptops: battery power changes the numbers (deeper idle states, lower clocks).
for s in /sys/class/power_supply/*; do
  [ "$(cat "$s/type" 2>/dev/null)" = Mains ] || continue
  if [ "$(cat "$s/online" 2>/dev/null)" = 0 ]; then
    echo "Running on battery. Plug in the charger for numbers comparable with other machines."
    printf 'Continue anyway? [y/N] '; read -r a; [ "$a" = y ] || exit 1
  fi
done

dir=$PWD/jitterboard-results
mkdir -p "$dir"; cd "$dir"
url=https://github.com/Akkshar/jitterboard/releases/latest/download
bin=jitterprobe-$arch
say "Downloading $bin"
# shellcheck disable=SC2086 # CURL_FLAGS is meant to split into options
curl ${CURL_FLAGS:-} -fsSLO "$url/$bin"
# shellcheck disable=SC2086
curl ${CURL_FLAGS:-} -fsSLO "$url/SHA256SUMS"
sha256sum -c --ignore-missing SHA256SUMS
chmod +x "$bin"
./"$bin" --version

sudo -v   # ask for the password once, up front

ctl=/sys/kernel/debug/sched/preempt
orig=""
if [ -n "$modes" ]; then
  sudo test -e $ctl || sudo mount -t debugfs none /sys/kernel/debug 2>/dev/null || true
  sudo test -e $ctl || die "--modes needs a PREEMPT_DYNAMIC kernel ($ctl not found)"
  offered=$(sudo cat $ctl)                      # e.g. "none (voluntary) full lazy"
  orig=$(echo "$offered" | sed -n 's/.*(\([a-z]*\)).*/\1/p')
  if [ "$modes" = all ]; then
    modes=$(echo "$offered" | tr -d '()' | tr ' ' '\n' | grep -vx none | tr '\n' ' ')
  fi
  for m in $modes; do
    echo "$offered" | tr -d '()' | tr ' ' '\n' | grep -qx "$m" || die "this kernel has no '$m' mode (offers: $offered)"
  done
  trap 'echo "$orig" | sudo tee $ctl >/dev/null; echo "preemption mode back to $orig"' EXIT
  echo "Preemption mode now: $orig. Will measure: $modes"
fi

pair() {   # MODE [jitterprobe options]: idle, a minute to cool down, mixed load
  m=$1; shift
  lbl="measure.sh${m:+; preemption mode set to $m at runtime}"
  say "Idle, 5 minutes${m:+ ($m)}. Leave the machine alone."
  sudo ./"$bin" --label "$lbl" "$@"
  say "Cooling down for 60 s"
  sleep 60
  say "Mixed load, 5 minutes${m:+ ($m)}"
  sudo ./"$bin" --load mixed --label "$lbl" "$@"
}

if [ -z "$modes" ]; then
  pair "" "$@"
else
  first=1
  for m in $modes; do
    [ $first = 1 ] || { say "Cooling down for 60 s"; sleep 60; }
    first=0
    echo "$m" | sudo tee $ctl >/dev/null
    pair "$m" "$@"
  done
fi

sudo chown -R "$(id -u):$(id -g)" "$dir"
say "Done. Results:"
ls -1 "$dir"/jp-*.json
cat <<EOF

Compare them: drop the files on https://akkshar.github.io/jitterboard/
Put them on the board: https://github.com/Akkshar/jitterboard/issues/new?template=submit-result.yml
EOF
