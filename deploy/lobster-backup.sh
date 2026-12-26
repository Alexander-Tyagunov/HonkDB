#!/bin/sh
# Makes one checked backup and copies it to another place. A systemd timer runs it.
# The directory /etc/lobster has two files, which systemd gives to the service in another place:
#   backup.conf     BACKUP_DIR=   the directory of --backup-dir on this computer
#                   upload()      a function that copies the file $1 to the storage of the cloud
#                   LOBSTER_URL=  only when the address is not http://127.0.0.1:7600. Another name needs https
#   backup.header   one line with an admin token: Authorization: Bearer lob_...
set -eu

conf=${LOBSTER_CONF:-/etc/lobster}
. "$conf/backup.conf"

url=${LOBSTER_URL:-http://127.0.0.1:7600}
known=yes
case $url in
*[@\\?#]*) known= ;;
https://?*) ;;
http://127.0.0.1 | http://127.0.0.1[:/]*) ;;
"http://[::1]" | "http://[::1]"[:/]*) ;;
*) known= ;;
esac
if test -z "$known"; then
    echo "LOBSTER_URL must start with https://, http://127.0.0.1 or http://[::1]" >&2
    exit 1
fi

# curl reads the token from a file, so it is not in the list of processes.
# It connects to the server itself, and does not read the settings of a person.
answer=$(curl -q --noproxy '*' --globoff --proto '=http,https' --fail-with-body --silent --show-error \
    --max-time 3600 --request POST --header "@$conf/backup.header" "$url/v1/backup") || {
    echo "no backup: $answer" >&2
    exit 1
}
name=$(printf '%s' "$answer" | sed -n 's/.*"file":"\([A-Za-z0-9._-]*\)".*/\1/p')
test -n "$name"

upload "$BACKUP_DIR/$name"

# The copy is in the cloud now. Keep the three newest ones here for a fast restore.
# The names have the time in them, so the order of the names is the order of the time.
ls "$BACKUP_DIR" | grep -E "^${name%-*}-[0-9]{8}T[0-9]+Z\.lobster\$" | sort -r | tail -n +4 |
    while read -r old; do rm -- "$BACKUP_DIR/$old"; done
echo "uploaded $name"
