#!/bin/sh
# Builds the compiler as a WebAssembly module, for the site's sandbox:
# target/web/corfli.wasm (see compiler/web.cfl), with the corfli named by
# CORFLI (default: the one on the PATH).
set -e
cd "$(dirname "$0")/.."
CORFLI=${CORFLI:-corfli}
mkdir -p target/web
"$CORFLI" build --wasm compiler/web.cfl -o target/web/corfli "$@"
# (the .js and .html it writes next to it aren't needed: the page has its own)
rm -f target/web/corfli.js target/web/corfli.html
ls -l target/web/corfli.wasm
