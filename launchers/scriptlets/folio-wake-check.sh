#!/bin/sh
# Name: Folio wake check
# Author: Folio
# Read-only probe for the wake sources of a Kindle 8th gen (KT3, kernel
# 3.10.53, i.MX6 SoloLite): magnet (hall sensor), USB power, RTC alarm.
#
# The power button is broken (AGENTS.md): this script must NEVER cause,
# request or prepare a suspend. It never writes /sys/power/*, wakealarm or
# any other sysfs file, never mounts anything, and never stops or starts
# lab126_gui. The only system write is the existing keep-awake assert
# (`lipc-set-prop com.lab126.powerd preventScreenSaver 1`), confirmed by
# reading it back at the start, checked during the run (re-asserted and
# recorded if lost) and asserted again on every exit path.
#
# It snapshots the wake-related device facts to a log, then runs a ~60 s
# magnet stage and a ~60 s USB power stage. The log is buffered in
# $FOLIO_TMP/folio-wake-check.txt and copied to
# $FOLIO_ROOT/folio/wake-check.txt at the end only if /mnt/us is mounted
# (the host test harness overrides FOLIO_ROOT). When run from /mnt/us the
# script first re-execs itself from a /tmp copy, so unmounting /mnt/us
# midway (a computer taking the drive) does not stop it.
#
# (verify) on the device: the screen shows scriptlet stdout via FBInk; if
# not, this final summary is the last thing the run prints.
#
# Environment overrides (host tests only; the device uses the defaults):
#   FOLIO_ROOT, FOLIO_TMP, FOLIO_SYSFS, PROC_ROOT, FOLIO_WAKE_CHECK_SECS,
#   FOLIO_WAKE_CHECK_TMP, FOLIO_WAKE_CHECK_RUN.
# POSIX sh only: the device runs busybox ash.

set -u
# A signal while a log write is in flight must not abort keep-awake.
trap '' PIPE

FOLIO_ROOT=${FOLIO_ROOT:-/mnt/us}
FOLIO_TMP=${FOLIO_TMP:-/tmp}
SYS_ROOT=${FOLIO_SYSFS:-/sys}
PROC_ROOT=${PROC_ROOT:-/proc}
POWERD=com.lab126.powerd
STAGE_SECS=${FOLIO_WAKE_CHECK_SECS:-60}
case "$STAGE_SECS" in
    ''|*[!0-9]*) STAGE_SECS=60 ;;
esac
OUT=$FOLIO_ROOT/folio/wake-check.txt
TMP_LOG=$FOLIO_TMP/folio-wake-check.txt
SELF_COPY=${FOLIO_WAKE_CHECK_RUN:-}

