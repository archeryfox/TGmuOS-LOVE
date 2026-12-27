#!/bin/sh
set -eu

cd "$(dirname "$0")" || exit 1

TARGET="${TARGET:-aarch64-unknown-linux-musl}"

CARGO="${CARGO:-}"
if [ -z "$CARGO" ]; then
    if [ -x "$HOME/.cargo/bin/cargo" ]; then
        CARGO="$HOME/.cargo/bin/cargo"
    else
        CARGO=cargo
    fi
fi

RUSTUP="${RUSTUP:-}"
if [ -z "$RUSTUP" ]; then
    if [ -x "$HOME/.cargo/bin/rustup" ]; then
        RUSTUP="$HOME/.cargo/bin/rustup"
    else
        RUSTUP=rustup
    fi
fi

if ! command -v "$CARGO" >/dev/null 2>&1; then
    echo "cargo not found; install Rust first." >&2
    exit 1
fi

if ! "$RUSTUP" target list --installed 2>/dev/null | grep -qx "$TARGET"; then
    echo "Rust target '$TARGET' is not installed." >&2
    echo "Install it with: rustup target add $TARGET" >&2
    exit 1
fi

echo "Building qrshare for $TARGET..."
"$CARGO" build --release --target "$TARGET"
install -m 755 "target/$TARGET/release/qrshare" qrshare