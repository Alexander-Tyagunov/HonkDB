#!/bin/sh
# Loads the key of an encrypted database from the secret store of the cloud into memory, before the
# server starts. The file /etc/lobster/key.conf has load(), a function that prints the key.
# /run is not on a disk, so a copy of the disks does not have the key.
set -eu
umask 077

run=${LOBSTER_RUN:-/run/lobster}
. "${LOBSTER_CONF:-/etc/lobster}/key.conf"

mkdir -p "$run"
# The network or the identity of the machine can need some time after a start.
tries=0
# 64 digits, with or without the end of the line, and nothing after them.
is_key() {
    grep -Eqx '[0-9a-f]{64}' "$1" && test "$(wc -c <"$1")" -le 65
}
until load >"$run/key.new" && is_key "$run/key.new"; do
    tries=$((tries + 1))
    if test "$tries" -ge "${LOBSTER_TRIES:-60}"; then
        rm -f -- "$run/key.new"
        echo "no key" >&2
        exit 1
    fi
    sleep 5
done
# The server in the container is user 65532.
if test "$(id -u)" -eq 0; then
    chown 65532:65532 "$run" "$run/key.new"
fi
chmod 400 "$run/key.new"
mv -f "$run/key.new" "$run/key"
