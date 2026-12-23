#!/bin/sh
# folio-probe runner. Runs ON the tablet, from /home/root/folio-probe/.
#
# The work runs as a transient unit, so an SSH drop does not strand the tablet.
# Inside the unit: stop xochitl, then run the probe. ExecStopPost starts xochitl
# again when the unit ends, however it ends (normal exit, crash, RuntimeMaxSec,
# or the SSH session going away). Nothing is enabled at boot.
#
# Usage: sh run-on-tablet.sh [--seconds N] [--swap-xy] [--invert-x] [--invert-y]
#        [--mode pen|mono|animation|ui|content] [--ab]   (all "$@" pass through)
set -u

DIR=/home/root/folio-probe
BIN="$DIR/folio-probe"
LOG="$DIR/probe.log"
UNIT=folio-probe

model=$(tr -d '\0' < /proc/device-tree/model 2>/dev/null) || model=""
case "$model" in
  "reMarkable 2"*) ;;
  *) echo "refusing: not a reMarkable 2 (model: $model)" >&2; exit 2 ;;
esac

# All checks come before anything is stopped.
if [ ! -x "$BIN" ]; then
  echo "refusing: $BIN is missing or not executable" >&2
  exit 2
fi
SYSTEMCTL=$(command -v systemctl) || { echo "refusing: systemctl not found" >&2; exit 2; }
SYSTEMD_RUN=$(command -v systemd-run) || { echo "refusing: systemd-run not found" >&2; exit 2; }
if "$SYSTEMCTL" is-active --quiet "$UNIT"; then
  echo "refusing: $UNIT is already running" >&2
  exit 2
fi

echo "Manual restore, if the stock UI is ever left down:"
echo "  systemctl start xochitl"

echo "== $(date) folio-probe start: $*" >> "$LOG"

# xochitl.service allows 4 starts in 600 s, then runs its failure handler.
# reset-failed clears that counter, so repeated probe runs cannot trip it.
# RuntimeMaxSec=660 is above the probe's own 600 s clamp.
# sh -c: stop xochitl, then exec the probe with its output in the log.
"$SYSTEMD_RUN" --unit="$UNIT" --collect --wait \
  --property=RuntimeMaxSec=660 \
  --property=TimeoutStopSec=20 \
  --property="ExecStopPost=-$SYSTEMCTL reset-failed xochitl" \
  --property="ExecStopPost=$SYSTEMCTL start xochitl" \
  --setenv=HOME=/home/root \
  --setenv=QT_QUICK_BACKEND=epaper \
  --setenv=QT_QPA_EVDEV_TOUCHSCREEN_PARAMETERS=rotate=180:invertx \
  --setenv=QT_FORCE_STDERR_LOGGING=1 \
  /bin/sh -c 'systemctl stop xochitl || exit 1; log=$1; shift; exec "$@" >>"$log" 2>&1' \
  sh "$LOG" "$BIN" -platform epaper "$@"
rc=$?

# Belt and braces: ExecStopPost should already have done this.
"$SYSTEMCTL" is-active --quiet xochitl || {
  "$SYSTEMCTL" reset-failed xochitl
  "$SYSTEMCTL" start xochitl
}

echo "== $(date) folio-probe end, exit $rc" >> "$LOG"
echo "probe exit $rc; log: $LOG"
echo "stock UI (xochitl): $("$SYSTEMCTL" is-active xochitl)"
exit "$rc"
