#!/bin/sh
# Tests the service of the Debian package in a new container with systemd. It never prints a token. It deletes and
# changes files of the system, so it refuses to run outside a container.
#   service.sh                 all tests before the restart of the container
#   service.sh after-restart   the tests after it
set -u
umask 022
systemd-detect-virt --quiet --container || { echo "run this only in a new container" >&2 && exit 1; }
cd /root || exit 1
deb=$(ls /root/lobsterdb_*.deb)
data=/var/lib/lobsterdb
db=$data/main.lobster
mark=/var/lib/lobsterdb.enabled
unit=lobsterdb.service
changes=/etc/systemd/system/$unit.d
policy=/usr/sbin/policy-rc.d
at=http://127.0.0.1:7600
wrong=0

# t NAME COMMAND... runs one test. The output of the command is shown only when the test fails.
t() {
    name=$1
    shift
    if "$@" >/tmp/out 2>&1; then
        echo "ok     $name"
    else
        echo "WRONG  $name"
        tail -5 /tmp/out | sed 's/^/         /'
        wrong=$((wrong + 1))
    fi
}
no() { ! "$@"; }
is() { test "$1" = "$2" || { echo "it is '$1' and not '$2'"; false; }; }
as() {
    user=$1
    shift
    (cd / && runuser -u "$user" -- "$@")
}
pid() { systemctl show -p MainPID --value $unit; }
state() { echo "$(systemctl is-active $unit) $(systemctl is-enabled $unit 2>/dev/null)"; }
# ready waits at most 15 seconds for the server.
ready() {
    for _ in $(seq 30); do
        curl -q -s -f --noproxy '*' $at/readyz >/dev/null && return 0
        sleep 0.5
    done
    systemctl status --no-pager $unit | head -20
    return 1
}
# code [HEADER FILE] shows the number of the answer to a request for data.
code() { curl -q -s --noproxy '*' -o /tmp/answer -w '%{http_code}' ${1:+-H "@$1"} $at/v1/describe; }
runs() { is "$(state)" "active enabled" && ready; }
# The old token opens the old data.
data_is_there() { is "$(code /root/header)" 200 && grep -q notes /tmp/answer; }
off() {
    sleep 3
    is "$(state)" "inactive $1" && no curl -q -s --noproxy '*' $at/readyz
}
# install_with TEXT NAME PACKAGE installs the package. That must work, and its message must have the text.
install_with() {
    dpkg -i "$3" >/tmp/message 2>&1
    t "$2 ends without an error" is "$?" 0
    t "it says: $1" sh -c "grep -q -F '$1' /tmp/message || { cat /tmp/message; false; }"
}
warns() { t "it says to send no token to the port" grep -q 'port 7600, send no token to it' /tmp/message; }
# answers NUMBER makes the file that permits or forbids that packages start services.
answers() {
    rm -f /tmp/asked
    printf '#!/bin/sh\necho "$*" >>/tmp/asked\nexit %s\n' "$1" >$policy
    chmod 755 $policy
}
# change LINE... replaces lines of the service, as "systemctl edit" does.
change() {
    mkdir -p $changes
    printf '%s\n' '[Service]' "$@" >$changes/override.conf
    systemctl daemon-reload
}
no_change() {
    rm -r $changes
    systemctl daemon-reload
}
variant() {
    rm -rf /tmp/variant
    dpkg-deb -R "$deb" /tmp/variant
    sed -i "s/^Version: .*/Version: $2/" /tmp/variant/DEBIAN/control
    if test -n "${3:-}"; then
        echo "$3" >>/tmp/variant/DEBIAN/prerm
    fi
    dpkg-deb --root-owner-group -b /tmp/variant "/root/$1.deb" >/dev/null
}
finish() {
    echo
    echo "== what systemd says about limits that it cannot use here"
    journalctl -b --no-pager -o cat | grep -i -E 'lobsterdb.*(ignoring|not supported|proceeding without)' | sort -u | head
    t "no token in the log" no sh -c "journalctl --no-pager | grep -q -F -f /root/token"
    echo
    if test "$wrong" -eq 0; then
        echo "all tests are right"
        exit 0
    fi
    echo "$wrong tests are wrong"
    exit 1
}

