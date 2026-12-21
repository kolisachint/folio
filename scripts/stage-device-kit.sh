#!/usr/bin/env bash
# Stage everything needed for the next Kindle session into one folder.
#
#   scripts/stage-device-kit.sh [--no-build] [--allow-dirty] [--help]
#
# Builds the ARM binary (unless --no-build), checks it is a static ARM EABI5
# soft-float executable, and writes ~/kindle-stage/<UTC date>-<short sha>/ with:
#
#   folio/folio.new            the binary (the device "Folio install" scriptlet
#                              copies folio/folio; this script never touches a
#                              Kindle, and copy-to-kindle.sh never writes folio)
#   folio/folio.new.sha256     shasum -a 256 of folio.new
#   documents/*.sh             the scriptlets from launchers/scriptlets/
#   folio/books/*              the reading fixtures (epub, pdf, txt, md)
#   MANIFEST.txt               sha256 of every staged file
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
    if [ "$ALLOW_DIRTY" -eq 1 ]; then
        echo "warning: working tree is dirty; continuing (--allow-dirty)" >&2
        git status --short >&2
    else
        echo "error: working tree is dirty; commit or stash, or pass --allow-dirty" >&2
        git status --short >&2
        exit 1
    fi
fi

SHA=$(git rev-parse HEAD)
SHORT=$(git rev-parse --short HEAD)
BRANCH=$(git rev-parse --abbrev-ref HEAD)
UTC_DATE=$(date -u +%Y-%m-%d)
UTC_STAMP=$(date -u +%Y-%m-%dT%H:%M:%SZ)

CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$REPO/target}"
export CARGO_TARGET_DIR
BIN="$CARGO_TARGET_DIR/armv7-unknown-linux-musleabi/release/folio"

if [ "$NO_BUILD" -eq 0 ]; then
    CARGO_LOCKED="${CARGO_LOCKED:-$HOME/.agents/skills/this-machine/scripts/cargo-locked.sh}"
    if [ ! -x "$CARGO_LOCKED" ]; then
        echo "error: cargo wrapper not found or not executable: $CARGO_LOCKED" >&2
        exit 1
    fi
    echo "building folio-app for armv7-unknown-linux-musleabi (target dir $CARGO_TARGET_DIR)"
    "$CARGO_LOCKED" build --release --locked --target armv7-unknown-linux-musleabi -p folio-app
fi

if [ ! -f "$BIN" ]; then
    echo "error: binary not found: $BIN" >&2
    echo "       build it first (drop --no-build), or set CARGO_TARGET_DIR" >&2
    exit 1
fi

# --- Verify the binary -------------------------------------------------------

FILE_OUT=$(file -b "$BIN")
echo "file: $FILE_OUT"
case "$FILE_OUT" in
    *"ELF 32-bit"*) ;;
    *) echo "error: not a 32-bit ELF: $BIN" >&2; exit 1 ;;
esac
case "$FILE_OUT" in
    *ARM*) ;;
    *) echo "error: not an ARM binary: $BIN" >&2; exit 1 ;;
esac
case "$FILE_OUT" in
    *EABI5*) ;;
    *) echo "error: not EABI5: $BIN" >&2; exit 1 ;;
esac
case "$FILE_OUT" in
    *"statically linked"*) ;;
    *) echo "error: not statically linked: $BIN" >&2; exit 1 ;;
esac
case "$FILE_OUT" in
    *"dynamically linked"*|*interpreter*)
        echo "error: binary has an interpreter (not static): $BIN" >&2; exit 1 ;;
esac

READELF=""
for tool in llvm-readelf readelf; do
    if command -v "$tool" >/dev/null 2>&1; then
        READELF=$(command -v "$tool")
        break
    fi
done

