#!/bin/sh
# folio-shell runner. Runs ON the tablet, from /home/root/folio/.
#
# Layout: bin/folio-shell and bin/folio-remarkable; books/ and state/ are
# created when absent; the log is state/folio.log.
#
# The work runs as a transient unit, so an SSH drop does not strand the tablet.
# Inside the unit: stop xochitl, then run the shell. When the unit ends, however
# it ends (normal exit, crash, RuntimeMaxSec, or the SSH session going away),
# ExecStopPost gives Wi-Fi back (wifi-restore.sh), clears the start counter and
# starts xochitl again.
# Nothing is enabled at boot.
#
# Usage: sh run-on-tablet.sh [--pen-down N] [--pen-up N] [--root DIR]
set -u

# FOLIO_DIR and FOLIO_MODEL_FILE let the host test (tests/) run the script
# with fake paths; on the tablet they are unset.
DIR=${FOLIO_DIR:-/home/root/folio}
MODEL_FILE=${FOLIO_MODEL_FILE:-/proc/device-tree/model}
SHELL_BIN="$DIR/bin/folio-shell"
CORE_BIN="$DIR/bin/folio-remarkable"
LOG="$DIR/state/folio.log"
UNIT=folio
# The installed unit (launch/folio-app.service). Never run alongside $UNIT.
APP_UNIT=folio-app

model=$(tr -d '\0' < "$MODEL_FILE" 2>/dev/null) || model=""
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

# state_of prints the unit state ("inactive", "activating", "active", ...).
# systemctl is-active prints it even when the exit status is non-zero.
state_of() { "$SYSTEMCTL" is-active "$UNIT" 2>/dev/null; }
# app_live: folio-app is starting, running, stopping or reloading.
app_live() {
  case "$("$SYSTEMCTL" is-active "$APP_UNIT" 2>/dev/null)" in
    active|activating|deactivating|reloading) return 0 ;;
  esac
  return 1
}
# unit_loaded: the unit name exists (running, starting, stopping or failed).
unit_loaded() { [ "$("$SYSTEMCTL" show -p LoadState --value "$UNIT" 2>/dev/null)" = loaded ]; }

st=$(state_of)
case "$st" in
  active|activating|deactivating|reloading)
    echo "refusing: $UNIT is already running ($st)" >&2
    exit 2 ;;
esac
if app_live; then
  echo "refusing: $APP_UNIT is live; stop it first (nothing touched)" >&2
  exit 2
fi
if unit_loaded; then
  echo "refusing: unit $UNIT already exists (state $st); nothing touched" >&2
  exit 2
fi

# Last resort: start xochitl again, but only when $UNIT is not live. A
# deactivating unit is given up to 25 s to finish first.
restore_stock() {
  waited=0
  while [ "$(state_of)" = deactivating ] && [ "$waited" -lt 25 ]; do
    sleep 1
    waited=$((waited + 1))
  done
  st=$(state_of)
  case "$st" in
    active|activating|reloading)
      echo "$UNIT is still $st: not starting xochitl" >&2
      return 1 ;;
  esac
  if app_live; then
    echo "$APP_UNIT is live: not starting xochitl" >&2
    return 1
  fi
  if ! "$SYSTEMCTL" is-active --quiet xochitl; then
    "$SYSTEMCTL" reset-failed xochitl
    "$SYSTEMCTL" start xochitl
  fi
}

mkdir -p "$DIR/books" "$DIR/state" || { echo "refusing: cannot create $DIR/books or state" >&2; exit 2; }

echo "Manual restore, if the stock UI is ever left down:"
echo "  systemctl reset-failed xochitl && systemctl start xochitl"

# Keep the log small: over 1 MB it becomes folio.log.1 (one old copy). A failure
# here never blocks the start.
if [ -f "$LOG" ] && [ "$(wc -c < "$LOG" 2>/dev/null)" -gt 1048576 ] 2>/dev/null; then
  mv -f "$LOG" "$LOG.1" || echo "note: could not rename $LOG" >&2
fi

echo "== $(date) folio-shell start: $*" >> "$LOG"

# xochitl.service allows 4 starts in 600 s, then runs its failure handler.
# reset-failed clears that counter before every start, so repeated runs of
# folio cannot trip it.
# RuntimeMaxSec=7200: a limit for these first trials; the owner stops the
# shell well before it.
# WatchdogSec=60: the shell pings every 15 s from its GUI thread; if it hangs,
# systemd kills it and still runs ExecStopPost. Type exec, not notify: a late
# READY=1 must not fail the start (see launch/folio-app.service).
# sh -c: wait until xochitl has been up for 15 s (stopped while still
# starting, it crashes and its failure handler REBOOTS the tablet), stop
# it, then exec the shell with its output in the log. Field 22 of stat is
# the start of xochitl in 1/100 s on the clock of /proc/uptime, which counts
# sleep; systemd's Monotonic times do not, and the wait was skipped after one.
"$SYSTEMD_RUN" --unit="$UNIT" --collect --wait \
  --service-type=exec \
  --property=NotifyAccess=main \
  --property=WatchdogSec=60 \
  --property=LimitCORE=0 \
  --property=RuntimeMaxSec=7200 \
  --property=TimeoutStopSec=20 \
  --property="ExecStopPost=-/usr/bin/env timeout 5 /bin/sh $DIR/wifi-restore.sh" \
  --property="ExecStopPost=-$SYSTEMCTL reset-failed xochitl" \
  --property="ExecStopPost=$SYSTEMCTL start xochitl" \
  --setenv=HOME=/home/root \
  --setenv=QT_QUICK_BACKEND=epaper \
  --setenv=QT_QPA_EVDEV_TOUCHSCREEN_PARAMETERS=rotate=180:invertx \
  --setenv=QT_FORCE_STDERR_LOGGING=1 \
  /bin/sh -c 'i=0; while [ $i -lt 15 ]; do a=$(cut -d" " -f22 "/proc/$(systemctl show -P MainPID xochitl)/stat" 2>/dev/null); u=$(cut -d. -f1 /proc/uptime 2>/dev/null || echo 999); [ $((u - ${a:-0} / 100)) -ge 15 ] && break; sleep 1; i=$((i + 1)); done; systemctl stop xochitl || exit 1; log=$1; shift; exec "$@" >>"$log" 2>&1' \
  sh "$LOG" "$SHELL_BIN" -platform epaper \
     --core "$CORE_BIN" --root "$DIR" "$@"
rc=$?

# systemd-run failed because the unit already exists: another run owns it.
# Touch nothing.
if [ "$rc" -ne 0 ] && unit_loaded; then
  echo "== $(date) folio-shell: $UNIT already exists, nothing touched, exit $rc" >> "$LOG"
  echo "folio-shell: $UNIT already exists; nothing touched (exit $rc)" >&2
  exit "$rc"
fi

# Belt and braces: ExecStopPost should already have done this.
restore_stock

echo "== $(date) folio-shell end, exit $rc" >> "$LOG"
echo "folio-shell exit $rc; log: $LOG"
echo "stock UI (xochitl): $("$SYSTEMCTL" is-active xochitl)"
exit "$rc"