if test "${1:-}" = after-restart; then
    echo "== after a restart of the machine"
    t "the server runs" runs
    t "the old token opens the old data" data_is_there
    t "the container still has no network" is "$(ip -o link show up | awk '{print $2}')" lo:
    finish
fi

variant newer 99.0
variant stuck 99.1 'if test "$1" = remove; then exit 1; fi'
# The image of Ubuntu forbids that packages start services. The tests of this file come later.
if test -e $policy; then echo "this image has $policy" && rm $policy; fi

echo "== a new installation"
t "the package installs" dpkg -i "$deb"
t "the server runs, and starts with the machine" runs
t "without a token, the answer is 401" is "$(code)" 401

# One collection, so that a new and empty database cannot pass as the old one.
systemctl stop $unit
printf 'name,size\nkept,1\n' >/tmp/notes.csv
chmod 644 /tmp/notes.csv
t "example data" as lobsterdb lobster import "$db" /tmp/notes.csv --into notes
systemctl start $unit
t "the server runs again" runs
(umask 077 && as lobsterdb lobster token add "$db" test --role read >/root/token)
(umask 077 && printf 'Authorization: Bearer %s\n' "$(cat /root/token)" >/root/header)
echo 'Authorization: Bearer lob_0' >/root/wrong
t "with the token, the answer has the data" data_is_there
t "with a wrong token, the answer is 401" is "$(code /root/wrong)" 401

echo "== who can connect"
ss -H -l -t -n 'sport = :7600' | awk '{print $4}' | sort >/tmp/listen
cat /tmp/listen
t "it listens on 127.0.0.1" grep -q -x '127.0.0.1:7600' /tmp/listen
t "and on no address of the network" no grep -q -v -x -e '127.0.0.1:7600' -e '\[::1\]:7600' /tmp/listen

echo "== the user and the limits of the running server"
status=/proc/$(pid)/status
t "it runs as lobsterdb" is "$(awk '/^Uid/{print $2, $3, $4}' "$status")" "$(id -u lobsterdb) $(id -u lobsterdb) $(id -u lobsterdb)"
for set in CapInh CapPrm CapEff CapBnd CapAmb; do
    t "no right in $set" is "$(awk "/^$set/{print \$2}" "$status")" 0000000000000000
done
t "no new rights" is "$(awk '/^NoNewPrivs/{print $2}' "$status")" 1
if sh -c 'echo -500 >/proc/self/oom_score_adj' 2>/dev/null; then
    t "other programs end before it when the memory is full" is "$(cat "/proc/$(pid)/oom_score_adj")" -500
else
    echo "SKIP   this container cannot change which program ends first when the memory is full"
fi
t "a filter for system calls" is "$(awk '/^Seccomp:/{print $2}' "$status")" 2
systemctl show $unit -p User -p ProtectSystem -p ProtectHome -p PrivateTmp -p PrivateDevices -p RestrictAddressFamilies -p MemoryDenyWriteExecute

# The same limits around a small script show whether the kernel really applies them. A service can lose one here with
# only a warning. First without the limits, so that a refusal comes from them and not from the rights of the files.
mkdir -m 1777 /opt/open
mkdir -m 755 /home/open
cat >/usr/local/bin/lobster-probe <<'E'
#!/bin/sh
yes_no() { if "$@" >/dev/null 2>&1; then echo yes; else echo no; fi; }
echo "write outside: $(yes_no touch /opt/open/file)"
echo "see home: $(yes_no ls /home/open)"
echo "netlink: $(yes_no ip link)"
echo "write data: $(yes_no touch /var/lib/lobsterdb/probe)"
E
chmod 755 /usr/local/bin/lobster-probe
as lobsterdb /usr/local/bin/lobster-probe >/tmp/without
t "without the limits, all is permitted" is "$(grep -c yes /tmp/without)" 4
rm -f /opt/open/file "$data/probe"
sed -e 's|^ExecStart=.*|ExecStart=/usr/local/bin/lobster-probe|' -e 's/^Type=.*/Type=oneshot/' -e '/^Restart/d' \
    -e '/^\[Install\]/,$d' /usr/lib/systemd/system/$unit >/run/systemd/system/lobster-probe.service
