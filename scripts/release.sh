#!/bin/sh
# Builds the files of a release on this computer, in target/release-VERSION. It publishes nothing.
#
#   scripts/release.sh build              programs, list of parts, build record and SHA256SUMS
#   scripts/release.sh join FOLDER...     one release from the folders of several computers
#   scripts/release.sh sign KEY           signs SHA256SUMS with an SSH key
#   scripts/release.sh verify FOLDER [ALLOWED_SIGNERS]
#
# "build" needs macOS on ARM, Docker and a commit without changes. ONLY="macos linux-arm64" builds a
# part, and ONLY=windows needs the Git Bash of Windows. Two builds of one commit give the same files for
# Linux, so other people can compare them.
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
signer=honkdb-release

fail() {
    echo "error: $1" >&2
    exit 1
}

# pack NAME PROGRAM... makes an archive with the programs and the documents.
pack() {
    name=honkdb-$version-$1
    shift
    folder=$out/$name
    mkdir -p "$folder"
    cp "$@" LICENSE README.md CHANGELOG.md SECURITY.md "$out/THIRD-PARTY.txt" "$folder"
    # No name of the person who builds, one time and one order for all files. The two kinds of tar have other
    # options for this. Not "tar | gzip", because "sh" does not see an error of the first program.
    time=$(git log -1 --format=%ct "$commit")
    (
        cd "$out"
        find "$name" >"$name.unsorted"
        LC_ALL=C sort "$name.unsorted" >"$name.list"
        if tar --version | grep -q GNU; then
            tar --no-recursion --owner=0 --group=0 --numeric-owner --mtime="@$time" -cf "$name.tar" -T "$name.list"
        else
            find "$name" -exec touch -t "$(date -r "$time" +%Y%m%d%H%M.%S)" {} +
            COPYFILE_DISABLE=1 tar --no-xattrs --no-read-sparse --no-recursion --uid 0 --gid 0 --uname '' --gname '' -cf "$name.tar" -T "$name.list"
        fi
        gzip -n "$name.tar"
        rm "$name.unsorted" "$name.list"
    )
    rm -r "$folder"
}

