#!/bin/sh
# Name: Folio keep awake
# Author: Folio
# Tap before starting Folio: sets powerd's preventScreenSaver to 1 and reads
# it back. Shows the result big and plain, plus the battery level and powerd
# status. Appends one line to $FOLIO_ROOT/folio/keep-awake.log.
#
# It never stops or starts anything and never sets preventScreenSaver to 0:
# the power button is broken, so a suspended device is lost (AGENTS.md).
# POSIX sh only: the device runs busybox ash.

set -u

# Overridable for the host test harness; the device uses /mnt/us.
FOLIO_ROOT=${FOLIO_ROOT:-/mnt/us}

LOG=$FOLIO_ROOT/folio/keep-awake.log
POWERD=com.lab126.powerd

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

mkdir -p "$FOLIO_ROOT/folio"

# Ask for 1, then read back what powerd holds. (verify) on the device.
# Every lipc call is bounded by brun so a wedged lipc cannot hang the scriptlet.
brun 5 lipc-set-prop "$POWERD" preventScreenSaver 1 >/dev/null 2>&1
readback=$(brun 5 lipc-get-prop "$POWERD" preventScreenSaver 2>/dev/null | tr -d '[:space:]')

if [ "$readback" = "1" ]; then
    line="KEEP-AWAKE OK: preventScreenSaver = 1"
else
    line="KEEP-AWAKE FAILED (read: ${readback:-none}) - do not start Folio"
fi
echo "$line"

# Informational only: a failure here is ignored and never changes the result.
batt=$(brun 5 lipc-get-prop "$POWERD" battLevel 2>/dev/null)
status=$(brun 5 lipc-get-prop "$POWERD" status 2>/dev/null)
echo "battLevel: ${batt:-unknown}"
echo "status: ${status:-unknown}"

# Best effort: a log write must never change the result or abort the script.
echo "$(date '+%Y-%m-%d %H:%M:%S') $line battLevel=${batt:-unknown} status=${status:-unknown}" >> "$LOG" 2>/dev/null || :
