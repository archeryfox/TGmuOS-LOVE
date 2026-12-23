#!/usr/bin/env sh
set -eu

SCRIPT_DIR=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
ROOT_DIR=$(CDPATH= cd -- "$SCRIPT_DIR/.." && pwd)
BINARY="$SCRIPT_DIR/target/release/tgmuos-native"
DEBUG_MODE=0
if [ "${1:-}" = "debug" ] || [ "${1:-}" = "--debug" ]; then
    DEBUG_MODE=1
    shift
fi
DEBUG_LOG="/tmp/tgmuos-native-debug.log"

if [ ! -x "$BINARY" ] || find "$SCRIPT_DIR/src" "$SCRIPT_DIR/Cargo.toml" "$SCRIPT_DIR/Cargo.lock" \
    -type f -newer "$BINARY" -print -quit 2>/dev/null | grep -q .; then
    echo "Building tgmuos-native..."
    cd "$SCRIPT_DIR"
    cargo build --release
fi

if [ -n "${TG_TDLIB_LIBRARY:-}" ]; then
    TDLIB_LIBRARY=$TG_TDLIB_LIBRARY
else
    TDLIB_LIBRARY=
    if command -v file >/dev/null 2>&1; then
        preferred=$HOME/.local/share/love/love_tg_native/native/libtdjson.so
        if [ -f "$preferred" ] &&
            nm -D "$preferred" 2>/dev/null | grep -q ' td_json_client_create$'; then
            TDLIB_LIBRARY=$preferred
        fi
    fi
    if [ -z "$TDLIB_LIBRARY" ] && command -v file >/dev/null 2>&1; then
        OLD_IFS=$IFS
        IFS='
'
        for candidate in $(find "$ROOT_DIR" "$HOME/Projects/anbernics" -name libtdjson.so -type f 2>/dev/null); do
            IFS=$OLD_IFS
            if file -b "$candidate" | grep -q 'x86-64'; then
                if nm -D "$candidate" 2>/dev/null | grep -q ' td_json_client_create$'; then
                    TDLIB_LIBRARY=$candidate
                    break
                fi
            fi
            IFS='
'
        done
        IFS=$OLD_IFS
    fi
fi

if [ -z "$TDLIB_LIBRARY" ]; then
    echo "No host x86-64 libtdjson.so found." >&2
    echo "Set TG_TDLIB_LIBRARY=/path/to/libtdjson.so" >&2
    exit 1
fi

cd "$SCRIPT_DIR"
if [ -z "${TG_CONFIG:-}" ] && [ -f "$ROOT_DIR/telegram.conf" ]; then
    TG_CONFIG="$ROOT_DIR/telegram.conf"
fi

if [ "$DEBUG_MODE" -eq 1 ]; then
    if ! command -v tmux >/dev/null 2>&1; then
        echo "tmux is required for debug mode." >&2
        exit 1
    fi
    : > "$DEBUG_LOG"
    SESSION="tgmuos-native-debug"
    tmux has-session -t "$SESSION" 2>/dev/null && tmux kill-session -t "$SESSION"

    APP_ENV="TG_NATIVE_DEBUG_LOG=$DEBUG_LOG TG_TDLIB_LIBRARY=$TDLIB_LIBRARY"
    if [ -n "${TG_CONFIG:-}" ]; then
        APP_ENV="$APP_ENV TG_CONFIG=$TG_CONFIG"
    fi
    tmux new-session -d -s "$SESSION" -x 120 -y 40 "cd '$SCRIPT_DIR' && env $APP_ENV '$BINARY' '$@'"
    tmux split-window -h -t "$SESSION" "tail -n 200 -F '$DEBUG_LOG'"
    tmux select-pane -t "$SESSION:0.0"
    echo "Debug session: $SESSION"
    echo "Debug log: $DEBUG_LOG"
    exec tmux attach-session -t "$SESSION"
fi
if [ -n "${TG_CONFIG:-}" ]; then
    exec env TG_TDLIB_LIBRARY="$TDLIB_LIBRARY" TG_CONFIG="$TG_CONFIG" "$BINARY" "$@"
fi
exec env TG_TDLIB_LIBRARY="$TDLIB_LIBRARY" "$BINARY" "$@"
