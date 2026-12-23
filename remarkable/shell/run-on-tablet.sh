#!/bin/sh
# folio-shell runner. Runs ON the tablet, from /home/root/folio/.
#
# Layout: bin/folio-shell and bin/folio-remarkable; books/ and state/ are
# created when absent; the log is state/folio.log.
#
# The work runs as a transient unit, so an SSH drop does not strand the tablet.
# Inside the unit: stop xochitl, then run the shell. ExecStopPost clears the
# start counter and starts xochitl again when the unit ends, however it ends
# (normal exit, crash, RuntimeMaxSec, or the SSH session going away).
# Nothing is enabled at boot.
#
# Usage: sh run-on-tablet.sh [--pen-down N] [--pen-up N] [--root DIR]
set -u

DIR=/home/root/folio
SHELL_BIN="$DIR/bin/folio-shell"
CORE_BIN="$DIR/bin/folio-remarkable"
LOG="$DIR/state/folio.log"
UNIT=folio

model=$(tr -d '\0' < /proc/device-tree/model 2>/dev/null) || model=""
case "$model" in
  "reMarkable 2"*) ;;
  *) echo "refusing: not a reMarkable 2 (model: $model)" >&2; exit 2 ;;
esac

# All checks come before anything is stopped.
if [ ! -x "$SHELL_BIN" ]; then
  echo "refusing: $SHELL_BIN is missing or not executable" >&2
  exit 2
fi
if [ ! -x "$CORE_BIN" ]; then
  echo "refusing: $CORE_BIN is missing or not executable" >&2
  exit 2
fi
SYSTEMCTL=$(command -v systemctl) || { echo "refusing: systemctl not found" >&2; exit 2; }
SYSTEMD_RUN=$(command -v systemd-run) || { echo "refusing: systemd-run not found" >&2; exit 2; }
if "$SYSTEMCTL" is-active --quiet "$UNIT"; then
  echo "refusing: $UNIT is already running" >&2
  exit 2
fi

mkdir -p "$DIR/books" "$DIR/state" || { echo "refusing: cannot create $DIR/books or state" >&2; exit 2; }

echo "Manual restore, if the stock UI is ever left down:"
echo "  systemctl reset-failed xochitl && systemctl start xochitl"

echo "== $(date) folio-shell start: $*" >> "$LOG"

# xochitl.service allows 4 starts in 600 s, then runs its failure handler.
# reset-failed clears that counter before every start, so repeated runs of
# folio cannot trip it.
# RuntimeMaxSec=7200: a limit for these first trials; the owner stops the
# shell well before it.
# sh -c: stop xochitl, then exec the shell with its output in the log.
"$SYSTEMD_RUN" --unit="$UNIT" --collect --wait \
  --property=RuntimeMaxSec=7200 \
  --property=TimeoutStopSec=20 \
  --property="ExecStopPost=-$SYSTEMCTL reset-failed xochitl" \
  --property="ExecStopPost=$SYSTEMCTL start xochitl" \
  --setenv=HOME=/home/root \
  --setenv=QT_QUICK_BACKEND=epaper \
  --setenv=QT_QPA_EVDEV_TOUCHSCREEN_PARAMETERS=rotate=180:invertx \
  --setenv=QT_FORCE_STDERR_LOGGING=1 \
  /bin/sh -c 'systemctl stop xochitl || exit 1; log=$1; shift; exec "$@" >>"$log" 2>&1' \
  sh "$LOG" "$SHELL_BIN" -platform epaper \
     --core "$CORE_BIN" --root "$DIR" "$@"
rc=$?

# Belt and braces: ExecStopPost should already have done this.
"$SYSTEMCTL" is-active --quiet xochitl || {
  "$SYSTEMCTL" reset-failed xochitl
  "$SYSTEMCTL" start xochitl
}

echo "== $(date) folio-shell end, exit $rc" >> "$LOG"
echo "folio-shell exit $rc; log: $LOG"
echo "stock UI (xochitl): $("$SYSTEMCTL" is-active xochitl)"
exit "$rc"
