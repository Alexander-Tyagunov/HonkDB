#!/bin/sh
# Tests the port for live views in a new container with systemd, python3 and curl, where the package is installed and
# lobsterdb runs. reach.py must be next to this file. It changes files of the system, so it refuses to run elsewhere.
set -u
systemd-detect-virt --quiet --container || { echo "run this only in a new container" >&2 && exit 1; }
here=$(cd "$(dirname "$0")" && pwd)
install -m 755 "$here/reach.py" /usr/local/bin/reach.py
pages=/run/lobsterdb-views
unit=lobsterdb-views
changes=/run/systemd/system/$unit.service.d
id=0123456789abcdef0123456789abcdef
wrong=0
t() {
    if test "$2" = "$3"; then echo "ok     $1"; else echo "WRONG  $1: '$2'" && wrong=1; fi
}
get() { curl -q -s -m 5 --noproxy '*' "http://127.0.0.1:7720/$1"; }
as() { runuser -u "$1" -- sh -c "$2" 2>/dev/null; }

t "the port is closed after the installation" "$(get healthz)" ""
t "the units are off" "$(systemctl is-enabled $unit.socket)" disabled
t "the rights of the folder" "$(stat -c '%U:%G %a' $pages)" "lobsterdb:lobsterdb-views 2750"
# The server takes away pages that it did not make, so it does not run while the test has its own.
page() {
    systemctl stop lobsterdb
    as lobsterdb "umask 027; printf '{\"format\":1,\"website\":null,\"until\":99999999999}\n<p>page</p>' >$pages/$id.view; : >$pages/alive"
}
page
systemctl enable --now $unit.socket 2>/dev/null
t "a page" "$(get $id)" "<p>page</p>"
t "no other file" "$(get alive | grep -c 'not available')" 1
t "the user of the port cannot change a page" "$(as $unit "echo x >$pages/$id.view" && echo changed)" ""
t "and cannot open the database" "$(as $unit "cat /var/lib/lobsterdb/main.lobster" | wc -c)" 0
t "the port is only on this computer" "$(ss -Hltn 'sport = 7720' 2>/dev/null | awk '{print $4}')" "127.0.0.1:7720"
# A connection of a reader has the rules of the socket, and not the ones of the service.
t "the socket refuses the address with the login of the machine" \
    "$(systemctl show $unit.socket -p IPAddressDeny | grep -c '169\.254\.0\.0/16')" 1

systemctl start lobsterdb

# Ends its connection with a reset.
reset() {
    python3 -c 'import socket, struct
reader = socket.create_connection(("127.0.0.1", 7720), 3)
reader.setsockopt(socket.SOL_SOCKET, socket.SO_LINGER, struct.pack("ii", 1, 0))
reader.close()'
}

# try WAY [CHANGE [PORT]] runs the attacker in place of the program.
mkdir -p $changes
try() {
    systemctl stop $unit.service $unit.socket 2>/dev/null
    printf '[Service]\nExecStart=\nExecStart=/usr/bin/python3 -u /usr/local/bin/reach.py %s %s\nRestart=no\n%s\n' \
        "${3:-7600}" "$1" "${2:-}" >$changes/attack.conf
    systemctl daemon-reload
    # systemd counts these starts.
    systemctl reset-failed $unit.service $unit.socket 2>/dev/null
    cursor=$(journalctl -n 0 --show-cursor | sed -n 's/^-- cursor: //p')
    systemctl start $unit.socket
    if test "$1" = bind; then reset; else get x >/dev/null; fi
    sleep 1
    journalctl --after-cursor "$cursor" -u $unit.service -o cat --no-pager | awk -v way="$1" '$1 == way { print $2; exit }'
}
for way in new listener accepted fastopen; do t "the attack '$way'" "$(try $way)" refused; done
# Without this, a test that can never reach the port would look good.
t "the same attack without the filter" "$(try accepted SystemCallFilter=)" REACHED
# The port of the database server is free only while that one restarts, so this takes another one.
t "the attack 'bind'" "$(try bind '' 7601)" refused
t "the same attack without the filter" "$(try bind SystemCallFilter= 7601)" REACHED

systemctl stop $unit.service $unit.socket
rm -r $changes
systemctl daemon-reload
systemctl reset-failed $unit.service $unit.socket 2>/dev/null
systemctl start $unit.socket
page
t "a page after all this" "$(get $id)" "<p>page</p>"
exit $wrong
