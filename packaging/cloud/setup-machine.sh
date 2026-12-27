#!/bin/bash
# Runs one time as root on a new Debian or Ubuntu machine, the same in each cloud:
#   setup-machine.sh DISK PACKAGE.deb UPLOAD
# UPLOAD is the file for /etc/lobsterdb/backup.conf. It has the function upload() for the storage of the cloud.
# It formats DISK only when the disk is empty. When it stopped in the middle, run it again: it goes on,
# because /etc/lobsterdb-setup on this machine says which disk it formats and if it finished.
set -euo pipefail
fail() { echo "error: $1" >&2; exit 1; }
disk=$1 package=$(realpath "$2") upload=$(realpath "$3")
test "$(id -u)" = 0 || fail "run this with sudo"
test -f "$package" || fail "there is no package $package"
test -f "$upload" || fail "there is no file $upload"
test -b "$disk" || fail "there is no disk $disk"
cd /

note=/etc/lobsterdb-setup
if grep -qsx finished "$note"; then echo "The setup finished earlier. Nothing was changed."; exit 0; fi
if ! test -e "$note"; then
    if dpkg-query -W lobsterdb >/dev/null 2>&1; then fail "LobsterDB is installed here already"; fi
    # wipefs also sees a table of partitions, which blkid can leave out.
    found=$(wipefs --noheadings "$disk")
    test -z "$found" || fail "$disk is not empty. Nothing was changed"
    # It does not see data without a file system. A new disk of a cloud has only zeros.
    cmp -s -n 1048576 "$disk" /dev/zero || fail "$disk has data at its start. Nothing was changed"
    cat /proc/sys/kernel/random/uuid >"$note.new"
    sync "$note.new"
    mv "$note.new" "$note"
fi
id=$(head -n 1 "$note")
trap 'echo "error: the setup is not finished. Correct the cause, and run the same command again" >&2' ERR
now=$(blkid -p -s UUID -o value "$disk" || test $? = 2)
if test "$now" != "$id"; then
    found=$(wipefs --noheadings "$disk")
    test -z "$found" || fail "$disk is not empty, and this setup did not format it. Nothing was changed on it"
    mkfs.ext4 -q -m 0 -U "$id" "$disk"
fi
# Adds a line to /etc/fstab one time.
fstab() { grep -qxF "$1" /etc/fstab || echo "$1" >>/etc/fstab; }
mkdir -p /srv/lobster
# noatime: a read of the database file causes no write. nofail: SSH works also without the disk.
fstab "UUID=$id /srv/lobster ext4 noatime,nofail 0 2"
systemctl daemon-reload
mountpoint -q /srv/lobster || mount /srv/lobster

id -u lobsterdb >/dev/null 2>&1 ||
    useradd --system --user-group --home-dir /var/lib/lobsterdb --no-create-home --shell /usr/sbin/nologin lobsterdb
install -d -o lobsterdb -g lobsterdb -m 700 /srv/lobster/data
install -d -o root -g root -m 755 /srv/lobster/backup
mkdir -p /var/lib/lobsterdb /var/lib/lobsterdb-backup
fstab "/srv/lobster/data /var/lib/lobsterdb none bind,nofail,x-systemd.requires-mounts-for=/srv/lobster 0 0"
fstab "/srv/lobster/backup /var/lib/lobsterdb-backup none bind,nofail,x-systemd.requires-mounts-for=/srv/lobster 0 0"
systemctl daemon-reload
for folder in /var/lib/lobsterdb /var/lib/lobsterdb-backup; do mountpoint -q "$folder" || mount "$folder"; done

# The settings, which only root can read. The package has none of these files.
install -d -o root -g root -m 700 /etc/lobsterdb
umask 077
# Half of the memory for the server, and the rest for the system, which keeps the pages of the file there.
mib=$(($(awk '/^MemTotal/{print $2}' /proc/meminfo) / 2048))
echo "LOBSTERDB_OPTIONS=--memory $((mib > 256 ? mib : 256))" >/etc/lobsterdb/server.conf
install -m 600 "$upload" /etc/lobsterdb/backup.conf
# The server talks only to this machine, so somebody who takes it over cannot send data out directly.
# To open it to other computers, first delete this file and run "systemctl daemon-reload".
(
    umask 022
    mkdir -p /etc/systemd/system/lobsterdb.service.d
    printf '[Service]\nIPAddressDeny=any\nIPAddressAllow=localhost\n' >/etc/systemd/system/lobsterdb.service.d/50-only-local.conf
    systemctl daemon-reload
)

export DEBIAN_FRONTEND=noninteractive
(
    umask 022
    # After a stop in the middle of an installation, apt refuses to work until this ran.
    dpkg --configure -a
    apt-get update -q
    apt-get install -y -q curl "$package"
)
systemctl start lobsterdb || fail "the server does not run: journalctl -u lobsterdb"
test "$(curl -qs --retry 5 --retry-connrefused --noproxy '*' http://127.0.0.1:7600/readyz)" = ok || fail "the server does not answer"

# The token of the backup goes directly into its file. Its name can exist from a setup that stopped here.
header=/etc/lobsterdb/backup.header
if ! test -s "$header"; then
    db=/var/lib/lobsterdb/main.lobster
    if runuser -u lobsterdb -- lobster user list "$db" | grep -q '^backup '; then
        token=$(runuser -u lobsterdb -- lobster user token "$db" backup)
    else
        token=$(runuser -u lobsterdb -- lobster user add "$db" backup --role backup --no-end)
    fi
    case $token in lob_*[!0-9a-z_]* | "") fail "lobster gave no token" ;; lob_*) ;; *) fail "lobster gave no token" ;; esac
    printf 'Authorization: Bearer %s\n' "$token" >"$header.new"
    mv "$header.new" "$header"
    unset token
fi
# The timer starts only after one backup was uploaded.
if ! systemctl start lobsterdb-backup; then
    journalctl -u lobsterdb-backup -n 8 --no-pager -o cat >&2
    fail "the first backup failed. The lines above are its log"
fi
systemctl enable --now lobsterdb-backup.timer
echo finished >>"$note"
echo "The server runs, and uploads a checked backup each hour."
