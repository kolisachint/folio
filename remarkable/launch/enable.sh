#!/usr/bin/env bash
# Install the folio-launch watcher on the reMarkable 2, over USB ssh
# (Mac side, in the style of remarkable/scripts/install.sh):
#
#   remarkable/launch/enable.sh [--host 10.11.99.1] [--bin PATH] [--yes]
#
# Copies folio-launch to /home/root/folio/bin, wifi-restore.sh to
# /home/root/folio and folio-app.service +
# folio-launch.service to /etc/systemd/system, enables and starts the
# watcher (folio-app itself is never enabled: it stops xochitl, so it
# must only ever be started on demand by the watcher). Shows the plan
# and asks for "yes" before writing anything.
#
# The binary is bin/folio-launch beside this script (a downloaded
# release kit), or target/remarkable-kit/bin/folio-launch in the repo
# (see fetch-build.sh); --bin overrides it. Safe to run twice: files are replaced
# (each is sha256-compared on the tablet before being renamed into
# place) and enable/start are idempotent.
#
# Root partition and OS updates: the units live on the root partition
# (/etc), which has ~20 MB free and is REPLACED by OS updates. An OS
# update removes the units (and the enable symlink); books and notes
# in /home stay. After an OS update, run this script again. Whether
# /etc changes survive a reboot depends on the device's overlay
# setup, which this script probes (a write/readback plus the /etc
# mount line) but cannot prove without a reboot: after enabling,
# reboot once and check `systemctl is-enabled folio-launch` and that
# the units are still in /etc/systemd/system. If they are gone, the
# watcher is simply not installed -- xochitl and Folio are unaffected.
#
# Nothing here touches power: no suspend, reboot or poweroff, and
# xochitl is never started or stopped by this script.

set -euo pipefail

usage() {
    awk 'NR > 1 && /^#/ { sub(/^# ?/, ""); print; next } NR > 1 { exit }' "$0"
}

HOST=10.11.99.1
BIN_ARG=""
ASSUME_YES=0
while [ $# -gt 0 ]; do
    case "$1" in
        --host)
            [ $# -ge 2 ] || { echo "error: --host needs an address" >&2; exit 2; }
            HOST=$2
            shift 2
            ;;
        --bin)
            [ $# -ge 2 ] || { echo "error: --bin needs a path" >&2; exit 2; }
            BIN_ARG=$2
            shift 2
            ;;
        --yes) ASSUME_YES=1; shift ;;
        -h|--help) usage; exit 0 ;;
        *) echo "enable: unknown argument: $1" >&2; usage >&2; exit 2 ;;
    esac
done

die() { echo "error: $*" >&2; exit 1; }

case "$HOST" in
    ''|*[!A-Za-z0-9._-]*) die "host must be a plain address or name: $HOST" ;;
esac

SSH_OPTS=(-i "$HOME/.ssh/remarkable" -o IdentitiesOnly=yes -o BatchMode=yes
          -o ConnectTimeout=6 -o StrictHostKeyChecking=yes)
REMOTE_DIR=/home/root/folio
REMOTE_BIN_DIR=$REMOTE_DIR/bin
REMOTE_UNIT_DIR=/etc/systemd/system

rsh() { ssh "${SSH_OPTS[@]}" "root@$HOST" "$@"; }

sha256() {
    if command -v shasum >/dev/null 2>&1; then
        shasum -a 256 "$1" | awk '{ print $1 }'
    else
        sha256sum "$1" | awk '{ print $1 }'
    fi
}

SCRIPT_DIR=$(cd "$(dirname "$0")" && pwd -P)
ROOT=$(cd "$SCRIPT_DIR/../.." && pwd -P)
UNIT_APP="$SCRIPT_DIR/folio-app.service"
UNIT_LAUNCH="$SCRIPT_DIR/folio-launch.service"
# The units run it; it lies beside this script, in the repo and in a kit.
RESTORE="$SCRIPT_DIR/wifi-restore.sh"

