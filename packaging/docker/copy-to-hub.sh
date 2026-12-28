#!/bin/sh
# Copies the public image of the last release from the registry of GitHub to Docker Hub, unchanged.
#
#   packaging/docker/copy-to-hub.sh DIGEST
#
# DIGEST is the checksum of the image on GitHub that passed our checks, as sha256:... It needs Docker, signed in to
# Docker Hub as the owner of the page. Docker Hub gives a personal account no way to publish from a workflow without a
# stored token, and such a token could write to all images of the account. So a person does this on their own computer.
set -eu
digest=${1:?give the digest of the checked image}
echo "$digest" | grep -Eqx 'sha256:[0-9a-f]{64}' || { echo "error: this is not a digest: $digest" >&2; exit 1; }
version=$(sed -n 's/^# version: //p' "$(dirname "$0")/release.sha256")
from=ghcr.io/alexander-tyagunov/honkdb
to=docker.io/alextyagunov/honkdb

# digest_of IMAGE: the checksum of the list of platforms, from the registry.
digest_of() {
    docker buildx imagetools inspect "$1" | sed -n 's/^Digest: *//p'
}

test "$(digest_of "$from:$version")" = "$digest" || { echo "error: $from:$version has another digest" >&2; exit 1; }
docker buildx imagetools create -t "$to:$version" -t "$to:latest" "$from@$digest"
for tag in "$version" latest; do
    test "$(digest_of "$to:$tag")" = "$digest" || { echo "error: $to:$tag has another digest" >&2; exit 1; }
done
echo "$to has $version, the same image as $from: $digest"
