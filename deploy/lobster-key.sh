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
is_key() {
    test "${#1}" -eq 64 && case $1 in *[!0-9a-f]*) false ;; esac
}
# The shell removes the ends of lines after the key. A cloud can add one.
until key=$(load) && is_key "$key"; do
    tries=$((tries + 1))
    if test "$tries" -ge "${LOBSTER_TRIES:-60}"; then
        echo "no key: load() gave ${#key} characters, and a key is 64 characters of 0-9 and a-f" >&2
        exit 1
    fi
    sleep 5
done
printf '%s\n' "$key" >"$run/key.new"
unset key
# The server in the container is user 65532.
if test "$(id -u)" -eq 0; then
    chown 65532:65532 "$run" "$run/key.new"
fi
chmod 400 "$run/key.new"
mv -f "$run/key.new" "$run/key"
