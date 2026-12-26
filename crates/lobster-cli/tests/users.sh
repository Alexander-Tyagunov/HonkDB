#!/bin/sh
# Runs `lobster web` and its file process on Linux as root, as a user with a strong right and as a
# normal user (WEB-21). It needs Docker and the official image of Rust:
#
#   sh crates/lobster-cli/tests/users.sh
#
# Six containers run one after another. None of them has a folder of this computer or the socket of
# Docker: files go in and out through pipes. Only the first one has a network, to load the libraries.
# At the end, the containers and the temporary folder with the program are gone.
#
# This cannot show a file or a port that a start as root opens for a moment and closes again. The test
# `root_hears_it_before_the_program_opens_anything` shows for `lobster web` and for `lobster frames`
# that the look at the user comes first.
set -eu

fail() {
    echo "FAILED: $*"
    exit 1
}

# ---- In a container ----

# reads_nothing CODE COMMAND... starts a file process. `cat` continues at the place where it stopped.
reads_nothing() {
    expected=$1
    shift
    printf 'the content of a file' >upload
    for work in read write; do
        code=0
        {
            "$@" ./lobster web-file "$work" >output 2>&1 || code=$?
            cat >rest
        } <upload
        test "$code" = "$expected" || fail "$work ended with $code, not with $expected: $(cat output)"
        test ! -s output || fail "$work wrote something: $(cat output)"
        cmp -s upload rest || fail "$work read a part of the file"
    done
}

# Makes a folder of pipes. A program that opens the certificate or the password there waits for ever.
make_traps() {
    mkdir traps
    mkfifo -m 600 traps/cert traps/key traps/password traps/shop.lobster.web-accounts
}
start_web="web traps/shop.lobster --socket traps/run --tls-cert traps/cert --tls-key traps/key"
add_account="web-account add traps/shop.lobster anna --from traps/password"
list_accounts="web-account list traps/shop.lobster"
start_frames="frames start --folder traps/frames"

# Everything that a start could leave: names, times and sizes of files, and open sockets.
look() {
    ls -ld --time-style=full-iso traps
    ls -lA --time-style=full-iso traps
    cat /proc/net/tcp /proc/net/tcp6 /proc/net/unix
}

# The codes 70 and 71 are in src/web/limits.rs.
as_root() {
    make_traps
    look >before
    for command in "$start_web" "$add_account" "$list_accounts" "$start_frames"; do
        code=0
        # shellcheck disable=SC2086
        timeout 10 ./lobster $command >output 2>&1 </dev/null || code=$?
        test "$code" = 1 || fail "$command as root ended with $code"
        grep -qF "Don't run this command as root. Start it as a normal user." output ||
            fail "$command: $(cat output)"
    done
    look >after
    cmp before after || fail "a start as root left something"
    reads_nothing 70 env
    echo "ok: root cannot start the web app or the frames, and its file process reads nothing"
}

# with_right RIGHT MASK
with_right() {
    as_user="setpriv --reuid 1000 --regid 1000 --clear-groups --inh-caps +$1 --ambient-caps +$1 --"
    # Without this look, a wrong setup of the test would not be clear.
    rights=$($as_user sed -n 's/^CapEff:[[:space:]]*//p' /proc/self/status)
    test "$rights" = "$2" || fail "the user has the rights $rights, not $2"
    # shellcheck disable=SC2086
    reads_nothing 71 $as_user
    echo "ok: the file process of a normal user with $1 reads nothing"
}

as_normal() {
    make_traps
    # The same commands get to the pipes here, so the traps work.
    for command in "$start_web" "$add_account"; do
        code=0
        # shellcheck disable=SC2086
        timeout 3 ./lobster $command >output 2>&1 </dev/null || code=$?
        test "$code" = 124 || fail "$command did not wait, it ended with $code: $(cat output)"
    done
    # shellcheck disable=SC2086
    if timeout 3 ./lobster $list_accounts >output 2>&1 </dev/null; then
        fail "$list_accounts accepted a pipe"
    fi
    grep -qF "is not a usual file" output || fail "$list_accounts: $(cat output)"
    # An error about the file has another code, so the process did read it.
    printf 'the content of a file' >upload
    # It cannot write into a file, so its output goes through a pipe, as in the web app.
    { ./lobster web-file read <upload 2>&1 || printf '\ncode %s\n' "$?"; } | cat >output
    grep -qx "code 1" output || fail "the file process did not end with 1: $(cat output)"
    echo "ok: a normal user passes the check, and its file process reads the file"
}

# Writes an archive with the program and its tests to the standard output.
build() {
    mkdir /tmp/home
    export HOME=/tmp/home CARGO_HOME=/tmp/cargo CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0
    cargo test --no-run --locked -p lobster-cli --bin lobster --test web >&2 2>/tmp/log ||
        fail "$(cat /tmp/log)" >&2
    # The tests look for the program in the directory above them.
    mkdir target/debug/checks
    for name in main web; do
        file=$(sed -n "s/.*$name\.rs (\([^)]*\)).*/\1/p" /tmp/log)
        test -x "$file" || fail "there is no test program for $name.rs: $(cat /tmp/log)" >&2
        cp "$file" "target/debug/checks/$name"
    done
    tar -c -C target/debug lobster checks
}

