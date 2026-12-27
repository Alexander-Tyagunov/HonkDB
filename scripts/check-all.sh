#!/bin/sh
# Runs all checks on this computer. No other place runs them now.
#
#   scripts/check-all.sh                 the parts "code", "speed", "fuzz" and "site"
#   scripts/check-all.sh all             all parts. The last four need Docker
#   scripts/check-all.sh linux windows   only these parts
#
# code      documents, format, clippy, tests, the known vulnerabilities of the libraries, the names in
#           the API contract, and the setups for a cloud with a false gcloud and a false aws
# speed     the limits of speed in docs/release-ready.md, on a quiet computer. On a Mac also the syncs
# fuzz      each fuzz target, for FUZZ_SECONDS (60)
# linux     clippy and all tests on Linux, for each platform in LINUX (ARM and x86-64)
# windows   clippy for Windows. It runs nothing, so file locks and syncs there are not tested
# large     a file of LARGE_GB (10) on a machine with 1 GB of memory. It needs that space in Docker
# site      the numbers and the safety of the website in site/
# image     the Docker image of the server: start, stop and check without rights
#
# It removes what it makes, except target/, the inputs in fuzz/corpus and its output, which it keeps in
# check-logs/ in a file with the name of the commit.
set -eu
cd "$(dirname "$0")/.."
export CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0

rust="rust:$(sed -n 's/^channel = "\(.*\)"/\1/p' rust-toolchain.toml)-slim-trixie"
# Docker keeps the image of the platform that it used last, so each start names one.
case $(uname -m) in
arm64 | aarch64) here=linux/arm64 ;;
*) here=linux/amd64 ;;
esac

