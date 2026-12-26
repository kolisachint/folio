#!/usr/bin/env bash
# Run Folio on the reMarkable 2 over USB ssh (Mac side): runs
# /home/root/folio/run-on-tablet.sh on the tablet, then reports whether
# xochitl is active and prints the last 20 lines of state/folio.log.
#
#   remarkable/scripts/run.sh [--host 10.11.99.1] [--help] [-- OPTIONS...]
#
# Everything after -- is passed to run-on-tablet.sh, one argument each. The
# exit status is run-on-tablet.sh's (255 if ssh could not connect).
# Starts and stops nothing else, never suspends or reboots the tablet.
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
OPTS=()
while [ $# -gt 0 ]; do
    case "$1" in
        --host)
            [ $# -ge 2 ] || { echo "error: --host needs an address" >&2; exit 2; }
            HOST=$2
            shift 2
            ;;
        -h|--help) usage; exit 0 ;;
        --) shift; while [ $# -gt 0 ]; do OPTS+=("$1"); shift; done ;;
        *) echo "run: unknown argument: $1" >&2; usage >&2; exit 2 ;;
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
REMOTE=/home/root/folio

# Single-quote a value for the remote shell.
sq() { printf "'%s'" "$(printf '%s' "$1" | sed "s/'/'\\\\''/g")"; }

ARGS=""
for o in ${OPTS[@]+"${OPTS[@]}"}; do
    ARGS="$ARGS $(sq "$o")"
done

# Refuse when either Folio unit is live (folio-app runs the same screen).
live=$(rsh 'for u in folio folio-app; do case "$(systemctl is-active $u 2>/dev/null)" in active|activating|deactivating|reloading) echo "$u";; esac; done' || true)
if [ -n "$live" ]; then
    die "refusing: $(echo $live) already live on the tablet; run stop.sh first"
fi

# Not rsh: a run that ends with 255, or a connection lost while the tablet
# sleeps, must not start Folio a second time.
rc=0
ssh "${SSH_OPTS[@]}" "root@$SSH_HOST" "cd $REMOTE && sh run-on-tablet.sh$ARGS" || rc=$?

echo
state=$(rsh 'systemctl is-active xochitl 2>/dev/null || true') || state="unknown"
echo "xochitl: ${state:-unknown}"
echo "last 20 lines of $REMOTE/state/folio.log:"
rsh "tail -n 20 $REMOTE/state/folio.log 2>/dev/null || echo '(no log yet)'" || true
echo "run-on-tablet.sh exit $rc"
exit "$rc"
