#!/bin/sh
set -eu

APP_DIR=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)

export TG_TDLIB_LIBRARY="${TG_TDLIB_LIBRARY:-$APP_DIR/lib/libtdjson.so}"
export TG_CONFIG="${TG_CONFIG:-/root/.config/tgmuos_love/telegram.conf}"

cd "$APP_DIR"
exec "$APP_DIR/tgmuos-native"
