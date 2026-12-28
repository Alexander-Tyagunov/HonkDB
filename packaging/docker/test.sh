#!/bin/sh
# Tests an image of HonkDB, and removes the containers and volumes that it makes. The image stays.
#
#   packaging/docker/test.sh IMAGE [PLATFORM]
set -eu
image=${1:?give the image}
platform=${2:+--platform $2}
name=honk-test-$$
work=$(mktemp -d)
clean() {
    docker rm -f "$name" "$name-2" "$name-3"
    docker volume rm "$name" "$name-new"
    rm -rf "$work"
}
trap 'clean >/dev/null 2>&1 || true' EXIT

fail() {
    echo "error: $1" >&2
    docker logs "$name" >&2 || true
    exit 1
}

# Without any right, as in compose.yaml.
run() {
    # shellcheck disable=SC2086
    docker run $platform --read-only --cap-drop ALL --security-opt no-new-privileges "$@"
}

healthy() {
    tries=0
    until test "$(docker inspect "$1" --format '{{.State.Health.Status}}')" = healthy; do
        tries=$((tries + 1))
        test "$tries" -lt 120 || fail "$1 is not healthy"
        sleep 0.5
    done
}

# ask PATH [OPTION OF CURL...] prints the status, and the answer is in the file "answer".
ask() {
    path=$1
    shift
    curl -q --noproxy 127.0.0.1 -s -o "$work/answer" -w '%{http_code}' "http://$address$path" "$@"
}

echo "== start with one command, on an empty volume"
run -d --name "$name" -p 127.0.0.1::7600 -v "$name:/data" "$image" >/dev/null
healthy "$name"
address=$(docker port "$name" 7600/tcp)
test "$(ask /readyz)" = 200 || fail "/readyz"
test "$(docker inspect "$name" --format '{{.Config.User}}')" = 65532:65532 || fail "the user"
docker top "$name" | grep -q '/usr/bin/honk serve' || fail "honk is not the first program"

echo "== no access without a token, and a token that somebody made"
test "$(ask /v1/info)" = 401 || fail "no token"
(umask 077 && token=$(docker exec "$name" honk user add /data/main.honk app --role write 2>/dev/null) &&
    printf 'Authorization: Bearer %s\n' "$token" >"$work/app")
test "$(ask /v1/info -H "@$work/app")" = 200 || fail "the token"
test "$(ask /v1/info -H "@$work/app" -H 'Host: 192.0.2.7:7600')" = 421 || fail "another address"
new='{"changes": [{"op": "create_collection", "collection": "notes", "fields": [{"name": "text", "type": "string"}]}]}'
test "$(ask /v1/write -H "@$work/app" -d "$new")" = 200 || fail "$(cat "$work/answer")"
add='{"changes": [{"op": "insert", "collection": "notes", "record": {"text": "kept"}}]}'
test "$(ask /v1/write -H "@$work/app" -d "$add")" = 200 || fail "$(cat "$work/answer")"

# kept: after another start, the record and the token are still there.
kept() {
    healthy "$name"
    address=$(docker port "$name" 7600/tcp)
    test "$(ask /v1/query -H "@$work/app" -d '{"query": "notes"}')" = 200 || fail "$(cat "$work/answer")"
    grep -q kept "$work/answer" || fail "the record is gone"
}

echo "== a clean stop, a kill, and a new container on the same volume"
docker stop --timeout 40 "$name" >/dev/null
test "$(docker inspect "$name" --format '{{.State.ExitCode}}')" = 0 || fail "the stop"
docker start "$name" >/dev/null
kept
docker kill "$name" >/dev/null
docker start "$name" >/dev/null
kept
docker rm -f "$name" >/dev/null
run --rm -v "$name:/data" "$image" check /data/main.honk
run -d --name "$name" -p 127.0.0.1::7600 -v "$name:/data" "$image" >/dev/null
kept

echo "== refusals: a second server, all addresses without TLS, a folder without rights"
if run --rm -v "$name:/data" "$image" 2>"$work/error"; then fail "two servers on one database"; fi
grep -q 'open in another process' "$work/error" || fail "$(cat "$work/error")"
docker stop --timeout 40 "$name" >/dev/null
if run --rm -v "$name:/data" "$image" serve /data/main.honk --listen 0.0.0.0:7600 2>"$work/error"; then
    fail "it must not start on all addresses without TLS"
fi
grep -q 'open to other computers' "$work/error" || fail "$(cat "$work/error")"
if run --rm --tmpfs /data:mode=0755 "$image" 2>"$work/error"; then fail "a folder of root"; fi
grep -q 'use a volume' "$work/error" || fail "$(cat "$work/error")"

echo "== three containers start at the same time with one empty volume: one serves, and its database is complete"
docker volume create "$name-new" >/dev/null
docker rm -f "$name" >/dev/null
for one in "$name" "$name-2" "$name-3"; do
    run -d --name "$one" -v "$name-new:/data" "$image" >/dev/null &
done
wait
sleep 3
test "$(docker ps -q --filter "name=$name" | wc -l)" -eq 1 || fail "not one server"
docker stop --timeout 40 "$name" "$name-2" "$name-3" >/dev/null
run --rm -v "$name-new:/data" "$image" check /data/main.honk

echo "== $(run --rm "$image" --version): all is well"
