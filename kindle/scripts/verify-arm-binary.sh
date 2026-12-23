#!/usr/bin/env bash
# Verify a built folio binary is what the Kindle (KT3) needs: a 32-bit ARM
# EABI5 hard-float (VFP) executable, statically linked, with no PT_INTERP
# segment.
#
#   kindle/scripts/verify-arm-binary.sh <path-to-binary>
#
# Used by kindle/scripts/stage-device-kit.sh and by the CI arm-build job (and the
# release workflow), so the checks live in exactly one place. Exits 1 on the
# first failed check; prints what it found as it goes.
#
# With llvm-readelf/readelf available it reads the ELF flags and program
# headers directly. Without either (a Mac with no readelf) it parses the ELF
# header with python3. Without both it falls back to file(1) only and warns.

set -euo pipefail

usage() {
    awk 'NR > 1 && /^#/ { sub(/^# ?/, ""); print; next } NR > 1 { exit }' "$0"
}

if [ $# -ne 1 ]; then
    echo "error: usage: verify-arm-binary.sh <path-to-binary>" >&2
    usage >&2
    exit 2
fi

BIN=$1
[ -f "$BIN" ] || { echo "error: binary not found: $BIN" >&2; exit 1; }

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
    if printf '%s\n' "$FLAGS" | grep -qi 'soft-float'; then
        echo "error: binary uses the soft-float ABI: $BIN" >&2
        exit 1
    fi
    if ! printf '%s\n' "$FLAGS" | grep -qi 'hard-float'; then
        echo "error: readelf flags do not show hard-float: ${FLAGS:-<none>}" >&2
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
    if e_flags & 0x200:
        sys.exit("error: binary uses the soft-float ABI (e_flags=0x%x): %s" % (e_flags, path))
    if not (e_flags & 0x400):
        sys.exit("error: e_flags do not show the hard-float ABI (e_flags=0x%x): %s" % (e_flags, path))
    f.seek(e_phoff)
    for _ in range(e_phnum):
        ph = f.read(e_phentsize)
        if len(ph) < 4:
            sys.exit("error: truncated program header table: " + path)
        p_type = struct.unpack_from("<I", ph, 0)[0]
        if p_type == 3:  # PT_INTERP
            sys.exit("error: binary has a PT_INTERP program header (not static): " + path)
print("elf header: ARM hard-float (e_flags=0x%x), no PT_INTERP, %d program headers" % (e_flags, e_phnum))
PY
else
    echo "warning: no llvm-readelf, readelf or python3; relying on file(1) only" >&2
fi

echo "ok: $BIN is a static ARM EABI5 hard-float binary with no INTERP"
