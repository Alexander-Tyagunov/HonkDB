#!/bin/sh
# Runs `lobster web` and its file process on Linux as root, as a user with a strong right and as a
# normal user (WEB-21). It needs Docker:
#
#   sh crates/lobster-cli/tests/users.sh
#
# The container gets a copy of the files of this folder, and goes away at the end with all that it built.
set -eu
cd "$(dirname "$0")/../../.."

if test "${1:-}" != inside; then
    rust="rust:$(sed -n 's/^channel = "\(.*\)"/\1/p' rust-toolchain.toml)-slim-trixie"
    git ls-files -co --exclude-standard | while read -r file; do
        if test -e "$file"; then echo "$file"; fi
    done | COPYFILE_DISABLE=1 tar -c -T - | docker run --rm -i \
        --cap-add SYS_RESOURCE --cap-add SYS_ADMIN --cap-add SYS_PTRACE \
        -e CARGO_INCREMENTAL=0 -e CARGO_PROFILE_DEV_DEBUG=0 \
        -e CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-2}" "$rust" sh -euc '
            mkdir /tmp/src && cd /tmp/src && tar -x && chown -R 1000:1000 /tmp/src
            exec sh crates/lobster-cli/tests/users.sh inside'
    exit
fi

# From here on, this is root in the container.
apt-get -qq update </dev/null
apt-get -qq install -y strace </dev/null >/dev/null
mkdir /tmp/home /tmp/cargo /tmp/work
chown 1000:1000 /tmp/home /tmp/cargo /tmp/work

# as_user [OPTION OF SETPRIV...] -- COMMAND...
as_user() {
    HOME=/tmp/home CARGO_HOME=/tmp/cargo setpriv --reuid 1000 --regid 1000 --clear-groups "$@"
}

fail() {
    echo "FAILED: $*"
    exit 1
}

as_user -- cargo build --locked -p lobster-cli
lobster=/tmp/src/target/debug/lobster
cd /tmp/work
printf 'the content of a file' >upload
chmod 644 upload

# Root. The trace has each file and each socket that the program opens.
for command in "web shop.lobster --socket run" "web-account list shop.lobster" \
    "web-account add shop.lobster anna --from password"; do
    code=0
    # shellcheck disable=SC2086
    strace -f -o trace -e trace=%file,%network "$lobster" $command >output 2>&1 || code=$?
    test "$code" = 1 || fail "$command as root ended with $code"
    grep -qF "Don't run the web app as root. Start it as a normal user." output || fail "$command: $(cat output)"
    grep -q execve trace || fail "there is no trace of $command"
    if grep -E 'socket\(|bind\(|shop\.lobster"|shop\.lobster\.|"run|"password"' trace | grep -v execve; then
        fail "$command as root opened something"
    fi
    test ! -e shop.lobster.web-accounts || fail "$command as root made a file"
done
echo "ok: root cannot start the web app"

# reads_nothing CODE COMMAND... starts a file process. `cat` continues at the place where it stopped.
reads_nothing() {
    expected=$1
    shift
    for work in read write; do
        code=0
        { "$@" "$lobster" web-file "$work" >output 2>&1 || code=$?; cat >rest; } <upload
        test "$code" = "$expected" || fail "$* $work ended with $code, not with $expected: $(cat output)"
        test ! -s output || fail "$* $work wrote something: $(cat output)"
        cmp -s upload rest || fail "$* $work read a part of the file"
    done
}

# The codes are in src/web/limits.rs.
reads_nothing 70 env
echo "ok: the file process of root reads nothing"
for right in sys_resource sys_admin; do
    reads_nothing 71 as_user --inh-caps "+$right" --ambient-caps "+$right" --
    echo "ok: a file process with $right reads nothing"
done

# A normal user gets an error about this file, so the process did read it.
code=0
as_user -- "$lobster" web-file read <upload >output 2>&1 || code=$?
test "$code" = 1 || fail "a normal user got $code: $(cat output)"
echo "ok: the file process of a normal user reads the file"

# These start real file processes. One of them tries to start another process.
cd /tmp/src
as_user -- cargo test --locked -p lobster-cli --bin lobster --test web -- \
    web::tests::files web::tests::limits web::tests::stops a_person_signs_in >/tmp/work/tests 2>&1 ||
    fail "$(cat /tmp/work/tests)"
grep '^test result' /tmp/work/tests
grep -q 'the_file_process_starts_no_other_process ... ok' /tmp/work/tests || fail "a test is missing"
echo "ok: a normal user imports and exports files"
