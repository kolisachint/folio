# shellcheck shell=bash
# Shared ssh/scp setup for the Mac-side scripts. Sourced, not run.
#
# ssh_open HOST: makes a private socket directory under /tmp (macOS socket
# paths are limited to about 104 characters) and sets SSH_OPTS so every ssh and
# scp call reuses one connection (ControlMaster, ControlPersist=30).
# ssh_close: closes the shared connection and removes the directory. Each
# script calls it from its EXIT cleanup.
# rsh CMD...: runs CMD on the tablet. retry_conn: retries connection failures
# only (ssh exit 255; any scp failure, since scp writes to a temporary name).
# A refusal from the remote command is never retried.

SSH_DIR=""
SSH_HOST=""
SSH_OPTS=()

ssh_open() {
    SSH_HOST=$1
    SSH_DIR=$(mktemp -d /tmp/folio-ssh.XXXXXX) || { echo "error: cannot make a socket directory" >&2; exit 1; }
    chmod 700 "$SSH_DIR"
    SSH_OPTS=(-i "$HOME/.ssh/remarkable" -o IdentitiesOnly=yes -o BatchMode=yes
              -o ConnectTimeout=6 -o StrictHostKeyChecking=yes
              -o ControlMaster=auto -o ControlPersist=30
              -o "ControlPath=$SSH_DIR/c")
}

ssh_close() {
    if [ -n "$SSH_DIR" ]; then
        ssh -O exit -o "ControlPath=$SSH_DIR/c" "root@$SSH_HOST" >/dev/null 2>&1 || true
        rm -rf -- "$SSH_DIR"
        SSH_DIR=""
    fi
}

# retry_conn KIND CMD...: KIND is ssh or scp. Up to 3 attempts, pauses of 1 s
# and 3 s. For ssh, only exit 255 (connection failure) is retried.
retry_conn() {
    local kind=$1 rc n=1
    shift
    while :; do
        "$@" && return 0
        rc=$?
        if [ "$kind" = ssh ] && [ "$rc" -ne 255 ]; then
            return "$rc"
        fi
        if [ "$n" -ge 3 ]; then
            return "$rc"
        fi
        if [ "$n" -eq 1 ]; then sleep 1; else sleep 3; fi
        n=$((n + 1))
        echo "$kind failed (exit $rc); retry $n of 3" >&2
    done
}

rsh() { retry_conn ssh ssh "${SSH_OPTS[@]}" "root@$SSH_HOST" "$@"; }
