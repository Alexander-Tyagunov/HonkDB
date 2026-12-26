#!/bin/sh
# Builds the files of a release on this computer, in target/release-VERSION. It publishes nothing.
#
#   scripts/release.sh build              programs, list of parts, build record and SHA256SUMS
#   scripts/release.sh sign KEY           signs SHA256SUMS with an SSH key
#   scripts/release.sh verify FOLDER [ALLOWED_SIGNERS]
#
# "build" needs macOS on ARM, Docker and a commit without changes. ONLY="macos linux-arm64" builds a
# part. Two builds of one commit give the same programs for Linux, so other people can compare them.
set -eu
start=$PWD
cd "$(dirname "$0")/.."

version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
out=target/release-$version
# A program from Debian 12 needs glibc 2.34, which most Linux systems from 2022 on have. Each platform has its
# own number, because Docker keeps only one platform for the number of the complete image.
image=rust:1.100.1-slim-bookworm
arm64=$image@sha256:032561515e852b73703d9195de6fcbfb134a29048eaa822950c67df83c1453a3
amd64=$image@sha256:58a798b00ab7ecb28e321b8ecab332730417120762c88fcaf145b7fe9ccf9abc
signer=lobsterdb-release

fail() {
    echo "error: $1" >&2
    exit 1
}

# pack NAME PROGRAM... makes an archive with the programs and the documents.
pack() {
    name=lobsterdb-$version-$1
    shift
    folder=$out/$name
    mkdir -p "$folder"
    cp "$@" LICENSE README.md CHANGELOG.md SECURITY.md "$out/THIRD-PARTY.txt" "$folder"
    (cd "$out" && COPYFILE_DISABLE=1 tar -czf "$name.tar.gz" "$name")
    rm -r "$folder"
}