[ -f "$UNIT_APP" ] || die "no unit at $UNIT_APP"
[ -f "$UNIT_LAUNCH" ] || die "no unit at $UNIT_LAUNCH"
[ -f "$RESTORE" ] || die "no script at $RESTORE"
grep -q 'folio-shell' "$UNIT_APP" || die "$UNIT_APP does not run folio-shell; refusing"
grep -q 'folio-launch' "$UNIT_LAUNCH" || die "$UNIT_LAUNCH does not run folio-launch; refusing"

BIN=$BIN_ARG
[ -z "$BIN" ] && BIN=${FOLIO_LAUNCH_BIN:-}
if [ -z "$BIN" ]; then
    for cand in "$SCRIPT_DIR/bin/folio-launch" \
                "$ROOT/target/remarkable-kit/bin/folio-launch" \
                "$ROOT/target/remarkable-kit/folio-launch" \
                "$ROOT/target/folio-launch/folio-launch"; do
        if [ -f "$cand" ]; then BIN=$cand; break; fi
    done
fi
[ -n "$BIN" ] && [ -f "$BIN" ] || die "no folio-launch binary found; fetch the folio-core-rm2 artifact (remarkable/scripts/fetch-build.sh) or pass --bin PATH"
[ -s "$BIN" ] || die "$BIN is empty"
BIN_SHA=$(sha256 "$BIN")
BIN_KB=$(( ($(wc -c < "$BIN") + 1023) / 1024 ))
echo "binary: $BIN ($BIN_KB KB, sha256 $BIN_SHA)"

# --- Preflight on the tablet (nothing is written yet) ------------------------

model=$(rsh 'tr -d "\000" < /proc/device-tree/model 2>/dev/null') \
    || die "cannot reach root@$HOST over ssh (USB network up? key installed?)"
case "$model" in
    "reMarkable 2"*) echo "model: $model" ;;
    *) die "refusing: not a reMarkable 2 (model: $model)" ;;
esac

free_kb=$(rsh 'df -Pk /home | tail -n 1' | awk '{ print $4 }')
case "$free_kb" in
    ''|*[!0-9]*) die "could not read free space on /home" ;;
esac
# Binary plus slack, on /home (the units are tiny and land on /).
[ "$free_kb" -ge $((BIN_KB * 2 + 10240)) ] \
    || die "refusing: /home has ${free_kb} KB free, need at least $((BIN_KB * 2 + 10240)) KB"
echo "free on /home: ${free_kb} KB"

for unit in folio folio-app folio-launch xochitl; do
    echo "$unit: $(rsh "systemctl is-active $unit 2>/dev/null || true")"
done

# --- Show the plan, then ask -------------------------------------------------

cat <<EOF
This will, on root@$HOST:
  1. copy $BIN
     -> $REMOTE_BIN_DIR/folio-launch (sha256 checked on the tablet)
     and wifi-restore.sh -> $REMOTE_DIR/
  2. copy folio-app.service and folio-launch.service
     -> $REMOTE_UNIT_DIR/ (from $SCRIPT_DIR)
  3. systemctl daemon-reload
  4. systemctl enable folio-launch.service   (NOT folio-app)
  5. systemctl start folio-launch.service    (the watcher)
It will not start or stop xochitl or Folio, and it will not enable
anything at boot except the watcher. Re-running it is safe.
An OS update later removes the units from /etc; run this again then.
EOF

if [ "$ASSUME_YES" -ne 1 ]; then
    printf 'Type "yes" to continue: '
    read -r reply || reply=""
    [ "$reply" = yes ] || die "aborted; nothing was written"
fi

PID=$$
RENAMED=0
TMP_FILES="$REMOTE_BIN_DIR/folio-launch.new-$PID $REMOTE_DIR/wifi-restore.sh.new-$PID $REMOTE_UNIT_DIR/folio-app.service.new-$PID $REMOTE_UNIT_DIR/folio-launch.service.new-$PID"
cleanup() {
    if [ "$RENAMED" -eq 0 ]; then
        for f in $TMP_FILES; do
            rsh "rm -f -- $f" >/dev/null 2>&1 || true
        done
        echo "nothing renamed; temporary files removed" >&2
    fi
}
trap cleanup EXIT

# --- Probe /etc first: a tmpfs /etc would lose the units at reboot ----------

