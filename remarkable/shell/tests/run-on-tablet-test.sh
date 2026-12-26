#!/bin/sh
# Host test for run-on-tablet.sh. Fake systemctl and systemd-run go first on
# PATH; FOLIO_DIR and FOLIO_MODEL_FILE point at a temp tree. Nothing touches a
# real systemd or the tablet. Usage: sh tests/run-on-tablet-test.sh
set -u

here=$(cd "$(dirname "$0")/.." && pwd)
script="$here/run-on-tablet.sh"
fails=0
total=0

# run_case NAME STATES RUN_RC RUN_CREATES [APP_STATE]
#   STATES: the "is-active folio" answers, one per line; the last one repeats.
#   APP_STATE: the "is-active folio-app" answer (default inactive).
run_case() {
  name=$1 states=$2 run_rc=$3 run_creates=$4 app_state=${5:-inactive}
  total=$((total + 1))
  t=$(mktemp -d "${TMPDIR:-/tmp}/folio-test.XXXXXX") || exit 1
  mkdir -p "$t/bin" "$t/fake" "$t/folio/bin"
  printf 'reMarkable 2.0\n' > "$t/model"
  printf '#!/bin/sh\nexit 0\n' > "$t/folio/bin/folio-shell"
  printf '#!/bin/sh\nexit 0\n' > "$t/folio/bin/folio-remarkable"
  chmod +x "$t/folio/bin/folio-shell" "$t/folio/bin/folio-remarkable"
  printf '%s\n' $states > "$t/fake/states"
  case "$name" in
    log-*)
      mkdir -p "$t/folio/state"
      size=1048577
      [ "$name" = log-small ] && size=1048576
      dd if=/dev/zero of="$t/folio/state/folio.log" bs="$size" count=1 2>/dev/null
      echo older > "$t/folio/state/folio.log.1" ;;
  esac

  cat > "$t/bin/systemctl" <<'EOF'
#!/bin/sh
F="$FAKE_DIR"
echo "systemctl $*" >> "$F/calls"
case "$*" in
  "is-active folio")
    first=$(head -n 1 "$F/states")
    if [ "$(wc -l < "$F/states")" -gt 1 ]; then
      tail -n +2 "$F/states" > "$F/states.tmp" && mv "$F/states.tmp" "$F/states"
    fi
    echo "$first"; exit 0 ;;
  "is-active folio-app")
    echo "$FAKE_APP_STATE"; exit 0 ;;
  "is-active xochitl"|"is-active --quiet xochitl")
    echo inactive; exit 3 ;;
  "show -p LoadState --value folio")
    if [ -e "$F/unit_exists" ]; then echo loaded; else echo not-found; fi
    exit 0 ;;
  *) exit 0 ;;
esac
EOF
  cat > "$t/bin/systemd-run" <<'EOF'
