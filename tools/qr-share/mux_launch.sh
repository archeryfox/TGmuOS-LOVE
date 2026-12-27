#!/bin/sh
# HELP: QR Code (Wi-Fi/VPN)
# ICON: qrshare
# GRID: qrshare

. /opt/muos/script/var/func.sh

echo app >/tmp/act_go
GOV_GO="/tmp/gov_go"
[ -e "$GOV_GO" ] && cat "$GOV_GO" >"$(GET_VAR "device" "cpu/governor")"
SETUP_SDL_ENVIRONMENT

BASE_DIR="$1"
[ -z "$BASE_DIR" ] && BASE_DIR="$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)"
cd "$BASE_DIR" || exit 1

for p in $(ps -eo pid,comm | awk '$2=="qrshare"{print $1}'); do kill "$p" 2>/dev/null; done
sleep 0.3
for p in $(ps -eo pid,comm | awk '$2=="qrshare"{print $1}'); do kill -9 "$p" 2>/dev/null; done

SET_VAR "system" "foreground_process" "qrshare"

"$BASE_DIR/qrshare" wifi
rc=$?

unset SDL_ASSERT SDL_HQ_SCALER SDL_ROTATION SDL_BLITTER_DISABLED
exit $rc