# The app and the command in one bundle, on a disk image. The signature "-" has no name: it is good on the
# Mac that builds. See packaging/README.md for other Macs.
dmg() {
    folder=$out/dmg
    contents=$folder/LobsterDB.app/Contents
    mkdir -p "$contents/MacOS" "$contents/Resources"
    cp "$1" "$contents/MacOS/lobster"
    cp "$2" "$contents/MacOS/LobsterDB"
    cp assets/mascot/LobsterDB.icns LICENSE "$out/THIRD-PARTY.txt" "$contents/Resources"
    # Two builds can have one version, so the number of commits is the number of the build. "About" shows both.
    sed -e "s/@VERSION@/$version/" -e "s/@BUILD@/$(git rev-list --count "$commit")/" packaging/macos/Info.plist \
        >"$contents/Info.plist"
    short=$(git rev-parse --short=8 "$commit")
    sed "s/@COMMIT@/$short/" packaging/macos/Credits.rtf >"$contents/Resources/Credits.rtf"
    plutil -lint "$contents/Info.plist"
    # "Open admin panel" in the app starts the program beside it, so both must come from one commit.
    "$contents/MacOS/lobster" --version | grep -qF "$commit" || fail "lobster is not from this commit"
    # The inner program first: the signature of the bundle covers it.
    codesign --force --sign - "$contents/MacOS/lobster"
    codesign --force --sign - "$folder/LobsterDB.app"
    codesign --verify --deep --strict "$folder/LobsterDB.app"
    # A signature changes a program, so its checksum is not the one of the archive.
    (cd "$folder" && shasum -a 256 LobsterDB.app/Contents/MacOS/*) >"$out/signed"
    ln -s /Applications "$folder/Applications"
    hdiutil create -quiet -volname "LobsterDB $version $short" -srcfolder "$folder" -format UDZO \
        "$out/lobsterdb-$version-$short-macos-arm64.dmg"
    rm -r "$folder"
}

macos() {
    # Without this, the texts of a panic have the name and the folders of the person who builds.
    home=$(cd ~ && pwd -P)
    flags="--remap-path-prefix=$home=/home --remap-path-prefix=$(pwd -P)=/src"
    CFLAGS="-ffile-prefix-map=$home=/home -ffile-prefix-map=$(pwd -P)=/src" RUSTFLAGS=$flags \
        cargo build --release --locked -p lobster-cli -p lobster-app --target-dir target/publish
    if grep -qaF "$home" target/publish/release/lobster target/publish/release/lobster-app; then
        fail "a program has the path of the home folder"
    fi
    pack macos-arm64 target/publish/release/lobster target/publish/release/lobster-app
    dmg target/publish/release/lobster target/publish/release/lobster-app
}

linux() {
    case $1 in arm64) from=$arm64 ;; amd64) from=$amd64 ;; *) fail "unknown platform $1" ;; esac
    mkdir -p "$out/$1"
    cp "$out/THIRD-PARTY.txt" "$out/$1"
    git archive "$commit" | docker run --rm -i --platform "linux/$1" -v "$PWD/$out/$1:/out" \
        -e CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-4}" -e RUSTUP_TOOLCHAIN=1.100.1 \
        -e LOBSTER_COMMIT="$commit" "$from" \
        sh -euc 'mkdir /src && cd /src && tar -x
            cargo build --release --locked -p lobster-cli && cp target/release/lobster /out/
            packaging/deb/build.sh /out/lobster /out/THIRD-PARTY.txt '"$version $1"' /out'
    pack "linux-$1" "$out/$1/lobster"
    mv "$out/$1/lobsterdb_${version}_$1.deb" "$out"
    rm -r "${out:?}/$1"
}

build() {
    commit=$(git rev-parse HEAD)
    test -z "$(git status --porcelain)" || fail "commit your changes first"
    rm -rf "$out"
    mkdir -p "$out"
    scripts/parts-list.py lobster-cli lobster-app >"$out/lobsterdb-$version-parts.cdx.json"
    scripts/parts-list.py --licenses lobster-cli lobster-app >"$out/THIRD-PARTY.txt"
    # All at one time. "wait" with a number gives the error of that build.
    builds=
    for part in ${ONLY:-macos linux-arm64 linux-amd64}; do
        case $part in
        macos) macos >"$out/$part.log" 2>&1 & ;;
        *) linux "${part#linux-}" >"$out/$part.log" 2>&1 & ;;
        esac
        builds="$builds $!"
    done
    for id in $builds; do
        wait "$id" || {
            tail -20 "$out"/*.log
            fail "a build failed"
        }
    done
    # The build for macOS reads this folder.
    test "$commit$(git status --porcelain)" = "$(git rev-parse HEAD)" ||
        fail "a file changed during the build"
    rm "$out"/*.log "$out/THIRD-PARTY.txt"
    {
        echo "version: $version"
        echo "commit: $commit"
        echo "date: $(date -u +%Y-%m-%dT%H:%M:%SZ)"
        echo "sha256 of Cargo.lock: $(shasum -a 256 Cargo.lock | cut -d' ' -f1)"
        echo "command: scripts/release.sh build"
        echo "image for Linux on ARM: $arm64"
        echo "image for Linux on Intel and AMD: $amd64"
        echo "compiler for macOS: $(rustc --version), macOS $(sw_vers -productVersion)"
        echo "sha256 of each program:"
        for archive in "$out"/*.tar.gz; do
            for file in $(tar -tzf "$archive" | grep -E '/lobster(-app)?$'); do
                echo "  $(tar -xzOf "$archive" "$file" | shasum -a 256 | cut -d' ' -f1)  $file"
            done
        done
        if test -e "$out/signed"; then
            echo "sha256 of each program in the disk image, after its signature:"
            sed 's/^/  /' "$out/signed"
        fi
    } >"$out/BUILD.txt"
    rm -f "$out/signed"
    (cd "$out" && shasum -a 256 -- * >SHA256SUMS)
    cat "$out/SHA256SUMS"
}

sign() {
    ssh-keygen -Y sign -f "$1" -n "$signer" "$out/SHA256SUMS"
}

verify() {
    cd "$1"
    if test -n "${2:-}"; then
        ssh-keygen -Y verify -f "$2" -I "$signer" -n "$signer" -s SHA256SUMS.sig <SHA256SUMS
    fi
    shasum -a 256 -c SHA256SUMS
    if test -z "${2:-}"; then
        echo "the checksums are right, but without the list of signers this does not show who made them"
    fi
}

# A path of the caller, also after the "cd" above.
full() {
    case $1 in
    /*) echo "$1" ;;
    *) echo "$start/$1" ;;
    esac
}

case ${1:-} in
build) build ;;
sign) sign "$(full "${2:?give the file of the key}")" ;;
verify) verify "$(full "${2:?give the folder}")" "${3:+$(full "$3")}" ;;
*) sed -n '2,10s/^# \{0,1\}//p' "$0" && exit 2 ;;
esac
