#!/usr/bin/env bash
# Tests for remarkable/launch/{enable,disable}.sh and the two units.
# Fake ssh/scp/systemctl/df first on PATH: the fake ssh runs the
# remote command locally with tablet paths mapped under a scratch
# root, and the fake systemctl is stateful. No tablet, no network.
#
#   bash remarkable/launch/tests/test-launch-scripts.sh

set -u

HERE=$(cd "$(dirname "$0")" && pwd -P)
LAUNCH_DIR=$(cd "$HERE/.." && pwd -P)
WORK=$(mktemp -d "${TMPDIR:-/tmp}/rm-launch-test.XXXXXX")
trap 'rm -rf "$WORK"' EXIT

PASS=0
FAIL=0
ok() { PASS=$((PASS + 1)); echo "ok   $1"; }
bad() { FAIL=$((FAIL + 1)); echo "FAIL $1"; [ -n "${2:-}" ] && printf '     %s\n' "$2"; }
expect_rc() { if [ "$RC" -eq "$2" ]; then ok "$1"; else bad "$1" "rc $RC, want $2: $OUT"; fi; }
expect_out() { if printf '%s\n' "$OUT" | grep -q -F -- "$2"; then ok "$1"; else bad "$1" "missing \"$2\" in: $OUT"; fi; }
expect_absent() { if [ ! -e "$2" ]; then ok "$1"; else bad "$1" "exists: $2"; fi; }
expect_exists() { if [ -e "$2" ]; then ok "$1"; else bad "$1" "missing: $2"; fi; }
expect_same() { if cmp -s "$2" "$3"; then ok "$1"; else bad "$1" "$2 differs from $3"; fi; }

# --- Fakes -------------------------------------------------------------------

BIN="$WORK/bin"
mkdir -p "$BIN"
export HOME="$WORK/home"
mkdir -p "$HOME"
export FAKE_LOG="$WORK/log.txt"
export FAKE_FREE_KB=900000

cat > "$BIN/ssh" <<'EOF'
#!/bin/sh
echo "ssh $*" >> "$FAKE_LOG"
for cmd; do :; done
cmd2=$(printf '%s\n' "$cmd" | sed -e "s#/home/root/folio#$FAKE_ROOT/folio#g" \
    -e "s#/etc/systemd/system#$FAKE_ROOT/etc/systemd/system#g" \
    -e "s#/proc/device-tree/model#$FAKE_ROOT/model#g" \
    -e "s#/proc/mounts#$FAKE_ROOT/mounts#g")
exec sh -c "$cmd2"
EOF

cat > "$BIN/scp" <<'EOF'
#!/bin/sh
echo "scp $*" >> "$FAKE_LOG"
n=$#
eval "dst=\${$n}"
eval "src=\${$((n - 1))}"
dst=$(printf '%s\n' "$dst" | sed -e 's#^root@[^:]*:##' \
    -e "s#^/home/root/folio#$FAKE_ROOT/folio#" \
    -e "s#^/etc/systemd/system#$FAKE_ROOT/etc/systemd/system#")
cp "$src" "$dst" || exit 1
exit 0
EOF

cat > "$BIN/df" <<'EOF'
#!/bin/sh
printf 'Filesystem 1024-blocks Used Available Capacity Mounted on\n'
printf 'rootfs 2000000 1000000 %s 50%% /home\n' "${FAKE_FREE_KB:-900000}"
EOF

cat > "$BIN/sha256sum" <<'EOF'
#!/bin/sh
exec shasum -a 256 "$@"
EOF

