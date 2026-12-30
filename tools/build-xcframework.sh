#!/bin/sh
# Builds the Rust core for iPhone and the iPhone simulator, and writes the Swift interface to it.
# Then creates the Xcode project. Run this after every change to the Rust code.
set -eu
cd "$(dirname "$0")/../core"
export IPHONEOS_DEPLOYMENT_TARGET=18.0

out=../ios/Generated
for target in aarch64-apple-ios aarch64-apple-ios-sim; do
    cargo build --locked --release -p ffi --lib --target "$target"
done
rm -rf "$out"
mkdir -p "$out/headers"
cargo run --locked -q -p ffi --features bindgen --bin uniffi-bindgen -- generate \
    --library target/aarch64-apple-ios/release/libtelltale.a --language swift --out-dir "$out"
mv "$out"/*.h "$out/headers/"
mv "$out"/*.modulemap "$out/headers/module.modulemap"
xcodebuild -create-xcframework \
    -library target/aarch64-apple-ios/release/libtelltale.a -headers "$out/headers" \
    -library target/aarch64-apple-ios-sim/release/libtelltale.a -headers "$out/headers" \
    -output "$out/TelltaleCore.xcframework"
cd ../ios
xcodegen generate
