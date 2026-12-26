#!/bin/sh
# Makes the storage of a cloud or of a web server the same as the folder of `lobster charts write`.
# A systemd timer runs it each minute, as another user than the one of `lobster charts write`.
# The file /etc/lobster/charts.conf has:
#   PAGES=    the folder of --to
#   list()    prints the names of the files in the storage, one on each line
#   upload()  copies the file $1 to the storage, with the name $2
#   delete()  deletes the file with the name $1 there
set -eu
umask 077

. "${LOBSTER_CONF:-/etc/lobster}/charts.conf"
state=${STATE_DIRECTORY:-/var/lib/lobster-copy}
page=$state/page
mkdir -p "$state/sent"

# With one run at a time, an old one cannot overwrite the page of a new one.
exec 9>"$state/lock"
flock -n 9 || {
    echo "another copy runs" >&2
    exit 1
}

failed=0
fail() {
    echo "$1" >&2
    failed=1
}

# Copies a page to a file that only this user can change, and then checks this copy. So nobody can put
# a link, a pipe or a very large file in its place.
take() {
    rm -f "$page"
    dd if="$PAGES/$1" of="$page" iflag=nofollow,nonblock bs=64K count=5 status=none || return 1
    test "$(wc -c <"$page")" -le 262144 || return 1
    head -n 6 "$page" | tr -d '\n' | grep -Eqx "<!DOCTYPE html><html lang=\"en\"><head>\
<meta charset=\"utf-8\"><meta http-equiv=\"Content-Security-Policy\" \
content=\"default-src 'none'; style-src 'sha256-[A-Za-z0-9+/]{43}='\">\
<meta http-equiv=\"refresh\" content=\"[0-9]{4,7}\">" || return 1
    # A fifth one could send readers to another address.
    test "$(grep -oi '<meta' "$page" | wc -l)" -eq 4 || return 1
    ! grep -qi '<script' "$page"
}

is_empty() { grep -qx '<p>This chart is not available.</p>' "$page"; }

# `lobster charts write` empties a page one hour after its next numbers should have come. A page that
# is older means that this program does not run.
is_old() {
    ! is_empty || return 1
    refresh=$(sed -n '6s/.*content="\([0-9]*\)".*/\1/p' "$page")
    test $(($(date +%s) - $(stat -c %Y "$PAGES/$1"))) -gt $((refresh + 4500))
}

is_page_name() { printf '%s\n' "$1" | grep -Eqx '[0-9a-f]{32}\.html'; }

# Without this folder, nobody knows which charts are there. So the script stops and changes nothing.
ls "$PAGES" >"$state/here"
list >"$state/there" || {
    fail "cannot list the storage"
    : >"$state/there"
}

: >"$state/good"
while read -r name; do
    is_page_name "$name" || continue
    if ! take "$name"; then
        # The chart can be gone since the list.
        test ! -e "$PAGES/$name" || fail "$name is not a page of lobster charts"
        continue
    fi
    if is_old "$name"; then
        fail "$name is too old. Does lobster charts write run?"
        continue
    fi
    echo "$name" >>"$state/good"
    if cmp -s "$page" "$state/sent/$name" && grep -qxF "$name" "$state/there"; then continue; fi
    # After a failure, the next run sends the page again.
    rm -f "$state/sent/$name"
    if upload "$page" "$name" </dev/null; then
        mv "$page" "$state/sent/$name"
    else
        fail "cannot upload $name"
        # No page is better than the old numbers.
        if is_empty && grep -qxF "$name" "$state/there"; then delete "$name" </dev/null || fail "cannot delete $name"; fi
    fi
done <"$state/here"

# Only pages of charts go away. Other files in the storage stay.
while read -r name; do
    if ! is_page_name "$name" || grep -qxF "$name" "$state/good"; then continue; fi
    if delete "$name" </dev/null; then rm -f "$state/sent/$name"; else fail "cannot delete $name"; fi
done <"$state/there"
exit "$failed"
