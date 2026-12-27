#!/usr/bin/env bash
# Tests for the reMarkable 2 Mac scripts: fetch-build.sh, install.sh, add-books.sh,
# run.sh, stop.sh and stage-kit.sh, and the kit it makes, unpacked with no repo
# around it (lib-ssh.sh is their shared ssh helper).
#
#   bash remarkable/scripts/test-scripts.sh
#
# No tablet and no GitHub. Fake ssh, scp, gh, systemctl, df and sha256sum come
# first on PATH. The fake ssh runs the remote command locally, with
# /home/root/folio and the device-tree model mapped under a scratch "tablet".
# The scripts run from a scratch git repo that ignores /target, so the real
# checkout and the real tablet are never touched. Runs on bash 3.2.

set -u

HERE=$(cd "$(dirname "$0")" && pwd -P)
SRC_ROOT=$(cd "$HERE/../.." && pwd -P)
WORK=$(mktemp -d "${TMPDIR:-/tmp}/rm-scripts-test.XXXXXX")
trap 'rm -rf "$WORK"' EXIT

PASS=0
FAIL=0
ok() { PASS=$((PASS + 1)); echo "ok   $1"; }
bad() { FAIL=$((FAIL + 1)); echo "FAIL $1"; [ -n "${2:-}" ] && printf '     %s\n' "$2"; }
expect_rc() { if [ "$RC" -eq "$2" ]; then ok "$1"; else bad "$1" "rc $RC, want $2: $OUT"; fi; }
expect_out() {
    if printf '%s\n' "$OUT" | grep -q -F -- "$2"; then ok "$1"; else bad "$1" "missing \"$2\" in: $OUT"; fi
}
expect_same() { if cmp -s "$2" "$3"; then ok "$1"; else bad "$1" "$2 differs from $3"; fi; }
expect_absent() {
    if [ ! -e "$2" ] && [ ! -L "$2" ]; then ok "$1"; else bad "$1" "exists: $2"; fi
}
expect_no_leftovers() {
    n=$(find "$FAKE_ROOT/folio" \( -name '*.new-*' -o -name '.add-*' \) | wc -l | tr -d ' ')
    if [ "$n" = 0 ]; then ok "$1"; else bad "$1" "$n temporary file(s) left"; fi
}

# --- Fakes ------------------------------------------------------------------

. "$HERE/test-fakes.sh"
make_fakes "$WORK/bin"
BIN="$WORK/bin"

export PATH="$BIN:$PATH"
export HOME="$WORK/home"
mkdir -p "$HOME"
export FAKE_LOG="$WORK/log.txt"
export FAKE_ART="$WORK/art"
export FAKE_FREE_KB=900000
export FAKE_FOLIO_STATE=inactive
export FAKE_GH_LATEST="42 abc1234"
export FAKE_GH_VIEW="42 success abc1234"

# --- Fixtures and scratch repo -----------------------------------------------

# An ELF32 ARM header (file(1) reads it as 32-bit ARM) and an x86-64 one.
printf '\177ELF\001\001\001\000\000\000\000\000\000\000\000\000\002\000\050\000\001\000\000\000\000\000\000\000\000\000\000\000\000\000\000\000\000\000\000\000\064\000\040\000\001\000\000\000\000\000\000\000\000\000\000\000\000\000\000\000\000\000\000\000\000\000\000\000\000\000\000\000\000\000\000' > "$WORK/arm.bin"
printf '\177ELF\002\001\001\000\000\000\000\000\000\000\000\000\002\000\076\000' > "$WORK/x86.bin"

make_artifacts() {
    rm -rf "$FAKE_ART"
    mkdir -p "$FAKE_ART/core" "$FAKE_ART/shell"
    cp "$WORK/arm.bin" "$FAKE_ART/core/folio-remarkable"
    cp "$WORK/arm.bin" "$FAKE_ART/shell/folio-shell"
    printf '#!/bin/sh\necho run\n' > "$FAKE_ART/shell/run-on-tablet.sh"
    (cd "$FAKE_ART/shell" && shasum -a 256 folio-shell run-on-tablet.sh > SHA256SUMS)
}

REPO="$WORK/repo"
mkdir -p "$REPO/remarkable/scripts"
(cd "$REPO" && git init -q && printf '/target\n' > .gitignore)
cp "$HERE"/fetch-build.sh "$HERE"/install.sh "$HERE"/add-books.sh "$HERE"/lib-ssh.sh \
   "$HERE"/run.sh "$HERE"/stop.sh "$REPO/remarkable/scripts/"
