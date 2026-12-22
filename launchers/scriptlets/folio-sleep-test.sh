#!/bin/sh
# Name: Folio sleep test
# Author: Folio
# One-off real suspend test for a Kindle 8th gen (KT3, kernel 3.10.53):
# arms the snvs RTC alarm, writes mem to /sys/power/state exactly once, and
# reports whether a wall charger or the RTC timer woke the device.
#
# The power button is broken (AGENTS.md). If nothing wakes the device it is
# stranded until the battery drains. So the script refuses unless every wake
# source it relies on is present: keep-awake reads 1, no external power,
# battery >= 20, the power state lists mem, PMIC wakeup is enabled, and the
# snvs RTC has wakeup enabled and a since_epoch that advances. The RTC alarm
# is armed and read back before the single suspend write; a bad readback
# clears the alarm and does not suspend.
#
# No loop, no retry of the suspend write. No stop/start of lab126_gui, no
# change to any power/wakeup file, and no powerd property other than
# preventScreenSaver 1 (re-asserted on every exit path).
#
# (verify) on the device: the screen shows scriptlet stdout via FBInk; the
# log is in $FOLIO_ROOT/folio/sleep-test.txt. A USB wake with keep-awake 1
# writes $FOLIO_ROOT/folio/state/charger-wake-ok atomically.
#
# Environment overrides (host tests only; the device uses the defaults):
#   FOLIO_ROOT, FOLIO_TMP, FOLIO_SYSFS, PROC_ROOT,
#   FOLIO_SLEEP_TEST_COUNTDOWN, FOLIO_SLEEP_TEST_TMP, FOLIO_SLEEP_TEST_RUN.
# POSIX sh only: the device runs busybox ash.

set -u
# A signal while a log write is in flight must not abort keep-awake.
trap '' PIPE

FOLIO_ROOT=${FOLIO_ROOT:-/mnt/us}
FOLIO_TMP=${FOLIO_TMP:-/tmp}
SYS_ROOT=${FOLIO_SYSFS:-/sys}
PROC_ROOT=${PROC_ROOT:-/proc}
POWERD=com.lab126.powerd
SLEEP_STATE=mem
STATE_PATH=$SYS_ROOT/power/state
COUNTDOWN=${FOLIO_SLEEP_TEST_COUNTDOWN:-15}
case "$COUNTDOWN" in
    ''|*[!0-9]*) COUNTDOWN=15 ;;
esac
OUT=$FOLIO_ROOT/folio/sleep-test.txt
TMP_LOG=$FOLIO_TMP/folio-sleep-test.txt
PASS_NOTE=$FOLIO_ROOT/folio/state/charger-wake-ok
SELF_COPY=${FOLIO_SLEEP_TEST_RUN:-}

