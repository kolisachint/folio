#!/usr/bin/env bash
# Stage everything needed for the next Kindle session into one folder.
#
#   kindle/scripts/stage-device-kit.sh [--no-build] [--allow-dirty] [--help]
#
# Builds the ARM binary (unless --no-build), checks it is a static ARM EABI5
# hard-float (VFP) executable, and writes ~/kindle-stage/<UTC date>-<short sha>/ with:
#
#   folio/folio.new            the binary (the device "Folio install" scriptlet
#                              copies folio/folio; this script never touches a
#                              Kindle, and copy-to-kindle.sh never writes folio)
#   folio/folio.new.sha256     shasum -a 256 of folio.new
#   documents/*.sh             the scriptlets from kindle/launchers/scriptlets/
#   folio/books/*              the reading fixtures (epub, pdf, txt, md)
#   licenses/LICENSE           Folio's MIT licence
#   licenses/OFL.txt           the embedded Noto fonts' OFL 1.1
#   licenses/THIRD_PARTY_LICENSES  crate name, version and licence
#                              (scripts/third-party-licenses.sh)
#   MANIFEST.txt               git sha, branch, dirty, built and the sha256
#                              of every staged file
#
# ~/kindle-stage/latest is a symlink to the newest kit.
#
# Env:
#   CARGO_LOCKED      build wrapper (default ~/.agents/skills/this-machine/scripts/cargo-locked.sh)
#   CARGO_TARGET_DIR  cargo target dir (default <repo>/target)

set -euo pipefail

usage() {
    awk 'NR > 1 && /^#/ { sub(/^# ?/, ""); print; next } NR > 1 { exit }' "$0"
}

NO_BUILD=0
ALLOW_DIRTY=0
for arg in "$@"; do
    case "$arg" in
        --no-build) NO_BUILD=1 ;;
        --allow-dirty) ALLOW_DIRTY=1 ;;
        -h|--help) usage; exit 0 ;;
        *) echo "stage-device-kit: unknown argument: $arg" >&2; usage >&2; exit 2 ;;
    esac
done

REPO=$(git -C "$(dirname "$0")" rev-parse --show-toplevel)
cd "$REPO"

# Dirty tree check.
if [ -n "$(git status --porcelain)" ]; then
    DIRTY=yes
    if [ "$ALLOW_DIRTY" -eq 1 ]; then
        echo "warning: working tree is dirty; continuing (--allow-dirty)" >&2
        git status --short >&2
    else
        echo "error: working tree is dirty; commit or stash, or pass --allow-dirty" >&2
        git status --short >&2
        exit 1
    fi
else
    DIRTY=no
fi

SHA=$(git rev-parse HEAD)
SHORT=$(git rev-parse --short HEAD)
BRANCH=$(git rev-parse --abbrev-ref HEAD)
if [ "$BRANCH" = "HEAD" ]; then
    # Detached HEAD: a release tag checkout (or a bare sha). Record the tag
    # when HEAD is exactly on one, so a release MANIFEST names the tag.
    BRANCH=$(git describe --tags --exact-match 2>/dev/null || echo "detached@$SHORT")
fi
UTC_DATE=$(date -u +%Y-%m-%d)
UTC_STAMP=$(date -u +%Y-%m-%dT%H:%M:%SZ)

CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$REPO/target}"
export CARGO_TARGET_DIR
BIN="$CARGO_TARGET_DIR/armv7-unknown-linux-musleabihf/release/folio"

if [ "$NO_BUILD" -eq 0 ]; then
    BUILT=yes
    CARGO_LOCKED="${CARGO_LOCKED:-$HOME/.agents/skills/this-machine/scripts/cargo-locked.sh}"
    if [ ! -x "$CARGO_LOCKED" ]; then
        echo "error: cargo wrapper not found or not executable: $CARGO_LOCKED" >&2
        exit 1
    fi
    echo "building folio-app for armv7-unknown-linux-musleabihf (target dir $CARGO_TARGET_DIR)"
    "$CARGO_LOCKED" build --release --locked --target armv7-unknown-linux-musleabihf -p folio-app
