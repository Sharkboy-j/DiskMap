#!/bin/bash
set -euo pipefail
version=2.11.1
archive="build/Sparkle-$version.tar.xz"
digest=d1ab0b72bb04127d1bc3c530a65521a69399149c772d18937e4b5a18a73ade98
mkdir -p build
if [[ ! -f "$archive" ]]; then
    curl -fsSL --retry 3 "https://github.com/sparkle-project/Sparkle/releases/download/$version/Sparkle-$version.tar.xz" -o "$archive.part"
    mv "$archive.part" "$archive"
fi
echo "$digest  $archive" | shasum -a 256 -c -
mkdir -p build/sparkle
tar -xf "$archive" -C build/sparkle Sparkle.framework bin LICENSE
