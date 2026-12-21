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

## Run on a development machine

Install stable Rust via rustup, then:

~~~sh
cd native
cargo run
~~~

Controls: arrows or WASD to navigate; F3 toggles diagnostics.

## Cross-compilation

The target triple and linker depend on the muOS userspace and available SDK.
Do not assume that a generic aarch64-unknown-linux-gnu binary will run on every
muOS image. First identify the device libc/graphics stack, then install the
matching Rust target and linker.

A first compile check can be run with:

~~~sh
cargo check
~~~

Release build after selecting a verified target:

~~~sh
cargo build --release --target aarch64-unknown-linux-gnu
~~~