etc_mount=$(rsh 'grep " /etc " /proc/mounts 2>/dev/null || true')
if [ -n "$etc_mount" ]; then
    echo "/etc mount: $etc_mount"
    etc_fstype=$(printf '%s\n' "$etc_mount" | awk '$2 == "/etc" { print $3; exit }')
    [ "$etc_fstype" != tmpfs ] || die "refusing: /etc is a tmpfs mount and would not survive a reboot, so the units would vanish; nothing installed"
fi
probe="$REMOTE_UNIT_DIR/.folio-launch-probe-$PID"
rsh "printf 'folio-launch-probe-$PID' > $probe && sync" || die "cannot write a probe file to $REMOTE_UNIT_DIR; nothing installed"
probe_got=$(rsh "cat $probe 2>/dev/null || true")
rsh "rm -f -- $probe" >/dev/null 2>&1 || true
case "$probe_got" in
    folio-launch-probe-*) echo "/etc write/readback ok (persistence across reboot is NOT proven by this; see below)" ;;
    *) die "/etc is not writable/readable on the tablet (probe gave '${probe_got:-nothing}'); nothing installed" ;;
esac

# --- Copy binary and units, sha256 compared, then renamed --------------------

rsh "mkdir -p $REMOTE_BIN_DIR $REMOTE_UNIT_DIR" || die "cannot create the remote directories"

copy_one() {
    # $1 local file, $2 remote tmp path, $3 remote final path, $4 mode
    echo "copy $3"
    scp -O "${SSH_OPTS[@]}" "$1" "root@$HOST:$2" >/dev/null || die "scp of $1 failed"
    rsh "chmod $4 $2" || die "chmod $2 failed"
    want=$(sha256 "$1")
    got=$(rsh "sha256sum $2" | awk '{ print $1 }')
    [ "$want" = "$got" ] || die "sha256 mismatch on the tablet for $3 (want $want, got $got)"
    rsh "mv -f -- $2 $3" || die "rename of $3 failed"
}

copy_one "$BIN" "$REMOTE_BIN_DIR/folio-launch.new-$PID" "$REMOTE_BIN_DIR/folio-launch" 755
copy_one "$RESTORE" "$REMOTE_DIR/wifi-restore.sh.new-$PID" "$REMOTE_DIR/wifi-restore.sh" 755
copy_one "$UNIT_APP" "$REMOTE_UNIT_DIR/folio-app.service.new-$PID" "$REMOTE_UNIT_DIR/folio-app.service" 644
copy_one "$UNIT_LAUNCH" "$REMOTE_UNIT_DIR/folio-launch.service.new-$PID" "$REMOTE_UNIT_DIR/folio-launch.service" 644
RENAMED=1
trap - EXIT

rsh "systemctl daemon-reload" || die "daemon-reload failed; files are installed but the watcher was not enabled"
rsh "systemctl enable folio-launch.service" || die "enable failed; run disable.sh to remove the installed files"
rsh "systemctl start folio-launch.service" || die "start failed; check with: systemctl status folio-launch (journalctl -u folio-launch)"

state=""
tries=0
while [ $tries -lt 5 ]; do
    state=$(rsh 'systemctl is-active folio-launch 2>/dev/null || true')
    [ "$state" = active ] && break
    tries=$((tries + 1))
    sleep 1
done
[ "$state" = active ] || die "folio-launch is '$state', not active; check: systemctl status folio-launch"

echo "watcher enabled and active. xochitl: $(rsh 'systemctl is-active xochitl 2>/dev/null || true') (untouched by this script)"
echo
echo "Now, on the tablet:"
echo "  1. five fingers down together and held still for 1.5 s starts Folio;"
echo "     it does nothing while Folio runs or while the stock UI is down."
echo "  2. reboot once and check the units survived:"
echo "       systemctl is-enabled folio-launch; ls -l $REMOTE_UNIT_DIR/folio-*.service"
echo "     If they are gone, /etc did not persist: the watcher is simply not"
echo "     installed, nothing else is affected, and enabling needs another"
echo "     approach for this OS version -- tell the repo notes."
echo "  3. after an OS update the units are gone by design (root partition is"
echo "     replaced; books/notes in /home stay): run enable.sh again."
echo
echo "Stop and remove everything: bash $(dirname "$0")/disable.sh"
