#!/usr/bin/env bash
# Builds the Debian package into target/debian. Needs cargo-deb (cargo install cargo-deb).
set -euo pipefail
cd "$(dirname "$0")/.."
export VOICE_ME_PACKAGE=1
cargo build --release --bin voice-me
runtime="$(cargo build --release --bin voice-me --message-format=json 2>/dev/null |
    python3 -c 'import json,sys
for line in sys.stdin:
    m = json.loads(line)
    if m.get("reason") == "build-script-executed" and "voice-me" in m["package_id"].lower():
        print(dict(m["env"])["NEUTTS_BUILD_DIR"])' | tail -1)"
out=target/package
rm -rf "$out"
mkdir -p "$out/voices" "$out/licenses"
cp -L "$runtime/libneutts.so" "$out/"
strip --strip-unneeded "$out/libneutts.so"
cp -r "$runtime/neutts-data" "$out/"
cp vendor/neutts/neutts/voices/{*.mtv,voices.json,VOICES.md} "$out/voices/"
cp vendor/neutts/runtime/LICENSE "$out/licenses/NeuTTS-LICENSE"
cp vendor/neutts/runtime/THIRD_PARTY_NOTICES.md "$out/licenses/NeuTTS-THIRD_PARTY_NOTICES.md"
cp vendor/neutts/runtime/licenses/*.txt "$out/licenses/"
cargo deb --no-build
