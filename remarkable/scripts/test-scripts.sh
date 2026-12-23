#!/usr/bin/env bash
# Tests for the reMarkable 2 Mac scripts: fetch-build.sh, install.sh, add-books.sh.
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
cp "$HERE"/fetch-build.sh "$HERE"/install.sh "$HERE"/add-books.sh "$REPO/remarkable/scripts/"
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

echo "== syntax"
for s in "$HERE"/*.sh "$SRC_ROOT/remarkable/shell/run-on-tablet.sh"; do
    if bash -n "$s" 2>/dev/null || sh -n "$s" 2>/dev/null; then ok "parses: $(basename "$s")"; else bad "parses: $(basename "$s")"; fi
done
if command -v shellcheck >/dev/null 2>&1; then
    if shellcheck -S warning -e SC2120 "$HERE"/fetch-build.sh "$HERE"/install.sh "$HERE"/add-books.sh "$HERE"/test-scripts.sh; then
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
if grep -q -- '--status success' "$FAKE_LOG" && grep -q -- '--branch folio-remarkable' "$FAKE_LOG"; then
    ok "gh asks for successful runs on the folio-remarkable branch"
else
    bad "gh asks for successful runs on the folio-remarkable branch" "$(cat "$FAKE_LOG")"
fi
for f in bin/folio-remarkable bin/folio-shell run-on-tablet.sh BUILD.txt; do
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
for f in bin/folio-remarkable bin/folio-shell run-on-tablet.sh BUILD.txt; do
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
expect_rc "PDF is refused" 1
expect_out "PDF refusal says not supported yet" "PDF is not supported yet"
run_add "$SRC/notes.docx"
expect_rc "other types are refused" 1
expect_out "other type refusal names the types" "only .epub, .md and .txt"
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

echo
echo "passed $PASS, failed $FAIL"
[ "$FAIL" -eq 0 ]