systemctl daemon-reload
systemctl start lobster-probe.service
journalctl --sync
journalctl -b --no-pager -o cat -u lobster-probe.service >/tmp/within
t "with them, it cannot write outside its folder" grep -q 'write outside: no' /tmp/within
t "it cannot see the homes" grep -q 'see home: no' /tmp/within
t "it cannot open another kind of socket" grep -q 'netlink: no' /tmp/within
t "it can write its data" grep -q 'write data: yes' /tmp/within
rm -f /run/systemd/system/lobster-probe.service /usr/local/bin/lobster-probe "$data/probe"
systemctl daemon-reload

echo "== other users"
t "another user cannot read the database" no as nobody cat "$db"
t "another user cannot make a token" no sh -c "cd / && runuser -u nobody -- lobster token add '$db' other >/dev/null"

echo "== a crash"
old=$(pid)
case $old in "" | 0 | *[!0-9]*) echo "WRONG  the server has no process, so the tests stop here" && exit 1 ;; esac
kill -KILL "$old"
sleep 4
t "the server runs again" runs
t "it is a new process" no is "$(pid)" "$old"
t "the old token opens the old data" data_is_there

echo "== update"
old=$(pid)
t "an update of a running server" dpkg -i /root/newer.deb
t "it runs" runs
t "it is a new process" no is "$(pid)" "$old"
t "the old token opens the old data" data_is_there
systemctl stop $unit
dpkg -i "$deb" >/tmp/message 2>&1
t "an update of a stopped server" is "$?" 0
t "it stays stopped" off enabled
t "and it gives no warning" no grep -q 'journalctl -u lobsterdb' /tmp/message
systemctl start $unit

echo "== removal"
t "a removal" dpkg -r lobsterdb
t "no server" no curl -q -s --noproxy '*' $at/readyz
t "the mark is there" test -e $mark
t "a new installation" dpkg -i "$deb"
t "the server runs" runs
t "the mark is gone" test ! -e $mark
t "the old token opens the old data" data_is_there
systemctl stop $unit
dpkg -r lobsterdb >/dev/null 2>&1
t "stopped by hand and removed: a new installation" dpkg -i "$deb"
t "the server runs, as the guide says" runs

echo "== a removal that fails"
dpkg -i /root/stuck.deb >/dev/null 2>&1
t "the removal fails" no dpkg -r lobsterdb
t "the server runs again" runs
t "the mark is gone" test ! -e $mark
t "back to the right package" dpkg -i "$deb"

echo "== disabled"
systemctl disable --now $unit >/dev/null 2>&1
t "an update" dpkg -i /root/newer.deb
t "it stays off" off disabled
t "a removal" dpkg -r lobsterdb
t "no mark" test ! -e $mark
t "a new installation" dpkg -i "$deb"
t "it stays off" off disabled
t "a purge" dpkg --purge lobsterdb
t "no mark" test ! -e $mark
t "a new installation" dpkg -i "$deb"
t "after a purge it runs, as the guide says" runs
t "the old token opens the old data" data_is_there

echo "== masked"
systemctl disable --now $unit >/dev/null 2>&1
systemctl mask $unit >/dev/null 2>&1
t "an update" dpkg -i /root/newer.deb
t "it stays off" off masked
t "a removal" dpkg -r lobsterdb
t "a new installation" dpkg -i "$deb"
t "it stays off" off masked
t "a purge" dpkg --purge lobsterdb
t "a new installation" dpkg -i "$deb"
t "it stays off" off masked
systemctl unmask $unit >/dev/null 2>&1
systemctl enable --now $unit >/dev/null 2>&1
t "after unmask and enable, it runs" runs

echo "== changes of the owner"
change Environment=LOBSTER_TEST=kept
dpkg --purge lobsterdb >/dev/null 2>&1
t "a new installation after a purge" dpkg -i "$deb"
t "it still has the change" sh -c "systemctl show -p Environment $unit | grep -q LOBSTER_TEST=kept"
no_change
systemctl restart $unit