cat > "$BIN/systemctl" <<'EOF'
#!/bin/sh
echo "systemctl $*" >> "$FAKE_LOG"
state_file() { printf '%s/units/%s.state' "$FAKE_ROOT" "$(printf '%s' "$1" | sed 's/\.service$//')"; }
get_state() { f=$(state_file "$1"); [ -f "$f" ] && cat "$f" || printf 'inactive'; }
set_state() { mkdir -p "$FAKE_ROOT/units" "$FAKE_ROOT/enabled"; printf '%s' "$2" > "$(state_file "$1")"; }
verb=$1; shift
case "$verb" in
    is-active)
        unit=$1
        st=$(get_state "$unit")
        echo "$st"
        [ "$st" = active ] && exit 0
        exit 3
        ;;
    is-enabled)
        unit=$1
        [ -e "$FAKE_ROOT/enabled/$(printf '%s' "$unit" | sed 's/\.service$//')" ] && { echo enabled; exit 0; }
        echo disabled; exit 1
        ;;
    daemon-reload|reset-failed) exit 0 ;;
    enable)
        unit=$1
        [ -f "$FAKE_ROOT/etc/systemd/system/$unit" ] || { echo "unit not found: $unit" >&2; exit 1; }
        mkdir -p "$FAKE_ROOT/enabled"
        : > "$FAKE_ROOT/enabled/$(printf '%s' "$unit" | sed 's/\.service$//')"
        exit 0
        ;;
    disable)
        now=0; unit=""
        for a in "$@"; do [ "$a" = --now ] && now=1; case "$a" in --*) ;; *) unit=$a ;; esac; done
        rm -f "$FAKE_ROOT/enabled/$(printf '%s' "$unit" | sed 's/\.service$//')"
        [ "$now" -eq 1 ] && set_state "$unit" inactive
        # A hold that started Folio just before the watcher stopped.
        if [ -e "$FAKE_ROOT/late-start" ]; then set_state folio-app activating; set_state xochitl inactive; fi
        exit 0
        ;;
    start)
        unit=$1
        [ -f "$FAKE_ROOT/etc/systemd/system/$unit" ] || { echo "unit not found: $unit" >&2; exit 1; }
        set_state "$unit" active
        exit 0
        ;;
    stop)
        unit=$1
        set_state "$unit" inactive
        # Simulate folio-app's ExecStopPost.
        if [ "$(printf '%s' "$unit" | sed 's/\.service$//')" = folio-app ]; then
            manual=$(get_state folio)
            [ -e "$FAKE_ROOT/no-stock" ] && exit 0
            case "$manual" in active|activating) ;; *) set_state xochitl active ;; esac
        fi
        exit 0
        ;;
    *) exit 0 ;;