mkdir -p "$REPO/remarkable/launch"
cp "$SRC_ROOT/remarkable/launch/wifi-restore.sh" "$REPO/remarkable/launch/"
KIT="$REPO/target/remarkable-kit"
GOOD_KIT="$WORK/kit-good"

# A fresh scratch tablet: model, /home/root/folio with books/ and state/.
new_tablet() {
    FAKE_ROOT="$WORK/tablet-$1"
    rm -rf "$FAKE_ROOT"
    mkdir -p "$FAKE_ROOT/folio/books" "$FAKE_ROOT/folio/state" "$FAKE_ROOT/folio/bin"
    printf 'reMarkable 2.0\000' > "$FAKE_ROOT/model"
    export FAKE_ROOT
    : > "$FAKE_LOG"
}

run_fetch() { OUT=$(bash "$REPO/remarkable/scripts/fetch-build.sh" "$@" 2>&1); RC=$?; }
run_install() { OUT=$(bash "$REPO/remarkable/scripts/install.sh" "$@" 2>&1); RC=$?; }
run_add() { OUT=$(bash "$REPO/remarkable/scripts/add-books.sh" "$@" 2>&1); RC=$?; }
run_run() { OUT=$(bash "$REPO/remarkable/scripts/run.sh" "$@" 2>&1); RC=$?; }
run_stop() { OUT=$(bash "$REPO/remarkable/scripts/stop.sh" "$@" 2>&1); RC=$?; }
# Number of ssh and scp calls the fakes logged since new_tablet.
ssh_calls() { grep -c '^ssh ' "$FAKE_LOG" || true; }
scp_calls() { grep -c '^scp ' "$FAKE_LOG" || true; }
ssh_dirs() { ls -d /tmp/folio-ssh.* 2>/dev/null | wc -l | tr -d ' '; }