# These start real file processes. One of them tries to start another process.
tests() {
    mkdir ../tmp
    ./checks/main --test-threads 4 web::tests::files web::tests::limits web::tests::stops \
        >/tmp/log 2>&1 || fail "$(cat /tmp/log)"
    ./checks/web --test-threads 1 a_person_signs_in >>/tmp/log 2>&1 || fail "$(cat /tmp/log)"
    grep '^test result' /tmp/log
    for name in web::tests::files::the_file_process_starts_no_other_process \
        a_person_signs_in_and_the_logs_have_no_secret; do
        grep -q "^test $name .*ok$" /tmp/log || fail "the test $name did not run"
    done
    echo "ok: a normal user imports and exports files"
}

case ${1:-} in
as_root | with_right | as_normal | build | tests)
    "$@"
    exit
    ;;
esac

# ---- On this computer ----

cd "$(dirname "$0")/../../.."
toolchain=$(sed -n 's/^channel = "\(.*\)"/\1/p' rust-toolchain.toml)
rust="rust:$toolchain-slim-trixie"
case $(uname -m) in
arm64 | aarch64) here=linux/arm64 ;;
*) here=linux/amd64 ;;
esac
# Only this script uses this name.
name=lobster-users-$$
out=$(mktemp -d)
export COPYFILE_DISABLE=1
clean() {
    docker rm -f "$name" >/dev/null 2>&1 || true
    rm -r "$out"
}
trap clean EXIT
trap 'exit 1' HUP INT TERM

echo "== build"
# Only files that git tracks go in, so no file with a secret that only lies beside them.
git ls-files -c | while read -r file; do
    if test -e "$file"; then echo "$file"; fi
done | tar -c -T - | docker run --rm -i --name "$name" --pull never --platform "$here" \
    --user 1000:1000 --cap-drop ALL --security-opt no-new-privileges \
    --memory 4g --memory-swap 4g --pids-limit 1024 \
    -e RUSTUP_TOOLCHAIN="$toolchain" -e CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-2}" "$rust" \
    sh -euc 'mkdir /tmp/src && cd /tmp/src && tar -x --no-same-owner
        exec sh crates/lobster-cli/tests/users.sh build' >"$out/build.tar"
tar -x -f "$out/build.tar" -C "$out"
cp crates/lobster-cli/tests/users.sh "$out/"
tar -c -f "$out/program.tar" -C "$out" lobster users.sh
tar -c -f "$out/tests.tar" -C "$out" lobster users.sh checks

echo "== root, without any right"
docker run --rm -i --name "$name" --pull never --platform "$here" --network none \
    --user 0:0 --cap-drop ALL --security-opt no-new-privileges \
    --read-only --tmpfs /tmp:exec,mode=1777 --memory 1g --memory-swap 1g --pids-limit 64 "$rust" \
    sh -euc 'cd /tmp && tar -x --no-same-owner && exec sh users.sh as_root' <"$out/program.tar"

# SETUID and SETGID let `setpriv` change from root to the normal user. The program does not get them.
echo "== a normal user with SYS_RESOURCE"
docker run --rm -i --name "$name" --pull never --platform "$here" --network none \
    --user 0:0 --cap-drop ALL --cap-add SETUID --cap-add SETGID --cap-add SYS_RESOURCE \
    --security-opt no-new-privileges \
    --read-only --tmpfs /tmp:exec,mode=1777 --memory 1g --memory-swap 1g --pids-limit 64 "$rust" \
    sh -euc 'cd /tmp && tar -x --no-same-owner
        exec sh users.sh with_right sys_resource 0000000001000000' <"$out/program.tar"

echo "== a normal user with SYS_ADMIN"
docker run --rm -i --name "$name" --pull never --platform "$here" --network none \
    --user 0:0 --cap-drop ALL --cap-add SETUID --cap-add SETGID --cap-add SYS_ADMIN \
    --security-opt no-new-privileges \
    --read-only --tmpfs /tmp:exec,mode=1777 --memory 1g --memory-swap 1g --pids-limit 64 "$rust" \
    sh -euc 'cd /tmp && tar -x --no-same-owner
        exec sh users.sh with_right sys_admin 0000000000200000' <"$out/program.tar"

echo "== a normal user"
docker run --rm -i --name "$name" --pull never --platform "$here" --network none \
    --user 1000:1000 --cap-drop ALL --security-opt no-new-privileges \
    --read-only --tmpfs /tmp:exec,mode=1777 --memory 1g --memory-swap 1g --pids-limit 64 "$rust" \
    sh -euc 'cd /tmp && tar -x --no-same-owner && exec sh users.sh as_normal' <"$out/program.tar"

# The tests know the place of the program from the build. They write databases, so not in the memory.
echo "== the tests with real files, as a normal user"
docker run --rm -i --name "$name" --pull never --platform "$here" --network none \
    --user 1000:1000 --cap-drop ALL --security-opt no-new-privileges \
    --memory 2g --memory-swap 2g --pids-limit 1024 "$rust" \
    sh -euc 'mkdir -p /tmp/src/target/debug && cd /tmp/src/target/debug && tar -x --no-same-owner
        exec sh users.sh tests' <"$out/tests.tar"
