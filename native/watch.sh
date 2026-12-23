#!/usr/bin/env sh
set -eu

SCRIPT_DIR=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
POLL_INTERVAL=${TG_WATCH_INTERVAL:-5}
APP_PID=

fingerprint() {
    cd "$SCRIPT_DIR"
    {
        find src assets scripts -type f -print 2>/dev/null
        printf '%s\n' Cargo.toml Cargo.lock
        if [ -f build.rs ]; then
            printf '%s\n' build.rs
        fi
    } | sort -u | xargs -r sha256sum | sha256sum | cut -d ' ' -f 1
}

stop_app() {
    if [ -n "$APP_PID" ] && kill -0 "$APP_PID" 2>/dev/null; then
        kill "$APP_PID" 2>/dev/null || true
        wait "$APP_PID" 2>/dev/null || true
    fi
    APP_PID=
}

cleanup() {
    stop_app
}
trap cleanup EXIT HUP INT TERM

case "$POLL_INTERVAL" in
    ''|*[!0-9]*|0)
        echo "TG_WATCH_INTERVAL must be a positive number of seconds." >&2
        exit 2
        ;;
esac

cd "$SCRIPT_DIR"
echo "Building tgmuos-native (release)..."
cargo build --release
LAST_FINGERPRINT=$(fingerprint)

start_app() {
    "$SCRIPT_DIR/run.sh" "$@" &
    APP_PID=$!
    echo "Started tgmuos-native (pid $APP_PID); checking every ${POLL_INTERVAL}s."
}

start_app "$@"
while kill -0 "$APP_PID" 2>/dev/null; do
    sleep "$POLL_INTERVAL"
    CURRENT_FINGERPRINT=$(fingerprint)
    if [ "$CURRENT_FINGERPRINT" = "$LAST_FINGERPRINT" ]; then
        continue
    fi

    LAST_FINGERPRINT=$CURRENT_FINGERPRINT
    echo "Source changes detected; rebuilding..."
    if cargo build --release; then
        stop_app
        start_app "$@"
    else
        echo "Build failed; keeping the current app process. Fix the errors to retry." >&2
    fi
done

wait "$APP_PID"
