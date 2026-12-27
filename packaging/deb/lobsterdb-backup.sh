#!/bin/sh
# Makes one checked backup and copies it to another place. lobsterdb-backup.timer runs it as the user lobsterdb-backup.
# Root writes these two files in /etc/lobsterdb, and systemd gives them to the service in another place:
#   backup.conf     upload()      a function that copies the file $1 to the storage of the cloud
#                   LOBSTER_URL=  only when the address is not http://127.0.0.1:7600. Another name needs https
#   backup.header   one line with an admin token: Authorization: Bearer lob_...
set -eu
umask 077

conf=${CREDENTIALS_DIRECTORY:?systemd starts this script: systemctl start lobsterdb-backup}
base=${LOBSTER_BACKUPS:-/var/lib/lobsterdb-backup}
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

# The server writes into "new". It cannot see "copies". A rename needs both on one file system, and a copy in its place
# would read what a link points to.
new=$base/new copies=$base/copies
if test "$(stat -c %d "$new")" != "$(stat -c %d "$copies")"; then
    echo "no backup: $new and $copies must be on one file system" >&2
    exit 1
fi

# What a run left that stopped in the middle. Somebody who controls the server can leave a folder that this user cannot
# delete, and that must not stop the backup. "rm" and "find" do not follow links here.
rm -rf -- "${copies:?}"/run.* 2>/dev/null || true
find "$new" -maxdepth 1 ! -type d -mmin +1440 \( -name 'main-*.lobster' -o -name 'main-*.lobster.partial' \) -delete || true

# curl reads the token from a file, so it is not in the list of processes.
# It connects to the server itself, and does not read the settings of a person.
answer=$(curl -q --noproxy '*' --globoff --proto '=http,https' --fail-with-body --silent --show-error \
    --max-time 3600 --request POST --header "@$conf/backup.header" "$url/v1/backup") || {
    echo "no backup: $answer" >&2
    exit 1
}
name=$(printf '%s' "$answer" | sed -n 's/.*"file":"\([^"]*\)".*/\1/p')
case $name in *[!A-Za-z0-9.-]*) name= ;; esac
if ! printf '%s\n' "$name" | grep -q -x -E 'main-[0-9]{8}T[0-9]{6,15}Z\.lobster'; then
    echo "no backup: the server gave a wrong name for the file" >&2
    exit 1
fi

# Who controls the server can put a link or a folder with this name there, or change it at any time. A rename takes the
# thing itself to a folder that the server cannot see. So the check after it stays true.
run=$(mktemp -d "$copies/run.XXXXXXXX")
trap 'rm -rf -- "${run:?}" 2>/dev/null || true' EXIT
mv -T -- "$new/$name" "$run/copy"
if test -L "$run/copy" || ! test -f "$run/copy" || ! test -r "$run/copy" ||
    test "$(stat -c %u "$run/copy")" != "$(stat -c %u "$new")"; then
    echo "no upload: $name is not a normal file of the server that this user can read" >&2
    exit 1
fi
# The clock of this script gives the name. With a name from the server, one copy could stay the newest for ever.
name=main-$(date -u +%Y%m%dT%H%M%SZ).lobster
if test -e "$copies/$name" || test -L "$copies/$name"; then
    echo "no upload: $copies/$name exists already" >&2
    exit 1
fi
mv -T -- "$run/copy" "$copies/$name"
upload "$copies/$name"

# The copy is in the cloud now. Keep the three newest ones here for a fast restore.
# The names have the time in them, so the order of the names is the order of the time.
ls "$copies" | grep -x -E 'main-[0-9]{8}T[0-9]{6}Z\.lobster' | sort -r | tail -n +4 |
    while read -r old; do rm -f -- "${copies:?}/${old:?}"; done
echo "uploaded $name"
