#!/bin/bash
# The Mac program (Apple processor, macOS 12 or newer), made on Linux, in dist/mac/. The first lines of ./cargo say what that needs.
set -e
cd "$(dirname "$0")/../.."
# Without this computer's paths in the file.
out="--remap-path-prefix=$HOME=home --remap-path-prefix=$PWD=src"
RUSTFLAGS="$out" build/mac/cargo build --release
mkdir -p dist/mac
cp LICENSE THIRD-PARTY.txt dist/mac/
install -m 755 target/aarch64-apple-darwin/release/mirror-nikki dist/mac/mirror-nikki
echo "$PWD/dist/mac/mirror-nikki"