echo "== a system that forbids that packages start services"
old=$(pid)
answers 101
install_with 'policy-rc.d does not permit it' "an update" /root/newer.deb
warns
t "the old server still runs" is "$(pid)" "$old"
t "the package asked for a restart" grep -q -x "$unit restart" /tmp/asked
t "a removal" dpkg -r lobsterdb
t "it stops the server" no curl -q -s --noproxy '*' $at/readyz
install_with 'policy-rc.d does not permit a start' "a new installation" "$deb"
warns
t "the server does not run now, but starts with the machine" off enabled
t "the package asked for a start" grep -q -x "$unit start" /tmp/asked
for answer in 0 104; do
    dpkg --purge lobsterdb >/dev/null 2>&1
    answers $answer
    t "with the answer $answer, a new installation" dpkg -i "$deb"
    t "the server runs" runs
done
rm $policy
t "the old token opens the old data" data_is_there

echo "== many starts before an update"
# systemd permits five starts in ten seconds, so the one of the update is the sixth.
systemctl reset-failed $unit
for _ in 1 2 3 4 5; do systemctl restart $unit; done
t "the server runs before the update" is "$(state)" "active enabled"
t "an update" dpkg -i /root/newer.deb
t "the server runs" runs

echo "== a server that fails"
dpkg --purge lobsterdb >/dev/null 2>&1
change ExecStart= "ExecStart=/bin/sh -c 'sleep 3; exit 1'"
install_with 'lobsterdb does not run yet' "a new installation, and the server fails after 3 seconds" "$deb"
warns
change ExecStart= ExecStart=/bin/false
systemctl reset-failed $unit
systemctl restart $unit
sleep 1
t "the server fails again and again" is "$(systemctl is-active $unit)" activating
install_with 'lobsterdb does not run after the update' "an update" /root/newer.deb
warns
change ExecStart= ExecStart=/bin/false Restart=no
systemctl reset-failed $unit
systemctl restart $unit
sleep 1
t "the server failed and stopped" is "$(systemctl is-active $unit)" failed
install_with 'lobsterdb failed before the update and is still stopped' "an update" "$deb"
warns
t "it is still stopped" is "$(systemctl is-active $unit)" failed
no_change
systemctl reset-failed $unit
systemctl restart $unit
t "without the changes, the server runs" runs
t "the old token opens the old data" data_is_there

echo "== another program has the port"
dpkg --purge lobsterdb >/dev/null 2>&1
dpkg-deb --fsys-tarfile "$deb" | tar -x -O ./usr/bin/lobster >/usr/local/bin/other-lobster
chmod 755 /usr/local/bin/other-lobster
install -d -o nobody -m 700 /tmp/other
as nobody /usr/local/bin/other-lobster new /tmp/other/a.lobster >/dev/null
as nobody /usr/local/bin/other-lobster serve /tmp/other/a.lobster >/dev/null 2>&1 &
t "the other program runs" ready
install_with 'journalctl -u lobsterdb' "a new installation" "$deb"
warns
journalctl --sync
t "the log names the reason" sh -c "journalctl -u $unit --no-pager -o cat | grep -q 'another program answers on 127.0.0.1:7600 already'"
pkill -x other-lobster
sleep 1
systemctl reset-failed $unit
systemctl restart $unit
t "when the port is free, the server runs" runs
t "the old token opens the old data" data_is_there
rm -rf /usr/local/bin/other-lobster /tmp/other

