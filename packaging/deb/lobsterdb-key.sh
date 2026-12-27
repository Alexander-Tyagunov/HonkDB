#!/bin/sh
# Loads the key of an encrypted database from the secret store of the cloud into memory, before the
# server starts. Root writes the file /etc/lobsterdb/key.conf with load(), a function that prints the key.
# /run is not on a disk, so a copy of the disks does not have the key.
set -eu
umask 077

run=${RUNTIME_DIRECTORY:?systemd starts this script: systemctl start lobsterdb-key}
. "${CREDENTIALS_DIRECTORY:?}/key.conf"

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
# The server reads it through its group. Nobody else can open the folder.
chmod 440 "$run/key.new"
mv -f "$run/key.new" "$run/key"
