# Rust/LÖVE parity audit

This summarizes the native Rust port against the active LOVE tree. The Rust
prototype remains isolated and has not replaced the LOVE launcher.

## Ported behavior

- **FSD layout:** Rust modules follow the requested `app`, `entities`,
  `features/{auth,chat,help,messages}`, and `shared/{api,lib,media,system,ui}`
  boundaries.
- **Telegram:** TDLib JSON FFI worker, private config loading, QR/phone/code/2FA
  authorization, isolated database directory, generated private database key,
  chat list, paginated history, message send/edit/delete/forward/pin/reactions,
  and local search.
- **Controller/UI:** framebuffer renderer, desktop preview, gamepad navigation,
  virtual English/Russian/emoji keyboard, message cursor, eased history
  scrolling, profile and attachments screens, and chat/message context menus.
- **Media:** photos and avatars, static WebP stickers, background TGS/GIF/WebM
  frame decoding, fullscreen Zoom/Pan/Pan×2 mode, video/voice/audio play
  controls, and media message labels.
- **Settings:** selectable 30/60 FPS frame cap, autoplay for animated stickers
  and videos, and persistent `display.conf` under the native data directory.

## Remaining parity gaps

- Theme and wallpaper settings, proxy/VPN controls, saved-account management,
  and some chat filters/actions still need porting.
- Full video seeking and complete-duration playback are not implemented. Frame
  decoding is deliberately bounded. Video/voice/audio sound uses an external
  `ffplay` executable, which is not bundled and has not been verified on muOS.
- Hardware checks are still needed for sound output, media tools, 30/60 FPS
  pacing, pan feel, controller mapping, TDLib authorization, and session
  recovery.

## Validation and deployment

- The pre-current-edit suite passed 53 unit tests. The latest settings, smooth
  pan and media-player changes were compile-checked, but not tested on device.
- A local host release build succeeded; it is x86_64 and cannot run on Anbernic.
- SFTP to `root@192.168.0.151:22` was attempted. The execution environment
  rejected outbound sockets (`Operation not permitted`), so no files were
  copied to the handheld.
- The current source tree is not deployed. Do not treat the prototype as a
  replacement for the existing LOVE application until target validation passes.