echo "== the backup and the key are off"
backups=/var/lib/lobsterdb-backup
conf=/etc/lobsterdb
cloud=/opt/cloud
other_state() { echo "$(systemctl is-active "$1") $(systemctl is-enabled "$1" 2>/dev/null)"; }
rights() { stat -c '%U:%G %a' "$1"; }
both_off() {
    is "$(other_state lobsterdb-backup.timer)" "inactive disabled" &&
        is "$(other_state lobsterdb-key.service)" "inactive disabled" &&
        is "$(systemctl is-active lobsterdb-backup.service)" inactive
}
backup() { systemctl start lobsterdb-backup.service; }
# in_log UNIT TEXT looks at the last lines of a service.
in_log() {
    journalctl --sync
    journalctl --no-pager -o cat -n 14 -u "$1" >/tmp/log
    grep -q -F -- "$2" /tmp/log
}
t "after the installation, both are off" both_off
t "the package made no settings" is "$(ls -A $conf)" ""
t "only root opens the settings" is "$(rights $conf)" "root:root 700"
t "the folder of the backups" is "$(rights $backups)" "root:root 755"
t "the server gives its copies to the group of the backup" is "$(rights $backups/new)" "lobsterdb:lobsterdb-backup 2770"
t "only the backup opens the finished copies" is "$(rights $backups/copies)" "lobsterdb-backup:lobsterdb-backup 700"
t "without its settings, the backup is an error" no backup
t "without its settings, the key is an error" no systemctl start lobsterdb-key.service
t "and the server still runs" runs

echo "== a backup"
install -d -o lobsterdb-backup -m 700 $cloud
mkdir -p /etc/systemd/system/lobsterdb-backup.service.d
printf '[Service]\nReadWritePaths=%s\n' $cloud >/etc/systemd/system/lobsterdb-backup.service.d/test.conf
systemctl daemon-reload
(umask 077 && printf 'Authorization: Bearer %s\n' "$(as lobsterdb lobster token add "$db" backup --role admin --no-end)" >$conf/backup.header)
# These run as the backup, within the limits of its service.
cat >$conf/backup.conf <<'E'
yes_no() { if "$@" >/dev/null 2>&1; then echo yes; else echo no; fi; }
upload() {
    server=$(pgrep -o -x -u lobsterdb lobster || true)
    echo "sees the server: ${server:-no}"
    echo "home: $HOME $(yes_no touch "$HOME/file")"
    echo "database: $(yes_no cat /var/lib/lobsterdb/main.lobster)"
    echo "key: $(yes_no ls /run/lobsterdb-key)"
    echo "settings: $(yes_no ls /etc/lobsterdb)"
    while test -e /opt/cloud/wait; do sleep 0.2; done
    cp "$1" /opt/cloud/
}
E
t "a backup" backup
copy=$(ls $cloud)
t "it is in the cloud" test -s "$cloud/$copy"
t "and on the machine" is "$(ls $backups/copies)" "$copy"
t "the group can read it, and nobody else" is "$(rights "$backups/copies/$copy")" "lobsterdb:lobsterdb-backup 640"
t "the server keeps only the time" is "$(ls $backups/new)" main.last-backup
t "it has the data" sh -c "lobster check '$cloud/$copy' | grep -q 'no damage'"
for line in "uploaded $copy" "sees the server: no" "home: /tmp yes" "database: no" "key: no" "settings: no"; do
    t "the backup says: $line" in_log lobsterdb-backup.service "$line"
done
systemctl restart $unit
t "the server runs" runs
(umask 077 && as lobsterdb lobster token add "$db" watch --role admin | sed 's/^/Authorization: Bearer /' >/root/watch)
t "after a new start, it still knows the time of the backup" sh -c \
    "curl -q -s --noproxy '*' -H @/root/watch $at/metrics | grep -q '^lobster_last_backup_timestamp_seconds [1-9]'"