esac
EOF
chmod +x "$BIN"/*
export PATH="$BIN:$PATH"

# --- Fixtures ----------------------------------------------------------------

FAKE_BIN="$WORK/folio-launch"
printf '#!/bin/sh\necho fake folio-launch\n' > "$FAKE_BIN"
chmod +x "$FAKE_BIN"

new_tablet() {
    FAKE_ROOT="$WORK/tablet-$1"
    rm -rf "$FAKE_ROOT"
    mkdir -p "$FAKE_ROOT/folio/bin" "$FAKE_ROOT/etc/systemd/system" "$FAKE_ROOT/units"
    printf 'reMarkable 2.0\000' > "$FAKE_ROOT/model"
    printf 'overlay / /overlay rw 0 0\noverlay /etc overlay rw 0 0\n' > "$FAKE_ROOT/mounts"
    printf 'active' > "$FAKE_ROOT/units/xochitl.state"
    printf 'inactive' > "$FAKE_ROOT/units/folio.state"
    export FAKE_ROOT
    : > "$FAKE_LOG"
}

run_enable() { OUT=$(bash "$LAUNCH_DIR/enable.sh" --bin "$FAKE_BIN" "$@" 2>&1); RC=$?; }
run_disable() { OUT=$(bash "$LAUNCH_DIR/disable.sh" "$@" 2>&1); RC=$?; }

echo "== syntax"
for s in "$LAUNCH_DIR/enable.sh" "$LAUNCH_DIR/disable.sh" "$HERE/test-launch-scripts.sh"; do
    if bash -n "$s" 2>/dev/null; then ok "parses: $(basename "$s")"; else bad "parses: $(basename "$s")"; fi
done
if command -v shellcheck >/dev/null 2>&1; then
    if shellcheck -S warning "$LAUNCH_DIR/enable.sh" "$LAUNCH_DIR/disable.sh"; then ok "shellcheck"; else bad "shellcheck"; fi
else
    echo "skip shellcheck (not installed)"
fi

echo "== unit files: safety invariants"
check_line() { if grep -q -F -- "$2" "$LAUNCH_DIR/$1"; then ok "$3"; else bad "$3" "no '$2' in $1"; fi; }
check_absent() { if grep -qE -- "$2" "$LAUNCH_DIR/$1"; then bad "$3" "'$2' found in $1"; else ok "$3"; fi; }

APP=folio-app.service
LAU=folio-launch.service
check_line $APP "Type=exec" "folio-app is Type=exec"
check_line $APP "NotifyAccess=main" "folio-app takes pings from the shell only"
check_line $APP "WatchdogSec=60" "folio-app has a watchdog"
check_line $APP "TimeoutStopSec=20" "folio-app TimeoutStopSec=20"
check_line $APP "systemctl stop xochitl" "folio-app stops xochitl inside ExecStart"
check_line $APP "-ge 15 ] && break; sleep 1; i=\$\$((i + 1)); done; /usr/bin/systemctl stop xochitl" "folio-app never stops a xochitl that is still starting"
check_line $APP "folio-shell -platform epaper" "folio-app runs the shell like run-on-tablet.sh"
check_line $APP "QT_QPA_EVDEV_TOUCHSCREEN_PARAMETERS=rotate=180:invertx" "folio-app keeps the touch environment"
check_line $APP "ExecStopPost=-/bin/sh -c '/usr/bin/systemctl reset-failed xochitl;" "folio-app ExecStopPost resets the counter first"
check_line $APP "systemctl start xochitl" "folio-app ExecStopPost starts xochitl"
check_absent $APP "^RuntimeMaxSec=" "folio-app has no RuntimeMaxSec"
check_absent $APP "^\\[Install\\]" "folio-app cannot be enabled at boot"
check_absent $APP "^Restart=" "folio-app never auto-restarts"
check_line $LAU "ExecStart=/home/root/folio/bin/folio-launch" "watcher unit runs the installed binary"
check_line $LAU "Restart=on-failure" "watcher Restart=on-failure"
check_line $LAU "RestartSec=30" "watcher RestartSec=30"
check_line $LAU "Nice=10" "watcher Nice=10"
check_line $LAU "MemoryMax=16M" "watcher MemoryMax=16M"
check_line $LAU "NoNewPrivileges=true" "watcher NoNewPrivileges"
check_line $LAU "StartLimitBurst=5" "watcher start limit"
check_line $LAU "WantedBy=multi-user.target" "watcher enabled into multi-user.target"
check_absent $LAU "^CPUQuota=" "watcher has no CPUQuota (its state checks must be quick)"
check_absent $LAU "^PrivateDevices=" "watcher keeps /dev/input access"
for unit in $APP $LAU; do
    if grep -qE '^(After|Before|Requires|Wants|Conflicts|BindsTo|PartOf|Upholds|Propagates)' "$LAUNCH_DIR/$unit"; then
        bad "$unit has no ordering/dependency directives" "$(grep -E '^(After|Before|Requires|Wants|Conflicts|BindsTo|PartOf|Upholds|Propagates)' "$LAUNCH_DIR/$unit")"
    else
        ok "$unit has no ordering/dependency directives (never before or required)"
    fi
    if grep -qiE 'systemctl (suspend|reboot|poweroff|halt)|/sys/power/state' "$LAUNCH_DIR/$unit"; then
        bad "$unit has no power commands"
    else
        ok "$unit has no power commands"
    fi
done
# ExecStopPost order: within its line, reset-failed must come before
# the xochitl start.
order=$(grep '^ExecStopPost=.*reset-failed' "$LAUNCH_DIR/$APP" | awk '{ r=index($0,"reset-failed xochitl"); s=index($0,"systemctl start xochitl"); print (r > 0 && s > r) ? "ok" : "bad" }')
if [ "$order" = ok ]; then
    ok "folio-app resets xochitl's counter before starting it"
else
    bad "folio-app resets xochitl's counter before starting it" "ExecStopPost line: $(grep '^ExecStopPost=' "$LAUNCH_DIR/$APP")"
fi

echo "== five-finger quit with a hung core"
# The shell blocks on a hung core for STOP + terminate + kill. That must end
# before systemd's stop timeout, and before the watchdog even when the last
# ping was a full period ago.
SHELL_DIR="$LAUNCH_DIR/../shell"
const() { sed -n "s/^constexpr int $2 = \([0-9]*\);.*/\1/p" "$SHELL_DIR/$1"; }
unit_secs() { sed -n "s/^$1=\([0-9]*\)\$/\1/p" "$LAUNCH_DIR/$APP"; }
flush=$(const core_link.cpp kStopFlushMs); stop=$(const core_link.cpp kStopWaitMs)
kill_ms=$(const core_link.cpp kKillWaitMs); ping=$(const main.cpp kWatchdogPingMs)
if [ -n "$flush" ] && [ -n "$stop" ] && [ -n "$kill_ms" ] && [ -n "$ping" ]; then
    worst=$((flush + stop + 2 * kill_ms))
    if [ "$worst" -lt $(($(unit_secs TimeoutStopSec) * 1000)) ]; then ok "a hung core is killed within TimeoutStopSec ($worst ms)"; else bad "a hung core is killed within TimeoutStopSec" "$worst ms"; fi
    if [ $((worst + ping)) -lt $(($(unit_secs WatchdogSec) * 1000)) ]; then ok "and before the watchdog fires"; else bad "and before the watchdog fires" "$((worst + ping)) ms"; fi
