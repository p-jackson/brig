#!/usr/bin/env bash
# Builds everything the trial needs and takes the weight measurements
# (checks 13 and 14). Output is meant to be kept: run/build.sh 2>&1 | tee run/transcript-build.txt
set -u
P=${P:-$(cd "$(dirname "$0")/.." && pwd)}
cd "$P" || exit 1
MUSL=x86_64-unknown-linux-musl
mkdir -p bin
say() { echo; echo "### $*"; }
run() { echo; echo "\$ $*"; "$@"; echo "[exit $?]"; }
size() { printf '%10d bytes  %s  %s\n' "$(stat -c %s "$1")" "$(sha256sum "$1" | cut -c1-16)" "$1"; }
finished() { grep -E '^ *Finished|^error|^warning' ; }
compiled() { grep -c '^ *Compiling' ; }

say "toolchain"
rustc --version; cargo --version; rustup target list --installed | tr '\n' ' '; echo
echo "protoc: $(command -v protoc || echo not installed)   buf: $(command -v buf || echo not installed)"

say "pinned versions resolved"
grep -A1 -E '^name = "(tonic|tonic-prost|tonic-build|tonic-prost-build|prost|prost-build|prost-derive|prost-types|protox|hyper|h2|hyper-util|tower|axum|tokio)"$' Cargo.lock | grep -v '^--' | paste - - | sed 's/name = //; s/version = //'

say "13. packages in Cargo.lock (all members, all features, build-time included)"
grep -c '^name = ' Cargo.lock
echo "of which our own: $(grep -c -E '^name = "(brig-proto|probe-server|probe-client)"' Cargo.lock)"

say "13. clean release build of the whole workspace, host target, crates already downloaded"
cargo clean 2>&1 | tail -1
cargo build --release 2>&1 | tee bin/build-workspace.log | finished
echo "crates compiled: $(compiled < bin/build-workspace.log)"
cp target/release/probe-server bin/server-from-workspace
cp target/release/probe-client bin/client-from-workspace

say "14. the same binaries built one package at a time"
cargo build --release -p probe-server 2>&1 | tee bin/build-server.log | finished
echo "crates recompiled for -p probe-server: $(compiled < bin/build-server.log)"
grep '^ *Compiling' bin/build-server.log | sed 's/^ */    /'
cp target/release/probe-server bin/server-alone
cargo build --release -p probe-client 2>&1 | tee bin/build-client.log | finished
echo "crates recompiled for -p probe-client: $(compiled < bin/build-client.log)"
grep '^ *Compiling' bin/build-client.log | sed 's/^ */    /'
cp target/release/probe-client bin/client-alone
size bin/server-from-workspace; size bin/server-alone
size bin/client-from-workspace; size bin/client-alone

say "14. features that differ for the server's dependencies: alone (<) against whole workspace (>)"
cargo tree -p probe-server -e normal --prefix none -f '{p} [{f}]' | sed 's/ ([^)]*)//g' | sort -u > bin/features-server-alone.txt
cargo tree --workspace -e normal --prefix none -f '{p} [{f}]' | sed 's/ ([^)]*)//g' | sort -u > bin/features-workspace.txt
cut -d' ' -f1 bin/features-server-alone.txt | sort -u > bin/server-packages.txt
grep -F -w -f bin/server-packages.txt bin/features-workspace.txt > bin/features-server-in-workspace.txt
diff bin/features-server-alone.txt bin/features-server-in-workspace.txt && echo "(no difference)"
say "14. the same for the client"
cargo tree -p probe-client -e normal --prefix none -f '{p} [{f}]' | sed 's/ ([^)]*)//g' | sort -u > bin/features-client-alone.txt
cut -d' ' -f1 bin/features-client-alone.txt | sort -u > bin/client-packages.txt
grep -F -w -f bin/client-packages.txt bin/features-workspace.txt > bin/features-client-in-workspace.txt
diff bin/features-client-alone.txt bin/features-client-in-workspace.txt && echo "(no difference)"

say "13. the dependency graph of the server (built without the router feature)"
echo "packages linked into probe-server (normal deps): $(cargo tree -p probe-server -e normal --prefix none | sed 's/ ([^)]*)//g' | sort -u | wc -l)"
echo "packages linked into probe-client (normal deps): $(cargo tree -p probe-client -e normal --prefix none | sed 's/ ([^)]*)//g' | sort -u | wc -l)"
run cargo tree -p probe-server -e normal -i h2 --depth 2
run cargo tree -p probe-server -e normal -i axum
echo "tonic features in the server: $(grep '^tonic v' bin/features-server-alone.txt)"
echo "tonic features in the client: $(grep '^tonic v' bin/features-client-alone.txt)"
echo "prost features: $(grep '^prost v' bin/features-server-alone.txt)"

say "13. the server with the router feature of tonic (axum) for comparison"
cargo build --release -p probe-server --features router 2>&1 | tee bin/build-router.log | finished
echo "crates compiled on top: $(compiled < bin/build-router.log)"
cp target/release/probe-server bin/server-router
size bin/server-router
echo "packages linked into probe-server with router: $(cargo tree -p probe-server --features router -e normal --prefix none | sed 's/ ([^)]*)//g' | sort -u | wc -l)"
run cargo tree -p probe-server --features router -e normal -i axum --depth 1

say "13. Cargo.lock size if probe-server had no optional router feature"
rm -rf target/lock-probe && mkdir -p target/lock-probe
cp -r Cargo.toml Cargo.lock brig-proto probe-server probe-client target/lock-probe/
sed -i '/^\[features\]/,/^$/d' target/lock-probe/probe-server/Cargo.toml
(cd target/lock-probe && rm Cargo.lock && cargo generate-lockfile --offline 2>&1 | tail -1; grep -c '^name = ' Cargo.lock)

say "13. static musl client with the stock toolchain"
cargo build --release -p probe-client --target $MUSL 2>&1 | tee bin/build-musl.log | finished
cp target/$MUSL/release/probe-client bin/client-musl
size bin/client-musl
run file bin/client-musl
run ldd bin/client-musl

say "2. proxy variable names inside the client binary"
echo "occurrences of HTTP_PROXY, HTTPS_PROXY, ALL_PROXY, NO_PROXY or grpc_proxy (any case) in the binary's strings: $(strings -a bin/client-musl | grep -i -c -E '(https?|all|no|grpc)_proxy')"
echo "(the http crate's header-name table does contain proxy-authenticate, proxy-authorization and proxy-connection)"

say "7 and 11. unit tests: canonical-form table, fuzz harness shapes"
cargo test -p brig-proto -p probe-server -- --nocapture --test-threads 1 2>&1 | grep -v -E '^ *(Compiling|Running|Doc-tests)|^$|running 0 tests|0 passed'

say "lines of our own code"
wc -l brig-proto/build.rs brig-proto/src/*.rs brig-proto/proto/probe/v1/canon.proto probe-server/src/*.rs probe-client/src/*.rs
