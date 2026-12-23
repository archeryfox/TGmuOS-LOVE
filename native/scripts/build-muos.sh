#!/usr/bin/env sh
set -eu

cd "$(dirname "$0")/.."

TARGET="${RUST_TARGET:-aarch64-unknown-linux-gnu}"

if [ "$TARGET" = "aarch64-unknown-linux-gnu" ]; then
    CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_LINKER="${CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_LINKER:-aarch64-linux-gnu-gcc}"
    export CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_LINKER
fi

if ! rustup target list --installed | grep -qx "$TARGET"; then
    echo "Rust target '$TARGET' is not installed." >&2
    echo "Install it with: rustup target add $TARGET" >&2
    exit 1
fi

echo "Building for $TARGET"
echo "IMPORTANT: ensure this target's libc and linker match the muOS image."
cargo build --release --target "$TARGET"