else
    bad "shutdown constants found in the shell sources" "flush=$flush stop=$stop kill=$kill_ms ping=$ping"
fi

echo "== folio-app ExecStart: log cap"
# Runs the unit's own sh line with fake paths ($$ is systemd's escape for $).
run_exec_start() {
    body=$(sed -n "s/^ExecStart=\/bin\/sh -c '\(.*\)'\$/\1/p" "$LAUNCH_DIR/$APP" \
        | sed -e 's/\$\$/$/g' -e "s#/usr/bin/systemctl#$BIN/systemctl#g" -e "s#/home/root/folio#$FAKE_ROOT/folio#g")
    OUT=$(sh -c "$body" 2>&1); RC=$?
}
app_tablet() {
    new_tablet "$1"
    mkdir -p "$FAKE_ROOT/folio/state"
    printf '#!/bin/sh\necho shell ran\n' > "$FAKE_ROOT/folio/bin/folio-shell"
    chmod +x "$FAKE_ROOT/folio/bin/folio-shell"
    LOGF="$FAKE_ROOT/folio/state/folio.log"
}
size_of() { wc -c < "$1" | tr -d ' '; }
app_tablet cap-none
run_exec_start
expect_rc "starts with no log" 0
if [ "$(cat "$LOGF")" = "shell ran" ]; then ok "the shell logs to folio.log"; else bad "the shell logs to folio.log" "$OUT"; fi
app_tablet cap-big
dd if=/dev/zero of="$LOGF" bs=1048577 count=1 2>/dev/null
echo older > "$LOGF.1"
run_exec_start
expect_rc "starts with a big log" 0
if [ "$(size_of "$LOGF.1")" = 1048577 ] && [ "$(size_of "$LOGF")" = 10 ]; then ok "a log over 1 MB becomes folio.log.1"; else bad "a log over 1 MB becomes folio.log.1" "$OUT"; fi
app_tablet cap-small
dd if=/dev/zero of="$LOGF" bs=1048576 count=1 2>/dev/null
run_exec_start
expect_absent "a log of 1 MB is kept" "$LOGF.1"
app_tablet cap-fail
dd if=/dev/zero of="$LOGF" bs=1048577 count=1 2>/dev/null
printf '#!/bin/sh\nexit 1\n' > "$BIN/mv"; chmod +x "$BIN/mv"
run_exec_start
rm -f "$BIN/mv"
expect_rc "a failed rename does not block the start" 0
if [ "$(size_of "$LOGF")" = 1048587 ]; then ok "the shell still ran after a failed rename"; else bad "the shell still ran after a failed rename" "$OUT"; fi

echo "== wifi-restore"
RESTORE="$LAUNCH_DIR/wifi-restore.sh"
if sh -n "$RESTORE" 2>/dev/null; then ok "parses: wifi-restore.sh"; else bad "parses: wifi-restore.sh"; fi
for unit in $APP $LAU; do
    check_line $unit "=-/usr/bin/env timeout 5 /bin/sh /home/root/folio/wifi-restore.sh" "$unit gives Wi-Fi back, bounded and harmless"
