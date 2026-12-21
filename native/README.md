# TGmuOS Native (prototype)

This is an isolated Rust prototype. It does not replace or modify the LÖVE
application in the repository root.

## Current scope

- 640x480 window
- Macroquad rendering
- Synthetic 500-row chat list with bounded visible rendering
- Keyboard navigation for desktop smoke tests
- FPS, frame-time, update/draw-time and uptime diagnostics (F3)

No TDLib, real gamepad mapping, media decoding, or muOS packaging is connected
yet. The prototype must be tested on the actual RG35XX SP/muOS image before
Macroquad is accepted as the final renderer.

## Get an Anbernic build

Every push to `rust-native-prototype` that changes `native/**` starts the
**Build Anbernic AArch64 prototype** workflow. You can also start it manually
from GitHub Actions using **Run workflow**.

When the workflow succeeds:

1. Open the workflow run in GitHub Actions.
2. Download the artifact named `tgmuos-native-aarch64-experimental`.
3. Extract it; it contains `tgmuos-native`, this README and run notes.

The binary is built for `aarch64-unknown-linux-gnu`. That is only a CPU/OS
target, not a guarantee of compatibility with every muOS image. The device's
libc, graphics backend and available display session still need verification.
Do not replace the existing LÖVE app with this prototype.

## Try it on RG35XX SP

Copy `tgmuos-native` to the device, open a terminal/SSH session and run:

~~~sh
chmod +x ./tgmuos-native
./tgmuos-native
~~~

If it fails, collect the exact error and these diagnostics:

~~~sh
uname -a
ldd ./tgmuos-native
echo "$DISPLAY"
~~~

A missing display or X11/GL library means the current Macroquad backend does
not match the muOS runtime. In that case, we should test an SDL2/KMSDRM path
rather than assume the executable itself is broken.

## Run on a development machine

Install stable Rust via rustup, then:

~~~sh
cd native
cargo run
~~~

Controls: arrows or WASD to navigate; F3 toggles diagnostics.

## Local cross-compilation

On Linux with the matching AArch64 linker and sysroot:

~~~sh
cd native
rustup target add aarch64-unknown-linux-gnu
./scripts/build-muos.sh
~~~

Set `RUST_TARGET` to another Rust target triple only after confirming that
the target matches the device userspace. A generic AArch64 build is not a
substitute for validating muOS ABI and graphics support.