echo "== a server that somebody took over"
login=169.254.169.254
ip address add $login/32 dev lo
dpkg-deb --fsys-tarfile "$deb" | tar -x -O ./usr/bin/lobster >/usr/local/bin/other-lobster
chmod 755 /usr/local/bin/other-lobster
install -d -o nobody -m 700 /tmp/other
as nobody /usr/local/bin/other-lobster new /tmp/other/a.lobster >/dev/null
as nobody /usr/local/bin/other-lobster serve /tmp/other/a.lobster --listen $login:7700 --without-tls >/dev/null 2>&1 &
sleep 1
touch $cloud/wait
systemctl start --no-block lobsterdb-backup.service
sleep 3
at_work=$(systemctl show -p MainPID --value lobsterdb-backup.service)
t "a backup is at work" test "$at_work" -gt 1
cat >/usr/local/bin/lobster-probe <<E
#!/bin/sh
yes_no() { if "\$@" >/dev/null 2>&1; then echo yes; else echo no; fi; }
echo "environ: \$(yes_no cat /proc/$at_work/environ)"
echo "root: \$(yes_no ls /proc/$at_work/root/)"
echo "mem: \$(yes_no dd if=/proc/$at_work/mem bs=1 count=0)"
echo "status: \$(yes_no cat /proc/$at_work/status)"
echo "signal: \$(yes_no kill -0 $at_work)"
echo "copies: \$(yes_no ls $backups/copies)"
echo "settings: \$(yes_no ls $conf)"
echo "credentials: \$(yes_no ls /run/credentials/lobsterdb-backup.service)"
echo "login: \$(yes_no curl -q -s -f --noproxy '*' --max-time 3 http://$login:7700/readyz)"
echo "itself: \$(yes_no curl -q -s -f --noproxy '*' --max-time 3 $at/readyz)"
E
chmod 755 /usr/local/bin/lobster-probe
/usr/local/bin/lobster-probe >/tmp/without
t "root can do all of this" is "$(grep -c yes /tmp/without)" 10
sed -e 's|^ExecStart=.*|ExecStart=/usr/local/bin/lobster-probe|' -e 's/^Type=.*/Type=oneshot/' -e '/^Restart/d' \
    -e '/^\[Install\]/,$d' /usr/lib/systemd/system/$unit >/run/systemd/system/lobster-probe.service
systemctl daemon-reload
systemctl start lobster-probe.service
for line in environ root mem status signal copies settings credentials login; do
    t "within the limits of the server, no $line" in_log lobster-probe.service "$line: no"
done
t "but it reaches this computer" in_log lobster-probe.service "itself: yes"
rm -f $cloud/wait
sleep 2
t "the backup ends well" is "$(systemctl show -p Result --value lobsterdb-backup.service) $(ls $backups/copies | wc -l)" "success 2"
pkill -x other-lobster
rm -rf /run/systemd/system/lobster-probe.service /usr/local/bin/lobster-probe /usr/local/bin/other-lobster /tmp/other
ip address del $login/32 dev lo
systemctl daemon-reload

# The script as its user, with an answer that somebody else chose.
mkdir -m 755 /tmp/bin /tmp/conf
fake=main-99990101T000000Z.lobster
printf '#!/bin/sh\necho '"'"'{"file":"%s"}'"'\n" $fake >/tmp/bin/curl
chmod 755 /tmp/bin/curl
echo 'upload() { cp "$1" /opt/cloud/; }' >/tmp/conf/backup.conf
as_backup() { as lobsterdb-backup env CREDENTIALS_DIRECTORY=/tmp/conf "PATH=/tmp/bin:$PATH" /usr/lib/lobsterdb/backup; }
before=$(ls $cloud $backups/copies)
file=$backups/new/$fake
as lobsterdb ln -s /etc/passwd $file
t "a link is refused" no as_backup
as lobsterdb mkfifo $file
t "a pipe is refused" no as_backup
as lobsterdb ln "$db" $file
t "the database itself is refused" no as_backup
as lobsterdb rm -f $file
as lobsterdb mkdir -m 700 $file
t "a folder is refused" no as_backup
as lobsterdb rmdir $file
as lobsterdb sh -c "umask 0 && mkdir $file $file/a && touch $file/a/b && chmod 700 $file/a"
t "a folder that is open to all is refused" no as_backup
t "nothing of this is a copy, here or in the cloud" is "$(ls $cloud $backups/copies | grep -v '^run\.')" "$before"
t "the next backup works" backup
t "and it does not have the name of the server" no test -e "$backups/copies/$fake"
as lobsterdb rm -rf $file
find $backups/copies -name 'run.*' -prune -exec rm -rf {} +
rm -r /tmp/bin /tmp/conf

echo "== a backup without the server"
systemctl stop $unit
t "it is an error" no backup
t "and it does not start the server" off enabled
systemctl start $unit
t "the server runs" runs