done
first=$(grep '^ExecStopPost=' "$LAUNCH_DIR/$APP" | head -n 1)
case "$first" in *wifi-restore.sh) ok "folio-app gives Wi-Fi back before xochitl starts" ;; *) bad "folio-app gives Wi-Fi back before xochitl starts" "$first" ;; esac
if grep -qi suspend "$RESTORE"; then bad "wifi-restore has no power commands"; else ok "wifi-restore has no power commands"; fi
# A fake nmcli that fails its first FAKE_NMCLI_FAILS calls.
cat > "$BIN/nmcli" <<'EOF'
#!/bin/sh
echo "nmcli $*" >> "$FAKE_LOG"
[ "$(grep -c '^nmcli ' "$FAKE_LOG")" -gt "${FAKE_NMCLI_FAILS:-0}" ]
EOF
printf '#!/bin/sh\nexit 0\n' > "$BIN/sleep"
chmod +x "$BIN/nmcli" "$BIN/sleep"
wifi_tablet() {
    new_tablet "$1"
    mkdir -p "$FAKE_ROOT/folio/state"
    cp "$RESTORE" "$FAKE_ROOT/folio/"
    MARKER="$FAKE_ROOT/folio/state/wifi-was-on"
    : > "$MARKER"
}
run_restore() { OUT=$(sh "$FAKE_ROOT/folio/wifi-restore.sh" 2>&1); RC=$?; }
nmcli_calls() { grep -c '^nmcli ' "$FAKE_LOG" || true; }
wifi_tablet wifi-on
run_restore
expect_rc "the marker turns Wi-Fi on" 0
if grep -qx 'nmcli radio wifi on' "$FAKE_LOG"; then ok "with nmcli radio wifi on"; else bad "with nmcli radio wifi on" "$(cat "$FAKE_LOG")"; fi
expect_absent "and the marker goes" "$MARKER"
wifi_tablet wifi-none
rm -f "$MARKER"
run_restore
expect_rc "no marker: nothing to do" 0
if [ "$(nmcli_calls)" = 0 ]; then ok "no marker: Wi-Fi is left alone"; else bad "no marker: Wi-Fi is left alone" "$(cat "$FAKE_LOG")"; fi
wifi_tablet wifi-late
FAKE_NMCLI_FAILS=2 run_restore
expect_rc "a NetworkManager that is late is asked again" 0
expect_absent "then the marker goes" "$MARKER"
wifi_tablet wifi-fails
FAKE_NMCLI_FAILS=99 run_restore
expect_rc "an nmcli that fails" 1
expect_exists "keeps the marker" "$MARKER"
for unit in folio folio-app; do
    wifi_tablet "wifi-live-$unit"
    printf 'active' > "$FAKE_ROOT/units/$unit.state"
    run_restore
    if [ "$(nmcli_calls)" = 0 ] && [ -e "$MARKER" ]; then ok "left alone while $unit runs"; else bad "left alone while $unit runs" "$(cat "$FAKE_LOG")"; fi
    printf 'deactivating' > "$FAKE_ROOT/units/$unit.state"
    run_restore
    expect_absent "given back when $unit ends" "$MARKER"
done
wifi_tablet wifi-off
rm -f "$MARKER"
OFF="$FAKE_ROOT/folio/state/wifi-was-off"
echo another-boot > "$OFF"
run_restore
expect_rc "the other marker turns Wi-Fi off" 0
if grep -qx 'nmcli radio wifi off' "$FAKE_LOG"; then ok "with nmcli radio wifi off"; else bad "with nmcli radio wifi off" "$(cat "$FAKE_LOG")"; fi
expect_absent "and that marker goes" "$OFF"
wifi_tablet wifi-off-fails
rm -f "$MARKER"
: > "$FAKE_ROOT/folio/state/wifi-was-off"
FAKE_NMCLI_FAILS=99 run_restore
expect_exists "a failed off keeps its marker" "$FAKE_ROOT/folio/state/wifi-was-off"
wifi_tablet wifi-both
: > "$FAKE_ROOT/folio/state/wifi-was-off"
run_restore
if [ "$(grep '^nmcli ' "$FAKE_LOG")" = 'nmcli radio wifi on' ]; then ok "of both markers on wins"; else bad "of both markers on wins" "$(cat "$FAKE_LOG")"; fi
expect_absent "both go (on)" "$MARKER"
expect_absent "both go (off)" "$FAKE_ROOT/folio/state/wifi-was-off"
rm -f "$BIN/nmcli" "$BIN/sleep"

