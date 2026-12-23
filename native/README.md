# TGmuOS Native (prototype)

This is an isolated Rust prototype. It does not replace or modify the LÖVE
application in the repository root.

## Code architecture

The Rust prototype follows the same feature sliced directory boundaries as the
LÖVE `src/` tree. Rust modules use `app`, `features`, `entities`, and `shared`:

~~~text
src/
├── app/                    # App composition, routing and screen state
├── entities/
│   ├── chat/model.rs       # Chat DTO used across features
│   └── message/model.rs    # Message/media DTOs and hitbox data
├── features/
│   ├── auth/{api,model,ui}/
│   ├── chat/{api,model,ui}/
│   ├── help/ui/
│   └── messages/{api,model,ui}/
└── shared/
    ├── api/telegram/       # TDLib FFI, worker and config
    ├── lib/                # Shared text/emoji helpers
    ├── media/              # Photo and animation decoding/cache
    ├── system/             # Framebuffer, desktop, gamepad and diagnostics
    └── ui/                 # Keyboard and shared UI primitives
~~~

`entities` holds data shared between features. `features` owns user-facing
flows and their behavior. `shared` contains reusable infrastructure and must
not depend on feature UI. `app` composes the modules and owns process-level
state. Keep the existing public behavior while moving code across these
boundaries; avoid adding dependencies between feature UI modules.

## Current scope

- 640x480 software renderer with direct `/dev/fb0` output (no X11/Wayland)
- TDLib QR/phone/code/2FA authorization, chat list and paginated message history
- Linux joystick gamepad controls (`/dev/input/js0` or `js1`)
- Virtual Anbernic controller overlay (F4)
- Lazy chat avatars with circular crops and private-user photo fallback
- Photo thumbnails with background file reads/decoding and a bounded texture cache
- Static WebP stickers and bounded background frame decoding for TGS/WebM when
  `lottie_convert` and `ffmpeg` are available; fallback uses TDLib thumbnails
- Private config loader and isolated TDLib C JSON worker
- Random TDLib database key stored with owner-only permissions in the native
  private data directory; existing unkeyed databases are preserved and refused
  until an explicit migration path is available
- FPS, frame-time, update/draw-time and uptime diagnostics (F3)
- Selectable 30/60 FPS pacing, saved with animated-sticker/video autoplay
  settings in the native `display.conf`
- Eased fullscreen panning, a video play/pause panel, and voice/audio message
  controls. Sound playback currently relies on an external `ffplay` executable.

Animated sticker decoding currently caps clips at 24 frames, 128 px per edge,
and two seconds. That keeps decode and cache work bounded, but does not yet
match the LÖVE playback duration or full media feature set.

The native data directory is separate from the LÖVE TDLib database. The
framebuffer renderer uses the device's 32-bit 640x480 `/dev/fb0`. Emoji text
uses the embedded Noto font through `fontdue`.

If an earlier native run left an unkeyed database, keep it intact. The native
app uses the fresh private directory `~/.local/share/tgmuos-native-v2`.
Set `TG_NATIVE_DATA_DIR` to choose another location. The old directory remains
intact; this does not migrate or delete existing TDLib data.

## Get an Anbernic build

Every push to `rust-native-prototype` that changes `native/**` starts the
**Build Anbernic AArch64 prototype** workflow. You can also start it manually
from GitHub Actions using **Run workflow**.

When the workflow succeeds:

1. Open the workflow run in GitHub Actions.
2. Download the artifact named `tgmuos-native-aarch64-experimental`.
3. Extract it; it contains `tgmuos-native`, this README and run notes.

The binary is built for `aarch64-unknown-linux-gnu` with a glibc-compatible
cross linker. Do not replace the existing LÖVE app with this prototype.

## Try it on RG35XX SP

Install the isolated application directory under `MUOS/application`, then
launch it with muOS using `mux_launch.sh`. The launcher uses the private
`/root/.config/tgmuos_love/telegram.conf` and logs under `logs/`.

~~~sh
./mux_launch.sh
~~~

The framebuffer must be 640x480 at 32 bpp. If startup fails, inspect the
launcher and process logs under `logs/`; the app writes startup errors to
stderr, which the launcher captures in that run's `app-*.log`.

~~~sh
uname -m
ldd ./tgmuos-native
~~~

No X11/Wayland display or graphics libraries are required.

## Run on a development machine

Install stable Rust via rustup to build and run tests on a development host:

~~~sh
cd native
cargo run
~~~

The muOS build writes to `/dev/fb0`. On PC, the native software canvas uses a
resizable desktop window when SDL2 has a usable video driver. Arrow keys navigate,
Enter selects/sends, Escape goes back, and F1/F2/F3 open diagnostics/settings/
chat search. If SDL2 has no usable video driver, render a one-frame PNG preview
instead:

~~~sh
TG_CONFIG=/tmp/no-telegram-config cargo run -- --screenshot /tmp/tgmuos-preview.png
~~~

The screenshot mode does not start the interactive loop. To show the auth
screen without loading any Telegram configuration, point `TG_CONFIG` at a
missing file. For headless validation, use the test suite instead.

For terminal authorization without a desktop window, run `./run.sh --auth-cli`.
It loads the same private `telegram.conf`, TDLib library and native data
directory as the app. It reuses an existing TDLib session and prompts for the
phone number, login code and 2FA password only when TDLib requests them; input
is hidden and is never logged. `TG_NATIVE_DATA_DIR` can override the native
session directory.
To build if needed and start with an automatically detected host TDLib library
on a framebuffer-equipped Linux host:

~~~sh
cd native
./run.sh
~~~

For development, watch Rust sources, assets and Cargo manifests and rebuild/restart
the host app after changes (checks every 5 seconds by default):

~~~
cd native
./watch.sh
~~~

Set `TG_WATCH_INTERVAL` to change the polling interval in seconds. A failed
rebuild leaves the currently running app in place and retries after the next
source change.

The muOS launcher is `mux_launch.sh`. It writes per-run app and process logs to
`logs/` and appends start/exit status to `logs/launcher.log`.

For a parallel terminal debug window, run:

~~~sh
cd native
./run.sh debug
~~~

This creates a `tmux` session named `tgmuos-native-debug`: one pane runs the
app and one tails `/tmp/tgmuos-native-debug.log`. MCP agents and terminal tools
can inspect the session without reading credentials or TDLib request payloads.
Useful commands:

~~~sh
tmux capture-pane -p -t tgmuos-native-debug:0.1
tmux capture-pane -p -t tgmuos-native-debug:0.0
tail -n 200 /tmp/tgmuos-native-debug.log
~~~

Controls: `/dev/input/js0` and `/dev/input/js1` provide D-pad, stick, triggers,
and face buttons. In a conversation, Up/Down moves the outlined message cursor,
Left/Right smoothly scrolls history, A activates media, and Y toggles message
selection. L1/R1 scroll by a page. Select opens the controls guide, or toggles
the virtual keyboard in a chat/search. With the keyboard open, Y/X cycle layouts
and L1/R1 switch emoji pages. Start opens Settings; left-stick click toggles the
virtual controller overlay. Settings includes Restart Application, which closes
the current TDLib client before starting the same executable again. For automatic
source rebuilds and restarts during development, use `./watch.sh`. X opens the
local chat filter in the chat list. The framebuffer input loop has no physical
keyboard events.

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
