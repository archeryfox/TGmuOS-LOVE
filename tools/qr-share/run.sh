#!/bin/sh
set -eu

cd "$(dirname "$0")" || exit 1

if [ ! -x qrshare ]; then
    ./build.sh
fi

if [ "$#" -eq 0 ]; then
    set -- wifi
fi

exec ./qrshare "$@"