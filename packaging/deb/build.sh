#!/bin/sh
# Makes the Debian package from a program that is built already. scripts/release.sh runs it in its
# container, from the folder of the source:
#
#   packaging/deb/build.sh PROGRAM LICENSES VERSION ARCH OUT
#
# LICENSES is the file with the licenses of the libraries in the program.
set -eu
program=$1 licenses=$2 version=$3 arch=$4 out=$5
from=$(dirname "$0")
root=$(mktemp -d)
trap 'rm -rf "$root"' EXIT
chmod 755 "$root"

install -D -m 755 "$program" "$root/usr/bin/lobster"
for unit in lobsterdb.service lobsterdb-backup.service lobsterdb-backup.timer lobsterdb-key.service lobsterdb-views.socket \
    lobsterdb-views.service; do
    install -D -m 644 "$from/$unit" "$root/usr/lib/systemd/system/$unit"
done
install -D -m 644 "$from/lobsterdb-views.conf" "$root/usr/lib/tmpfiles.d/lobsterdb-views.conf"
install -D -m 755 "$from/lobsterdb-backup.sh" "$root/usr/lib/lobsterdb/backup"
install -m 755 "$from/lobsterdb-key.sh" "$root/usr/lib/lobsterdb/key"
# The settings have a token, so only root can open the folder. The package has no file for it.
install -d -m 755 "$root/etc"
install -d -m 700 "$root/etc/lobsterdb"
install -D -m 644 LICENSE "$root/usr/share/doc/lobsterdb/copyright"
install -m 644 "$licenses" "$root/usr/share/doc/lobsterdb/THIRD-PARTY.txt"
mkdir "$root/DEBIAN"
sed "s/@VERSION@/$version/; s/@ARCH@/$arch/" "$from/control" >"$root/DEBIAN/control"
install -m 755 "$from/postinst" "$from/prerm" "$from/postrm" "$root/DEBIAN/"
# With one time for all files, two builds of a commit give the same package.
SOURCE_DATE_EPOCH=$(stat -c %Y Cargo.toml)
export SOURCE_DATE_EPOCH
dpkg-deb --root-owner-group --build "$root" "$out/lobsterdb_${version}_$arch.deb"