# Run from a /tmp copy when started from /mnt/us, so a mid-run unmount of
# /mnt/us cannot interrupt reading the script. Host tests source the script
# from the repo, not from FOLIO_ROOT, so this is skipped there.
if [ "${FOLIO_WAKE_CHECK_TMP:-}" != 1 ]; then
    case "$0" in
        "$FOLIO_ROOT"/*)
            if cp "$0" "$FOLIO_TMP/folio-wake-check-run.$$" 2>/dev/null; then
                FOLIO_ROOT="$FOLIO_ROOT" FOLIO_TMP="$FOLIO_TMP" \
                FOLIO_SYSFS="$SYS_ROOT" PROC_ROOT="$PROC_ROOT" \
                FOLIO_WAKE_CHECK_TMP=1 \
                FOLIO_WAKE_CHECK_RUN="$FOLIO_TMP/folio-wake-check-run.$$" \
                exec sh "$FOLIO_TMP/folio-wake-check-run.$$" "$@"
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

# show_file FILE: log "path: contents" or "(absent)" (read only).
show_file() {
    if [ -e "$1" ]; then
        sf_v=$(head -n 5 "$1" 2>/dev/null | tr '\n' ' ')
        log "$1: $sf_v"
    else
        log "$1: (absent)"
    fi
}

root_mounted() {
    if [ "$FOLIO_ROOT" = "/mnt/us" ]; then
        [ -r "$PROC_ROOT/mounts" ] &&
            grep -q '[[:space:]]/mnt/us[[:space:]]' "$PROC_ROOT/mounts" 2>/dev/null
    else
        [ -d "$FOLIO_ROOT" ]
    fi
}

FINALIZED=0
LOG_TARGET=$TMP_LOG
flush_log() {
    [ "$FINALIZED" = 1 ] && return 0
    FINALIZED=1
    [ -f "$TMP_LOG" ] || return 0
    LOG_TARGET=$TMP_LOG
    if root_mounted; then
        mkdir -p "$FOLIO_ROOT/folio" 2>/dev/null || :
        if [ -d "$FOLIO_ROOT/folio" ] && [ -w "$FOLIO_ROOT/folio" ]; then
            if cat "$TMP_LOG" > "$OUT" 2>/dev/null; then
                sync 2>/dev/null || :
                LOG_TARGET=$OUT
                rm -f "$TMP_LOG" 2>/dev/null || :
            fi
        fi
    fi
    return 0
}

RUN_STARTED=0
on_exit() {
    oe_rc=$?
    trap '' HUP INT TERM
    trap - EXIT
    # Keep-awake stays at 1 on every exit path (AGENTS.md).
    if [ "$RUN_STARTED" = 1 ]; then
        brun 5 lipc-set-prop "$POWERD" preventScreenSaver 1 >/dev/null 2>&1 || :
    fi
    flush_log
    if [ -n "${SELF_COPY:-}" ]; then
        rm -f "$SELF_COPY" 2>/dev/null || :
    fi
    exit "$oe_rc"
}
trap 'exit 129' HUP
trap 'exit 130' INT
trap 'exit 143' TERM
trap on_exit EXIT

# --- 1. Refuse if Folio is running, then assert keep-awake ----------------
if command -v pidof >/dev/null 2>&1 && pidof folio >/dev/null 2>&1; then
    echo "WAKE CHECK STOPPED: Folio is running - exit Folio first"
    exit 1
fi

RUN_STARTED=1
rm -f "$TMP_LOG" 2>/dev/null || :

brun 5 lipc-set-prop "$POWERD" preventScreenSaver 1 >/dev/null 2>&1 || :
ka0=$(brun 5 lipc-get-prop "$POWERD" preventScreenSaver 2>/dev/null | tr -d '[:space:]')
if [ "$ka0" != "1" ]; then
    echo "WAKE CHECK STOPPED: keep-awake not confirmed (read: ${ka0:-none})"
    exit 3
fi
log "folio-wake-check $(ts)"
KA_REASSERTS=0
KA_LAST=1
log_ts "KEEP-AWAKE OK: preventScreenSaver = 1"

ensure_keep_awake() {
    eka_now=$(brun 5 lipc-get-prop "$POWERD" preventScreenSaver 2>/dev/null | tr -d '[:space:]')
    if [ "$eka_now" != "1" ]; then
        brun 5 lipc-set-prop "$POWERD" preventScreenSaver 1 >/dev/null 2>&1 || :
        eka_new=$(brun 5 lipc-get-prop "$POWERD" preventScreenSaver 2>/dev/null | tr -d '[:space:]')
        KA_REASSERTS=$((KA_REASSERTS + 1))
        log_ts "KEEP-AWAKE lost (read: ${eka_now:-none}); re-asserted, read: ${eka_new:-none}"
        KA_LAST=$eka_new
    else
        KA_LAST=$eka_now
    fi
}

# --- helpers for reads ------------------------------------------------------
# Selected /proc/interrupts lines: hall, PMIC, USB and RTC.
irq_lines() {
    [ -r "$PROC_ROOT/interrupts" ] || return 0
    grep -i -E 'heisenberg_hall|hall|bd718|bd7181|pmic|004b|usb|otg|udc|ci_hdrc|ehci|dwc|rtc|alarm' \
        "$PROC_ROOT/interrupts" 2>/dev/null || :
}

# irq_total REGEX: sum of the numeric CPU columns of matching intact lines.
irq_total() {
    [ -r "$PROC_ROOT/interrupts" ] || { echo 0; return 0; }
    grep -i -E "$1" "$PROC_ROOT/interrupts" 2>/dev/null | awk -F: '
        NF > 1 {
            n = split($2, a, " ")
            for (i = 1; i <= n; i++)
                if (a[i] ~ /^[0-9]+$/) s += a[i]
        }
        END { print s + 0 }
    '
}

show_wakeup_attrs() {
    swa_dir=$1
    swa_power=$swa_dir/power
    log "device: $(basename "$swa_dir")"
    log "  path: $swa_dir"
    for swa_a in wakeup wakeup_count wakeup_active_count wakeup_last_time_ms; do
        if [ -e "$swa_power/$swa_a" ]; then
            log "  $swa_a: $(read_trim "$swa_power/$swa_a")"
        else
            log "  $swa_a: (absent)"
        fi
    done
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

lipc_is_charging() {
    brun 5 lipc-get-prop "$POWERD" isCharging 2>/dev/null | tr -d '[:space:]'
}

# PMIC device: /sys/bus/i2c/devices/0-004b (or equivalent *-004b).
PMIC_DEV=
for pmic_d in "$SYS_ROOT"/bus/i2c/devices/*-004b; do
    [ -e "$pmic_d" ] || continue
    PMIC_DEV=$pmic_d
    break
done

pmic_wakeup_count() {
    if [ -n "$PMIC_DEV" ] && [ -e "$PMIC_DEV/power/wakeup_count" ]; then
        read_trim "$PMIC_DEV/power/wakeup_count"
    else
        printf 'absent'
    fi
}

# Every USB-related device that exposes power/wakeup, listed once.
USB_WAKEUP_FILES=$(find "$SYS_ROOT/devices" -path '*/power/wakeup' 2>/dev/null |
    grep -i -E 'usb|otg|udc|ci_hdrc|ehci|dwc|android_usb' | LC_ALL=C sort)