if [ -n "$READELF" ]; then
    HDR=$("$READELF" -h "$BIN")
    FLAGS=$(printf '%s\n' "$HDR" | grep -E '^[[:space:]]*Flags:' || true)
    echo "readelf flags: ${FLAGS:-<none>}"
    if printf '%s\n' "$FLAGS" | grep -qi 'hard-float'; then
        echo "error: binary uses the hard-float ABI: $BIN" >&2
        exit 1
    fi
    if ! printf '%s\n' "$FLAGS" | grep -qi 'soft-float'; then
        echo "error: readelf flags do not show soft-float: ${FLAGS:-<none>}" >&2
        exit 1
    fi
    PHDRS=$("$READELF" -l "$BIN")
    if printf '%s\n' "$PHDRS" | grep -q 'INTERP'; then
        echo "error: binary has an INTERP program header (not static): $BIN" >&2
        exit 1
    fi
elif command -v python3 >/dev/null 2>&1; then
    # No readelf on this Mac: parse the ELF header and program headers directly.
    python3 - "$BIN" <<'PY'
import struct, sys

path = sys.argv[1]
with open(path, "rb") as f:
    hdr = f.read(52)
    if len(hdr) < 52 or hdr[:4] != b"\x7fELF":
        sys.exit("error: not an ELF file: " + path)
    if hdr[4] != 1 or hdr[5] != 1:
        sys.exit("error: not a 32-bit little-endian ELF: " + path)
    e_machine = struct.unpack_from("<H", hdr, 18)[0]
    e_phoff = struct.unpack_from("<I", hdr, 28)[0]
    e_flags = struct.unpack_from("<I", hdr, 36)[0]
    e_phentsize = struct.unpack_from("<H", hdr, 42)[0]
    e_phnum = struct.unpack_from("<H", hdr, 44)[0]
    if e_machine != 40:  # EM_ARM
        sys.exit("error: not an ARM binary (e_machine=%d): %s" % (e_machine, path))
    # EF_ARM_ABI_FLOAT_SOFT = 0x200, EF_ARM_ABI_FLOAT_HARD = 0x400.
    if e_flags & 0x400:
        sys.exit("error: binary uses the hard-float ABI (e_flags=0x%x): %s" % (e_flags, path))
    if not (e_flags & 0x200):
        sys.exit("error: e_flags do not show the soft-float ABI (e_flags=0x%x): %s" % (e_flags, path))
    f.seek(e_phoff)
    for _ in range(e_phnum):
        ph = f.read(e_phentsize)
        if len(ph) < 4:
            sys.exit("error: truncated program header table: " + path)
        p_type = struct.unpack_from("<I", ph, 0)[0]
        if p_type == 3:  # PT_INTERP
            sys.exit("error: binary has a PT_INTERP program header (not static): " + path)
print("elf header: ARM soft-float (e_flags=0x%x), no PT_INTERP, %d program headers" % (e_flags, e_phnum))
PY
else
    echo "warning: no llvm-readelf, readelf or python3; relying on file(1) only" >&2
fi

# --- Stage -------------------------------------------------------------------

STAGE_ROOT="$HOME/kindle-stage"
DEST="$STAGE_ROOT/$UTC_DATE-$SHORT"
rm -rf "$DEST"
mkdir -p "$DEST/folio/books" "$DEST/documents"

cp "$BIN" "$DEST/folio/folio.new"
chmod 755 "$DEST/folio/folio.new"
(cd "$DEST/folio" && shasum -a 256 folio.new > folio.new.sha256)

for f in "$REPO"/launchers/scriptlets/*.sh; do
    cp "$f" "$DEST/documents/"
    chmod 755 "$DEST/documents/$(basename "$f")"
done

FIXTURES="$REPO/crates/folio-app/tests/fixtures"
for f in "$FIXTURES"/*.epub "$FIXTURES"/*.pdf "$FIXTURES"/*.txt "$FIXTURES"/*.md; do
    [ -f "$f" ] || continue
    cp "$f" "$DEST/folio/books/"
done

BIN_SIZE=$(wc -c < "$DEST/folio/folio.new" | tr -d ' ')
{
    echo "Folio device kit"
    echo "date: $UTC_STAMP"
    echo "git sha: $SHA"
    echo "branch: $BRANCH"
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