echo "== syntax"
for s in "$HERE"/*.sh "$SRC_ROOT/remarkable/shell/run-on-tablet.sh"; do
    if bash -n "$s" 2>/dev/null || sh -n "$s" 2>/dev/null; then ok "parses: $(basename "$s")"; else bad "parses: $(basename "$s")"; fi
done
if command -v shellcheck >/dev/null 2>&1; then
    if shellcheck -S warning -e SC2120 "$HERE"/fetch-build.sh "$HERE"/install.sh "$HERE"/add-books.sh \
        "$HERE"/lib-ssh.sh "$HERE"/run.sh "$HERE"/stop.sh "$HERE"/stage-kit.sh "$HERE"/test-scripts.sh "$HERE"/test-fakes.sh; then
        ok "shellcheck"
    else
        bad "shellcheck"
    fi
else
    echo "skip shellcheck (not installed)"
fi

echo "== fetch-build"
make_artifacts
run_fetch --help
expect_rc "help exits 0" 0
expect_out "help shows the usage header" "remarkable/scripts/fetch-build.sh [--run ID]"
run_fetch --bogus
expect_rc "unknown option exits 2" 2
make_artifacts
run_fetch
expect_rc "latest good run is fetched" 0
expect_out "reports the run and commit" "run: 42 commit: abc1234"
if grep -q -- '--status success' "$FAKE_LOG" && grep -q -- '--branch main' "$FAKE_LOG"; then
    ok "gh asks for successful runs on main"
else
    bad "gh asks for successful runs on main" "$(cat "$FAKE_LOG")"
fi
grep -q 'select(.event != "pull_request")' "$FAKE_LOG" && ok "a pull request's run is never taken" || bad "a pull request's run is never taken"
: > "$FAKE_LOG"
RM_BRANCH=other run_fetch
grep -q -- '--branch other' "$FAKE_LOG" && ok "RM_BRANCH chooses the branch" || bad "RM_BRANCH chooses the branch" "$(cat "$FAKE_LOG")"
run_fetch
for f in bin/folio-remarkable bin/folio-shell run-on-tablet.sh wifi-restore.sh BUILD.txt; do
    [ -f "$KIT/$f" ] && ok "kit has $f" || bad "kit has $f"
done
expect_out "BUILD.txt has the run id" "run: 42"
expect_out "BUILD.txt has the commit" "commit: abc1234"
run_fetch --run 42
expect_rc "a given successful run is fetched" 0
rm -rf "$GOOD_KIT"
cp -R "$KIT" "$GOOD_KIT"
FAKE_GH_VIEW="42 failure abc1234" run_fetch --run 42
expect_rc "a failed run is refused" 1
expect_out "failed run refusal says why" "did not succeed"
run_fetch --run 4x2
expect_rc "a non-numeric run id is refused" 1
FAKE_GH_LATEST="" run_fetch
expect_rc "no successful run is refused" 1
make_artifacts
cp "$WORK/x86.bin" "$FAKE_ART/core/folio-remarkable"
run_fetch
expect_rc "an x86-64 binary is refused" 1
expect_out "non-ARM refusal says why" "not a 32-bit ARM ELF"
expect_same "old kit kept after refusal" "$KIT/BUILD.txt" "$GOOD_KIT/BUILD.txt"
make_artifacts
printf x >> "$FAKE_ART/shell/folio-shell"
run_fetch
expect_rc "SHA256SUMS mismatch is refused" 1
make_artifacts
mv "$REPO/.gitignore" "$WORK/gitignore.off"
run_fetch
expect_rc "an unignored kit directory is refused" 1
mv "$WORK/gitignore.off" "$REPO/.gitignore"
expect_same "old kit kept after refusals" "$KIT/bin/folio-shell" "$GOOD_KIT/bin/folio-shell"

fresh_kit() {
    rm -rf "$KIT"
    cp -R "$GOOD_KIT" "$KIT"
}

echo "== install"
new_tablet install-ok
fresh_kit
echo state > "$FAKE_ROOT/folio/state/keep.txt"
echo book > "$FAKE_ROOT/folio/books/keep.epub"
cp "$FAKE_ROOT/folio/state/keep.txt" "$WORK/keep-state"
cp "$FAKE_ROOT/folio/books/keep.epub" "$WORK/keep-book"
run_install
expect_rc "install to a reMarkable 2 succeeds" 0
for f in bin/folio-remarkable bin/folio-shell run-on-tablet.sh wifi-restore.sh BUILD.txt; do
    expect_same "installed $f matches the kit" "$KIT/$f" "$FAKE_ROOT/folio/$f"
done
expect_no_leftovers "no temporary files left after install"
expect_same "state/ untouched" "$WORK/keep-state" "$FAKE_ROOT/folio/state/keep.txt"
expect_same "books/ untouched" "$WORK/keep-book" "$FAKE_ROOT/folio/books/keep.epub"
expect_out "prints the run command" "cd /home/root/folio && sh run-on-tablet.sh"
expect_out "prints the restore command" "systemctl reset-failed xochitl && systemctl start xochitl"
if grep -a 'systemctl' "$FAKE_LOG" | grep -a -v 'is-active' >/dev/null; then
    bad "install never starts or stops a unit" "$(grep -a systemctl "$FAKE_LOG")"
else
    ok "install never starts or stops a unit"
fi

last_line() { printf '%s\n' "$OUT" | tail -n 1; }
new_tablet install-old-unit
fresh_kit
mkdir -p "$FAKE_ROOT/etc/systemd/system"
echo '[Service]' > "$FAKE_ROOT/etc/systemd/system/folio-app.service"
run_install
expect_rc "install over an old folio-app unit succeeds" 0
case "$(last_line)" in
    "NOW RUN: bash $REPO/remarkable/scripts/../launch/enable.sh "*) ok "the last line says to run enable.sh" ;;
    *) bad "the last line says to run enable.sh" "$OUT" ;;
esac
expect_same "the files are installed all the same" "$KIT/wifi-restore.sh" "$FAKE_ROOT/folio/wifi-restore.sh"
: > "$KIT/enable.sh"
cp "$REPO/remarkable/scripts/install.sh" "$REPO/remarkable/scripts/lib-ssh.sh" "$KIT/"
OUT=$(bash "$KIT/install.sh" --host tablet.local 2>&1)
case "$(last_line)" in
    "NOW RUN: bash $KIT/enable.sh --host tablet.local "*) ok "in a kit it names the kit's enable.sh" ;;
    *) bad "in a kit it names the kit's enable.sh" "$OUT" ;;
esac
echo 'ExecStopPost=-wifi-restore.sh' > "$FAKE_ROOT/etc/systemd/system/folio-app.service"
fresh_kit
run_install
if printf '%s\n' "$OUT" | grep -q 'NOW RUN'; then bad "a new unit needs no enable.sh" "$OUT"; else ok "a new unit needs no enable.sh"; fi

new_tablet install-model
fresh_kit
printf 'Kindle 5\000' > "$FAKE_ROOT/model"
run_install
expect_rc "a non reMarkable 2 model is refused" 1
expect_out "model refusal says why" "not a reMarkable 2"
expect_absent "nothing copied to a refused model" "$FAKE_ROOT/folio/bin/folio-remarkable"

new_tablet install-space
fresh_kit
FAKE_FREE_KB=10000 run_install
expect_rc "less than 50 MB free is refused" 1
expect_absent "nothing copied when short of space" "$FAKE_ROOT/folio/bin/folio-remarkable"

new_tablet install-active
fresh_kit
FAKE_FOLIO_STATE=active run_install
expect_rc "an active folio unit is refused" 1
expect_out "active refusal says why" "is active"
expect_absent "nothing copied while folio runs" "$FAKE_ROOT/folio/bin/folio-remarkable"

new_tablet install-down
fresh_kit
FAKE_SSH_DOWN=1 run_install
expect_rc "an unreachable tablet is refused" 1

new_tablet install-old
fresh_kit
echo old > "$FAKE_ROOT/folio/bin/folio-shell"
FAKE_SCP_CORRUPT=1 run_install
expect_rc "a hash mismatch is refused" 1
expect_out "mismatch refusal says why" "sha256 mismatch"
[ "$(cat "$FAKE_ROOT/folio/bin/folio-shell")" = old ] && ok "old binary kept after a mismatch" \
    || bad "old binary kept after a mismatch"
expect_no_leftovers "no temporary files left after a mismatch"

new_tablet install-tamper
fresh_kit
printf x >> "$KIT/bin/folio-shell"
run_install
expect_rc "a local kit that does not match BUILD.txt is refused" 1
expect_absent "nothing copied from a tampered kit" "$FAKE_ROOT/folio/bin/folio-shell"

new_tablet install-nokit
rm -rf "$KIT"
run_install
expect_rc "no kit is refused" 1
fresh_kit

echo "== add-books"
SRC="$WORK/src"
rm -rf "$SRC"
mkdir -p "$SRC"
printf 'plain text\n' > "$SRC/Plain Book.txt"
printf 'epub bytes\n' > "$SRC/नमस्ते दुनिया.epub"
printf '# quoted\n' > "$SRC/it's \"quoted\".md"
printf 'dash\n' > "$SRC/-dash.txt"
printf 'pdf\n' > "$SRC/paper.pdf"
printf 'doc\n' > "$SRC/notes.docx"

run_add --help
expect_rc "add-books help exits 0" 0
new_tablet add-ok
run_add "$SRC/Plain Book.txt" "$SRC/नमस्ते दुनिया.epub" "$SRC/it's \"quoted\".md" "$SRC/-dash.txt"
expect_rc "odd file names are copied" 0
expect_out "reports the copy count" "done: 4 copied, 0 already there"
expect_same "plain name copied intact" "$SRC/Plain Book.txt" "$FAKE_ROOT/folio/books/Plain Book.txt"
expect_same "Hindi name copied intact" "$SRC/नमस्ते दुनिया.epub" "$FAKE_ROOT/folio/books/नमस्ते दुनिया.epub"
expect_same "quotes in name copied intact" "$SRC/it's \"quoted\".md" "$FAKE_ROOT/folio/books/it's \"quoted\".md"
expect_same "name starting with a dash copied intact" "$SRC/-dash.txt" "$FAKE_ROOT/folio/books/-dash.txt"
expect_no_leftovers "no temporary files left after add"
if grep systemctl "$FAKE_LOG" >/dev/null; then bad "add-books never calls systemctl"; else ok "add-books never calls systemctl"; fi

new_tablet add-pdf
run_add "$SRC/paper.pdf"
expect_rc "a PDF is accepted" 0
expect_same "PDF copied intact" "$SRC/paper.pdf" "$FAKE_ROOT/folio/books/paper.pdf"
dd if=/dev/zero of="$SRC/big.pdf" bs=1048576 count=129 2>/dev/null
run_add "$SRC/big.pdf"
expect_rc "a PDF over 128 MB is refused" 1
expect_out "oversize refusal says why" "larger than 128 MB"
expect_absent "oversize PDF not copied" "$FAKE_ROOT/folio/books/big.pdf"
dd if=/dev/zero of="$SRC/edge.pdf" bs=1048576 count=128 2>/dev/null
run_add "$SRC/edge.pdf"
expect_rc "a PDF of exactly 128 MB is accepted" 0
run_add "$SRC/notes.docx"
expect_rc "other types are refused" 1
expect_out "other type refusal names the types" "only .epub, .md, .txt and .pdf"
run_add "$SRC/Plain Book.txt" "$SRC/Plain Book.txt"
expect_rc "two files with one name are refused" 1
run_add
expect_rc "no files is a usage error" 2

new_tablet add-clash
printf 'other\n' > "$FAKE_ROOT/folio/books/Plain Book.txt"
run_add "$SRC/Plain Book.txt" "$SRC/-dash.txt"
expect_rc "a different file with the same name is refused" 1
expect_out "clash refusal names --replace" "use --replace"
[ "$(cat "$FAKE_ROOT/folio/books/Plain Book.txt")" = other ] && ok "existing book kept" || bad "existing book kept"
expect_absent "nothing else copied when one clashes" "$FAKE_ROOT/folio/books/-dash.txt"
run_add --replace "$SRC/Plain Book.txt"
expect_rc "--replace overwrites a different file" 0
expect_same "--replace wrote the new content" "$SRC/Plain Book.txt" "$FAKE_ROOT/folio/books/Plain Book.txt"

new_tablet add-same
cp "$SRC/-dash.txt" "$FAKE_ROOT/folio/books/-dash.txt"
run_add "$SRC/-dash.txt"
expect_rc "the same content already there is skipped" 0
expect_out "skip is reported" "already there, same content"

new_tablet add-mismatch
FAKE_SCP_CORRUPT=1 run_add "$SRC/Plain Book.txt"
expect_rc "a hash mismatch is refused" 1
expect_absent "mismatched book not kept" "$FAKE_ROOT/folio/books/Plain Book.txt"
expect_no_leftovers "no temporary files left after a mismatch"

new_tablet add-model
printf 'Kindle 5\000' > "$FAKE_ROOT/model"
run_add "$SRC/Plain Book.txt"
expect_rc "add-books refuses a non reMarkable 2" 1
expect_absent "nothing copied to a refused model" "$FAKE_ROOT/folio/books/Plain Book.txt"

new_tablet add-space
FAKE_FREE_KB=100 run_add "$SRC/Plain Book.txt"
expect_rc "add-books refuses when short of space" 1

echo "== connection"
new_tablet conn-drop
FAKE_SSH_FAILS=1 run_add "$SRC/Plain Book.txt"
expect_rc "a dropped connection then success is retried" 0
expect_out "the retry is reported" "retry 2 of 3"
expect_same "book copied after the dropped connection" "$SRC/Plain Book.txt" "$FAKE_ROOT/folio/books/Plain Book.txt"

new_tablet conn-three
FAKE_SSH_DOWN=1 run_add "$SRC/Plain Book.txt"
expect_rc "three connection failures are refused" 1
expect_out "refusal after three tries says so" "cannot reach"
[ "$(ssh_calls)" = 3 ] && ok "ssh is tried exactly three times" || bad "ssh is tried exactly three times" "$(ssh_calls) calls"

new_tablet conn-refuse
FAKE_SSH_EXIT=1 run_add "$SRC/Plain Book.txt"
expect_rc "a refusal (exit 1) is refused" 1
[ "$(ssh_calls)" = 1 ] && ok "a refusal is not retried" || bad "a refusal is not retried" "$(ssh_calls) calls"

new_tablet conn-scp
FAKE_SCP_FAILS=1 run_add "$SRC/Plain Book.txt"
expect_rc "a failed scp is retried" 0
[ "$(scp_calls)" = 2 ] && ok "scp ran twice" || bad "scp ran twice" "$(scp_calls) calls"
expect_same "book copied after the failed scp" "$SRC/Plain Book.txt" "$FAKE_ROOT/folio/books/Plain Book.txt"

new_tablet conn-socket
before=$(ssh_dirs)
run_add "$SRC/Plain Book.txt"
after=$(ssh_dirs)
[ "$before" = "$after" ] && ok "the shared socket directory is removed" || bad "the shared socket directory is removed" "$before before, $after after"

echo "== folio-launch"
make_artifacts
cp "$WORK/arm.bin" "$FAKE_ART/core/folio-launch"
run_fetch
expect_rc "an artifact with folio-launch is fetched" 0
[ -x "$KIT/bin/folio-launch" ] && ok "folio-launch is staged in the kit" || bad "folio-launch is staged in the kit"
grep -q ' bin/folio-launch$' "$KIT/BUILD.txt" && ok "BUILD.txt has the folio-launch sha256" || bad "BUILD.txt has the folio-launch sha256"
rm -rf "$GOOD_KIT"; cp -R "$KIT" "$GOOD_KIT"
make_artifacts
cp "$WORK/x86.bin" "$FAKE_ART/core/folio-launch"
run_fetch
expect_rc "a non-ARM folio-launch is refused" 1
expect_out "non-ARM folio-launch refusal says why" "not a 32-bit ARM ELF"
expect_same "old kit kept after folio-launch refusal" "$KIT/BUILD.txt" "$GOOD_KIT/BUILD.txt"
make_artifacts
run_fetch
expect_rc "an artifact without folio-launch is fetched" 0
expect_out "a missing folio-launch prints a note" "folio-core-rm2 has no folio-launch"
expect_absent "no folio-launch staged without it" "$KIT/bin/folio-launch"
if grep -q 'folio-launch' "$KIT/BUILD.txt"; then bad "BUILD.txt has no folio-launch line without it"; else ok "BUILD.txt has no folio-launch line without it"; fi
rm -rf "$GOOD_KIT"; cp -R "$KIT" "$GOOD_KIT"
make_artifacts
cp "$WORK/arm.bin" "$FAKE_ART/core/folio-launch"
run_fetch
rm -rf "$GOOD_KIT"; cp -R "$KIT" "$GOOD_KIT"

new_tablet launch-enabled
fresh_kit
printf 'old' > "$FAKE_ROOT/folio/bin/folio-launch"
run_install
expect_rc "install with folio-launch enabled succeeds" 0
expect_same "enabled folio-launch is replaced with the kit copy" "$KIT/bin/folio-launch" "$FAKE_ROOT/folio/bin/folio-launch"
expect_out "install says to restart folio-launch" "systemctl restart folio-launch"
expect_no_leftovers "no temporary files left after the folio-launch copy"

new_tablet launch-not-enabled
fresh_kit
run_install
expect_rc "install without folio-launch on the tablet succeeds" 0
expect_absent "folio-launch is not copied when not enabled" "$FAKE_ROOT/folio/bin/folio-launch"
if printf '%s\n' "$OUT" | grep -q 'systemctl restart folio-launch'; then bad "no restart note when folio-launch is not copied"; else ok "no restart note when folio-launch is not copied"; fi

new_tablet launch-kit-without
make_artifacts
run_fetch
rm -rf "$GOOD_KIT"; cp -R "$KIT" "$GOOD_KIT"
fresh_kit
printf 'old' > "$FAKE_ROOT/folio/bin/folio-launch"
cp "$FAKE_ROOT/folio/bin/folio-launch" "$WORK/old-launch"
run_install
expect_rc "install with a kit that lacks folio-launch succeeds" 0
expect_same "tablet folio-launch kept when the kit lacks it" "$WORK/old-launch" "$FAKE_ROOT/folio/bin/folio-launch"

echo "== stop and run"
rm -f "$WORK/xo-up"
new_tablet stop-up
FAKE_FOLIO_STATE=active FAKE_XO_FILE="$WORK/xo-up" FAKE_XOCHITL_STATE=active run_stop
expect_rc "stop with xochitl up exits 0" 0
expect_out "stop reports xochitl active" "xochitl: active"
grep -q 'systemctl stop folio' "$FAKE_LOG" && ok "stop runs systemctl stop folio" || bad "stop runs systemctl stop folio"
grep -q 'start xochitl' "$FAKE_LOG" && bad "stop does not start xochitl when it is up" || ok "stop does not start xochitl when it is up"

rm -f "$WORK/xo-up"
new_tablet stop-down
FAKE_XO_FILE="$WORK/xo-up" FAKE_XOCHITL_STATE=inactive FOLIO_STOP_WAIT_SECS=2 run_stop
expect_rc "stop with xochitl down recovers it" 0
expect_out "stop reports the wait" "not active after 2 s"
grep -q 'systemctl reset-failed xochitl' "$FAKE_LOG" && ok "reset-failed xochitl runs" || bad "reset-failed xochitl runs"
grep -q 'systemctl start xochitl' "$FAKE_LOG" && ok "start xochitl runs" || bad "start xochitl runs"
expect_out "stop reports xochitl active after start" "xochitl: active"

new_tablet stop-dead
FAKE_XO_FILE='' FAKE_XOCHITL_STATE=inactive FOLIO_STOP_WAIT_SECS=2 run_stop
expect_rc "xochitl that will not start exits 1" 1
expect_out "dead xochitl is reported" "still not active"

new_tablet stop-down-tablet
FAKE_SSH_DOWN=1 run_stop
expect_rc "stop with the tablet unreachable exits 1" 1

new_tablet run-ok
cat > "$FAKE_ROOT/folio/run-on-tablet.sh" <<'EOS'
echo "tablet run $*"
i=1
while [ "$i" -le 30 ]; do printf 'L%02d\n' "$i" >> state/folio.log; i=$((i + 1)); done
exit "${RUN_RC:-0}"
EOS
rm -f "$WORK/xo-up"
FAKE_XOCHITL_STATE=active run_run -- --foo "a b"
expect_rc "run exits with run-on-tablet's status" 0
expect_out "options reach run-on-tablet.sh" "tablet run --foo a b"
expect_out "run reports xochitl" "xochitl: active"
expect_out "run prints the last log lines" "L30"
if printf '%s\n' "$OUT" | grep -q -F -- "L10"; then bad "only the last 20 log lines are printed" "L10 shown"; else ok "only the last 20 log lines are printed"; fi
expect_out "run prints the exit status" "run-on-tablet.sh exit 0"
RUN_RC=3 FAKE_XOCHITL_STATE=inactive run_run
expect_rc "run returns the tablet's exit status" 3
expect_out "failed run still reports xochitl" "xochitl: inactive"
run_run --help
expect_rc "run help exits 0" 0
expect_out "run help shows the usage" "remarkable/scripts/run.sh [--host"
run_run --bogus
expect_rc "run unknown option exits 2" 2
run_stop --help
expect_rc "stop help exits 0" 0

new_tablet stop-app
FAKE_FOLIO_STATE=inactive FAKE_APP_STATE=active FAKE_XO_FILE="$WORK/xo-up" FAKE_XOCHITL_STATE=active run_stop
expect_rc "stop with only folio-app live exits 0" 0
grep -q 'systemctl stop folio-app' "$FAKE_LOG" && ok "stop stops a live folio-app" || bad "stop stops a live folio-app"
grep -q 'systemctl stop folio$' "$FAKE_LOG" && bad "stop leaves folio alone when it is not live" || ok "stop leaves folio alone when it is not live"

new_tablet run-app-live
FAKE_APP_STATE=active run_run
expect_rc "run refuses while folio-app is live" 1
expect_out "run names folio-app" "folio-app"
grep -q 'run-on-tablet' "$FAKE_LOG" && bad "run starts nothing while folio-app is live" || ok "run starts nothing while folio-app is live"

new_tablet install-app-live
FAKE_APP_STATE=activating run_install
expect_rc "install refuses while folio-app is activating" 1
expect_out "install names folio-app" "folio-app unit is activating"

echo "== release kit"
# A cargo that knows two crates, so the licence list needs no registry.
cat > "$WORK/cargo" <<'EOS'
#!/bin/sh
echo '{"workspace_members":["w"],"packages":[{"id":"w","name":"folio","version":"1.0.0","source":null},{"id":"a","name":"acrate","version":"0.1.0","source":"registry","license":"MIT"}]}'
EOS
chmod +x "$WORK/cargo"
export CARGO="$WORK/cargo"
REL="$WORK/release"
run_stage() {
    OUT=$(bash "$HERE/stage-kit.sh" --core "$FAKE_ART/core" --shell "$FAKE_ART/shell" \
        --out "$REL" --version 1.2.3 --commit abc1234 --run 42 "$@" 2>&1); RC=$?
}
make_artifacts
run_stage
expect_rc "stage-kit refuses without folio-launch" 1
cp "$WORK/arm.bin" "$FAKE_ART/core/folio-launch"
cp "$SRC_ROOT/remarkable/shell/run-on-tablet.sh" "$FAKE_ART/shell/run-on-tablet.sh"
run_stage
expect_rc "stage-kit refuses a shell artifact that does not match its sums" 1
(cd "$FAKE_ART/shell" && shasum -a 256 folio-shell run-on-tablet.sh > SHA256SUMS)
run_stage --version v1.2
expect_rc "stage-kit refuses a version that is not X.Y.Z" 1
cp "$WORK/x86.bin" "$FAKE_ART/core/folio-launch"
run_stage
expect_rc "stage-kit refuses an x86-64 binary" 1
expect_absent "nothing is staged after a refusal" "$REL"
cp "$WORK/arm.bin" "$FAKE_ART/core/folio-launch"
chmod 644 "$FAKE_ART/core"/* "$FAKE_ART/shell"/*
run_stage
expect_rc "stage-kit makes the kit" 0
run_stage
expect_rc "stage-kit does not write over a kit" 1

# Unpacked where there is no repo, in a folder with a space.
UNPACKED="$WORK/My Downloads/folio-remarkable-kit-1.2.3"
mkdir -p "$WORK/My Downloads"
tar -xzf "$REL/folio-remarkable-kit-1.2.3.tar.gz" -C "$WORK/My Downloads"
want="BUILD.txt README.md add-books.sh bin/folio-launch bin/folio-remarkable bin/folio-shell disable.sh enable.sh folio-app.service folio-launch.service install.sh lib-ssh.sh licenses/GAMES.md licenses/LICENSE licenses/OFL.txt licenses/THIRD_PARTY_LICENSES run-on-tablet.sh run.sh stop.sh wifi-restore.sh"
got=$(cd "$UNPACKED" && find . -type f | sed 's#^\./##' | LC_ALL=C sort | tr '\n' ' ' | sed 's/ $//')
[ "$got" = "$want" ] && ok "the kit holds exactly its files" || bad "the kit holds exactly its files" "$got"
grep -q '^acrate .*MIT' "$UNPACKED/licenses/THIRD_PARTY_LICENSES" && ok "the kit has the licence list" || bad "the kit has the licence list"
for f in "$UNPACKED"/bin/* "$UNPACKED"/*.sh; do
    [ -x "$f" ] || bad "executable: $(basename "$f")"
done
if grep -rn 'remarkable/scripts/\|remarkable/launch/' "$UNPACKED"/*.sh "$UNPACKED/README.md" | grep -v 'fetch-build.sh'; then
    bad "the kit names no repo folder"
else
    ok "the kit names no repo folder"
fi
for w in $(sed -n 's/^ *bash \([a-z-]*\.sh\).*/\1/p' "$UNPACKED/README.md"); do
    [ -f "$UNPACKED/$w" ] || bad "README.md names $w, which is not in the kit"
