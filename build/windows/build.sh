#!/bin/bash
# The Windows program (64 bits, Windows 10 or newer), made on Linux, in dist/windows/. The first lines of ./cargo say what that needs.
set -e
cd "$(dirname "$0")/../.."
# Without this computer's paths in the file.
out="--remap-path-prefix=$HOME=home --remap-path-prefix=$PWD=src"
APP=1 RUSTFLAGS="$out" build/windows/cargo build --release
mkdir -p dist/windows
cp LICENSE THIRD-PARTY.txt dist/windows/
install -m 755 target/x86_64-pc-windows-gnu/release/mirror-nikki.exe dist/windows/mirror-nikki.exe
echo "$PWD/dist/windows/mirror-nikki.exe"
