#!/usr/bin/env bash
# Install the reMarkable 2 kit to /home/root/folio on the tablet, over USB ssh
# (Mac side). The kit is the folder this script is in (a downloaded release
# kit), or target/remarkable-kit/ in the repo (see fetch-build.sh).
#
#   remarkable/scripts/install.sh [--host 10.11.99.1] [--help]
#
# Copies bin/folio-remarkable, bin/folio-shell, run-on-tablet.sh,
# wifi-restore.sh and BUILD.txt.
# Refuses unless:
#   - the model starts with "reMarkable 2";
#   - /home has at least 50 MB free;
#   - the folio unit is not active (or activating, or reloading).
# Each file goes to a temporary name in its final folder, the sha256 is
# compared on both sides, and only then is it renamed into place.
#
# Never touches books/ or state/, never starts or stops any unit, and writes
# only under /home/root/folio. Nothing is run on the tablet.
#
# Needs: ssh, scp (with -O, no sftp on the tablet), shasum. The key is
# ~/.ssh/remarkable; there are no passwords (BatchMode).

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
        *) echo "install: unknown argument: $1" >&2; usage >&2; exit 2 ;;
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
MIN_FREE_KB=51200  # 50 MB

HERE=$(cd "$(dirname "$0")" && pwd -P)
if [ -f "$HERE/BUILD.txt" ]; then
    KIT=$HERE
else
    KIT="$(cd "$HERE/../.." && pwd -P)/target/remarkable-kit"
    [ -f "$KIT/BUILD.txt" ] || die "no kit at $KIT; run remarkable/scripts/fetch-build.sh first"
fi
FILES="bin/folio-remarkable bin/folio-shell run-on-tablet.sh wifi-restore.sh BUILD.txt"

# --- Check the local kit against BUILD.txt -----------------------------------

for rel in $FILES; do
    [ -f "$KIT/$rel" ] || die "kit has no $rel"
done
# bin/folio-launch is optional: it is in the kit only when the artifact had it.
HAS_LAUNCH=0
[ -f "$KIT/bin/folio-launch" ] && HAS_LAUNCH=1
SUMS="bin/folio-remarkable bin/folio-shell run-on-tablet.sh wifi-restore.sh"
[ "$HAS_LAUNCH" -eq 1 ] && SUMS="$SUMS bin/folio-launch"
for rel in $SUMS; do
    # BUILD.txt lines are "<64 hex>  <path>": the path starts at column 67.
    want=$(awk -v p="$rel" 'length($1) == 64 && substr($0, 67) == p { print $1 }' "$KIT/BUILD.txt")
    [ -n "$want" ] || die "BUILD.txt has no sha256 for $rel"
    got=$(shasum -a 256 "$KIT/$rel" | awk '{ print $1 }')
    [ "$want" = "$got" ] || die "local $rel does not match BUILD.txt"
done
echo "kit: $KIT"
echo "kit ok: $(sed -n 's/^run: //p' "$KIT/BUILD.txt") commit $(sed -n 's/^commit: //p' "$KIT/BUILD.txt")"

# --- Preflight on the tablet (nothing is written yet) ------------------------

model=$(rsh 'tr -d "\000" < /proc/device-tree/model 2>/dev/null' ) \
    || die "cannot reach root@$HOST over ssh (USB network up? key installed?)"
case "$model" in
    "reMarkable 2"*) echo "model: $model" ;;
    *) die "refusing: not a reMarkable 2 (model: $model)" ;;
esac

free_kb=$(rsh 'df -Pk /home | tail -n 1' | awk '{ print $4 }')
case "$free_kb" in
    ''|*[!0-9]*) die "could not read free space on /home" ;;
esac
[ "$free_kb" -ge "$MIN_FREE_KB" ] || die "refusing: /home has ${free_kb} KB free, need ${MIN_FREE_KB} KB"
echo "free on /home: ${free_kb} KB"

for unit in folio folio-app; do
    state=$(rsh "systemctl is-active $unit 2>/dev/null || true")
    case "$state" in
        active|activating|deactivating|reloading)
            die "refusing: the $unit unit is $state; run stop.sh first" ;;
    esac
    echo "$unit unit: ${state:-unknown}"
done

# folio-launch is replaced only where the owner already enabled it (enable.sh).
COPY_LAUNCH=0
if [ "$HAS_LAUNCH" -eq 1 ]; then
    if [ "$(rsh "[ -e $REMOTE/bin/folio-launch ] && echo yes || echo no" || true)" = yes ]; then
        COPY_LAUNCH=1
        FILES="$FILES bin/folio-launch"
        echo "folio-launch is installed on the tablet: it will be replaced"
    else
        echo "folio-launch is not installed on the tablet: not copied"
    fi
fi

# --- Copy to temporary names, compare, then rename ---------------------------

PID=$$
RENAMED=0
STAGED=0
cleanup() {
    if [ "$STAGED" -eq 1 ] && [ "$RENAMED" -eq 0 ]; then
        for rel in $FILES; do
            rsh "rm -f -- $REMOTE/$rel.new-$PID" >/dev/null 2>&1 || true
        done
        echo "nothing renamed; temporary files removed" >&2
    fi
    ssh_close
}
trap cleanup EXIT

rsh "mkdir -p $REMOTE/bin" || die "cannot create $REMOTE/bin"
STAGED=1

for rel in $FILES; do
    tmp="$REMOTE/$rel.new-$PID"
    echo "copy $rel"
    retry_conn scp scp -O "${SSH_OPTS[@]}" "$KIT/$rel" "root@$HOST:$tmp" >/dev/null \
        || die "scp of $rel failed"
    case "$rel" in
        bin/*) rsh "chmod 755 $tmp" || die "chmod $tmp failed" ;;
    esac
    want=$(shasum -a 256 "$KIT/$rel" | awk '{ print $1 }')
    got=$(rsh "sha256sum $tmp" | awk '{ print $1 }')
    [ "$want" = "$got" ] || die "sha256 mismatch on the tablet for $rel (want $want, got $got)"
done

for rel in $FILES; do
    tmp="$REMOTE/$rel.new-$PID"
    rsh "mv -f -- $tmp $REMOTE/$rel" || die "rename of $rel failed"
done
RENAMED=1

echo "installed to $REMOTE: $FILES"
echo "books/ and state/ were not touched; nothing was started."
if [ "$COPY_LAUNCH" -eq 1 ]; then
    echo "folio-launch (the five-finger start) was replaced. Start the new one:"
    echo "  ssh -i ~/.ssh/remarkable root@$HOST 'systemctl restart folio-launch'"
fi
echo
echo "Run (on the tablet, as root, over ssh):"
echo "  ssh -i ~/.ssh/remarkable root@$HOST 'cd $REMOTE && sh run-on-tablet.sh'"
echo "or, on this computer: bash $(dirname "$0")/run.sh"
echo
echo "Restore the stock UI if it is ever left down:"
echo "  systemctl reset-failed xochitl && systemctl start xochitl"

# The five-finger start's unit is only written by enable.sh, and an older one
# does not give Wi-Fi back.
old=$(rsh "u=/etc/systemd/system/folio-app.service; [ -e \$u ] && ! grep -q wifi-restore.sh \$u && echo yes || echo no" || true)
if [ "$old" = yes ]; then
    enable="$(dirname "$0")/enable.sh"
    [ -f "$enable" ] || enable="$(dirname "$0")/../launch/enable.sh"
    at=""
    [ "$HOST" = 10.11.99.1 ] || at=" --host $HOST"
    echo
    echo "NOW RUN: bash $enable$at   (the five-finger start on the tablet is older and would not give Wi-Fi back)"
fi
