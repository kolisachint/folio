#!/bin/sh
# Name: Folio install
# Author: Folio
# WinterBreak scriptlet: install the Mac-built ARM binary.
#
# The Mac stages two files on the USB drive:
#   $FOLIO_ROOT/folio/folio.new         the new binary
#   $FOLIO_ROOT/folio/folio.new.sha256  `shasum -a 256 folio.new` output
# Then tap this scriptlet. It checks nothing is running, verifies the checksum
# and the ARM ELF header, keeps the old binary as folio.prev, moves folio.new
# into place and verifies the installed copy.
# POSIX sh only: the device runs busybox ash.

set -u

# Overridable for the host test harness; the device uses /mnt/us.
FOLIO_ROOT=${FOLIO_ROOT:-/mnt/us}
FOLIO_TMP=${FOLIO_TMP:-/tmp}

DIR=$FOLIO_ROOT/folio
NEW=$DIR/folio.new
SUM=$DIR/folio.new.sha256
DST=$DIR/folio
PREV=$DIR/folio.prev
LOG=$DIR/install.log
LOCK=${FOLIO_LOCK:-$FOLIO_TMP/folio-launch.lock}
LOCK_HELD=0
PROC_ROOT=${PROC_ROOT:-/proc}

mkdir -p "$DIR"

log() {
    # Best effort: a log write must never abort the script or skip a command.
    echo "$(date '+%Y-%m-%d %H:%M:%S') folio-install: $*" >> "$LOG" 2>/dev/null || :
}

# sha256 of a file, with sha256sum or busybox sha256sum. Prints the raw tool
# output; empty output means the tool is missing or failed (fail closed).
sha256_of() {
    if command -v sha256sum >/dev/null 2>&1; then
        sha256sum "$1" 2>/dev/null
    elif command -v busybox >/dev/null 2>&1; then
        busybox sha256sum "$1" 2>/dev/null
    else
        return 1
    fi
}

# Exactly 64 lowercase hex chars.
is_sha256() {
    case "$1" in
        *[!0-9a-f]*) return 1 ;;
    esac
    [ "${#1}" -eq 64 ]
}

# First and last 8 chars of a hash, for the on-screen line.
first8() { printf '%s' "$1" | cut -c 1-8; }
last8() { printf '%s' "$1" | cut -c 57-64; }

# brun SECS cmd [args]: run a command with a hard time limit.
# Returns the command's exit status, or 124 when it timed out.
# Uses timeout when it works (busybox: "timeout SECS", old "timeout -t SECS",
# with -k 2 when supported), else runs the command in the background and
# enforces the limit with TERM, a 1 s grace, then KILL.
brun() {
    br_secs=$1
    shift
    if [ -z "${BR_PROBED:-}" ]; then
        BR_PROBED=1
        BR_TO=
        BR_KILL=
        if command -v timeout >/dev/null 2>&1; then
            if timeout 5 true >/dev/null 2>&1; then
                BR_TO=timeout
                if timeout -k 1 5 true >/dev/null 2>&1; then
                    BR_KILL=1
                fi
            elif timeout -t 5 true >/dev/null 2>&1; then
                BR_TO="timeout -t"
            fi
        fi
    fi
    if [ -n "$BR_TO" ]; then
        # BR_TO is two words in the old busybox form: unquoted on purpose.
        if [ -n "$BR_KILL" ]; then
            # shellcheck disable=SC2086
            $BR_TO -k 2 "$br_secs" "$@"
        else
            # shellcheck disable=SC2086
            $BR_TO "$br_secs" "$@"
        fi
        br_rc=$?
        # GNU timeout: 124 on timeout, 137 when -k had to KILL.
        [ "$br_rc" -eq 137 ] && br_rc=124
        return "$br_rc"
    fi
    "$@" &
    br_pid=$!
    br_waited=0
    while [ "$br_waited" -lt "$br_secs" ]; do
        kill -0 "$br_pid" 2>/dev/null || break
        sleep 1
        br_waited=$((br_waited + 1))
    done
    if kill -0 "$br_pid" 2>/dev/null; then
        kill "$br_pid" 2>/dev/null
        sleep 1
        kill -9 "$br_pid" 2>/dev/null
        wait "$br_pid" 2>/dev/null
        return 124
    fi
    br_rc=0
    wait "$br_pid" || br_rc=$?
    return "$br_rc"
}

