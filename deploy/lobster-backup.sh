#!/bin/sh
# Makes one checked backup and copies it to another place. A systemd timer runs it.
# The directory /etc/lobster has two files, which systemd gives to the service in another place:
#   backup.conf     BACKUP_DIR=   the directory of --backup-dir on this computer. Beside it must be a directory
#                                 "upload", on the same disk, that the container does not see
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

# The container sees all that is in the directory of the backups. So the folder for the upload must be beside it, also
# when the setting ends with a slash. This script deletes the backups in that folder, so it must be another one.
dir=$(CDPATH='' cd -- "$BACKUP_DIR" && pwd -P)
folder=${dir%/*}/upload
if test -L "$folder" || ! test -d "$folder" || test "$folder" -ef "$dir"; then
    echo "no backup: $folder must be a directory of its own beside the backups, and not a link" >&2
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

# Who controls the container can put a link with this name there, or change it at any time. "ln -P" takes the file
# itself, or the link itself, to a folder that the container does not see. So the check stays true.
copy=$folder/$name
# Also the copy of a run that stopped in the middle, because it would keep its space on the disk.
rm -f -- "$folder"/*.lobster
trap 'rm -f -- "$copy"' EXIT
ln -P -- "$dir/$name" "$copy"
if test -L "$copy" || ! test -f "$copy"; then
    echo "no upload: $name is not a normal file" >&2
    exit 1
fi
upload "$copy"

# The copy is in the cloud now. Keep the three newest ones here for a fast restore.
# The names have the time in them, so the order of the names is the order of the time.
ls "$dir" | grep -E "^${name%-*}-[0-9]{8}T[0-9]+Z\.lobster\$" | sort -r | tail -n +4 |
    while read -r old; do rm -- "$dir/$old"; done
echo "uploaded $name"
