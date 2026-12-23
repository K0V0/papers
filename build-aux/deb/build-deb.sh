#!/bin/bash
# Build a Debian package of this source tree which replaces the Papers packages
# of the distribution (papers, papers-common, libppsview, libppsdocument).
#
# The build runs in a container, so only Docker is needed:
#
#   build-aux/deb/build-deb.sh
#   sudo apt install ./_build/papers_*.deb
#
# The container has to match the system the package is installed on. It defaults
# to the running Ubuntu release, set BASE_IMAGE for another one.
set -euo pipefail

here=$(dirname "$(readlink -f "${BASH_SOURCE[0]}")")
src=$(readlink -f "$here/../..")
out=$src/_build
image=papers-deb-builder

if [ -z "${BASE_IMAGE:-}" ]; then
    . /etc/os-release
    BASE_IMAGE=$ID:$VERSION_ID
fi

echo "==> Preparing the build container ($BASE_IMAGE)"
docker build -q -t "$image" --build-arg "BASE_IMAGE=$BASE_IMAGE" - < "$here/Dockerfile"

# Kept between runs, to only compile what changed
mkdir -p "$out/deb"

echo "==> Building (the first time takes about 10 minutes)"
docker run --rm \
    --user "$(id -u):$(id -g)" \
    --volume "$src:/src" \
    --volume "$out/deb:/b" \
    --volume "$out:/out" \
    --env HOME=/tmp \
    "$image" bash /src/build-aux/deb/package.sh