done
in_kit() { local s=$1; shift; OUT=$(cd "$UNPACKED" && bash "$s" "$@" 2>&1); RC=$?; }
for s in install add-books run stop enable disable; do
    in_kit "$s.sh" --help
    expect_rc "kit: $s.sh --help" 0
done
expect_out "kit: help names the script as it lies there" "  disable.sh [--host"

new_tablet kit-install
echo state > "$FAKE_ROOT/folio/state/keep.txt"
in_kit install.sh
expect_rc "kit: install" 0
expect_out "kit: install says which kit it took" "kit: $UNPACKED"
for f in bin/folio-remarkable bin/folio-shell run-on-tablet.sh wifi-restore.sh BUILD.txt; do
    expect_same "kit: installed $f" "$UNPACKED/$f" "$FAKE_ROOT/folio/$f"
done
[ "$(cat "$FAKE_ROOT/folio/state/keep.txt")" = state ] && ok "kit: state/ untouched" || bad "kit: state/ untouched"
expect_no_leftovers "kit: no temporary files left"
in_kit add-books.sh "$SRC/Plain Book.txt"
expect_rc "kit: add-books" 0
expect_same "kit: the book is there" "$SRC/Plain Book.txt" "$FAKE_ROOT/folio/books/Plain Book.txt"
FAKE_XOCHITL_STATE=active in_kit stop.sh
expect_rc "kit: stop" 0
printf 'echo "tablet run $*"\n' > "$FAKE_ROOT/folio/run-on-tablet.sh"
in_kit run.sh -- --x
expect_out "kit: run" "tablet run --x"
printf 'Kindle 5\000' > "$FAKE_ROOT/model"
in_kit install.sh
expect_rc "kit: another model is refused" 1
printf x >> "$UNPACKED/bin/folio-shell"
new_tablet kit-tamper
in_kit install.sh
expect_rc "kit: a file that does not match BUILD.txt is refused" 1
expect_absent "kit: nothing copied then" "$FAKE_ROOT/folio/bin/folio-shell"
if grep -rn 'suspend\|poweroff\|/sys/power\|systemctl reboot' "$UNPACKED"/*.sh "$UNPACKED"/*.service | grep -v ':[0-9]*:#'; then
    bad "kit: no power commands"
else
    ok "kit: no power commands"
fi

echo
echo "passed $PASS, failed $FAIL"
[ "$FAIL" -eq 0 ]
