#!/usr/bin/env bash
# Copy books to the reMarkable 2 over USB ssh (Mac side), into
# /home/root/folio/books/.
#
#   remarkable/scripts/add-books.sh [--replace] [--host 10.11.99.1] [--help] FILE...
#
# Accepts .epub, .md, .txt and .pdf. A PDF may be up to 128 MB. Every file is
# checked before anything is written. Refuses if:
#   - a file is not one of those types, or a PDF is larger than 128 MB;
#   - the model does not start with "reMarkable 2";
#   - two files have the same name, or a name has a line break;
#   - /home has too little free space for the files;
#   - a different file with the same name is already in books/ and --replace
#     is not given. The same content already there is skipped, not copied.
# Each file goes to a temporary name in books/, the sha256 is compared on both
# sides, and only then is it renamed to its name. Nothing is ever deleted.
#
# Never touches state/, never starts or stops any unit, never writes outside
# /home/root/folio/books/.
#
# One ssh connection is shared (ControlMaster) and closed on exit. Connection
# failures are retried up to 3 times; refusals are not.
#
# Needs: ssh, scp (with -O), shasum. Key: ~/.ssh/remarkable; no passwords.

set -euo pipefail

usage() {
    awk 'NR > 1 && /^#/ { sub(/^# ?/, ""); print; next } NR > 1 { exit }' "$0"
}

HOST=10.11.99.1
REPLACE=0
FILES=()
while [ $# -gt 0 ]; do
    case "$1" in
        --host)
            [ $# -ge 2 ] || { echo "error: --host needs an address" >&2; exit 2; }
            HOST=$2
            shift 2
            ;;
        --replace) REPLACE=1; shift ;;
        -h|--help) usage; exit 0 ;;
        --) shift; while [ $# -gt 0 ]; do FILES+=("$1"); shift; done ;;
        -*) echo "add-books: unknown option: $1" >&2; usage >&2; exit 2 ;;
        *) FILES+=("$1"); shift ;;
    esac
done
[ "${#FILES[@]}" -ge 1 ] || { echo "error: no files given" >&2; usage >&2; exit 2; }

die() { echo "error: $*" >&2; exit 1; }

case "$HOST" in
    ''|*[!A-Za-z0-9._-]*) die "host must be a plain address or name: $HOST" ;;
esac

# shellcheck source=lib-ssh.sh
. "$(dirname "$0")/lib-ssh.sh"
ssh_open "$HOST"
trap ssh_close EXIT
REMOTE=/home/root/folio
PDF_MAX_BYTES=134217728  # 128 MB

# Single-quote a value for the remote shell (names may hold spaces, quotes, Unicode).
sq() { printf "'%s'" "$(printf '%s' "$1" | sed "s/'/'\\\\''/g")"; }

# --- Check every file before anything is written ------------------------------

NAMES=()
SRCS=()
WANT=()
NEED_KB=0
for f in "${FILES[@]}"; do
    [ -f "$f" ] || die "not a regular file: $f"
    name=$(basename -- "$f")
    case "$name" in
        *"
"*) die "file name has a line break: $name" ;;
    esac
    lower=$(printf '%s' "$name" | tr '[:upper:]' '[:lower:]')
    case "$lower" in
        *.epub|*.md|*.txt) ;;
        *.pdf) ;;
        *) die "only .epub, .md, .txt and .pdf are accepted: $name" ;;
    esac
    for seen in ${NAMES[@]+"${NAMES[@]}"}; do
        [ "$seen" != "$name" ] || die "two files are named $name"
    done
    NAMES+=("$name")
    SRCS+=("$f")
    WANT+=("$(shasum -a 256 "$f" | awk '{ print $1 }')")
    size=$(wc -c < "$f" | tr -d ' ')
    case "$lower" in
        *.pdf) [ "$size" -le "$PDF_MAX_BYTES" ] || die "PDF is larger than 128 MB: $name" ;;
    esac
    NEED_KB=$(( NEED_KB + (size + 1023) / 1024 ))
done

model=$(rsh 'tr -d "\000" < /proc/device-tree/model 2>/dev/null') \
    || die "cannot reach root@$HOST over ssh (USB network up? key installed?)"
case "$model" in
    "reMarkable 2"*) ;;
    *) die "refusing: not a reMarkable 2 (model: $model)" ;;
esac

FREE_KB=$(rsh 'df -Pk /home | tail -n 1' | awk '{ print $4 }')
case "$FREE_KB" in
    ''|*[!0-9]*) die "could not read free space on /home" ;;
esac
[ "$FREE_KB" -ge $(( NEED_KB + 1024 )) ] \
    || die "refusing: need ${NEED_KB} KB (+1 MB), /home has ${FREE_KB} KB free"

# State of each target: none, same (skip), or a different file (refuse unless --replace).
ACTION=()
for i in "${!NAMES[@]}"; do
    q=$(sq "$REMOTE/books/${NAMES[$i]}")
    st=$(rsh "if [ -f $q ]; then sha256sum $q | awk '{ print \$1 }'; elif [ -e $q ] || [ -L $q ]; then echo OTHER; else echo none; fi") \
        || die "cannot check ${NAMES[$i]} on the tablet"
    if [ "$st" = "none" ]; then
        ACTION+=("copy")
    elif [ "$st" = "${WANT[$i]}" ]; then
        ACTION+=("same")
    elif [ "$REPLACE" -eq 1 ] && [ "$st" != "OTHER" ]; then
        ACTION+=("replace")
    else
        die "books/${NAMES[$i]} already exists with different content; use --replace to overwrite it"
    fi
done

# --- Copy: temporary name, compare, rename ----------------------------------

PID=$$
STAGED=0
cleanup() {
    if [ "$STAGED" -eq 1 ]; then
        rsh "rm -f -- $REMOTE/books/.add-$PID-*.tmp" >/dev/null 2>&1 || true
    fi
    ssh_close
}
trap cleanup EXIT

rsh "mkdir -p $REMOTE/books" || die "cannot create $REMOTE/books"
STAGED=1

COPIED=0
SKIPPED=0
for i in "${!NAMES[@]}"; do
    name=${NAMES[$i]}
    case "${ACTION[$i]}" in
        same)
            echo "already there, same content: $name"
            SKIPPED=$(( SKIPPED + 1 ))
            continue
            ;;
        replace) echo "replacing $name" ;;
        copy) echo "copy $name" ;;
    esac
    tmp="$REMOTE/books/.add-$PID-$i.tmp"
    retry_conn scp scp -O "${SSH_OPTS[@]}" "${SRCS[$i]}" "root@$HOST:$tmp" >/dev/null \
        || die "scp of $name failed"
    got=$(rsh "sha256sum $tmp | awk '{ print \$1 }'")
    [ "$got" = "${WANT[$i]}" ] || die "sha256 mismatch on the tablet for $name (want ${WANT[$i]}, got $got)"
    rsh "mv -f -- $tmp $(sq "$REMOTE/books/$name")" || die "rename of $name failed"
    COPIED=$(( COPIED + 1 ))
done

echo "done: $COPIED copied, $SKIPPED already there, in $REMOTE/books/"