# Single-instance lock, shared with the launcher and m1. mkdir is atomic on
# tmpfs. A live pid whose command line mentions folio holds it; anything else
# is stale and is stolen once.
release_lock() {
    if [ "$LOCK_HELD" = 1 ]; then
        if [ "$(cat "$LOCK/pid" 2>/dev/null | tr -d '[:space:]')" = "$$" ]; then
            rm -rf "$LOCK" 2>/dev/null || :
        fi
        LOCK_HELD=0
    fi
}

lock_pid() { cat "$LOCK/pid" 2>/dev/null | tr -d '[:space:]'; }

pid_is_folio() { # pid_is_folio <pid>: alive and its cmdline mentions folio
    lp_pid=$1
    kill -0 "$lp_pid" 2>/dev/null || return 1
    lp_cmd=$(tr '\000' ' ' < "$PROC_ROOT/$lp_pid/cmdline" 2>/dev/null)
    case "$lp_cmd" in
        *folio*) return 0 ;;
    esac
    return 1
}

acquire_lock() {
    if mkdir "$LOCK" 2>/dev/null; then
        echo $$ > "$LOCK/pid" 2>/dev/null || :
        LOCK_HELD=1
        return 0
    fi
    holder=$(lock_pid)
    lp_try=0
    # An empty pid can be the instant between mkdir and writing the pid file:
    # re-read a few times before calling it stale.
    while [ -z "$holder" ] && [ "$lp_try" -lt 3 ]; do
        sleep 1
        lp_try=$((lp_try + 1))
        holder=$(lock_pid)
    done
    case "$holder" in
        ''|*[!0-9]*) holder= ;;
    esac
    if [ -n "$holder" ] && pid_is_folio "$holder"; then
        return 1
    fi
    # Stale: steal atomically, then re-check the pid we judged stale.
    lp_stale=$LOCK.stale.$$
    rm -rf "$lp_stale" 2>/dev/null || :
    if ! mv "$LOCK" "$lp_stale" 2>/dev/null; then
        return 1
    fi
    holder2=$(cat "$lp_stale/pid" 2>/dev/null | tr -d '[:space:]')
    case "$holder2" in
        ''|*[!0-9]*) holder2= ;;
    esac
    if [ "$holder2" != "$holder" ]; then
        # Someone retook it between our read and the steal: put it back.
        mv "$lp_stale" "$LOCK" 2>/dev/null || rm -rf "$lp_stale" 2>/dev/null || :
        return 1
    fi
    rm -rf "$lp_stale" 2>/dev/null || :
    if mkdir "$LOCK" 2>/dev/null; then
        echo $$ > "$LOCK/pid" 2>/dev/null || :
        LOCK_HELD=1
        return 0
    fi
    return 1
}

# elf_is_hard_float <file>: true when the ELF e_flags (offset 36, 4 bytes
# little-endian) has the hard-float bit 0x400 (bit 2 of byte 37). A header
# that cannot be read or is shorter than 40 bytes is treated as hard-float,
# so the CPU gate applies. Uses od/hexdump/awk, the tools the ELF header
# check uses.
elf_is_hard_float() {
    ehf_file=$1
    ehf_hdr=
    if command -v od >/dev/null 2>&1; then
        if ehf_hdr=$(od -An -tx1 -N 40 "$ehf_file" 2>/dev/null); then :; else ehf_hdr=; fi
    fi
    ehf_hdr=$(printf '%s' "$ehf_hdr" | tr -s ' \t\n' ' ')
    if [ -z "$ehf_hdr" ] && command -v hexdump >/dev/null 2>&1; then
        if ehf_hdr=$(hexdump -v -e '1/1 "%02x "' -n 40 "$ehf_file" 2>/dev/null); then :; else ehf_hdr=; fi
        ehf_hdr=$(printf '%s' "$ehf_hdr" | tr -s ' \t\n' ' ')
    fi
    ehf_byte=
    if [ -n "$ehf_hdr" ]; then
        ehf_byte=$(printf '%s\n' "$ehf_hdr" | awk '{ if (NF >= 40) print $38 }')
    fi
    if [ -z "$ehf_byte" ]; then
        return 0
    fi
    case "$ehf_byte" in
        *[4567cdefABCDEF]) return 0 ;;
    esac
    return 1
}