usb_wakeup_key() {
    uwk_out=
    for uwk_f in $USB_WAKEUP_FILES; do
        [ -f "$uwk_f" ] || continue
        uwk_wc=${uwk_f%/wakeup}/wakeup_count
        uwk_v=absent
        [ -e "$uwk_wc" ] && uwk_v=$(read_trim "$uwk_wc")
        uwk_out="$uwk_out ${uwk_f#"$SYS_ROOT"}=$uwk_v"
    done
    printf '%s' "$uwk_out"
}

# A computer on the OTG port enumerates the gadget as CONFIGURED/CONNECTED.
# A wall charger does not. power_supply online is NOT checked here: a wall
# charger sets it too.
computer_connected() {
    for cc_f in \
        "$SYS_ROOT/devices/virtual/android_usb/android0/state" \
        "$SYS_ROOT"/devices/virtual/android_usb/*/state \
        "$SYS_ROOT"/class/android_usb/*/state \
        "$SYS_ROOT"/class/udc/*/state; do
        [ -f "$cc_f" ] || continue
        cc_v=$(tr -d '[:space:]' < "$cc_f" 2>/dev/null | tr 'a-z' 'A-Z')
        case "$cc_v" in
            CONFIGURED|CONNECTED) return 0 ;;
        esac
    done
    return 1
}

# --- 2. Snapshot ------------------------------------------------------------
log ""
log "=== snapshot $(ts)"
log "This probe is read-only. It never writes sysfs, never mounts, and"
log "never asks powerd to suspend, set rtcWakeup or change the screen saver."

sec "kernel and cpu"
show_file "$PROC_ROOT/version"
if [ -r "$PROC_ROOT/cpuinfo" ]; then
    while IFS= read -r smp_l; do log "$smp_l"; done < "$PROC_ROOT/cpuinfo"
else
    log "$PROC_ROOT/cpuinfo: (absent)"
fi
log "\$ uname -a"
log "$(uname -a 2>&1)"

sec "power state (read only)"
show_file "$SYS_ROOT/power/state"
show_file "$SYS_ROOT/power/wakeup_count"

sec "battery and charging (sysfs power_supply)"
for ps_d in "$SYS_ROOT"/class/power_supply/*; do
    [ -d "$ps_d" ] || continue
    log "power_supply: $(basename "$ps_d")"
    for ps_a in type online status capacity present; do
        show_file "$ps_d/$ps_a"
    done
done

sec "battery and charging (powerd lipc, read only)"
log "battLevel: $(brun 5 lipc-get-prop "$POWERD" battLevel 2>/dev/null | tr -d '[:space:]')"
log "isCharging: $(brun 5 lipc-get-prop "$POWERD" isCharging 2>/dev/null | tr -d '[:space:]')"

sec "PMIC (i2c *-004b)"
if [ -n "$PMIC_DEV" ]; then
    log "pmic path: $PMIC_DEV"
    show_wakeup_attrs "$PMIC_DEV"
else
    log "pmic: no $SYS_ROOT/bus/i2c/devices/*-004b"
fi

sec "hall sensor device(s)"
HALL_DETECT=
for hd_d in "$SYS_ROOT"/devices/platform/heisenberg_hall*; do
    [ -d "$hd_d" ] || continue
    log "hall dir: $hd_d"
    show_wakeup_attrs "$hd_d"
    for hd_a in hall_detect hall_enable hall_trig_wkup hall_gpio_pullup hall_debug; do
        show_file "$hd_d/$hd_a"
    done
    if [ -z "$HALL_DETECT" ] && [ -e "$hd_d/hall_detect" ]; then
        HALL_DETECT=$hd_d/hall_detect
    fi
done
if [ -z "$HALL_DETECT" ]; then
    log "hall_detect: (absent; no heisenberg_hall*/hall_detect node)"
