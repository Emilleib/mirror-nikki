#!/bin/bash
# The Linux program, in dist/linux/. Needs Rust and a static libc (libc.a; part of glibc on Arch).
set -e
cd "$(dirname "$0")/../.."
# Without this computer's paths in the file.
out="--remap-path-prefix=$HOME=home --remap-path-prefix=$PWD=src"
RUSTFLAGS="-C target-feature=+crt-static $out" cargo build --release
mkdir -p dist/linux
cp LICENSE THIRD-PARTY.txt dist/linux/
install -m 755 target/x86_64-unknown-linux-gnu/release/mirror-nikki dist/linux/mirror-nikki
echo "$PWD/dist/linux/mirror-nikki"
