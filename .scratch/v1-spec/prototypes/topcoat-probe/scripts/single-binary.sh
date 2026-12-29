#!/usr/bin/env bash
# Two-pass single-binary build (question C.3).
#   pass 1: build the release binary and bundle its assets into a stage dir
#   pass 2: rebuild the same binary with that directory embedded (build.rs
#           reads PROBE_EMBED_ASSETS and generates an include_bytes! table)
set -euo pipefail
root=$(cd "$(dirname "$0")/.." && pwd)
cd "$root"
export PATH="$root/tools/bin:$PATH"
stage="$root/target/embed-stage"

echo "--- pass 1: bundle"
topcoat asset bundle -p server --bin server --release --out "$stage"
cp target/release/server target/release/server.pass1

echo "--- pass 2: embed"
PROBE_EMBED_ASSETS="$stage" cargo build --release -p server --bin server
ls -l target/release/server.pass1 target/release/server
