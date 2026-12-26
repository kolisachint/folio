#!/usr/bin/env bash
# Remove the folio-launch watcher from the reMarkable 2, over USB ssh
# (Mac side, in the style of remarkable/scripts/install.sh):
#
#   remarkable/launch/disable.sh [--host 10.11.99.1] [--yes]
#
# Removes exactly what enable.sh added, and nothing else:
#   - disables and stops folio-launch.service (the watcher);
#   - if folio-app.service is then live, stops it (its ExecStopPost
#     brings the stock UI, xochitl, back) and waits up to 25 s for
#     xochitl to be active; if it is not, nothing is deleted;
#   - deletes /etc/systemd/system/folio-launch.service,
#     /etc/systemd/system/folio-app.service and
#     /home/root/folio/bin/folio-launch;
#   - daemon-reload, and clears the two units' failed state.
# Books, notes and everything else in /home are untouched (wifi-restore.sh
# stays: run-on-tablet.sh uses it too). Safe to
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

# Overridden only by the tests.
WAIT_SECS=${FOLIO_STOP_WAIT_SECS:-25}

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
  2. stop folio-app.service if it is live by then, and wait until
     xochitl is active (unless the manual folio unit is running)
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

# Read the states again: the ones above are from before the prompt, and a
# hold may have started Folio since. With the watcher stopped nothing can
# start folio-app behind our back now.
state_of() { rsh "systemctl is-active $1 2>/dev/null || true"; }
is_live() {
    case "$1" in active|activating|deactivating|reloading) return 0 ;; esac
    return 1
}
watcher=$(state_of folio-launch) || die "cannot read the state of folio-launch; no files removed"
if is_live "$watcher"; then die "folio-launch is still $watcher; no files removed"; fi
app=$(state_of folio-app) || die "cannot read the state of folio-app; no files removed"
[ -n "$app" ] || die "cannot read the state of folio-app; no files removed"

# Its ExecStopPost starts xochitl again (unless the manual folio unit
# runs, by design). The unit file must stay until that has happened.
if is_live "$app"; then
    echo "folio-app is $app: stopping it (stock UI returns via ExecStopPost)"
    rsh 'systemctl stop folio-app.service' || die "stopping folio-app failed; files not removed yet -- check systemctl status folio-app"
    waited=0
    while :; do
        app=$(state_of folio-app) || die "lost the tablet while waiting for xochitl; no files removed"
        stock=$(state_of xochitl) || die "lost the tablet while waiting for xochitl; no files removed"
        manual=$(state_of folio) || die "lost the tablet while waiting for xochitl; no files removed"
        if ! is_live "$app"; then
            if [ "$stock" = active ] || is_live "$manual"; then break; fi
        fi
        [ "$waited" -lt "$WAIT_SECS" ] || die "after ${waited} s folio-app is '$app' and xochitl is '$stock'; no files removed. Restore the stock UI on the tablet with: systemctl reset-failed xochitl && systemctl start xochitl"
        sleep 1
        waited=$((waited + 1))
    done
fi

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
echo "Reinstall any time with: bash $(dirname "$0")/enable.sh"