fi
log "driver fact (heisenberg_hall.c): probe registers a platform device and"
log "creates hall_detect only after probe. hall_detect reads one GPIO (1 ="
log "magnet/cover closed, 0 = no magnet/open); there is no sensor ID read."
log "So an unwired/absent sensor can still show hall_detect with a constant"
log "value. A missing node means the driver/platform device did not probe."

sec "RTC(s) (read only; wakealarm is never written)"
TIMER_RESULT=missing
for rtc_d in "$SYS_ROOT"/class/rtc/rtc*; do
    [ -d "$rtc_d" ] || continue
    log "rtc: $rtc_d"
    show_file "$rtc_d/name"
    show_file "$rtc_d/since"
    show_file "$rtc_d/wakealarm"
    if [ -e "$rtc_d/device" ]; then
        show_wakeup_attrs "$rtc_d/device"
    fi
    if [ -e "$rtc_d/wakealarm" ]; then
        TIMER_RESULT=present
    fi
done
if [ "$TIMER_RESULT" = missing ]; then
    log "rtc: no /class/rtc/rtc*/wakealarm node"
fi

sec "all devices with power/wakeup"
WAKE_FILES=$(find "$SYS_ROOT/devices" -path '*/power/wakeup' 2>/dev/null | LC_ALL=C sort)
if [ -n "$WAKE_FILES" ]; then
    for wf in $WAKE_FILES; do
        wf_dev=${wf%/power/wakeup}
        show_wakeup_attrs "$wf_dev"
    done
else
    log "(no power/wakeup files under $SYS_ROOT/devices)"
fi

sec "debugfs wakeup_sources (only if debugfs is already mounted)"
if [ -r "$PROC_ROOT/mounts" ] && grep -q '[[:space:]]debugfs[[:space:]]' "$PROC_ROOT/mounts" 2>/dev/null; then
    if [ -r "$SYS_ROOT/kernel/debug/wakeup_sources" ]; then
        while IFS= read -r ws_l; do log "$ws_l"; done < "$SYS_ROOT/kernel/debug/wakeup_sources"
    else
        log "$SYS_ROOT/kernel/debug/wakeup_sources: (not readable)"
    fi
else
    log "debugfs is not mounted; not mounting it"
fi

sec "/proc/interrupts (hall, PMIC, USB, RTC lines)"
selected_irqs=$(irq_lines)
if [ -n "$selected_irqs" ]; then
    printf '%s\n' "$selected_irqs" | while IFS= read -r irq_l; do log "$irq_l"; done
else
    log "(no matching interrupt lines)"
fi

# --- fractional sleep check -------------------------------------------------
if sleep 0.25 2>/dev/null; then
    POLL_SLEEP=0.25
    POLLS=$((STAGE_SECS * 4))
    log ""
    log "poll sleep: 0.25 s (about 4/s)"
else
    POLL_SLEEP=1
    POLLS=$STAGE_SECS
    log ""
    log "poll sleep: 1 s fallback (fractional sleep not supported)"
fi

# --- 3. Magnet stage --------------------------------------------------------
MAGNET_RESULT="no sensor"
if [ -z "$HALL_DETECT" ]; then
    MAGNET_RESULT="no sensor"
    say "No hall device (heisenberg_hall*/hall_detect absent); skipping magnet stage."
    log "magnet: skipped; no hall device node"