# Run from a /tmp copy when started from /mnt/us, so a mid-run unmount of
# /mnt/us cannot interrupt reading the script. Host tests source the script
# from the repo, not from FOLIO_ROOT, so this is skipped there.
if [ "${FOLIO_SLEEP_TEST_TMP:-}" != 1 ]; then
    case "$0" in
        "$FOLIO_ROOT"/*)
            if cp "$0" "$FOLIO_TMP/folio-sleep-test-run.$$" 2>/dev/null; then
                FOLIO_ROOT="$FOLIO_ROOT" FOLIO_TMP="$FOLIO_TMP" \
                FOLIO_SYSFS="$SYS_ROOT" PROC_ROOT="$PROC_ROOT" \
                FOLIO_SLEEP_TEST_COUNTDOWN="$COUNTDOWN" \
                FOLIO_SLEEP_TEST_TMP=1 \
                FOLIO_SLEEP_TEST_RUN="$FOLIO_TMP/folio-sleep-test-run.$$" \
                exec sh "$FOLIO_TMP/folio-sleep-test-run.$$" "$@"
            fi
            ;;
    esac
fi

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

log() {
    printf '%s\n' "$*" >> "$TMP_LOG" 2>/dev/null || :
}

ts() {
    date '+%Y-%m-%d %H:%M:%S'
}

# now_secs: whole seconds from /proc/uptime, falling back to date +%s.
now_secs() {
    if [ -r "$PROC_ROOT/uptime" ]; then
        ns_v=$(awk 'NR == 1 { printf "%d\n", $1 }' "$PROC_ROOT/uptime" 2>/dev/null)
        case "$ns_v" in
            ''|*[!0-9]*) ;;
            *) printf '%s' "$ns_v"; return 0 ;;
        esac
    fi
    date +%s
}

log_ts() {
    log "$(date '+%Y-%m-%d %H:%M:%S') $*"
}

say() {
    printf '%s\n' "$*"
    log "$*"
}

sec() {
    log ""
    log "=== $1"
}

# read_trim FILE: file contents with whitespace removed, or empty (read only).
read_trim() {
    [ -r "$1" ] || return 0
    tr -d ' \t\r\n' < "$1" 2>/dev/null || :
}

root_mounted() {
    if [ "$FOLIO_ROOT" = "/mnt/us" ]; then
        [ -r "$PROC_ROOT/mounts" ] &&
            grep -q '[[:space:]]/mnt/us[[:space:]]' "$PROC_ROOT/mounts" 2>/dev/null
    else
        [ -d "$FOLIO_ROOT" ]
    fi
}

# save_log: copy the log so far to /mnt/us and sync. Safe to call repeatedly.
save_log() {
    [ -f "$TMP_LOG" ] || return 0
    root_mounted || return 0
    mkdir -p "$FOLIO_ROOT/folio" 2>/dev/null || :
    [ -d "$FOLIO_ROOT/folio" ] && [ -w "$FOLIO_ROOT/folio" ] || return 0
    cat "$TMP_LOG" > "$OUT" 2>/dev/null || return 0
    sync 2>/dev/null || :
    return 0
}

on_exit() {
    oe_rc=$?
    trap '' HUP INT TERM
    trap - EXIT
    # Keep-awake stays at 1 on every exit path (AGENTS.md).
    brun 5 lipc-set-prop "$POWERD" preventScreenSaver 1 >/dev/null 2>&1 || :
    save_log
    if [ -n "${SELF_COPY:-}" ]; then
        rm -f "$SELF_COPY" 2>/dev/null || :
    fi
    exit "$oe_rc"
}
trap 'exit 129' HUP
trap 'exit 130' INT
trap 'exit 143' TERM
trap on_exit EXIT

# --- helpers ----------------------------------------------------------------
# The PMIC IRQ action name is bd7181x (the whole last field, not bd7181x-rtc).
IRQ_PMIC_ACTION='bd7181x'
IRQ_RTC_ACTION='rtc alarm'

# irq_action_total ACTION: sum of the numeric CPU columns of lines whose
# action name (the trailing text after the chip column) is exactly ACTION.
irq_action_total() {
    [ -r "$PROC_ROOT/interrupts" ] || { echo 0; return 0; }
    awk -v action="$1" '
        {
            ci = index($0, ":")
            if (ci == 0) next
            rest = substr($0, ci + 1)
            s = 0
            # Sum the leading numeric CPU columns.
            while (rest ~ /^[[:space:]]*[0-9]+([[:space:]]|$)/) {
                sub(/^[[:space:]]*/, "", rest)
                split(rest, f, /[[:space:]]+/)
                s += f[1]
                rest = substr(rest, length(f[1]) + 1)
            }
            sub(/^[[:space:]]+/, "", rest)
            # Drop the chip column when an action follows it; some fixtures
            # have only the action name after the CPU columns.
            if (rest ~ /[[:space:]]/) {
                sub(/^[^[:space:]]+[[:space:]]*/, "", rest)
            }
            sub(/[[:space:]]+$/, "", rest)
            if (rest != action) next
            total += s
        }
        END { print total + 0 }
    ' "$PROC_ROOT/interrupts" 2>/dev/null || echo 0
}

