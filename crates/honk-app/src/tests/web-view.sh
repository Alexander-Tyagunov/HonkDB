#!/bin/sh
# Stands in for `honk web-view DB --app`. A file `answer` next to the database is another answer.
# Without a database, it is the start page.
if [ "$2" = --app ]; then
    dir=/nowhere
else
    dir=$(dirname "$2")
    echo "$1 $3" > "$dir/arguments"
fi
if [ -f "$dir/answer" ]; then
    cat "$dir/answer"
    exit 1
fi
access='"link":"http://a1.localhost:4000/","name":"web-view","password":"pass-word"'
echo "{\"ok\":true,\"start\":\"/run/web-view/open.html\",$access}"
# The app keeps the input open until it wants the end.
while read -r _; do :; done
[ "$dir" = /nowhere ] || touch "$dir/stopped"