# The app and the command in one bundle, on a disk image. The signature "-" has no name: it is good on the
# Mac that builds. See packaging/README.md for other Macs.
dmg() {
    folder=$out/dmg
    contents=$folder/HonkDB.app/Contents
    mkdir -p "$contents/MacOS" "$contents/Resources"
    cp "$1" "$contents/MacOS/honk"
    cp "$2" "$contents/MacOS/HonkDB"
    cp assets/mascot/HonkDB.icns LICENSE "$out/THIRD-PARTY.txt" "$contents/Resources"
    # Two builds can have one version, so the number of commits is the number of the build. "About" shows both.
    sed -e "s/@VERSION@/$version/" -e "s/@BUILD@/$(git rev-list --count "$commit")/" packaging/macos/Info.plist \
        >"$contents/Info.plist"
    short=$(git rev-parse --short=8 "$commit")
    sed "s/@COMMIT@/$short/" packaging/macos/Credits.rtf >"$contents/Resources/Credits.rtf"
    plutil -lint "$contents/Info.plist"
    # "Open Web view" in the app starts the program beside it, so both must come from one commit.
    "$contents/MacOS/honk" --version | grep -qF "$commit" || fail "honk is not from this commit"
    # The inner program first: the signature of the bundle covers it.
    codesign --force --sign - "$contents/MacOS/honk"
    codesign --force --sign - "$folder/HonkDB.app"
    codesign --verify --deep --strict "$folder/HonkDB.app"
    # A signature changes a program, so its checksum is not the one of the archive.
    (cd "$folder" && shasum -a 256 HonkDB.app/Contents/MacOS/*) >"$out/signed"
    ln -s /Applications "$folder/Applications"
    hdiutil create -quiet -volname "HonkDB $version $short" -srcfolder "$folder" -format UDZO \
        "$out/honkdb-$version-$short-macos-arm64.dmg"
    rm -r "$folder"
}

macos() {
    # Without this, the texts of a panic have the name and the folders of the person who builds.
    home=$(cd ~ && pwd -P)
    flags="--remap-path-prefix=$home=/home --remap-path-prefix=$(pwd -P)=/src"
    CFLAGS="-ffile-prefix-map=$home=/home -ffile-prefix-map=$(pwd -P)=/src" RUSTFLAGS=$flags \
        cargo build --release --locked -p honk-cli -p honk-app --target-dir target/publish
    if grep -qaF "$home" target/publish/release/honk target/publish/release/honk-app; then
        fail "a program has the path of the home folder"
    fi
    pack macos-arm64 target/publish/release/honk target/publish/release/honk-app
    dmg target/publish/release/honk target/publish/release/honk-app
}

# Only the command. The desktop app is not in it, because nobody tried its window on Windows.
windows() {
    # The programs need no other file, also not the library of the compiler.
    home=$(cygpath -w ~)
    flags="-C target-feature=+crt-static --remap-path-prefix=$home=/home --remap-path-prefix=$(cygpath -w "$PWD")=/src"
    HONK_COMMIT=$commit RUSTFLAGS=$flags cargo build --release --locked -p honk-cli --target-dir target/publish
    # In the folder with this name, so that nothing lands loose in Downloads.
    name=honkdb-$version-windows-x86_64
    if grep -qaF "$home" target/publish/release/honk.exe; then
        fail "a program has the path of the home folder"
    fi
    mkdir "$out/$name"
    cp target/publish/release/honk.exe LICENSE README.md CHANGELOG.md SECURITY.md "$out/THIRD-PARTY.txt" "$out/$name"
    (cd "$out" && 7z a -bd -tzip "$name.zip" "$name")
    rm -r "${out:?}/$name"
}

linux() {
    case $1 in arm64) from=$arm64 ;; amd64) from=$amd64 ;; *) fail "unknown platform $1" ;; esac
    mkdir -p "$out/$1"
    cp "$out/THIRD-PARTY.txt" "$out/$1"
    git archive "$commit" | docker run --rm -i --platform "linux/$1" -v "$PWD/$out/$1:/out" \
        -e CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-4}" -e RUSTUP_TOOLCHAIN=1.100.1 \
        -e HONK_COMMIT="$commit" "$from" \
        sh -euc 'mkdir /src && cd /src && tar -x
            cargo build --release --locked -p honk-cli && cp target/release/honk /out/
            packaging/deb/build.sh /out/honk /out/THIRD-PARTY.txt '"$version $1"' /out'
    pack "linux-$1" "$out/$1/honk"
    mv "$out/$1/honkdb_${version}_$1.deb" "$out"
    rm -r "${out:?}/$1"
}

build() {
    commit=$(git rev-parse HEAD)
    test -z "$(git status --porcelain)" || fail "commit your changes first"
    rm -rf "$out"
    mkdir -p "$out"
    # Python for Windows ends each line with another sign and writes another code than UTF-8, and "join" compares the
    # files. Not "python | tr", because "sh" does not see an error of the first program.
    export PYTHONUTF8=1
    scripts/parts-list.py honk-cli honk-app >"$out/parts"
    scripts/parts-list.py --licenses honk-cli honk-app >"$out/licenses"
    tr -d '\r' <"$out/parts" >"$out/honkdb-$version-parts.cdx.json"
    tr -d '\r' <"$out/licenses" >"$out/THIRD-PARTY.txt"
    rm "$out/parts" "$out/licenses"
    test -s "$out/honkdb-$version-parts.cdx.json" && test -s "$out/THIRD-PARTY.txt" || fail "no list of the libraries"
    # All at one time. "wait" with a number gives the error of that build.
    builds=
    for part in ${ONLY:-macos linux-arm64 linux-amd64}; do
        case $part in
        macos | windows) "$part" >"$out/$part.log" 2>&1 & ;;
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
        for part in ${ONLY:-macos linux-arm64 linux-amd64}; do
            case $part in
            macos) echo "compiler for macOS: $(rustc --version), macOS $(sw_vers -productVersion)" ;;
            windows) echo "compiler for Windows: $(rustc --version)" ;;
            linux-arm64) echo "image for Linux on ARM: $arm64" ;;
            linux-amd64) echo "image for Linux on Intel and AMD: $amd64" ;;
            esac
        done
        echo "sha256 of each program:"
        for archive in "$out"/*.tar.gz; do
            test -e "$archive" || continue
            for file in $(tar -tzf "$archive" | grep -E '/honk(-app)?$'); do
                echo "  $(tar -xzOf "$archive" "$file" | shasum -a 256 | cut -d' ' -f1)  $file"
            done
        done
        for archive in "$out"/*.zip; do
            test -e "$archive" || continue
            echo "  $(unzip -p "$archive" '*/honk.exe' | shasum -a 256 | cut -d' ' -f1)  $(basename "$archive" .zip)/honk.exe"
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

# Each folder is target/release-VERSION from another computer. All must be from one commit.
join() {
    test ! -e "$out" || fail "$out exists already"
    mkdir -p "$out"
    record=$(mktemp)
    commit=
    for folder in "$@"; do
        (cd "$folder" && shasum -a 256 -c SHA256SUMS) || fail "a file in $folder is wrong"
        # A file without a checksum would get a new one here, and nobody would see that it is not from the build.
        for file in "$folder"/*; do
            name=$(basename "$file")
            case $name in SHA256SUMS | SHA256SUMS.sig) continue ;; esac
            awk -v name="$name" 'substr($0, 67) == name { found = 1 } END { exit !found }' "$folder/SHA256SUMS" ||
                fail "$file is not in SHA256SUMS"
        done
        this=$(sed -n 's/^commit: //p' "$folder/BUILD.txt")
        test -n "$this" || fail "$folder/BUILD.txt has no commit"
        test "$this" = "${commit:-$this}" || fail "$folder is from another commit"
        commit=$this
        for file in "$folder"/*; do
            name=$(basename "$file")
            case $name in
            BUILD.txt) { cat "$file" && echo; } >>"$record" ;;
            SHA256SUMS | SHA256SUMS.sig) ;;
            *)
                # The list of the libraries is in each folder, and it must be the same.
                test ! -e "$out/$name" || cmp "$file" "$out/$name" || fail "two different files $name"
                cp "$file" "$out/$name"
                ;;
            esac
        done
    done
    mv "$record" "$out/BUILD.txt"
    chmod 644 "$out/BUILD.txt"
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
join)
    shift
    for folder in "$@"; do
        shift
        set -- "$@" "$(full "$folder")"
    done
    test $# -gt 0 || fail "give the folders"
    join "$@"
    ;;
sign) sign "$(full "${2:?give the file of the key}")" ;;
verify) verify "$(full "${2:?give the folder}")" "${3:+$(full "$3")}" ;;
*) sed -n '2,12s/^# \{0,1\}//p' "$0" && exit 2 ;;
esac
