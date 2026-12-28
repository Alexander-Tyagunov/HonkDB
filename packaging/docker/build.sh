#!/bin/sh
# Makes the Docker image from the programs of a release, and builds only the small first program itself.
#
#   packaging/docker/build.sh FOLDER [OPTION OF "docker buildx build"...]
#
# FOLDER has the archives of the release for Linux. For example, for this computer:
#                                packaging/docker/build.sh target/release-0.4.0 --load
# as files for "docker load":    OUT=target/docker packaging/docker/build.sh target/release-0.4.0
#
# The archives must have the checksums in packaging/docker/release.sha256, which came from our own build
# and not from the place of the download. RELEASE=FILE takes another list, for a build that is not public.
set -eu
folder=$(cd "${1:?give the folder with the files of the release}" && pwd)
shift
sums=${RELEASE:-$(dirname "$0")/release.sha256}
sums=$(cd "$(dirname "$sums")" && pwd)/$(basename "$sums")
out=${OUT:+$(mkdir -p "$OUT" && cd "$OUT" && pwd)}
cd "$(dirname "$0")/../.."

fail() {
    echo "error: $1" >&2
    exit 1
}

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
mkdir "$work/program"

# known NAME: the file is in the list, and its checksum is right.
known() {
    awk -v name="$1" 'substr($0, 67) == name' "$sums" >"$work/line"
    test "$(wc -l <"$work/line")" -eq 1 || fail "$1 is not in $sums"
    (cd "$folder" && shasum -a 256 -c "$work/line" >/dev/null) || fail "$1 has another checksum than in $sums"
}

version=$(sed -n 's/^# version: //p' "$sums")
commit=$(sed -n 's/^# commit: //p' "$sums")
SOURCE_DATE_EPOCH=$(sed -n 's/^# time of the commit: //p' "$sums")
echo "$version $commit $SOURCE_DATE_EPOCH" | grep -Eqx '[0-9.]+ [0-9a-f]{40,64} [0-9]+' ||
    fail "$sums has no version, commit or time"
# One time for all files, so that two builds give the same image.
export SOURCE_DATE_EPOCH

platforms=
for arch in amd64 arm64; do
    name=honkdb-$version-linux-$arch
    test -e "$folder/$name.tar.gz" || continue
    known "$name.tar.gz"
    mkdir -p "$work/program/$arch/doc"
    # Only these files, whatever else the archive has.
    tar -xzf "$folder/$name.tar.gz" -C "$work" "$name/honk" "$name/LICENSE" "$name/THIRD-PARTY.txt"
    mv "$work/$name/honk" "$work/program/$arch/"
    mv "$work/$name/LICENSE" "$work/$name/THIRD-PARTY.txt" "$work/program/$arch/doc/"
    chmod 755 "$work/program/$arch/honk"
    chmod 644 "$work/program/$arch/doc/"*
    grep -qaF "$commit" "$work/program/$arch/honk" || fail "the program for $arch is not from $commit"
    platforms=$platforms${platforms:+ }linux/$arch
done
test -n "$platforms" || fail "$folder has no archive for Linux"

name=${IMAGE:-ghcr.io/alexander-tyagunov/honkdb}

build() {
    docker buildx build --build-context "program=$work/program" --provenance=false --sbom=false \
        --label org.opencontainers.image.title=HonkDB \
        --label org.opencontainers.image.description="A small database in one file, for local development" \
        --label org.opencontainers.image.source=https://github.com/Alexander-Tyagunov/HonkDB \
        --label org.opencontainers.image.documentation=https://honkdb.com/docs/docker \
        --label org.opencontainers.image.licenses=Apache-2.0 \
        --label org.opencontainers.image.version="$version" \
        --label org.opencontainers.image.revision="$commit" \
        -t "$name:$version" "$@" .
}

if test -z "$out"; then
    build "$@"
    exit
fi
for platform in $platforms; do
    file=honkdb-$version-docker-${platform#linux/}.tar
    build --platform "$platform" --output "type=docker,dest=$out/$file,rewrite-timestamp=true" "$@"
    gzip -nf "$out/$file"
done
(cd "$out" && shasum -a 256 -- honkdb-*-docker-*.tar.gz | tee SHA256SUMS)
