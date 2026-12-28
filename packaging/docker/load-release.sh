#!/bin/sh
# Loads the files for the image from the release on GitHub into a new folder. build.sh checks them. The version is
# the one in release.sha256, and not the one of this source, which can be newer than the last release.
#
#   packaging/docker/load-release.sh FOLDER
set -eu
folder=${1:?give a new folder}
mkdir "$folder"
version=$(sed -n 's/^# version: //p' "$(dirname "$0")/release.sha256")
gh release download "v$version" --repo "${GITHUB_REPOSITORY:-Alexander-Tyagunov/HonkDB}" --dir "$folder" \
    --pattern "honkdb-$version-linux-*.tar.gz"
