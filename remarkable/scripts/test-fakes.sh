#!/usr/bin/env bash
# Fake ssh, scp, gh, systemctl, df and sha256sum for test-scripts.sh. Sourced;
# make_fakes DIR writes them into DIR. Each fake logs to $FAKE_LOG.

make_fakes() {
    local BIN=$1
    mkdir -p "$BIN"

cat > "$BIN/ssh" <<'EOF'
#!/bin/sh
case " $* " in *" -O "*) exit 0 ;; esac
echo "ssh $*" >> "$FAKE_LOG"
n=$(grep -c '^ssh ' "$FAKE_LOG")
[ "$n" -le "${FAKE_SSH_FAILS:-0}" ] && exit 255
[ -n "${FAKE_SSH_DOWN:-}" ] && exit 255
[ -n "${FAKE_SSH_EXIT:-}" ] && exit "$FAKE_SSH_EXIT"
for cmd; do :; done
cmd2=$(printf '%s\n' "$cmd" | sed -e "s#/home/root/folio#$FAKE_ROOT/folio#g" \
    -e "s#/etc/systemd/system#$FAKE_ROOT/etc/systemd/system#g" \
    -e "s#/proc/device-tree/model#$FAKE_ROOT/model#g")
exec sh -c "$cmd2"
EOF

cat > "$BIN/scp" <<'EOF'
#!/bin/sh
echo "scp $*" >> "$FAKE_LOG"
n=$(grep -c '^scp ' "$FAKE_LOG")
[ "$n" -le "${FAKE_SCP_FAILS:-0}" ] && exit 1
n=$#
eval "dst=\${$n}"
eval "src=\${$((n - 1))}"
dst=$(printf '%s\n' "$dst" | sed -e 's#^root@[^:]*:##' -e "s#^/home/root/folio#$FAKE_ROOT/folio#")
cp "$src" "$dst" || exit 1
[ -n "${FAKE_SCP_CORRUPT:-}" ] && printf x >> "$dst"
exit 0
EOF

cat > "$BIN/sha256sum" <<'EOF'
#!/bin/sh
exec shasum -a 256 "$@"
EOF

cat > "$BIN/df" <<'EOF'
#!/bin/sh
echo "df $*" >> "$FAKE_LOG"
printf 'Filesystem 1024-blocks Used Available Capacity Mounted on\n'
printf 'rootfs 2000000 1000000 %s 50%% /home\n' "${FAKE_FREE_KB:-900000}"
EOF

cat > "$BIN/systemctl" <<'EOF'
#!/bin/sh
echo "systemctl $*" >> "$FAKE_LOG"
if [ "$*" = "is-active folio" ]; then
    echo "${FAKE_FOLIO_STATE:-inactive}"
    [ "${FAKE_FOLIO_STATE:-inactive}" = active ] && exit 0
    exit 3
fi
if [ "$*" = "is-active folio-app" ]; then
    echo "${FAKE_APP_STATE:-inactive}"
    [ "${FAKE_APP_STATE:-inactive}" = active ] && exit 0
    exit 3
fi
if [ "$*" = "is-active xochitl" ]; then
    if [ -n "${FAKE_XO_FILE:-}" ] && [ -e "$FAKE_XO_FILE" ]; then
        echo active
        exit 0
    fi
    echo "${FAKE_XOCHITL_STATE:-active}"
    [ "${FAKE_XOCHITL_STATE:-active}" = active ] && exit 0
    exit 3
fi
if [ "$*" = "start xochitl" ] && [ -n "${FAKE_XO_FILE:-}" ]; then
    touch "$FAKE_XO_FILE"
fi
exit 0
EOF

cat > "$BIN/gh" <<'EOF'
#!/bin/sh
echo "gh $*" >> "$FAKE_LOG"
case "$1 $2" in
    "run list") printf '%s\n' "${FAKE_GH_LATEST-}" ;;
    "run view") printf '%s\n' "${FAKE_GH_VIEW-}" ;;
    "run download")
        kind=""
        dir=""
        shift 3
        while [ $# -gt 0 ]; do
            case "$1" in
                --name) [ "$2" = folio-core-rm2 ] && kind=core
                        [ "$2" = folio-shell-rm2 ] && kind=shell
                        shift 2 ;;
                --dir) dir=$2; shift 2 ;;
                *) shift ;;
            esac
        done
        [ -n "$kind" ] && [ -n "$dir" ] || exit 1
        mkdir -p "$dir" && cp -R "$FAKE_ART/$kind/." "$dir/"
        ;;
    *) exit 1 ;;
esac
EOF
chmod +x "$BIN"/*
}