# Features the hard-float Cortex-A9 binary needs in /proc/cpuinfo. The
# release binary uses VFPv3 scalar instructions (no NEON) and uses the high
# double registers d16-d31 (s32-s63), so it needs vfpv3 and 32 D registers:
# neon or vfpd32. Disassembly of the release binary: 23,377 instructions use
# d16-d31, 0 NEON instructions, 0 vcvtb/vcvtt half-precision conversions.
# Without these the binary would die with SIGILL.
# cpu_feature_problem: succeeds when the Features line of /proc/cpuinfo lists
# everything required; otherwise prints a reason and returns 1. An unreadable
# or missing cpuinfo fails closed. Parsed with a POSIX sh read loop (tabs,
# spaces and a last line without a newline), no awk character classes.
# PROC_ROOT is overridable for the host tests, like the other /proc reads.
cpu_feature_problem() {
    cfp_file=$PROC_ROOT/cpuinfo
    cfp_found=0
    cfp_vfpv3=0
    cfp_d32=0
    if [ -r "$cfp_file" ]; then
        while IFS= read -r cfp_line || [ -n "$cfp_line" ]; do
            cfp_key=${cfp_line%%:*}
            while :; do
                case "$cfp_key" in
                    *' '|*'	') cfp_key=${cfp_key%?} ;;
                    *) break ;;
                esac
            done
            [ "$cfp_key" = "Features" ] || continue
            cfp_rest=${cfp_line#*:}
            # shellcheck disable=SC2086 # default IFS splits tabs and spaces
            for cfp_word in $cfp_rest; do
                case "$cfp_word" in
                    vfpv3) cfp_vfpv3=1 ;;
                    neon|vfpd32) cfp_d32=1 ;;
                esac
            done
            cfp_found=1
            break
        done < "$cfp_file"
    fi
    if [ "$cfp_found" -ne 1 ]; then
        echo "cannot read CPU features from $cfp_file (need vfpv3 and neon or vfpd32)"
        return 1
    fi
    cfp_missing=
    if [ "$cfp_vfpv3" -ne 1 ]; then
        cfp_missing=vfpv3
    fi
    if [ "$cfp_d32" -ne 1 ]; then
        cfp_missing="${cfp_missing:+$cfp_missing and }neon or vfpd32"
    fi
    if [ -n "$cfp_missing" ]; then
        echo "CPU or kernel lacks $cfp_missing (need vfpv3 and neon or vfpd32; this build uses d16-d31)"
        return 1
    fi
    return 0
}

# The running binary must not be replaced under its own feet.
if command -v pidof >/dev/null 2>&1 && pidof folio >/dev/null 2>&1; then
    echo "INSTALL FAILED: folio is running - exit Folio first"
    log "refused: folio is running"
    exit 1
fi

if [ ! -f "$NEW" ]; then
    echo "No $NEW. On the Mac: cp target/armv7-unknown-linux-musleabihf/release/folio $NEW"
    echo "Then: shasum -a 256 folio.new > folio.new.sha256  (both in $DIR)"
    log "missing $NEW"
    exit 1
fi

if [ ! -f "$SUM" ]; then
    echo "No $SUM. On the Mac: shasum -a 256 folio.new > folio.new.sha256"
    log "missing $SUM"
    exit 1
fi

# ----- checksum -------------------------------------------------------------
# Strip CR (the Mac may write CRLF). Accept GNU/busybox "<hex>  <name>" and
# BSD "SHA256 (<name>) = <hex>". Require exactly one valid 64-char lowercase
# hex hash; an empty, malformed or multi-line file fails closed.
got_raw=$(sha256_of "$NEW")
got=$(printf '%s\n' "$got_raw" | cut -d ' ' -f 1 | tr -d '\r')
if ! is_sha256 "$got"; then
    echo "INSTALL FAILED: cannot compute the sha256 of folio.new"
    log "sha256 tool missing or failed for $NEW (got: ${got:-none})"
    exit 1
fi

want=
want_n=0
bad=0
while IFS= read -r line || [ -n "$line" ]; do
    line=$(printf '%s' "$line" | tr -d '\r')
    [ -n "$line" ] || continue
    case "$line" in
        "SHA256 ("*") = "*)
            h=${line##*= }
            ;;
        *)
            h=${line%%[[:space:]]*}
            ;;
    esac
    h=$(printf '%s' "$h" | tr -d '[:space:]')
    if is_sha256 "$h"; then
        want=$h
        want_n=$((want_n + 1))
    else
        bad=$((bad + 1))
    fi
done < "$SUM"

if [ "$bad" -ne 0 ] || [ "$want_n" -ne 1 ]; then
    echo "INSTALL FAILED: checksum file is empty or malformed: $SUM"
    echo "  expected one 64-char lowercase hex sha256"
    log "checksum file empty/malformed (valid=$want_n, bad=$bad); old binary kept"
    exit 1
fi

if [ "$got" != "$want" ]; then
    echo "INSTALL FAILED: checksum mismatch"
    echo "  new:  $got"
    echo "  file: $want"
    log "checksum mismatch: new $got, file $want; old binary kept"
    exit 1