echo "== a backup while another program has the port"
# It lets connections wait, so the server needs two seconds to see that the port is taken. Then it reads what they sent.
cat >/tmp/taker.pl <<'E'
use strict;
use Socket qw(:DEFAULT SOCK_NONBLOCK);
socket(my $in, PF_INET, SOCK_STREAM, 0) or die;
setsockopt($in, SOL_SOCKET, SO_REUSEADDR, 1);
bind($in, sockaddr_in(7600, INADDR_LOOPBACK)) && listen($in, 0) or die "no port: $!";
$| = 1;
print "ready\n";
while (1) {
    my @fill;
    for (1 .. 4) {
        socket(my $out, PF_INET, SOCK_STREAM | SOCK_NONBLOCK, 0);
        connect($out, sockaddr_in(7600, INADDR_LOOPBACK));
        push @fill, $out;
    }
    sleep 3;
    @fill = ();
    my $end = time + 4;
    while (time < $end) {
        my $ready = "";
        vec($ready, fileno($in), 1) = 1;
        next unless select($ready, undef, undef, 0.2);
        accept(my $one, $in) or next;
        my $wait = "";
        vec($wait, fileno($one), 1) = 1;
        next unless select($wait, undef, undef, 0.5);
        my $text = "";
        sysread($one, $text, 4096) and print "got: $text\n";
    }
}
E
chmod 644 /tmp/taker.pl
systemctl stop $unit
as nobody perl /tmp/taker.pl >/tmp/taken 2>&1 &
sleep 1
t "the other program has the port" grep -q ready /tmp/taken
# This request shows that the program reads what it gets.
curl -q -s --noproxy '*' --max-time 8 -H 'X-Test: hello' $at/ >/dev/null
t "it reads a request" grep -q 'X-Test: hello' /tmp/taken
before=$(ls $cloud)
systemctl start --no-block $unit
starts=$(systemctl show -p NRestarts --value $unit)
for _ in 1 2 3 4 5 6 7 8 9 10; do
    timeout 4 systemctl start lobsterdb-backup.service >/dev/null 2>&1
done
t "systemd started the server again and again" test "$(systemctl show -p NRestarts --value $unit)" -gt "$((starts + 4))"
t "the other program got no token from 10 backups" no grep -q -i authorization /tmp/taken
t "and there is no new backup" is "$(ls $cloud)" "$before"
pkill -x -u nobody perl
sleep 6
t "when the port is free, the server runs" runs
t "and a backup works" backup
t "it is in the cloud" no is "$(ls $cloud)" "$before"

echo "== the timer, removal and purge"
# Units that somebody installed by hand before the package had them.
printf '[Service]\nExecStart=/bin/true\n' >/etc/systemd/system/lobster-backup.service
systemctl enable --now lobsterdb-backup.timer >/dev/null 2>&1
timer() { is "$(other_state lobsterdb-backup.timer)" "$1"; }
t "an update" dpkg -i /root/newer.deb
t "the timer is on" timer "active enabled"
t "a removal" dpkg -r lobsterdb
t "no timer" no systemctl is-active --quiet lobsterdb-backup.timer
t "the settings are there" test -s $conf/backup.header
t "a new installation" dpkg -i "$deb"
t "the timer is on again" timer "active enabled"
t "the settings are still for root" is "$(rights $conf) $(rights $conf/backup.header)" "root:root 700 root:root 600"
t "a backup" backup
systemctl disable --now lobsterdb-backup.timer >/dev/null 2>&1
dpkg -r lobsterdb >/dev/null 2>&1
t "switched off and removed: a new installation" dpkg -i "$deb"
t "the timer stays off" timer "inactive disabled"
systemctl enable --now lobsterdb-backup.timer >/dev/null 2>&1
t "a purge" dpkg --purge lobsterdb
t "no marks" is "$(ls /var/lib | grep -c enabled)" 0
t "it keeps the copies and the settings" test -s $conf/backup.header -a -n "$(ls $backups/copies)"
t "a new installation" dpkg -i "$deb"
t "after a purge, the timer is off" timer "inactive disabled"
systemctl mask lobsterdb-backup.timer >/dev/null 2>&1
t "with a masked timer, a removal" dpkg -r lobsterdb
t "and a new installation" dpkg -i "$deb"
t "it stays masked" timer "inactive masked"
systemctl unmask lobsterdb-backup.timer >/dev/null 2>&1
systemctl enable --now lobsterdb-backup.timer >/dev/null 2>&1
dpkg -r lobsterdb >/dev/null 2>&1
answers 101
install_with 'The backup each hour starts with the machine' "a new installation where policy-rc.d forbids a start" "$deb"
t "the timer starts with the machine" timer "inactive enabled"
rm $policy
systemctl disable lobsterdb-backup.timer >/dev/null 2>&1
systemctl start $unit
t "the unit made by hand is unchanged" grep -q /bin/true /etc/systemd/system/lobster-backup.service
rm /etc/systemd/system/lobster-backup.service