charging_key() {
    ck_out=
    for ck_d in "$SYS_ROOT"/class/power_supply/*; do
        [ -d "$ck_d" ] || continue
        ck_n=$(basename "$ck_d")
        ck_t=$(read_trim "$ck_d/type")
        ck_o=$(read_trim "$ck_d/online")
        ck_s=$(read_trim "$ck_d/status")
        ck_out="$ck_out $ck_n:type=$ck_t,online=$ck_o,status=$ck_s"
    done
    printf '%s' "$ck_out"
}

# 1 when any non-battery power_supply reports online=1.
external_power_present() {
    epp_out=0
    for epp_d in "$SYS_ROOT"/class/power_supply/*; do
        [ -d "$epp_d" ] || continue
        epp_t=$(read_trim "$epp_d/type")
        case "$epp_t" in
            Battery|battery) continue ;;
        esac
        if [ "$(read_trim "$epp_d/online")" = "1" ]; then
            epp_out=1
        fi
    done
    printf '%s' "$epp_out"
}

battery_capacity() {
    bc_out=
    for bc_d in "$SYS_ROOT"/class/power_supply/*; do
        [ -d "$bc_d" ] || continue
        bc_t=$(read_trim "$bc_d/type")
        case "$bc_t" in
            Battery|battery) ;;
            *) continue ;;
        esac
        bc_v=$(read_trim "$bc_d/capacity")
        case "$bc_v" in
            ''|*[!0-9]*) continue ;;
            *) bc_out=$bc_v ;;
        esac
    done
    printf '%s' "$bc_out"
}

# PMIC device: /sys/bus/i2c/devices/*-004b (0-004b on this device).
PMIC_DEV=
for pmic_d in "$SYS_ROOT"/bus/i2c/devices/*-004b; do
    [ -e "$pmic_d" ] || continue
    PMIC_DEV=$pmic_d
    break
done

# Find the snvs RTC by its name, never by rtc number.
RTC_DIR=
RTC_NAME=
for rtc_d in "$SYS_ROOT"/class/rtc/rtc*; do
    [ -d "$rtc_d" ] || continue
    rtc_n=$(read_trim "$rtc_d/name")
    case "$rtc_n" in
        *snvs*)
            RTC_DIR=$rtc_d
            RTC_NAME=$rtc_n
            break
            ;;
    esac
done
RTC_WAKEALARM=$RTC_DIR/wakealarm
RTC_SINCE=$RTC_DIR/since_epoch
RTC_WAKEUP=$RTC_DIR/device/power/wakeup

# is_uint VALUE: true when VALUE is a non-empty string of digits.
is_uint() {
    case "${1:-}" in
        ''|*[!0-9]*) return 1 ;;
        *) return 0 ;;
    esac
}

# clear_alarm: best effort write of 0 to the snvs RTC wakealarm.
clear_alarm() {
    [ -n "$RTC_DIR" ] || return 0
    printf '0\n' > "$RTC_WAKEALARM" 2>/dev/null || :
}

# --- 0. Start: remove any old pass note -------------------------------------
mkdir -p "$FOLIO_ROOT/folio/state" 2>/dev/null || :
rm -f "$PASS_NOTE" 2>/dev/null || :
rm -f "$PASS_NOTE".tmp.* 2>/dev/null || :
rm -f "$TMP_LOG" 2>/dev/null || :
log "folio-sleep-test $(ts)"
log "pass note removed at start: $PASS_NOTE"

refuse() {
    say "SLEEP TEST STOPPED: $*"
    log_ts "STOPPED: $*"
    exit 1
}

# --- 1. Refusals ------------------------------------------------------------
if command -v pidof >/dev/null 2>&1 && pidof folio >/dev/null 2>&1; then
    refuse "Folio is running - exit Folio first"
fi

brun 5 lipc-set-prop "$POWERD" preventScreenSaver 1 >/dev/null 2>&1 || :
ka0=$(brun 5 lipc-get-prop "$POWERD" preventScreenSaver 2>/dev/null | tr -d '[:space:]')
if [ "$ka0" != "1" ]; then
    refuse "keep-awake not confirmed (read: ${ka0:-none})"
fi
log_ts "KEEP-AWAKE OK: preventScreenSaver = 1"

ext0=$(external_power_present)
if [ "$ext0" = "1" ]; then
    refuse "external power present - unplug the charger first"
fi
log_ts "external power absent"

batt_lipc=$(brun 5 lipc-get-prop "$POWERD" battLevel 2>/dev/null | tr -d '[:space:]')
batt_cap=$(battery_capacity)
batt_used=$batt_lipc
[ -n "$batt_used" ] || batt_used=$batt_cap
if ! is_uint "$batt_used"; then
    refuse "battery level unreadable (read: ${batt_used:-none})"
fi
if [ "$batt_used" -lt 20 ]; then
    refuse "battery $batt_used% (need 20% or more)"
fi
log_ts "battery ok: $batt_used% (lipc=${batt_lipc:-none} capacity=${batt_cap:-none})"

state_words=$(tr '\n' ' ' < "$STATE_PATH" 2>/dev/null || :)
has_mem=0
for state_w in $state_words; do
    [ "$state_w" = "$SLEEP_STATE" ] && has_mem=1
done
if [ "$has_mem" != "1" ]; then
    refuse "power state does not list $SLEEP_STATE (read: ${state_words:-none})"
fi
log_ts "power state lists $SLEEP_STATE: $state_words"

if [ -z "$PMIC_DEV" ]; then
    refuse "PMIC device *-004b not found"
fi
pmic_wakeup=$(read_trim "$PMIC_DEV/power/wakeup")
if [ "$pmic_wakeup" != "enabled" ]; then
    refuse "PMIC wakeup is not enabled (read: ${pmic_wakeup:-none})"
fi
log_ts "PMIC wakeup enabled: $PMIC_DEV"

if [ -z "$RTC_DIR" ]; then
    refuse "no snvs RTC found"
fi
rtc_wakeup=$(read_trim "$RTC_WAKEUP")
if [ "$rtc_wakeup" != "enabled" ]; then
    refuse "snvs RTC wakeup is not enabled (read: ${rtc_wakeup:-none})"
fi
rtc_s0=$(read_trim "$RTC_SINCE")
if ! is_uint "$rtc_s0"; then
    refuse "snvs RTC since_epoch unreadable (read: ${rtc_s0:-none})"
fi
sleep 2
rtc_s1=$(read_trim "$RTC_SINCE")
if ! is_uint "$rtc_s1" || [ "$rtc_s1" -le "$rtc_s0" ]; then
    refuse "snvs RTC since_epoch did not advance (${rtc_s0:-none} -> ${rtc_s1:-none})"
fi
log_ts "snvs RTC ok: $RTC_DIR name=$RTC_NAME since_epoch $rtc_s0 -> $rtc_s1"

# --- 2. Show the message and count down -------------------------------------
say "The Kindle will sleep. Wait 1 minute, then plug in a WALL CHARGER. If nothing happens it should wake by itself after 5 minutes."
log_ts "countdown ${COUNTDOWN}s"
cd_i=$COUNTDOWN
while [ "$cd_i" -gt 0 ]; do
    if [ "$(external_power_present)" = "1" ]; then
        refuse "external power appeared during countdown - not sleeping"
    fi
    printf 'Sleeping in %s s\n' "$cd_i"
    log "countdown: $cd_i"
    sleep 1
    cd_i=$((cd_i - 1))
done
if [ "$(external_power_present)" = "1" ]; then
    refuse "external power appeared during countdown - not sleeping"
fi

# --- 3. Arm the RTC alarm and check the readback ----------------------------
sec "arming RTC alarm (target since_epoch + 300)"
save_log

rtc_now=$(read_trim "$RTC_SINCE")
if ! is_uint "$rtc_now"; then
    refuse "snvs RTC since_epoch unreadable before arming (read: ${rtc_now:-none})"
fi
alarm_target=$((rtc_now + 300))
log_ts "alarm: since_epoch=$rtc_now target=$alarm_target wakealarm=$RTC_WAKEALARM"

printf '0\n' > "$RTC_WAKEALARM" 2>/dev/null || :
printf '%s\n' "$alarm_target" > "$RTC_WAKEALARM" 2>/dev/null || :
# The alarm readback check: must be within 2 s of target and >= 240 s ahead.
alarm_rb=$(read_trim "$RTC_WAKEALARM")
alarm_now=$(read_trim "$RTC_SINCE")
alarm_ok=0
if is_uint "$alarm_rb" && is_uint "$alarm_now"; then
    alarm_diff=$((alarm_rb - alarm_target))
    [ "$alarm_diff" -lt 0 ] && alarm_diff=$((0 - alarm_diff))
    alarm_ahead=$((alarm_rb - alarm_now))
    log_ts "alarm readback: read=$alarm_rb target=$alarm_target diff=$alarm_diff ahead=$alarm_ahead"
    if [ "$alarm_diff" -le 2 ] && [ "$alarm_ahead" -ge 240 ]; then
        alarm_ok=1
    fi
else
    log_ts "alarm readback unreadable (read: ${alarm_rb:-none} now: ${alarm_now:-none})"
fi
if [ "$alarm_ok" != "1" ]; then
    clear_alarm
    refuse "RTC alarm readback failed (read: ${alarm_rb:-none}, target: $alarm_target) - alarm cleared, not sleeping"
fi
log_ts "RTC alarm armed and verified: $alarm_rb"

# --- 4. Capture the before state, then make ONE suspend write ---------------
sec "before suspend"
rtc_before=$(read_trim "$RTC_SINCE")
uptime_before=$(now_secs)
pmic_irq_before=$(irq_action_total "$IRQ_PMIC_ACTION")
rtc_irq_before=$(irq_action_total "$IRQ_RTC_ACTION")
batt_before_lipc=$(brun 5 lipc-get-prop "$POWERD" battLevel 2>/dev/null | tr -d '[:space:]')
batt_before_cap=$(battery_capacity)
ext_before=$(external_power_present)
log_ts "before: rtc_since=${rtc_before:-none} uptime=${uptime_before} ext_power=$ext_before"
log_ts "before: pmic_irq($IRQ_PMIC_ACTION)=$pmic_irq_before rtc_irq($IRQ_RTC_ACTION)=$rtc_irq_before"
log_ts "before: charging=$(charging_key)"
log_ts "before: battery lipc=${batt_before_lipc:-none} capacity=${batt_before_cap:-none}"

if [ "$(external_power_present)" = "1" ]; then
    clear_alarm
    refuse "external power appeared before suspend - alarm cleared, not sleeping"
fi

log_ts "SUSPENDING: one write of $SLEEP_STATE to $STATE_PATH"
save_log
# --- suspend: the only write of the power state in any scriptlet -----------
( printf '%s\n' "$SLEEP_STATE" > "$STATE_PATH" ) 2>/dev/null
sleep_rc=$?

if [ "$sleep_rc" -ne 0 ]; then
    sleep_elapsed=0
    woke_by="did not sleep"
    clear_alarm
    log_ts "suspend write failed (rc=$sleep_rc): did not sleep"
    say "SLEEP TEST: did not sleep (suspend write failed)"
    ka_resume=$ka0
else
    # --- 5. Resume: keep-awake first, then record ---------------------------
    brun 5 lipc-set-prop "$POWERD" preventScreenSaver 1 >/dev/null 2>&1 || :
    ka_resume=$(brun 5 lipc-get-prop "$POWERD" preventScreenSaver 2>/dev/null | tr -d '[:space:]')
    log_ts "RESUMED: keep-awake read: ${ka_resume:-none}"
    if [ "$ka_resume" != "1" ]; then
        log_ts "KEEP-AWAKE lost after resume (read: ${ka_resume:-none}); re-asserting"
        brun 5 lipc-set-prop "$POWERD" preventScreenSaver 1 >/dev/null 2>&1 || :
    fi

    # Power state can take a few seconds to settle: poll for up to 5 s.
    settle_i=0
    while [ "$settle_i" -lt 5 ]; do
        ext_settle=$(external_power_present)
        [ "$ext_settle" = "1" ] && break
        sleep 1
        settle_i=$((settle_i + 1))
    done

    ext_after=$(external_power_present)
    rtc_after=$(read_trim "$RTC_SINCE")
    uptime_after=$(now_secs)
    pmic_irq_after=$(irq_action_total "$IRQ_PMIC_ACTION")
    rtc_irq_after=$(irq_action_total "$IRQ_RTC_ACTION")
    batt_after_lipc=$(brun 5 lipc-get-prop "$POWERD" battLevel 2>/dev/null | tr -d '[:space:]')
    batt_after_cap=$(battery_capacity)

    sec "after resume $(ts)"
    if is_uint "$rtc_before" && is_uint "$rtc_after"; then
        sleep_elapsed=$((rtc_after - rtc_before))
        [ "$sleep_elapsed" -lt 0 ] && sleep_elapsed=0
    else
        sleep_elapsed=$((uptime_after - uptime_before))
        [ "$sleep_elapsed" -lt 0 ] && sleep_elapsed=0
    fi
    pmic_rose=0
    if is_uint "$pmic_irq_before" && is_uint "$pmic_irq_after" &&
        [ "$pmic_irq_after" -gt "$pmic_irq_before" ]; then
        pmic_rose=1
    fi

    log_ts "RTC elapsed: ${sleep_elapsed}s (rtc $rtc_before -> $rtc_after)"
    log_ts "wall clock: $(date '+%Y-%m-%d %H:%M:%S')"
    log_ts "uptime: $uptime_before -> $uptime_after s"
    log_ts "charger state: external_power=$ext_after charging=$(charging_key)"
    log_ts "PMIC interrupt count ($IRQ_PMIC_ACTION): $pmic_irq_before -> $pmic_irq_after rose=$pmic_rose"
    log_ts "RTC interrupt count ($IRQ_RTC_ACTION): $rtc_irq_before -> $rtc_irq_after"
    log_ts "battery after: lipc=${batt_after_lipc:-none} capacity=${batt_after_cap:-none} (before lipc=${batt_before_lipc:-none} capacity=${batt_before_cap:-none})"
    log_ts "keep-awake after resume: ${ka_resume:-none}"

    if [ -r "$SYS_ROOT/kernel/debug/wakeup_sources" ]; then
        log "wakeup_sources:"
        while IFS= read -r ws_l; do log "$ws_l"; done < "$SYS_ROOT/kernel/debug/wakeup_sources"
    else
        log "wakeup_sources: (not readable; debugfs not mounted)"
    fi

    log "dmesg tail (PM lines):"
    dmesg_tail=$(brun 5 dmesg 2>/dev/null | grep -i -E 'PM:|suspend|resume|wakeup|wake|bd7181x|rtc' | tail -n 40)
    if [ -n "$dmesg_tail" ]; then
        printf '%s\n' "$dmesg_tail" | while IFS= read -r dm_l; do log "$dm_l"; done
    else
        log "(no matching dmesg lines)"
    fi

    # --- 6. Cause -----------------------------------------------------------
    if [ "$sleep_elapsed" -lt 5 ]; then
        woke_by="UNKNOWN"
        say "SLEEP TEST: did not really sleep (${sleep_elapsed}s elapsed)"
        log_ts "cause: did not really sleep (elapsed ${sleep_elapsed}s < 5s)"
    elif [ "$sleep_elapsed" -ge 285 ]; then
        woke_by="TIMER"
        log_ts "cause: TIMER (elapsed ${sleep_elapsed}s >= 285s)"
    elif [ "$ext_after" = "1" ] && [ "$pmic_rose" = "1" ]; then
        woke_by="USB"
        log_ts "cause: USB (elapsed ${sleep_elapsed}s, charger present, PMIC irq rose)"
    else
        woke_by="UNKNOWN"
        log_ts "cause: UNKNOWN (elapsed ${sleep_elapsed}s, ext_power=$ext_after, pmic_rose=$pmic_rose)"
    fi

    clear_alarm
    log_ts "RTC alarm cleared"

    # --- 7. Pass note: USB with keep-awake 1 only ---------------------------
    if [ "$woke_by" = "USB" ] && [ "$ka_resume" = "1" ]; then
        mkdir -p "$FOLIO_ROOT/folio/state" 2>/dev/null || :
        note_tmp=$PASS_NOTE.tmp.$$
        note_line="v1 usb $sleep_elapsed $(uname -r) $(date '+%Y-%m-%d')"
        if printf '%s\n' "$note_line" > "$note_tmp" 2>/dev/null &&
            mv "$note_tmp" "$PASS_NOTE" 2>/dev/null; then
            sync 2>/dev/null || :
            log_ts "pass note written: $note_line"
        else
            rm -f "$note_tmp" 2>/dev/null || :
            log_ts "pass note write failed"
        fi
    else
        log_ts "no pass note (woke_by=$woke_by keep_awake=${ka_resume:-none})"
    fi
fi

# --- 8. Final screen --------------------------------------------------------
ka_final=$(brun 5 lipc-get-prop "$POWERD" preventScreenSaver 2>/dev/null | tr -d '[:space:]')
if [ "$ka_final" != "1" ]; then
    brun 5 lipc-set-prop "$POWERD" preventScreenSaver 1 >/dev/null 2>&1 || :
    ka_final=$(brun 5 lipc-get-prop "$POWERD" preventScreenSaver 2>/dev/null | tr -d '[:space:]')
fi
case "$ka_final" in
    1) ka_final=1 ;;
    *) ka_final="not confirmed" ;;
esac

say "SLEEP TEST DONE"
say "SLEPT: ${sleep_elapsed} s"
say "WOKE BY: $woke_by"
say "KEEP-AWAKE: $ka_final"
say "Log: $OUT"
