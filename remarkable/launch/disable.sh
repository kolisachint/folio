#!/usr/bin/env bash
# Remove the folio-launch watcher from the reMarkable 2, over USB ssh
# (Mac side, in the style of remarkable/scripts/install.sh):
#
#   remarkable/launch/disable.sh [--host 10.11.99.1] [--yes]
#
# Removes exactly what enable.sh added, and nothing else:
#   - disables and stops folio-launch.service (the watcher);
#   - if folio-app.service is running, stops it (its ExecStopPost
#     then brings the stock UI, xochitl, back);
#   - deletes /etc/systemd/system/folio-launch.service,
#     /etc/systemd/system/folio-app.service and
#     /home/root/folio/bin/folio-launch;
#   - daemon-reload, and clears the two units' failed state.
# Books, notes and everything else in /home are untouched. Safe to
# run twice: missing files and inactive units are fine. Shows the
# plan and asks for "yes" (--yes skips) before removing anything.
#
# Note: if the manual transient `folio` unit is running, it is left
# running -- it is not part of what enable.sh installed.

set -euo pipefail

usage() {
    awk 'NR > 1 && /^#/ { sub(/^# ?/, ""); print; next } NR > 1 { exit }' "$0"
}

HOST=10.11.99.1
ASSUME_YES=0
while [ $# -gt 0 ]; do
    case "$1" in
        --host)
            [ $# -ge 2 ] || { echo "error: --host needs an address" >&2; exit 2; }
            HOST=$2
            shift 2
            ;;
        --yes) ASSUME_YES=1; shift ;;
        -h|--help) usage; exit 0 ;;
        *) echo "disable: unknown argument: $1" >&2; usage >&2; exit 2 ;;
    esac
done

die() { echo "error: $*" >&2; exit 1; }

case "$HOST" in
    ''|*[!A-Za-z0-9._-]*) die "host must be a plain address or name: $HOST" ;;
esac

SSH_OPTS=(-i "$HOME/.ssh/remarkable" -o IdentitiesOnly=yes -o BatchMode=yes
          -o ConnectTimeout=6 -o StrictHostKeyChecking=yes)

rsh() { ssh "${SSH_OPTS[@]}" "root@$HOST" "$@"; }

FILES="/home/root/folio/bin/folio-launch /etc/systemd/system/folio-app.service /etc/systemd/system/folio-launch.service"

# --- Preflight (nothing is removed yet) --------------------------------------

model=$(rsh 'tr -d "\000" < /proc/device-tree/model 2>/dev/null') \
    || die "cannot reach root@$HOST over ssh (USB network up? key installed?)"
case "$model" in
    "reMarkable 2"*) echo "model: $model" ;;
    *) die "refusing: not a reMarkable 2 (model: $model)" ;;
esac

watcher=$(rsh 'systemctl is-active folio-launch 2>/dev/null || true')
app=$(rsh 'systemctl is-active folio-app 2>/dev/null || true')
stock=$(rsh 'systemctl is-active xochitl 2>/dev/null || true')
manual=$(rsh 'systemctl is-active folio 2>/dev/null || true')
echo "folio-launch: ${watcher:-unknown}; folio-app: ${app:-unknown}; xochitl: ${stock:-unknown}; folio (manual): ${manual:-unknown}"

cat <<EOF
This will, on root@$HOST:
  1. systemctl disable --now folio-launch.service (if present)
  2. stop folio-app.service if it is running (xochitl then returns
     via its ExecStopPost, unless the manual folio unit is running)
  3. delete exactly these files:
EOF
for f in $FILES; do echo "     $f"; done
cat <<EOF
  4. systemctl daemon-reload and reset-failed for the two units
Books, notes and the rest of /home are not touched. Safe to re-run.
EOF

if [ "$ASSUME_YES" -ne 1 ]; then
    printf 'Type "yes" to continue: '
    read -r reply || reply=""
    [ "$reply" = yes ] || die "aborted; nothing was removed"
fi

# --- Remove, in an order that always leaves a way back to xochitl ------------

rsh 'systemctl disable --now folio-launch.service 2>/dev/null || true'

# Stop folio-app only when it is actually up; its ExecStopPost starts
# xochitl again (conditional on the manual folio unit, by design).
case "$app" in
    active|activating|deactivating|reloading)
        echo "stopping folio-app (stock UI returns via ExecStopPost)"
        rsh 'systemctl stop folio-app.service' || die "stopping folio-app failed; files not removed yet -- check systemctl status folio-app"
        ;;
esac

for f in $FILES; do
    rsh "rm -f -- $f" || die "removing $f failed"
    echo "removed $f"
done

rsh 'systemctl daemon-reload' || die "daemon-reload failed after removal"
rsh 'systemctl reset-failed folio-launch folio-app 2>/dev/null || true'

stock=$(rsh 'systemctl is-active xochitl 2>/dev/null || true')
echo "watcher removed. xochitl now: ${stock:-unknown}; folio (manual): $(rsh 'systemctl is-active folio 2>/dev/null || true')"
case "$stock" in
    active) ;;
    *)
        manual=$(rsh 'systemctl is-active folio 2>/dev/null || true')
        case "$manual" in
            active|activating|deactivating|reloading)
                echo "note: the manual folio unit is running, so xochitl stays down until it ends (its ExecStopPost starts xochitl)."
                ;;
            *)
                echo "warning: xochitl is not active. If nothing else is using the screen, restore it with:"
                echo "  systemctl reset-failed xochitl && systemctl start xochitl"
                ;;
        esac
        ;;
esac
echo "Reinstall any time with: remarkable/launch/enable.sh"