fi

# ----- verify folio.new is an ARM ELF --------------------------------------
# Bytes of the first 20 of the ELF header:
#   0-3   magic 7f 45 4c 46
#   4     EI_CLASS 01 (32-bit)
#   5     EI_DATA  01 (little-endian)
#   18-19 e_machine 28 00 (EM_ARM, 0x28, LE)
# read_elf_hdr <file>: first 20 bytes as space-separated hex. Prefer od; if od
# is missing or fails, fall back to hexdump. Returns 1 when nothing was read.
read_elf_hdr() {
    re_file=$1
    re_out=
    if command -v od >/dev/null 2>&1; then
        if re_out=$(od -An -tx1 -N 20 "$re_file" 2>/dev/null); then :; else re_out=; fi
    fi
    re_out=$(printf '%s' "$re_out" | tr -s ' \t\n' ' ')
    if [ -z "$re_out" ] && command -v hexdump >/dev/null 2>&1; then
        if re_out=$(hexdump -v -e '1/1 "%02x "' -n 20 "$re_file" 2>/dev/null); then :; else re_out=; fi
        re_out=$(printf '%s' "$re_out" | tr -s ' \t\n' ' ')
    fi
    [ -n "$re_out" ] || return 1
    printf '%s\n' "$re_out"
}

hdr=
if ! hdr=$(read_elf_hdr "$NEW"); then
    echo "INSTALL FAILED: cannot read ELF header (od missing?)"
    log "could not read ELF header of $NEW (od/hexdump missing or failed); old binary kept"
    exit 1
fi
elf_ok=$(printf '%s\n' "$hdr" | awk '
    {
        if (tolower($1)=="7f" && tolower($2)=="45" &&
            tolower($3)=="4c" && tolower($4)=="46" &&
            tolower($5)=="01" && tolower($6)=="01" &&
            tolower($19)=="28" && tolower($20)=="00") print "yes"
    }')
if [ "$elf_ok" != "yes" ]; then
    echo "INSTALL FAILED: not an ARM binary"
    echo "  header: ${hdr:-unreadable}"
    log "not an ARM ELF binary: $NEW; old binary kept"
    exit 1
fi

# ----- CPU features ---------------------------------------------------------
# Only a hard-float target needs VFP (the older soft-float binary does not).
# An unreadable or short ELF header counts as hard-float, so the gate applies.
if elf_is_hard_float "$NEW"; then
    # The hard-float Cortex-A9 build uses VFPv3 with d16-d31. Without vfpv3
    # and neon/vfpd32 it would crash with SIGILL, so refuse before running
    # --version or touching the old binary.
    cpu_problem=
    if ! cpu_problem=$(cpu_feature_problem); then
        echo "INSTALL FAILED: $cpu_problem"
        log "cpu preflight failed: $cpu_problem; old binary kept"
        exit 1
    fi
fi

# ----- preflight the new binary ---------------------------------------------
# A binary that cannot even print --version must never replace the old one.

# version_of <binary>: print the first --version line and return 0 only when
# the binary exits 0 and the output starts with "folio ".
version_of() {
    vo_bin=$1
    [ -x "$vo_bin" ] || return 1
    vo_out=$(brun 10 "$vo_bin" --version 2>/dev/null)
    vo_rc=$?
    vo_out=$(printf '%s\n' "$vo_out" | head -n 1)
    [ "$vo_rc" -eq 0 ] || return 1
    case "$vo_out" in
        "folio "*) printf '%s\n' "$vo_out"; return 0 ;;
    esac
    return 1
}

CHECK=$FOLIO_TMP/folio-new-check
rm -f "$CHECK" 2>/dev/null || :
if ! cp "$NEW" "$CHECK" 2>/dev/null || ! chmod 755 "$CHECK" 2>/dev/null; then
    rm -f "$CHECK" 2>/dev/null || :
    echo "INSTALL FAILED: new binary does not run"
    log "could not stage $NEW at $CHECK for preflight; old binary kept"
    exit 1
fi
new_version=$(version_of "$CHECK")
new_rc=$?
rm -f "$CHECK" 2>/dev/null || :
if [ "$new_rc" -ne 0 ]; then
    echo "INSTALL FAILED: new binary does not run"
    log "new binary preflight failed (--version rc=$new_rc); old binary kept"
    exit 1
fi

# Same launch lock as the launcher and m1: no install while Folio is starting.
if ! acquire_lock; then
    echo "Folio is running or starting; exit it first"
    log "refused: launch lock held"
    exit 1
fi