#!/bin/sh
echo "systemd-run $*" >> "$FAKE_DIR/calls"
if [ "${FAKE_RUN_CREATES:-0}" = 1 ]; then : > "$FAKE_DIR/unit_exists"; fi
exit "${FAKE_RUN_RC:-0}"
EOF
  chmod +x "$t/bin/systemctl" "$t/bin/systemd-run"
  if [ "$name" = log-mv-fails ]; then
    printf '#!/bin/sh\nexit 1\n' > "$t/bin/mv"
    chmod +x "$t/bin/mv"
  fi

  out=$(FAKE_DIR="$t/fake" FAKE_RUN_RC="$run_rc" FAKE_RUN_CREATES="$run_creates" \
        FOLIO_DIR="$t/folio" FOLIO_MODEL_FILE="$t/model" \
        FAKE_APP_STATE="$app_state" PATH="$t/bin:$PATH" sh "$script" 2>&1)
  rc=$?
  calls=$(cat "$t/fake/calls" 2>/dev/null)
  ok=1
  new_size=$(wc -c 2>/dev/null < "$t/folio/state/folio.log")
  old_size=$(wc -c 2>/dev/null < "$t/folio/state/folio.log.1")
  echo "$name: exit $rc"
  case "$name" in
    plain)
      [ "$rc" -eq "$run_rc" ] || ok=0
      echo "$calls" | grep -q '^systemd-run ' || ok=0
      for opt in --service-type=exec --property=NotifyAccess=main --property=WatchdogSec=60 \
                 --property=RuntimeMaxSec=7200 '--property=ExecStopPost=[^ ]*systemctl start xochitl'; do
        echo "$calls" | grep '^systemd-run ' | grep -q -e "$opt" || ok=0
      done
      echo "$calls" | grep -qx 'systemctl start xochitl' || ok=0
      # Wi-Fi is given back before xochitl starts.
      echo "$calls" | grep '^systemd-run ' \
        | grep -q 'ExecStopPost=-/usr/bin/env timeout 5 /bin/sh [^ ]*/wifi-restore.sh .*start xochitl' || ok=0 ;;
    log-big)
      # renamed over the older copy, a new log begun, and Folio started
      [ "$old_size" -eq 1048577 ] && [ "$new_size" -lt 1000 ] || ok=0
      echo "$calls" | grep -q '^systemd-run ' || ok=0 ;;
    log-small)
      [ "$old_size" -eq 6 ] && [ "$new_size" -gt 1048576 ] || ok=0 ;;
    log-mv-fails)
      [ "$rc" -eq 0 ] && [ "$old_size" -eq 6 ] || ok=0
      echo "$calls" | grep -q '^systemd-run ' || ok=0 ;;
    refuse-activating)
      [ "$rc" -eq 2 ] || ok=0
      echo "$calls" | grep -q '^systemd-run ' && ok=0
      echo "$calls" | grep -q '^systemctl start xochitl' && ok=0 ;;
    deactivating-then-inactive)
      echo "$calls" | grep -qx 'systemctl start xochitl' || ok=0 ;;
    deactivating-forever)
      # Still deactivating after the 25 s wait: the rule is to start xochitl
      # only when the unit is not active, so this must start it.
      echo "$calls" | grep -qx 'systemctl start xochitl' || ok=0 ;;
    run-failed-unit-exists)
      [ "$rc" -eq 1 ] || ok=0
      echo "$calls" | grep -q '^systemctl start xochitl' && ok=0
      echo "$calls" | grep -q '^systemctl reset-failed xochitl' && ok=0 ;;
    run-failed-no-unit)
      [ "$rc" -eq 1 ] || ok=0
      echo "$calls" | grep -qx 'systemctl start xochitl' || ok=0 ;;
    active-after-run)
      echo "$calls" | grep -q '^systemctl start xochitl' && ok=0 ;;
    app-live-refuse-*)
      # folio-app is live: refuse before any stop, run or xochitl start
      [ "$rc" -eq 2 ] || ok=0
      echo "$calls" | grep -q '^systemd-run ' && ok=0
      echo "$calls" | grep -q '^systemctl stop' && ok=0
      echo "$calls" | grep -q '^systemctl start xochitl' && ok=0 ;;
  esac
  if [ "$ok" -eq 1 ]; then
    echo "  pass"
  else
    echo "  FAIL"
    echo "  calls:"; echo "$calls" | sed 's/^/    /'
    echo "  output:"; echo "$out" | sed 's/^/    /'
    fails=$((fails + 1))
  fi
  rm -rf "$t"
}

# plain: unit inactive, run ok, xochitl started once after the run
run_case plain "inactive" 0 0
# log over 1 MB: renamed; at 1 MB: kept; a failed rename does not block
run_case log-big "inactive" 0 0
run_case log-small "inactive" 0 0
run_case log-mv-fails "inactive" 0 0
# activating before the run: refuse, touch nothing
run_case refuse-activating "activating" 0 0
# deactivating: waited on, then xochitl started (the unit is no longer live)
run_case deactivating-then-inactive "inactive deactivating deactivating inactive" 0 0
# deactivating past the 25 s wait is not active: xochitl started
run_case deactivating-forever "inactive deactivating" 0 0
# systemd-run fails because the unit exists: touch nothing
run_case run-failed-unit-exists "inactive" 1 1
# systemd-run fails before the unit is created: restore xochitl
run_case run-failed-no-unit "inactive" 1 0
# unit still active after the run: do not start xochitl
run_case active-after-run "inactive active" 0 0
# folio-app live in any of its live states: refuse, touch nothing
run_case app-live-refuse-active "inactive" 0 0 active
run_case app-live-refuse-activating "inactive" 0 0 activating
run_case app-live-refuse-deactivating "inactive" 0 0 deactivating
run_case app-live-refuse-reloading "inactive" 0 0 reloading

echo "$((total - fails))/$total passed"
[ "$fails" -eq 0 ]
