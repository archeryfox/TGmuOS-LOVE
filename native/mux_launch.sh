#!/bin/sh
set -eu

# HELP: TGmuOS Native
# ICON: telegram
# GRID: TGmuOS Native

SETUP_SDL_ENVIRONMENT
SET_VAR "system" "foreground_process" "TGmuOS Native"

[ -n "${BASE_DIR:-}" ] || BASE_DIR="$(cd -- "$(dirname -- "$0")" && pwd)"
cd "$BASE_DIR" || exit 1

LOG_DIR="$BASE_DIR/logs"
mkdir -p "$LOG_DIR" || exit 1
RUN_ID="$(date '+%Y%m%d-%H%M%S')-$$"
APP_LOG="$LOG_DIR/app-$RUN_ID.log"
PROCESS_LOG="$LOG_DIR/process-$RUN_ID.log"
LAUNCHER_LOG="$LOG_DIR/launcher.log"

log_launcher() {
    printf '%s %s\n' "$(date '+%Y-%m-%d %H:%M:%S')" "$*" >>"$LAUNCHER_LOG"
}

export TG_TDLIB_LIBRARY="${TG_TDLIB_LIBRARY:-$BASE_DIR/lib/libtdjson.so}"
export TG_CONFIG="${TG_CONFIG:-/root/.config/tgmuos_love/telegram.conf}"

"$BASE_DIR/tgmuos-native" >>"$APP_LOG" 2>&1 &
APP_PID=$!
log_launcher "start launcher_pid=$$ app_pid=$APP_PID app_log=$APP_LOG process_log=$PROCESS_LOG"
printf 'timestamp pid ppid stat command\n' >"$PROCESS_LOG"

stop_app() {
    kill -TERM "$APP_PID" 2>/dev/null || true
}
trap stop_app HUP INT TERM

(
    while kill -0 "$APP_PID" 2>/dev/null; do
        if process_info=$(ps -o pid,ppid,stat,comm |
            awk -v pid="$APP_PID" 'NR > 1 && $1 == pid { print; found = 1 } END { if (!found) exit 1 }'); then
            printf '%s %s\n' "$(date '+%Y-%m-%d %H:%M:%S')" "$process_info" >>"$PROCESS_LOG"
        else
            printf '%s process_not_listed pid=%s\n' \
                "$(date '+%Y-%m-%d %H:%M:%S')" "$APP_PID" >>"$PROCESS_LOG"
        fi
        sleep 5
    done
) &
MONITOR_PID=$!

if wait "$APP_PID"; then
    APP_STATUS=0
else
    APP_STATUS=$?
fi

kill "$MONITOR_PID" 2>/dev/null || true
wait "$MONITOR_PID" 2>/dev/null || true
log_launcher "exit app_pid=$APP_PID status=$APP_STATUS"
exit "$APP_STATUS"