# ----- install --------------------------------------------------------------
# Once the old binary has been saved as folio.prev, any later failure puts it
# back and says so, so a failed install never leaves a broken folio behind.
has_prev=0
prev_version=
fail_restore() { # fail_restore <step>
    step=$1
    restored=0
    if [ "$has_prev" = 1 ]; then
        # Restoring means the old binary is executable again, byte-for-byte
        # the saved copy, and it runs. Only then is it safe to say so.
        if cp "$PREV" "$DST" 2>/dev/null &&
           chmod 755 "$DST" 2>/dev/null &&
           [ -x "$DST" ]; then
            prev_hash=$(sha256_of "$PREV")
            prev_hash=$(printf '%s\n' "$prev_hash" | cut -d ' ' -f 1 | tr -d '\r')
            dst_hash=$(sha256_of "$DST")
            dst_hash=$(printf '%s\n' "$dst_hash" | cut -d ' ' -f 1 | tr -d '\r')
            if [ -n "$prev_hash" ] && is_sha256 "$prev_hash" &&
               [ "$dst_hash" = "$prev_hash" ] &&
               version_of "$DST" >/dev/null; then
                restored=1
            fi
        fi
    fi
    if [ "$restored" = 1 ]; then
        echo "INSTALL FAILED: $step; old binary restored"
        log "INSTALL FAILED: $step; old binary restored from $PREV"
    elif [ "$has_prev" = 1 ]; then
        echo "INSTALL FAILED: $step"
        echo "INSTALL FAILED: COULD NOT RESTORE old binary — do not tap Folio"
        log "INSTALL FAILED: $step; could not restore $PREV to $DST"
    else
        echo "INSTALL FAILED: $step"
        log "INSTALL FAILED: $step (no previous binary)"
    fi
    release_lock
    exit 1
}

# Keep one old binary for a rollback. Only overwrite folio.prev when the
# current folio actually runs (same --version check), and verify the copy.
# A pre-existing prev counts only if it runs too.
if [ -f "$DST" ]; then
    if old_version=$(version_of "$DST"); then
        if ! cp "$DST" "$PREV" 2>/dev/null; then
            echo "INSTALL FAILED: could not save $PREV"
            log "could not save $PREV; old binary kept"
            release_lock
            exit 1
        fi
        sync 2>/dev/null || :
        old_hash=$(sha256_of "$DST")
        old_hash=$(printf '%s\n' "$old_hash" | cut -d ' ' -f 1 | tr -d '\r')
        prev_hash=$(sha256_of "$PREV")
        prev_hash=$(printf '%s\n' "$prev_hash" | cut -d ' ' -f 1 | tr -d '\r')
        if ! is_sha256 "$prev_hash" || [ "$prev_hash" != "$old_hash" ]; then
            echo "INSTALL FAILED: folio.prev does not match the current binary"
            log "folio.prev hash mismatch after copy; old binary kept"
            release_lock
            exit 1
        fi
        has_prev=1
        prev_version=$old_version
    else
        log "current binary does not run (--version failed); keeping existing $PREV"
        if [ -f "$PREV" ]; then
            if prev_version=$(version_of "$PREV"); then
                has_prev=1
            else
                log "existing $PREV does not run; not counted as a rollback"
            fi
        fi
    fi
fi

# Last check: Folio must not have started while we were working.
if command -v pidof >/dev/null 2>&1 && pidof folio >/dev/null 2>&1; then
    echo "INSTALL FAILED: folio is running - exit Folio first"
    log "refused before mv: folio is running"
    release_lock
    exit 1
fi

if ! mv "$NEW" "$DST" 2>/dev/null; then
    fail_restore "could not move folio.new into place"
fi

if ! chmod 755 "$DST" 2>/dev/null; then
    fail_restore "chmod 755 failed"
fi

sync 2>/dev/null || :

if [ ! -x "$DST" ]; then
    fail_restore "installed binary is not executable"
fi

got2_raw=$(sha256_of "$DST")
got2=$(printf '%s\n' "$got2_raw" | cut -d ' ' -f 1 | tr -d '\r')
if [ "$got2" != "$want" ]; then
    fail_restore "installed binary checksum mismatch"
fi

echo "INSTALLED $(first8 "$want")…$(last8 "$want")"
echo "  installed version: $new_version"
if [ "$has_prev" = 1 ]; then
    echo "  kept as prev: $prev_version"
    log "installed $want ($new_version) (previous kept as $PREV: $prev_version)"
else
    echo "  kept as prev: none"
    log "installed $want ($new_version) (no previous binary kept)"
fi
release_lock
