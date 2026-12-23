#!/usr/bin/env bash
# Copy a staged Folio kit to the mounted Kindle USB volume.
#
#   kindle/scripts/copy-to-kindle.sh [--dry-run] [--force] [--eject] [--help]
#   kindle/scripts/copy-to-kindle.sh --pull-logs [--dry-run]
#
# Copies from ~/kindle-stage/latest (override with KINDLE_STAGE):
#   documents/*.sh          -> <vol>/documents/
#   folio/folio.new         -> <vol>/folio/folio.new
#   folio/folio.new.sha256  -> <vol>/folio/folio.new.sha256
#   folio/books/*           -> <vol>/folio/books/   (existing books are kept unless --force)
#
# licenses/ in the kit is never copied to the Kindle.
#
# Never writes <vol>/folio/folio: the device "Folio install" scriptlet copies
# folio.new into place. Verifies every copied file against MANIFEST.txt, then
# runs sync and tells you to eject (only ejects automatically with --eject).
#
# --pull-logs copies <vol>/folio/{log.txt,keep-awake.log,install.log,
# usb-probe.txt,power-probe.txt}, the volume-root probes
# <vol>/{folio-facts.txt,folio-ssh-probe.txt,folio-wifi-probe.txt} and
# <vol>/folio/hall-probe/ to ~/kindle-logs/<UTC date>/.
#
# Env:
#   KINDLE_VOL    the Kindle volume (default: the one Kindle volume under
#                 $VOLUMES_DIR, matched case-insensitively; refuses if none
#                 or if two distinct volumes are mounted)
#   VOLUMES_DIR   where volumes are mounted (default /Volumes)
#   KINDLE_STAGE  the staged kit (default ~/kindle-stage/latest)
#   KINDLE_LOGS   log destination root (default ~/kindle-logs)

set -euo pipefail

usage() {
    awk 'NR > 1 && /^#/ { sub(/^# ?/, ""); print; next } NR > 1 { exit }' "$0"
}

DRY_RUN=0
FORCE=0
EJECT=0
PULL_LOGS=0
for arg in "$@"; do
    case "$arg" in
        --dry-run) DRY_RUN=1 ;;
        --force) FORCE=1 ;;
        --eject) EJECT=1 ;;
        --pull-logs) PULL_LOGS=1 ;;
        -h|--help) usage; exit 0 ;;
        *) echo "copy-to-kindle: unknown argument: $arg" >&2; usage >&2; exit 2 ;;
    esac
done

die() { echo "error: $*" >&2; exit 1; }

# --- Find the Kindle volume --------------------------------------------------

if [ -n "${KINDLE_VOL:-}" ]; then
    VOL="$KINDLE_VOL"
    [ -d "$VOL" ] || die "KINDLE_VOL is not a directory: $VOL"