code() {
    scripts/docs.py check
    python3 scripts/test_docs.py
    python3 scripts/test_site_docs.py
    python3 packaging/cloud/test_create_gcp.py
    python3 packaging/cloud/test_create_aws.py
    bash -n packaging/cloud/setup-machine.sh
    cargo fmt --all --check
    cargo fmt --manifest-path fuzz/Cargo.toml --check
    cargo clippy --workspace --all-targets --locked -- -D warnings
    cargo check --locked --manifest-path fuzz/Cargo.toml
    cargo test --workspace --locked
    cargo deny check
    ruby scripts/check-names.rb docs/api/openapi.yaml docs/api/README.md tests/conformance/*.json
}

speed() {
    cargo test --release --locked -p lobster-import --test speed -- --ignored --nocapture
    if test "$(uname)" = Darwin; then
        cargo build --release --locked -p lobster-cli
        scripts/check-sync.sh target/release/lobster
    fi
}

fuzz() {
    # Random bytes never become a database, so this target starts with real files.
    mkdir -p fuzz/corpus/file
    cp crates/lobster-core/tests/files/*.lobster fuzz/corpus/file/
    for file in fuzz/fuzz_targets/*.rs; do
        target=$(basename "$file" .rs)
        cargo +nightly fuzz run "$target" -- "-max_total_time=${FUZZ_SECONDS:-60}" \
            -rss_limit_mb=3000 -timeout=20
    done
    rm -rf fuzz/target
}

site() {
    cargo build --release --locked -p lobster-cli
    python3 scripts/site.py check target/release/lobster
}

# in_linux PREPARE SCRIPT [OPTION OF DOCKER...] gives the files of this folder, also the new ones, to a
# container, and runs PREPARE as root and SCRIPT as a user without rights: root can also write where the
# rights forbid it. The container goes away at the end, with all that it built.
in_linux() {
    prepare=$1 script=$2
    shift 2
    git ls-files -co --exclude-standard | while read -r file; do
        if test -e "$file"; then echo "$file"; fi
    done | COPYFILE_DISABLE=1 tar -c -T - | docker run --rm -i --platform "$here" "$@" \
        -e CARGO_INCREMENTAL=0 -e CARGO_PROFILE_DEV_DEBUG=0 \
        -e CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-4}" \
        -e SCRIPT="export HOME=/tmp/home CARGO_HOME=/tmp/cargo
            mkdir /tmp/home /tmp/src && cd /tmp/src && tar -x && $script" \
        "$rust" sh -euc "$prepare
            exec setpriv --reuid 1000 --regid 1000 --clear-groups sh -euc \"\$SCRIPT\""
}

install='apt-get -qq update </dev/null && apt-get -qq install -y </dev/null >/dev/null'

linux() {
    for platform in ${LINUX:-linux/arm64 linux/amd64}; do
        echo "== $platform"
        # Some tests of the app draw real pictures, and this driver needs no graphics card.
        in_linux "$install curl mesa-vulkan-drivers" 'cargo clippy --workspace --all-targets --locked -- -D warnings
            cargo test --workspace --locked --no-fail-fast' --platform "$platform"
    done
}

windows() {
    in_linux "$install gcc-mingw-w64-x86-64 g++-mingw-w64-x86-64
        rustup -q target add x86_64-pc-windows-gnu" \
        'cargo clippy --workspace --all-targets --locked --target x86_64-pc-windows-gnu -- -D warnings'
}

large() {
    # The first container builds the program with all the memory, and the second one is small.
    volume=lobster-large-$$
    trap 'docker volume rm "$volume" >/dev/null' EXIT
    in_linux 'chown 1000:1000 /data' 'cargo build --release --locked -p lobster-core --example large
        cp target/release/examples/large /data/' -v "$volume:/data"
    docker run --rm --platform "$here" --memory 1g --memory-swap 1g -v "$volume:/data" "$rust" \
        /data/large /data/large.lobster "${LARGE_GB:-10}"
}

image() {
    name=lobster-check-$$
    clean() {
        docker rm -f "$name"
        docker volume rm "$name"
        docker rmi "$name"
    }
    trap 'clean >/dev/null 2>&1 || true' EXIT
    run() {
        docker run --read-only --cap-drop ALL --security-opt no-new-privileges -v "$name:/data" "$@"
    }
    # A changed file is not in the commit, so the image then has no commit.
    commit=
    if test -z "$(git status --porcelain)"; then commit=$(git rev-parse HEAD); fi
    docker build -q --build-arg LOBSTER_COMMIT="$commit" -t "$name" .
    run --rm "$name" --version | grep -F "(${commit:-unknown})"
    if run --rm "$name"; then
        echo "it must not start on all addresses without TLS"
        exit 1
    fi
    run --rm "$name" demo /data/main.lobster
    run -d --name "$name" -p 127.0.0.1::7600 "$name" \
        serve /data/main.lobster --listen 0.0.0.0:7600 --without-tls
    address=$(docker port "$name" 7600/tcp)
    curl -q --noproxy '*' --fail --silent --retry 10 --retry-all-errors --retry-delay 1 \
        "http://$address/readyz"
    docker stop --timeout 40 "$name"
    test "$(docker inspect "$name" --format '{{.State.ExitCode}}')" = 0
    run --rm "$name" check /data/main.lobster
    # Docker on a Mac gives a folder of the Mac as a network disk, and the server must refuse it.
    if test "$(uname)" = Darwin; then
        folder=$(mktemp -d "$PWD/target/shared.XXXXXX")
        docker run --rm -v "$folder:/data" "$name" new /data/main.lobster
        answer=$(docker run --rm -v "$folder:/data" "$name" serve /data/main.lobster 2>&1 || true)
        rm -r "$folder"
        echo "$answer"
        case $answer in *"where a lock or a sync may not work"*) ;; *) exit 1 ;; esac
    fi
}

if test "$#" = 0; then set -- code speed fuzz site; fi
if test "$1" = all; then set -- code speed fuzz site linux windows large image; fi
for part in "$@"; do
    case $part in
    code | speed | fuzz | site | linux | windows | large | image) ;;
    *) echo "there is no part '$part'" && exit 2 ;;
    esac
done
if test -z "${CHECK_LOG:-}"; then
    CHECK_LOG=check-logs/$(git rev-parse --short HEAD).log
    export CHECK_LOG
    mkdir -p check-logs
    {
        echo "== commit $(git rev-parse HEAD), $(date -u +%Y-%m-%dT%H:%M:%SZ): $*"
        git status --short | sed 's/^/== not in the commit: /'
        code=0
        sh scripts/check-all.sh "$@" 2>&1 || code=$?
        # A pipe loses the exit code, so the last line of the file keeps it.
        echo "== exit $code"
    } | tee -a "$CHECK_LOG"
    exit "$(sed -n '$s/^== exit //p' "$CHECK_LOG")"
fi
for part in "$@"; do
    echo "== $part, $(date -u +%H:%M:%S)"
    # In its own process, where an error stops the part.
    ("$part")
done
echo "== all is well: $*"
