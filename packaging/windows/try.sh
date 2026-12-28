#!/bin/bash
# Tries the command from the archive on Windows, in Git Bash, with example data in a new folder:
#
#   packaging/windows/try.sh PATH_OF_HONK_EXE COMMIT
set -euo pipefail
honk=$1 commit=$2
work=$(mktemp -d)
cd "$work"

"$honk" --version | tee version
grep -qF "($commit)" version
"$honk" demo shop.honk
"$honk" check shop.honk
"$honk" query shop.honk 'products | sort -price | take 3 | select name, price' | tee answer
grep -qF 'White Mug' answer
"$honk" backup shop.honk copy.honk
"$honk" check copy.honk
"$honk" user add shop.honk try --role read >user
token=$(grep -o 'hnk_[0-9a-f]*' user)

"$honk" serve shop.honk --listen 127.0.0.1:7655 >log 2>&1 &
server=$!
trap 'kill "$server" || true' EXIT
curl --fail --silent --show-error --retry 20 --retry-connrefused --retry-delay 1 http://127.0.0.1:7655/readyz
# Another program must not open the database of the server.
if "$honk" query shop.honk 'products | take 1' 2>/dev/null; then
    echo "two programs opened one database" >&2
    exit 1
fi
test "$(curl --silent --output /dev/null --write-out '%{http_code}' http://127.0.0.1:7655/v1/describe)" = 401
printf 'header = "Authorization: Bearer %s"\n' "$token" >login
curl --fail --silent --show-error --config login --header 'Content-Type: application/json' \
    --data '{"query": "products | take 1"}' http://127.0.0.1:7655/v1/query | tee row
grep -q rows row
if grep -qF "$token" log; then
    echo "the log has the token" >&2
    exit 1
fi
echo "all good"