else
    # /Volumes is case-insensitive on macOS, so /Volumes/Kindle and
    # /Volumes/KINDLE can name the same mount. Enumerate the volumes,
    # match the basename case-insensitively, and dedupe by real path and
    # inode; only two distinct volumes is an error.
    VOLUMES_DIR="${VOLUMES_DIR:-/Volumes}"
    FOUND=()
    SEEN=()
    for cand in "$VOLUMES_DIR"/*; do
        [ -d "$cand" ] || continue
        base=$(basename "$cand" | tr '[:upper:]' '[:lower:]')
        [ "$base" = "kindle" ] || continue
        real=$(cd "$cand" 2>/dev/null && pwd -P) || continue
        ino=$(ls -di "$cand" 2>/dev/null | awk '{ print $1 }') || continue
        key="$real|$ino"
        dup=0
        for seen in ${SEEN[@]+"${SEEN[@]}"}; do
            if [ "$seen" = "$key" ]; then
                dup=1
                break
            fi
        done
        if [ "$dup" -eq 1 ]; then
            continue
        fi
        SEEN+=("$key")
        FOUND+=("$cand")
    done
    if [ "${#FOUND[@]}" -eq 0 ]; then
        die "no Kindle volume mounted under $VOLUMES_DIR (no case-insensitive match for 'kindle'); plug in the Kindle and try again"
    fi
    if [ "${#FOUND[@]}" -gt 1 ]; then
        die "two distinct Kindle volumes mounted (${FOUND[*]}); set KINDLE_VOL to pick one"
    fi
    VOL="${FOUND[0]}"
fi
echo "volume: $VOL"

# --- Pull logs ---------------------------------------------------------------

if [ "$PULL_LOGS" -eq 1 ]; then
    LOGDIR="${KINDLE_LOGS:-$HOME/kindle-logs}/$(date -u +%Y-%m-%d)"
    echo "logs: $LOGDIR"
    FOLIO_LOGS="log.txt keep-awake.log install.log usb-probe.txt power-probe.txt"
    ROOT_PROBES="folio-facts.txt folio-ssh-probe.txt folio-wifi-probe.txt"
    if [ "$DRY_RUN" -eq 1 ]; then
        for name in $FOLIO_LOGS; do
            [ -f "$VOL/folio/$name" ] && echo "would copy $VOL/folio/$name -> $LOGDIR/$name" \
                || echo "skip (missing): $VOL/folio/$name"
        done
        for name in $ROOT_PROBES; do
            [ -f "$VOL/$name" ] && echo "would copy $VOL/$name -> $LOGDIR/$name" \
                || echo "skip (missing): $VOL/$name"
        done
        if [ -d "$VOL/folio/hall-probe" ]; then
            echo "would copy $VOL/folio/hall-probe/ -> $LOGDIR/hall-probe/"
        else
            echo "skip (missing): $VOL/folio/hall-probe/"
        fi
        exit 0
    fi
    mkdir -p "$LOGDIR"
    for name in $FOLIO_LOGS; do
        if [ -f "$VOL/folio/$name" ]; then
            cp "$VOL/folio/$name" "$LOGDIR/$name"
            echo "pulled $name ($(wc -c < "$LOGDIR/$name" | tr -d ' ') bytes)"
        else
            echo "skip (missing): $VOL/folio/$name"
        fi
    done
    for name in $ROOT_PROBES; do
        if [ -f "$VOL/$name" ]; then
            cp "$VOL/$name" "$LOGDIR/$name"
            echo "pulled $name ($(wc -c < "$LOGDIR/$name" | tr -d ' ') bytes)"
        else
            echo "skip (missing): $VOL/$name"
        fi
    done
    if [ -d "$VOL/folio/hall-probe" ]; then
        rm -rf "$LOGDIR/hall-probe"
        cp -R "$VOL/folio/hall-probe" "$LOGDIR/hall-probe"
        echo "pulled hall-probe/ ($(find "$LOGDIR/hall-probe" -type f | wc -l | tr -d ' ') files)"
    else
        echo "skip (missing): $VOL/folio/hall-probe/"
    fi
    exit 0
fi

# --- Copy the staged kit -----------------------------------------------------

STAGE="${KINDLE_STAGE:-$HOME/kindle-stage/latest}"
[ -d "$STAGE" ] || die "no staged kit at $STAGE; run kindle/scripts/stage-device-kit.sh first"
[ -f "$STAGE/MANIFEST.txt" ] || die "no MANIFEST.txt in $STAGE"
STAGE=$(cd "$STAGE" && pwd -P)

# sha256 of a staged file, from MANIFEST.txt. Field 1 is the hash; the rest
# of the line (spaces included) is the path, as stage-device-kit.sh writes it.
manifest_sha() {
    awk -v p="$1" '
        {
            hash = $1
            path = $0
            sub(/^[^ ]+ +/, "", path)
            if (hash ~ /^[0-9a-f]+$/ && path == p) {
                print hash
                found = 1
            }
        }
        END { exit !found }
    ' "$STAGE/MANIFEST.txt"
}

# Build the copy list: "<source relative path>|<destination path>|<skip if exists>".
# Only these three groups are copied; licenses/ in the kit is left alone.
PLAN=()
for f in "$STAGE"/documents/*.sh; do
    [ -f "$f" ] || continue
    PLAN+=("documents/$(basename "$f")|$VOL/documents/$(basename "$f")|0")
done
for name in folio.new folio.new.sha256; do
    [ -f "$STAGE/folio/$name" ] || die "missing $STAGE/folio/$name"
    PLAN+=("folio/$name|$VOL/folio/$name|0")
done
for f in "$STAGE"/folio/books/*; do
    [ -f "$f" ] || continue
    PLAN+=("folio/books/$(basename "$f")|$VOL/folio/books/$(basename "$f")|1")
done

# Sanity: the plan must never touch <vol>/folio/folio.
for entry in ${PLAN[@]+"${PLAN[@]}"}; do
    IFS='|' read -r rel dst keep <<< "$entry"
    if [ "$dst" = "$VOL/folio/folio" ]; then
        die "refusing to write $dst (the install scriptlet owns that file)"
    fi
    manifest_sha "$rel" >/dev/null || die "MANIFEST.txt has no sha256 for $rel"
done

# Free space check (bytes needed for files we will actually write).
NEED_KB=0
for entry in ${PLAN[@]+"${PLAN[@]}"}; do
    IFS='|' read -r rel dst keep <<< "$entry"
    if [ "$keep" -eq 1 ] && [ -e "$dst" ] && [ "$FORCE" -eq 0 ]; then
        continue
    fi
    size=$(wc -c < "$STAGE/$rel" | tr -d ' ')
    NEED_KB=$(( NEED_KB + (size + 1023) / 1024 ))
done
FREE_KB=$(df -Pk "$VOL" | awk 'NR == 2 { print $4 }')
echo "space: need ${NEED_KB} KB, free ${FREE_KB} KB on $VOL"
if [ "$NEED_KB" -gt "$FREE_KB" ]; then
    die "not enough free space on $VOL (need ${NEED_KB} KB, have ${FREE_KB} KB)"
fi

# Copy.
COPIED=()
COPIED_COUNT=0
for entry in ${PLAN[@]+"${PLAN[@]}"}; do
    IFS='|' read -r rel dst keep <<< "$entry"
    if [ "$keep" -eq 1 ] && [ -e "$dst" ] && [ "$FORCE" -eq 0 ]; then
        if [ "$DRY_RUN" -eq 1 ]; then
            echo "would skip (exists): $dst"
        else
            echo "skip (exists): $dst"
        fi
        continue
    fi
    if [ "$DRY_RUN" -eq 1 ]; then
        echo "would copy $rel -> $dst"
        continue
    fi
    mkdir -p "$(dirname "$dst")"
    cp "$STAGE/$rel" "$dst"
    case "$rel" in
        documents/*) chmod 755 "$dst" ;;
    esac
    echo "copied $rel -> $dst"
    COPIED+=("$rel|$dst")
    COPIED_COUNT=$(( COPIED_COUNT + 1 ))
done

if [ "$DRY_RUN" -eq 1 ]; then
    echo "dry run: nothing written"
    exit 0
fi

# Verify every copied file against MANIFEST.txt.
for entry in ${COPIED[@]+"${COPIED[@]}"}; do
    IFS='|' read -r rel dst <<< "$entry"
    want=$(manifest_sha "$rel")
    got=$(shasum -a 256 "$dst" | awk '{print $1}')
    if [ "$want" != "$got" ]; then
        die "sha256 mismatch after copy: $dst (want $want, got $got)"
    fi
done
echo "verified $COPIED_COUNT copied files against MANIFEST.txt"

sync

if [ "$EJECT" -eq 1 ]; then
    diskutil eject "$VOL"
    echo "ejected $VOL"
else
    echo "Now eject: diskutil eject $VOL"
fi
