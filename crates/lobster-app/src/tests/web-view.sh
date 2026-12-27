#!/bin/sh
# Stands in for `lobster web-view DB --app`. A file `answer` next to the database is another answer.
dir=$(dirname "$2")
echo "$1 $3" > "$dir/arguments"
if [ -f "$dir/answer" ]; then
    cat "$dir/answer"
    exit 1
fi
access='"link":"http://a1.localhost:4000/","name":"web-view","password":"pass-word"'
echo "{\"ok\":true,\"start\":\"/run/web-view/open.html\",$access}"
# The app keeps the input open until it wants the end.
while read -r _; do :; done
touch "$dir/stopped"
