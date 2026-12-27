#!/usr/bin/env bash
# Put the reMarkable 2 kit together from the two CI artifacts, as one folder
# and one .tar.gz that needs no repo and no gh. CI runs this.
#
#   remarkable/scripts/stage-kit.sh --core DIR --shell DIR --version X.Y.Z \
#       --out DIR [--commit SHA] [--run ID] [--help]
#
# DIR of --core is folio-core-rm2 (folio-remarkable, folio-launch), DIR of
# --shell is folio-shell-rm2 (folio-shell, run-on-tablet.sh, SHA256SUMS).
# Writes OUT/folio-remarkable-kit-X.Y.Z/ and OUT/folio-remarkable-kit-X.Y.Z.tar.gz:
#
#   README.md              how to install, and how to go back
#   bin/                   folio-remarkable, folio-shell, folio-launch
#   run-on-tablet.sh       the safe runner, copied to the tablet
#   wifi-restore.sh        gives Wi-Fi back after Folio, copied to the tablet
#   BUILD.txt              version, commit, run and the sha256 of every file
#                          that goes to the tablet; install.sh checks it
#   install.sh add-books.sh run.sh stop.sh lib-ssh.sh    for the computer
#   enable.sh disable.sh folio-app.service folio-launch.service
#   licenses/              LICENSE, OFL.txt, THIRD_PARTY_LICENSES, GAMES.md
#
# Refuses if a file is missing, a binary is not 32-bit ARM, SHA256SUMS of the
# shell artifact does not match, or the folder in OUT already exists.
#
# Needs: file, shasum, tar, and cargo for the licence list.

set -euo pipefail

usage() {
    awk 'NR > 1 && /^#/ { sub(/^# ?/, ""); print; next } NR > 1 { exit }' "$0"
}

CORE="" SHELL_DIR="" VERSION="" OUT="" COMMIT=unknown RUN=unknown
while [ $# -gt 0 ]; do
    case "$1" in
        -h|--help) usage; exit 0 ;;
        --core|--shell|--version|--out|--commit|--run)
            [ $# -ge 2 ] || { echo "error: $1 needs a value" >&2; exit 2; }
            case "$1" in
                --core) CORE=$2 ;;
                --shell) SHELL_DIR=$2 ;;
                --version) VERSION=$2 ;;
                --out) OUT=$2 ;;
                --commit) COMMIT=$2 ;;
                --run) RUN=$2 ;;
            esac
            shift 2
            ;;
        *) echo "stage-kit: unknown argument: $1" >&2; usage >&2; exit 2 ;;
    esac
done

die() { echo "error: $*" >&2; exit 1; }

[ -n "$CORE" ] && [ -n "$SHELL_DIR" ] && [ -n "$OUT" ] || { usage >&2; exit 2; }
[[ "$VERSION" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || die "version must be X.Y.Z: '$VERSION'"

ROOT=$(cd "$(dirname "$0")/../.." && pwd -P)
NAME="folio-remarkable-kit-$VERSION"
KIT="$OUT/$NAME"
[ ! -e "$KIT" ] || die "$KIT already exists"

# --- Check the artifacts -------------------------------------------------------

for f in "$CORE/folio-remarkable" "$CORE/folio-launch" "$SHELL_DIR/folio-shell" \
         "$SHELL_DIR/run-on-tablet.sh" "$SHELL_DIR/SHA256SUMS"; do
    [ -s "$f" ] || die "missing or empty: $f"
done
(cd "$SHELL_DIR" && shasum -a 256 -c SHA256SUMS >/dev/null) \
    || die "SHA256SUMS does not match the shell artifact"
for f in "$CORE/folio-remarkable" "$CORE/folio-launch" "$SHELL_DIR/folio-shell"; do
    desc=$(file -b "$f")
    case "$desc" in
        *"ELF 32-bit"*ARM*) ;;
        *) die "$f is not a 32-bit ARM ELF: $desc" ;;
    esac
done

# --- Stage ---------------------------------------------------------------------

mkdir -p "$KIT/bin" "$KIT/licenses"
cp "$CORE/folio-remarkable" "$CORE/folio-launch" "$SHELL_DIR/folio-shell" "$KIT/bin/"
cp "$SHELL_DIR/run-on-tablet.sh" "$KIT/"
cp "$ROOT/remarkable/kit/README.md" "$KIT/README.md"
# The scripts lie flat in the kit, so their help must not name repo folders.
for s in scripts/install.sh scripts/add-books.sh scripts/run.sh scripts/stop.sh \
         scripts/lib-ssh.sh launch/enable.sh launch/disable.sh launch/wifi-restore.sh; do
    sed -e '/^#/s#remarkable/scripts/##g' -e '/^#/s#remarkable/launch/##g' \
        "$ROOT/remarkable/$s" > "$KIT/$(basename "$s")"
done
cp "$ROOT/remarkable/launch/folio-app.service" "$ROOT/remarkable/launch/folio-launch.service" "$KIT/"
cp "$ROOT/LICENSE" "$ROOT/assets/fonts/OFL.txt" "$KIT/licenses/"
cp "$ROOT/crates/folio-remarkable/src/games/THIRD_PARTY.md" "$KIT/licenses/GAMES.md"
"$ROOT/scripts/third-party-licenses.sh" > "$KIT/licenses/THIRD_PARTY_LICENSES"
# Artifacts lose the executable bit on the way.
chmod 755 "$KIT/bin"/* "$KIT"/*.sh

{
    echo "folio reMarkable 2 kit"
    echo "version: $VERSION"
    echo "run: $RUN"
    echo "commit: $COMMIT"
    echo "staged: $(date -u +%Y-%m-%dT%H:%M:%SZ)"
    echo
    echo "sha256 (hash, two spaces, path inside the kit):"
    (cd "$KIT" && shasum -a 256 bin/folio-remarkable bin/folio-shell run-on-tablet.sh wifi-restore.sh bin/folio-launch)
} > "$KIT/BUILD.txt"

tar -czf "$OUT/$NAME.tar.gz" -C "$OUT" "$NAME"
echo "kit: $KIT"
echo "archive: $OUT/$NAME.tar.gz"
cat "$KIT/BUILD.txt"