echo "== enable"
new_tablet enable-ok
run_enable --yes
expect_rc "enable succeeds" 0
expect_same "binary installed" "$FAKE_BIN" "$FAKE_ROOT/folio/bin/folio-launch"
expect_same "folio-app unit installed" "$LAUNCH_DIR/folio-app.service" "$FAKE_ROOT/etc/systemd/system/folio-app.service"
expect_same "folio-launch unit installed" "$LAUNCH_DIR/folio-launch.service" "$FAKE_ROOT/etc/systemd/system/folio-launch.service"
expect_same "wifi-restore.sh installed" "$LAUNCH_DIR/wifi-restore.sh" "$FAKE_ROOT/folio/wifi-restore.sh"
expect_exists "watcher enabled marker" "$FAKE_ROOT/enabled/folio-launch"
expect_absent "folio-app NOT enabled" "$FAKE_ROOT/enabled/folio-app"
if grep -q 'systemctl start folio-launch.service' "$FAKE_LOG"; then ok "watcher started"; else bad "watcher started" "$(cat "$FAKE_LOG")"; fi
if grep -qE 'systemctl (start|stop|disable|enable) (xochitl|folio-app)' "$FAKE_LOG"; then
    bad "enable never starts/stops xochitl or folio-app" "$(grep systemctl "$FAKE_LOG")"
else
    ok "enable never starts/stops xochitl or folio-app"
fi
if grep -qE 'systemctl (suspend|reboot|poweroff)' "$FAKE_LOG"; then bad "enable has no power commands"; else ok "enable has no power commands"; fi
expect_out "enable warns about OS updates" "OS update"
expect_out "enable tells the reboot check" "systemctl is-enabled folio-launch"
expect_out "enable reports the watcher active" "watcher enabled and active"

echo "== enable twice (idempotent)"
run_enable --yes
expect_rc "second enable succeeds" 0
expect_same "binary still installed" "$FAKE_BIN" "$FAKE_ROOT/folio/bin/folio-launch"

echo "== enable prompt"
new_tablet enable-prompt-no
OUT=$(printf 'no\n' | bash "$LAUNCH_DIR/enable.sh" --bin "$FAKE_BIN" 2>&1); RC=$?
expect_rc "answering no aborts with rc 1" 1
expect_absent "nothing installed after no" "$FAKE_ROOT/folio/bin/folio-launch"
expect_absent "no units after no" "$FAKE_ROOT/etc/systemd/system/folio-launch.service"
new_tablet enable-prompt-yes
OUT=$(printf 'yes\n' | bash "$LAUNCH_DIR/enable.sh" --bin "$FAKE_BIN" 2>&1); RC=$?
expect_rc "answering yes installs" 0
expect_exists "installed after yes" "$FAKE_ROOT/folio/bin/folio-launch"

echo "== enable refusals"
new_tablet enable-model
printf 'Kindle 5\000' > "$FAKE_ROOT/model"
run_enable --yes
expect_rc "wrong model refused" 1
expect_absent "nothing installed for wrong model" "$FAKE_ROOT/folio/bin/folio-launch"
new_tablet enable-tmpfs
printf 'tmpfs /etc tmpfs rw 0 0\n' > "$FAKE_ROOT/mounts"
run_enable --yes
expect_rc "tmpfs /etc refused" 1
expect_out "tmpfs refusal explains reboot loss" "tmpfs"
expect_absent "nothing installed on tmpfs /etc" "$FAKE_ROOT/folio/bin/folio-launch"
expect_absent "no units on tmpfs /etc" "$FAKE_ROOT/etc/systemd/system/folio-launch.service"
new_tablet enable-space
FAKE_FREE_KB=2048 run_enable --yes
expect_rc "low /home space refused" 1
unset FAKE_FREE_KB; export FAKE_FREE_KB=900000
new_tablet enable-nobin
OUT=$(bash "$LAUNCH_DIR/enable.sh" --bin "$WORK/does-not-exist" --yes 2>&1); RC=$?
expect_rc "missing binary refused" 1
expect_out "missing binary says so" "no folio-launch binary"

run_enable --help
expect_rc "enable --help exits 0" 0
expect_out "help shows usage" "remarkable/launch/enable.sh"