else
    BUILT=no-build
fi

if [ ! -f "$BIN" ]; then
    echo "error: binary not found: $BIN" >&2
    echo "       build it first (drop --no-build), or set CARGO_TARGET_DIR" >&2
    exit 1
fi

# --- Verify the binary -------------------------------------------------------
# The checks live in kindle/scripts/verify-arm-binary.sh, shared with CI and the
# release workflow, so staging and CI cannot drift apart.

"$REPO/kindle/scripts/verify-arm-binary.sh" "$BIN"

# --- Stage -------------------------------------------------------------------

STAGE_ROOT="$HOME/kindle-stage"
DEST="$STAGE_ROOT/$UTC_DATE-$SHORT"
rm -rf "$DEST"
mkdir -p "$DEST/folio/books" "$DEST/documents" "$DEST/licenses"

cp "$BIN" "$DEST/folio/folio.new"
chmod 755 "$DEST/folio/folio.new"
(cd "$DEST/folio" && shasum -a 256 folio.new > folio.new.sha256)

for f in "$REPO"/kindle/launchers/scriptlets/*.sh; do
    cp "$f" "$DEST/documents/"
    chmod 755 "$DEST/documents/$(basename "$f")"
done
# The wake check probe is staged with the rest; fail loudly if it is missing.
if [ ! -f "$DEST/documents/folio-wake-check.sh" ]; then
    echo "error: folio-wake-check.sh was not staged from kindle/launchers/scriptlets/" >&2
    exit 1
fi

FIXTURES="$REPO/crates/folio-app/tests/fixtures"
for f in "$FIXTURES"/*.epub "$FIXTURES"/*.pdf "$FIXTURES"/*.txt "$FIXTURES"/*.md; do
    [ -f "$f" ] || continue
    cp "$f" "$DEST/folio/books/"
done

# Licences: Folio's MIT LICENSE, the Noto fonts' OFL (they are embedded in
# the binary), and the third-party crate list. copy-to-kindle.sh does not
# copy licenses/ to the Kindle.
cp "$REPO/LICENSE" "$DEST/licenses/LICENSE"
cp "$REPO/assets/fonts/OFL.txt" "$DEST/licenses/OFL.txt"
"$REPO/scripts/third-party-licenses.sh" > "$DEST/licenses/THIRD_PARTY_LICENSES"

BIN_SIZE=$(wc -c < "$DEST/folio/folio.new" | tr -d ' ')
{
    echo "Folio device kit"
    echo "date: $UTC_STAMP"
    echo "git sha: $SHA"
    echo "branch: $BRANCH"
    echo "dirty: $DIRTY"
    echo "built: $BUILT"
    echo "binary path: folio/folio.new"
    echo "binary bytes: $BIN_SIZE"
    echo "files:"
    (cd "$DEST" && find . -type f ! -name MANIFEST.txt | LC_ALL=C sort | while read -r rel; do
        rel=${rel#./}
        printf '%s  %s\n' "$(shasum -a 256 "$rel" | awk '{print $1}')" "$rel"
    done)
} > "$DEST/MANIFEST.txt"

ln -sfn "$DEST" "$STAGE_ROOT/latest"

echo "staged: $DEST"
echo "latest: $STAGE_ROOT/latest -> $DEST"
echo "binary: $BIN_SIZE bytes, sha256 $(awk '{print $1}' "$DEST/folio/folio.new.sha256")"
echo "documents: $(ls "$DEST/documents" | wc -l | tr -d ' ') scriptlets"
echo "books: $(ls "$DEST/folio/books" | wc -l | tr -d ' ') fixtures"
echo "licenses: $(ls "$DEST/licenses" | tr '\n' ' ' | sed 's/ $//')"
