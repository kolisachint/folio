#!/usr/bin/env bash
# Stop Folio on the reMarkable 2 over USB ssh (Mac side) and bring the stock UI
# back if it did not come up.
#
#   remarkable/scripts/stop.sh [--host 10.11.99.1] [--help]
#
# Stops whichever of folio and folio-app is live, then waits up to 25 s for xochitl to become
# active and reports it. If xochitl is still not active, runs
# `systemctl reset-failed xochitl` and `systemctl start xochitl`, and reports
# again. Exit 0 only when xochitl is active at the end.
# Never suspends, reboots or powers off the tablet.
#
# One ssh connection is shared (ControlMaster) and closed on exit. Connection
# failures are retried up to 3 times; refusals are not.
#
# Needs: ssh. Key: ~/.ssh/remarkable; no passwords.

set -euo pipefail

usage() {
    awk 'NR > 1 && /^#/ { sub(/^# ?/, ""); print; next } NR > 1 { exit }' "$0"
}

HOST=10.11.99.1
while [ $# -gt 0 ]; do
    case "$1" in
        --host)
            [ $# -ge 2 ] || { echo "error: --host needs an address" >&2; exit 2; }
            HOST=$2
            shift 2
            ;;
        -h|--help) usage; exit 0 ;;
        *) echo "stop: unknown argument: $1" >&2; usage >&2; exit 2 ;;
    esac
done

die() { echo "error: $*" >&2; exit 1; }

case "$HOST" in
    ''|*[!A-Za-z0-9._-]*) die "host must be a plain address or name: $HOST" ;;
esac

# shellcheck source=lib-ssh.sh
. "$(dirname "$0")/lib-ssh.sh"
ssh_open "$HOST"
trap ssh_close EXIT
WAIT_SECS=${FOLIO_STOP_WAIT_SECS:-25}

xochitl_active() {
    [ "$(rsh 'systemctl is-active xochitl 2>/dev/null || true')" = active ]
}

# Stop whichever Folio unit is live: the transient folio, or the installed folio-app.
rsh 'for u in folio folio-app; do case "$(systemctl is-active $u 2>/dev/null)" in active|activating|deactivating|reloading) systemctl stop $u || exit 1; echo "stopped $u";; esac; done' \
    || die "cannot stop folio on root@$HOST (is the tablet reachable?)"
echo "folio stopped; waiting up to $WAIT_SECS s for xochitl"

waited=0
while [ "$waited" -lt "$WAIT_SECS" ] && ! xochitl_active; do
    sleep 1
    waited=$((waited + 1))
done

if xochitl_active; then
    echo "xochitl: active"
    exit 0
fi

echo "xochitl: not active after $WAIT_SECS s; restoring the stock UI"
rsh 'systemctl reset-failed xochitl; systemctl start xochitl' || true
if xochitl_active; then
    echo "xochitl: active"
    exit 0
fi
echo "xochitl: still not active; check the tablet" >&2
exit 1