else
    log ""
    log "=== magnet stage (${STAGE_SECS} s)"
    say "MAGNET STAGE (${STAGE_SECS}s): move a magnet slowly around all four edges and the front of the Kindle now."
    MAG_LAST_DET=$(read_trim "$HALL_DETECT")
    MAG_LAST_IRQ=$(irq_total 'heisenberg_hall|hall')
    log "magnet baseline: hall_detect=$MAG_LAST_DET hall_irq=$MAG_LAST_IRQ"
    MAG_FOUND=0
    MAG_CHANGES=0
    kg_i=0
    while [ "$kg_i" -lt "$POLLS" ]; do
        sleep "$POLL_SLEEP"
        kg_i=$((kg_i + 1))
        if [ $((kg_i % 4)) -eq 0 ]; then
            ensure_keep_awake
        fi
        mag_det=$(read_trim "$HALL_DETECT")
        mag_irq=$(irq_total 'heisenberg_hall|hall')
        if [ "$mag_det" != "$MAG_LAST_DET" ]; then
            log "$(date '+%H:%M:%S') magnet change: hall_detect $MAG_LAST_DET -> $mag_det"
            MAG_FOUND=1
            MAG_CHANGES=$((MAG_CHANGES + 1))
            MAG_LAST_DET=$mag_det
        fi
        if [ "$mag_irq" != "$MAG_LAST_IRQ" ]; then
            log "$(date '+%H:%M:%S') magnet change: hall interrupt count $MAG_LAST_IRQ -> $mag_irq"
            MAG_FOUND=1
            MAG_CHANGES=$((MAG_CHANGES + 1))
            MAG_LAST_IRQ=$mag_irq
        fi
    done
    if [ "$MAG_FOUND" = 1 ]; then
        MAGNET_RESULT=found
    else
        MAGNET_RESULT="no reaction"
    fi
    say "MAGNET: $MAGNET_RESULT"
    log "magnet result: $MAGNET_RESULT (changes: $MAG_CHANGES)"
    if [ "$MAGNET_RESULT" = found ]; then
        log "  proves: the magnet reached the hall GPIO/IRQ while awake (hall_detect and/or its interrupt count changed)."
        log "  does not prove: that a magnet wakes from a real suspend. The driver requests both edges and calls"
        log "  enable_irq_wake, but wake from suspend is not tested and must not be assumed."
    else
        log "  proves: no hall_detect or hall interrupt change was seen in this window."
        log "  does not prove: that the sensor is absent or that a magnet cannot wake the device (magnet position,"
        log "  a stuck/constant GPIO or a disabled hall control can all read unchanged)."
    fi
fi
if [ "$MAGNET_RESULT" = "no sensor" ]; then
    log "  proves: no heisenberg_hall*/hall_detect node was found; the stage was skipped."
    log "  does not prove: that the physical sensor is absent (driver/board/probe failure) or anything about wake."
fi

# --- 4. USB power stage -----------------------------------------------------
log ""
log "=== USB stage (${STAGE_SECS} s)"
USB_RESULT="no event"
if computer_connected; then
    log_ts "computer USB connection seen before the USB stage; stopping cleanly"
    say "Computer USB detected: stopping cleanly (unplug, use a wall charger)."
