#!/usr/bin/env bash
# Fetch a good build of the reMarkable 2 kit from GitHub Actions (Mac side).
#
#   remarkable/scripts/fetch-build.sh [--run ID] [--help]
#
# Takes the newest SUCCESSFUL run of remarkable-probe.yml on branch main (never
# a pull request's run: a fork can have a branch of the same name), or the run
# ID given (which must have succeeded), and downloads the artifacts folio-core-rm2 and folio-shell-rm2 with gh. The kit
# is staged in target/remarkable-kit/ (target/ is git-ignored; dist/ is not):
#
#   bin/folio-remarkable   (folio-core-rm2)
#   bin/folio-shell        (folio-shell-rm2)
#   run-on-tablet.sh       (folio-shell-rm2)
#   wifi-restore.sh        (from this repo, remarkable/launch/)
#   BUILD.txt              (run id, commit, sha256 sums)
#
# Refuses unless both binaries are 32-bit ARM ELF files (file(1)), the
# shell artifact's SHA256SUMS matches its files, and the kit directory is
# git-ignored. The old kit is replaced only after everything above passed.
# Nothing is sent to the tablet; use install.sh for that.
#
# Needs: gh (logged in), file, shasum.
#
# Env:
#   RM_BRANCH   branch to read (default main)

set -euo pipefail

usage() {
    awk 'NR > 1 && /^#/ { sub(/^# ?/, ""); print; next } NR > 1 { exit }' "$0"
}

RUN=""
while [ $# -gt 0 ]; do
    case "$1" in
        --run)
            [ $# -ge 2 ] || { echo "error: --run needs a run ID" >&2; exit 2; }
            RUN=$2
            shift 2
            ;;
        -h|--help) usage; exit 0 ;;
        *) echo "fetch-build: unknown argument: $1" >&2; usage >&2; exit 2 ;;
    esac
done

die() { echo "error: $*" >&2; exit 1; }

if [ -n "$RUN" ]; then
    case "$RUN" in
        *[!0-9]*) die "run ID must be a number: $RUN" ;;
    esac
fi

BRANCH=${RM_BRANCH:-main}
WORKFLOW=remarkable-probe.yml

for tool in gh file shasum; do
    command -v "$tool" >/dev/null 2>&1 || die "$tool not found"
done

ROOT=$(cd "$(dirname "$0")/../.." && pwd -P)
KIT="$ROOT/target/remarkable-kit"
git -C "$ROOT" check-ignore -q -- target/remarkable-kit/BUILD.txt \
    || die "target/remarkable-kit is not git-ignored; refusing to stage the kit there"

# --- Find the run -----------------------------------------------------------

if [ -z "$RUN" ]; then
    line=$(gh run list --workflow "$WORKFLOW" --branch "$BRANCH" --status success \
        --limit 30 --json databaseId,headSha,event \
        --jq '[.[] | select(.event != "pull_request")][0] // empty | "\(.databaseId) \(.headSha)"') \
        || die "gh run list failed (is gh logged in?)"
    [ -n "$line" ] || die "no successful $WORKFLOW run on branch $BRANCH"
    read -r RUN_ID SHA <<< "$line"
else
    line=$(gh run view "$RUN" --json databaseId,conclusion,headSha \
        --jq '"\(.databaseId) \(.conclusion) \(.headSha)"') \
        || die "gh run view $RUN failed"
    read -r RUN_ID CONCLUSION SHA <<< "$line"
    [ "$CONCLUSION" = "success" ] || die "run $RUN did not succeed (conclusion: $CONCLUSION)"
fi
echo "run: $RUN_ID commit: $SHA branch: $BRANCH"

# --- Download into a scratch folder inside target/ ----------------------------

mkdir -p "$ROOT/target"
TMP=$(mktemp -d "$ROOT/target/remarkable-kit.XXXXXX")
trap 'rm -rf "$TMP"' EXIT
mkdir -p "$TMP/core" "$TMP/shell"

gh run download "$RUN_ID" --name folio-core-rm2 --dir "$TMP/core" \
    || die "download of folio-core-rm2 failed"
gh run download "$RUN_ID" --name folio-shell-rm2 --dir "$TMP/shell" \
    || die "download of folio-shell-rm2 failed"

for f in core/folio-remarkable shell/folio-shell shell/run-on-tablet.sh shell/SHA256SUMS; do
    [ -f "$TMP/$f" ] || die "artifact has no $f"
done
(cd "$TMP/shell" && shasum -a 256 -c SHA256SUMS >/dev/null) \
    || die "SHA256SUMS does not match the shell artifact"

# --- Check the binaries -------------------------------------------------------

check_arm() {
    local desc
    desc=$(file -b "$1")
    case "$desc" in
        *"ELF 32-bit"*ARM*) echo "$(basename "$1"): $desc" ;;
        *) die "$1 is not a 32-bit ARM ELF: $desc" ;;
    esac
}
check_arm "$TMP/core/folio-remarkable"
check_arm "$TMP/shell/folio-shell"
# folio-launch (the five-finger watcher) rides in folio-core-rm2 from newer runs.
HAS_LAUNCH=0
if [ -f "$TMP/core/folio-launch" ]; then
    check_arm "$TMP/core/folio-launch"
    HAS_LAUNCH=1
else
    echo "note: folio-core-rm2 has no folio-launch; the kit leaves it out"
fi

# --- Stage the kit ------------------------------------------------------------

OUT="$TMP/out"
mkdir -p "$OUT/bin"
cp "$TMP/core/folio-remarkable" "$OUT/bin/folio-remarkable"
cp "$TMP/shell/folio-shell" "$OUT/bin/folio-shell"
cp "$TMP/shell/run-on-tablet.sh" "$OUT/run-on-tablet.sh"
cp "$(dirname "$0")/../launch/wifi-restore.sh" "$OUT/wifi-restore.sh"
chmod 755 "$OUT/bin/folio-remarkable" "$OUT/bin/folio-shell" "$OUT/run-on-tablet.sh" "$OUT/wifi-restore.sh"
SUMS="bin/folio-remarkable bin/folio-shell run-on-tablet.sh wifi-restore.sh"
if [ "$HAS_LAUNCH" -eq 1 ]; then
    cp "$TMP/core/folio-launch" "$OUT/bin/folio-launch"
    chmod 755 "$OUT/bin/folio-launch"
    SUMS="$SUMS bin/folio-launch"
fi
sh -n "$OUT/run-on-tablet.sh" || die "run-on-tablet.sh does not parse"

{
    echo "folio reMarkable 2 kit"
    echo "run: $RUN_ID"
    echo "commit: $SHA"
    echo "branch: $BRANCH"
    echo "workflow: $WORKFLOW"
    echo "artifacts: folio-core-rm2, folio-shell-rm2"
    echo "fetched: $(date -u +%Y-%m-%dT%H:%M:%SZ)"
    echo
    echo "sha256 (hash, two spaces, path inside the kit):"
    (cd "$OUT" && shasum -a 256 $SUMS)
} > "$OUT/BUILD.txt"

rm -rf "$KIT"
mv "$OUT" "$KIT"
echo "kit: $KIT"
cat "$KIT/BUILD.txt"
