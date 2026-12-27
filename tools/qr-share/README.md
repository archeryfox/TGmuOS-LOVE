# qr-share

A small Rust tool that renders a QR code on an Anbernic/muOS framebuffer. It can share Wi-Fi credentials, a sing-box/WireGuard/text config, arbitrary text, or a one-time phone-pairing URL. If `/dev/fb0` is unavailable it writes `qr.png` instead.

The tool is intended to run as root on the device. The default build is a static AArch64 binary.

## Build

    ./build.sh

This builds for `aarch64-unknown-linux-musl` and installs the binary as `./qrshare`. For a host build:

    TARGET=x86_64-unknown-linux-gnu ./build.sh

The build needs the Rust target installed (`rustup target add ...`).

## Run

`run.sh` builds `./qrshare` if it is missing and runs it. With no arguments it uses the current Wi-Fi settings from `/etc/wpa_supplicant.conf`.

    ./run.sh
    ./run.sh wifi "My Network" "secret"
    ./run.sh wifi "My Network" --open
    ./run.sh vpn config.json
    ./run.sh text "hello"
    ./run.sh pair

`pair` shows `http://<ip>:<port>/pair?token=<token>`. Scan it with the qrpair Android app; the app POSTs a public key to `/pair?token=...`. The endpoint appends the key to `/root/.ssh/authorized_keys` and returns `200 {"ok":true}`; a bad token returns `401 {"ok":false,...}`. After pairing the process stays in the foreground and waits for another key, so stop it when done.

Other commands:

    qrshare png <data-or-file> <out.png>
    qrshare bt

`bt` only prints Bluetooth information; Bluetooth pairing itself is not carried by a QR code.

## Files

- `src/main.rs` — CLI, QR generation, framebuffer drawing, pairing server.
- `src/ui.rs` — 640×960/640×480 framebuffer UI and layout tests.
- `fonts/` — DejaVu fonts embedded in the binary.
- `build.sh`, `run.sh` — device build/run helpers.
- `mux_launch.sh` — optional muOS menu launcher; it expects `/opt/muos/script/var/func.sh`, the `qrshare` binary in this directory, and runs `wifi`.

## Notes

- The framebuffer UI expects `/dev/fb0` and appropriate permissions. The layout caps the QR viewport at 480 px, while the screen can be up to 640×960.
- `wifi` without an explicit SSID/password reads `/etc/wpa_supplicant.conf`; `--open` marks an open network.
- The pairing endpoint trusts any client that knows the one-time token; use it only on a trusted LAN.
- The qrpair Android app/source is not included in this folder.
- `target/`, the built `qrshare`, and generated `qr.png` are ignored.