echo "== enable from an unpacked kit"
KITDIR="$WORK/a kit"
mkdir -p "$KITDIR/bin"
cp "$LAUNCH_DIR"/enable.sh "$LAUNCH_DIR"/disable.sh "$LAUNCH_DIR"/wifi-restore.sh "$LAUNCH_DIR"/*.service "$KITDIR/"
cp "$FAKE_BIN" "$KITDIR/bin/folio-launch"
new_tablet enable-kit
OUT=$(bash "$KITDIR/enable.sh" --yes 2>&1); RC=$?
expect_rc "enable finds bin/folio-launch beside itself" 0
expect_same "the kit's binary is installed" "$KITDIR/bin/folio-launch" "$FAKE_ROOT/folio/bin/folio-launch"
expect_same "the kit's unit is installed" "$KITDIR/folio-app.service" "$FAKE_ROOT/etc/systemd/system/folio-app.service"
OUT=$(bash "$KITDIR/disable.sh" --yes 2>&1); RC=$?
expect_rc "disable from the kit" 0
expect_absent "the watcher is removed" "$FAKE_ROOT/folio/bin/folio-launch"

echo "== disable"
new_tablet disable-ok
run_enable --yes
run_disable --yes
expect_rc "disable succeeds" 0
expect_absent "binary removed" "$FAKE_ROOT/folio/bin/folio-launch"
expect_absent "folio-app unit removed" "$FAKE_ROOT/etc/systemd/system/folio-app.service"
expect_absent "folio-launch unit removed" "$FAKE_ROOT/etc/systemd/system/folio-launch.service"
expect_absent "watcher disabled marker gone" "$FAKE_ROOT/enabled/folio-launch"
if grep -q 'systemctl disable --now folio-launch.service' "$FAKE_LOG"; then ok "watcher disabled with --now"; else bad "watcher disabled with --now" "$(cat "$FAKE_LOG")"; fi
run_disable --yes
expect_rc "second disable succeeds (idempotent)" 0

echo "== disable while folio-app runs (stock UI must return)"
new_tablet disable-app
run_enable --yes
printf 'active' > "$FAKE_ROOT/units/folio-app.state"
printf 'inactive' > "$FAKE_ROOT/units/xochitl.state"
run_disable --yes
expect_rc "disable with folio-app running succeeds" 0
if grep -q 'systemctl stop folio-app.service' "$FAKE_LOG"; then ok "folio-app stopped first"; else bad "folio-app stopped first" "$(cat "$FAKE_LOG")"; fi
if [ "$(cat "$FAKE_ROOT/units/xochitl.state")" = active ]; then ok "xochitl is back after folio-app stop"; else bad "xochitl is back after folio-app stop" "state: $(cat "$FAKE_ROOT/units/xochitl.state")"; fi

echo "== disable when folio-app starts after the first look"
new_tablet disable-late
run_enable --yes
: > "$FAKE_ROOT/late-start"
OUT=$(printf 'yes\n' | bash "$LAUNCH_DIR/disable.sh" 2>&1); RC=$?
expect_rc "disable with a late folio-app start succeeds" 0
expect_out "the first look saw it inactive" "folio-app: inactive"
if grep -q 'systemctl stop folio-app.service' "$FAKE_LOG"; then ok "the late folio-app is stopped"; else bad "the late folio-app is stopped" "$OUT"; fi
if [ "$(cat "$FAKE_ROOT/units/xochitl.state")" = active ]; then ok "xochitl is back after the late start"; else bad "xochitl is back after the late start"; fi
expect_absent "unit removed after the late start" "$FAKE_ROOT/etc/systemd/system/folio-app.service"

echo "== disable when xochitl does not return"
new_tablet disable-no-stock
run_enable --yes
printf 'active' > "$FAKE_ROOT/units/folio-app.state"
printf 'inactive' > "$FAKE_ROOT/units/xochitl.state"
: > "$FAKE_ROOT/no-stock"
export FOLIO_STOP_WAIT_SECS=1
run_disable --yes
unset FOLIO_STOP_WAIT_SECS
expect_rc "disable fails while xochitl is down" 1
expect_out "it says how to restore the stock UI" "systemctl reset-failed xochitl && systemctl start xochitl"
expect_exists "folio-app unit kept while xochitl is down" "$FAKE_ROOT/etc/systemd/system/folio-app.service"

echo "== disable prompt"
new_tablet disable-prompt
run_enable --yes
OUT=$(printf 'no\n' | bash "$LAUNCH_DIR/disable.sh" 2>&1); RC=$?
expect_rc "disable answering no aborts" 1
expect_exists "nothing removed after no" "$FAKE_ROOT/folio/bin/folio-launch"
OUT=$(printf 'yes\n' | bash "$LAUNCH_DIR/disable.sh" 2>&1); RC=$?
expect_rc "disable answering yes removes" 0
expect_absent "removed after yes" "$FAKE_ROOT/folio/bin/folio-launch"

run_disable --help
expect_rc "disable --help exits 0" 0

echo
echo "passed: $PASS  failed: $FAIL"
[ "$FAIL" -eq 0 ]