echo "== a disk that is not mounted"
for path in $data $backups; do
    cp -a /etc/fstab /root/fstab 2>/dev/null || : >/root/fstab
    echo "/opt/disk $path none bind,nofail 0 0" >>/etc/fstab
    t "$path: the installation refuses" no sh -c "dpkg -i '$deb' >/tmp/message 2>&1"
    t "it says why" grep -q 'but it is not mounted' /tmp/message
    cat /root/fstab >/etc/fstab
    t "without this line it goes on" dpkg --configure lobsterdb
done
t "the server runs" runs

echo "== the key"
key=/run/lobsterdb-key/key
systemctl stop $unit
as lobsterdb cp "$db" "$data/open.lobster"
(umask 077 && echo "load() { echo $(openssl rand -hex 32); }" >$conf/key.conf)
t "the key loads" systemctl enable --now lobsterdb-key.service
t "only the server can read it" is "$(rights /run/lobsterdb-key) $(rights $key)" "lobsterdb-key:lobsterdb 750 lobsterdb-key:lobsterdb 440"
t "the server cannot change it" no as lobsterdb sh -c "echo a >$key"
t "the backup cannot read it" no as lobsterdb-backup cat $key
t "the database gets the key" as lobsterdb lobster key set "$db" --new-key-file $key
printf 'LOBSTER_KEY_FILE=%s\nLOBSTERDB_OPTIONS=--listen 127.0.0.1:7600 --host db.example.com\n' $key >$conf/server.conf
systemctl start $unit
t "the server runs with the key" runs
t "the old token opens the old data" data_is_there
t "the server has the options" sh -c "tr '\\0' ' ' </proc/$(pid)/cmdline | grep -q -- '--host db.example.com'"
t "no warning about the rights of the key" no in_log $unit "other users can read"
t "a backup" backup
t "the backup needs the key too" no lobster check "$cloud/$(ls $cloud | tail -1)"
t "a removal" dpkg -r lobsterdb
t "it deletes the key from the memory" test ! -e /run/lobsterdb-key
t "a new installation" dpkg -i "$deb"
t "the server runs with the key" runs
t "the old token opens the old data" data_is_there
mv $conf/key.conf /root/key.conf
systemctl stop $unit lobsterdb-key.service
t "without the settings of the key, the server does not start" no systemctl start $unit
mv /root/key.conf $conf/key.conf
systemctl start $unit
t "with them, it starts and gets the key" runs
systemctl stop $unit
systemctl disable --now lobsterdb-key.service >/dev/null 2>&1
rm $conf/server.conf
as lobsterdb mv "$data/open.lobster" "$db"
systemctl start $unit
t "without the encryption again, the server runs" runs
t "the old token opens the old data" data_is_there

echo "== another system language"
if LC_ALL=de_DE.UTF-8 stat -c %F / | grep -q -x directory; then
    echo "SKIP   this container has no German texts, so these tests would show nothing"
else
    export LC_ALL=de_DE.UTF-8
    t "a removal" dpkg -r lobsterdb
    t "a new installation accepts the old folder" dpkg -i "$deb"
    t "the server runs" runs
    dpkg --purge lobsterdb >/dev/null 2>&1
    chown root:root $data
    t "a wrong owner stops it" no dpkg -i "$deb"
    chown lobsterdb:lobsterdb $data
    t "after the correction, the installation goes on" dpkg --configure lobsterdb
    t "the server runs" runs
    unset LC_ALL
fi

finish
