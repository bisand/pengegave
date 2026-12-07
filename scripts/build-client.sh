#!/bin/sh
# Builds client/ (Rust -> WASM) into static/pkg/, which the server embeds.
# Needs: rustup target add wasm32-unknown-unknown; cargo install wasm-bindgen-cli --version 0.2.130
set -eu
cd "$(dirname "$0")/.."
# Panic messages carry source paths; keep home directories out of the shipped file.
RUSTFLAGS="--remap-path-prefix=$HOME=~ --remap-path-prefix=$PWD=." \
  cargo build -p client --release --target wasm32-unknown-unknown
wasm-bindgen --target web --no-typescript --out-dir static/pkg \
  target/wasm32-unknown-unknown/release/client.wasm
ls -l static/pkg