else
    USB_LAST_CHG=$(charging_key)
    USB_LAST_PMIC=$(pmic_wakeup_count)
    USB_LAST_USB=$(usb_wakeup_key)
    USB_LAST_IRQ=$(irq_total 'bd718|pmic|004b|usb|otg|udc|ci_hdrc|ehci|dwc|rtc|alarm')
    USB_LAST_LIPC=$(lipc_is_charging)
    log "usb baseline: charging=$USB_LAST_CHG"
    log "usb baseline: pmic_wakeup_count=$USB_LAST_PMIC usb_wakeup_count=$USB_LAST_USB irq_total=$USB_LAST_IRQ lipc_isCharging=$USB_LAST_LIPC"
    say "USB STAGE (${STAGE_SECS}s): unplug any cable, then plug in a WALL CHARGER or power bank now."
    say "Do NOT plug into a computer: a computer can take /mnt/us away while the script runs."
    USB_EVENT=0
    USB_STOPPED=0
    kg_i=0
    while [ "$kg_i" -lt "$POLLS" ]; do
        sleep "$POLL_SLEEP"
        kg_i=$((kg_i + 1))
        if [ $((kg_i % 4)) -eq 0 ]; then
            ensure_keep_awake
        fi
        if computer_connected; then
            log_ts "computer USB connection seen; stopping cleanly"
            say "Computer USB detected: stopping cleanly."
            USB_STOPPED=1
            break
        fi
        usb_chg=$(charging_key)
        usb_pmic=$(pmic_wakeup_count)
        usb_usb=$(usb_wakeup_key)
        usb_irq=$(irq_total 'bd718|pmic|004b|usb|otg|udc|ci_hdrc|ehci|dwc|rtc|alarm')
        if [ "$usb_chg" != "$USB_LAST_CHG" ]; then
            log "$(date '+%H:%M:%S') usb change: charging $USB_LAST_CHG -> $usb_chg"
            USB_EVENT=1
            USB_LAST_CHG=$usb_chg
        fi
        if [ "$usb_pmic" != "$USB_LAST_PMIC" ]; then
            log "$(date '+%H:%M:%S') usb change: PMIC wakeup_count $USB_LAST_PMIC -> $usb_pmic"
            USB_EVENT=1
            USB_LAST_PMIC=$usb_pmic
        fi
        if [ "$usb_usb" != "$USB_LAST_USB" ]; then
            log "$(date '+%H:%M:%S') usb change: USB wakeup_count $USB_LAST_USB -> $usb_usb"
            USB_EVENT=1
            USB_LAST_USB=$usb_usb
        fi
        if [ "$usb_irq" != "$USB_LAST_IRQ" ]; then
            log "$(date '+%H:%M:%S') usb change: PMIC/USB/RTC interrupt total $USB_LAST_IRQ -> $usb_irq"
            USB_EVENT=1
            USB_LAST_IRQ=$usb_irq
        fi
        if [ $((kg_i % 4)) -eq 0 ]; then
            usb_lipc=$(lipc_is_charging)
            if [ "$usb_lipc" != "$USB_LAST_LIPC" ]; then
                log "$(date '+%H:%M:%S') usb change: powerd isCharging $USB_LAST_LIPC -> $usb_lipc"
                USB_EVENT=1
                USB_LAST_LIPC=$usb_lipc
            fi
        fi
    done
    if [ "$USB_EVENT" = 1 ]; then
        USB_RESULT="event seen"
    else
        USB_RESULT="no event"
    fi
    say "USB: $USB_RESULT"
    log "usb result: $USB_RESULT (stopped_early: $USB_STOPPED)"
    if [ "$USB_RESULT" = "event seen" ]; then
        log "  proves: the USB power event changed charging state, PMIC/USB wakeup_count or interrupt counts"
        log "  while the device was awake (the event reached the kernel wake code while awake)."
        log "  does not prove: that it wakes the device from a real suspend (not tested)."
    else
        log "  proves: no watched charging/wakeup/interrupt value changed in this window."
        log "  does not prove: that USB power cannot wake the device (cable not plugged, no state change, or"
        log "  the driver does not update these counters while awake)."
    fi
fi
log "timer result: $TIMER_RESULT"
if [ "$TIMER_RESULT" = present ]; then
    log "  proves: an RTC wakealarm node exists (the RTC driver exposes an alarm interface)."
    log "  does not prove: that the RTC alarm irq is wake-enabled or wakes the device from suspend."
else
    log "  proves: no /sys/class/rtc/rtc*/wakealarm node was found."
    log "  does not prove: that no RTC hardware exists (the driver or its alarm support may be missing)."
fi

# --- 5. Final screen --------------------------------------------------------
ensure_keep_awake
KA_FINAL=$KA_LAST
if [ "$KA_FINAL" != "1" ]; then
    KA_FINAL=$(brun 5 lipc-get-prop "$POWERD" preventScreenSaver 2>/dev/null | tr -d '[:space:]')
fi
case "$KA_FINAL" in
    1) KA_FINAL=1 ;;
    *) KA_FINAL="not confirmed" ;;
esac

say "WAKE CHECK DONE"
say "MAGNET: $MAGNET_RESULT"
say "USB: $USB_RESULT"
say "TIMER: $TIMER_RESULT"
say "KEEP-AWAKE: $KA_FINAL"
log "keep-awake re-asserts during run: $KA_REASSERTS"
