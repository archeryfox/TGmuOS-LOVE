# Rust/LÖVE parity audit

This tracks the behavior of the active LÖVE app against `native/`. The Rust
prototype remains isolated; do not replace the LÖVE launcher until the release
criteria in `RUST_MIGRATION_PLAN.md` pass on RG35XX SP.

## Current audit

| Area | LÖVE behavior | Rust status | Next work |
| --- | --- | --- | --- |
| TDLib startup | Inline `setTdlibParameters`, encrypted database, proxy setup, account-specific paths | Inline request shape tested; new native DBs get a private generated key; existing unkeyed data is refused; proxy application remains incomplete | Apply configured proxy before auth and validate database recovery on target |
| Authorization | QR, phone number, code, 2FA, test/production switch, account switching | QR and phone/code/password TDLib request paths; controller keyboard now supplies text | Add environment switching, saved accounts, richer auth errors and target validation |
| Chat lists | Main, archive, folders, local/remote search, unread/pinned/muted state, context actions | Main list, local loaded-chat filter, and RU/EN/emoji controller keyboard | Add filters/archive, preserve TDLib ordering and badges, and remote search/context actions |
| Conversation | Paginated history, formatted text, sender/status/reactions, album and media layouts | Paginated history is rendered as a scrollable viewport with eased pixel scrolling and auto-scroll to focused messages | Add sender/format/reaction rows, albums, and service events |
| Message actions | Reply, forward, edit, delete, pin, multi-select, reactions, search | Visible message cursor, Y multi-select, media activation and text sending | Add typed commands and a gamepad context menu |
| Stickers and media | Static/animated stickers, GIF, video, video notes, audio/voice, download state and previews | Static WebP plus background TGS/WebM frame extraction when external tools exist; photos and several media thumbnails | Remove external decoder assumptions or bundle/validate them; support full durations, GIF/video/audio and loading/progress UI |
| Gamepad input | Context-specific controls, virtual keyboard, RU/EN and emoji layouts | Linux joystick, context-aware text keyboard, RU/EN/emoji keys, emoji page cycling, and search/composer/auth input | Audit trigger repeat and every button against hardware |
| Settings/profile | Accounts, themes, performance/media preferences, proxy/VPN, profile and update actions | Basic settings, logout, and graceful process restart | Port settings model, profile screens and safe proxy/VPN status |
| Smoothness | Cached layouts, asynchronous media work and target-specific performance tuning | Eased history scrolling, bounded photo/animation caches, background decode; full-frame redraw | Measure on hardware; reduce repeated layout/decode work and validate 60/30 FPS modes |

## Input audit

| Control | Rust behavior now | Parity gap |
| --- | --- | --- |
| D-pad / stick | Navigate chat list; move message cursor up/down and scroll history left/right | Message context menu is still missing |
| A | Open chat, activate focused media, select settings | No virtual keyboard key activation |
| B | Back | Does not close message menus/selection states because those are not ported |
| X | Toggle local loaded-chat filter | No gamepad text entry; message context menu missing |
| Y | Select/deselect focused message; switch keyboard layout when keyboard is open | Multi-message bulk actions are not ported |
| Start | Settings | Present |
| Select | Controls guide; opens keyboard in chat/search/auth prompts | Implemented for guide and keyboard |
| L1/R1, triggers | Page-scroll chat history; cycle emoji pages while keyboard is open; triggers move message focus | Trigger repeat still needs hardware audit |
| Physical keyboard/mouse | PC path only when SDL video works; text support is host-only | muOS framebuffer input needs keyboard/gamepad text input |

## Validation notes

- `cargo test` currently covers 50 Rust unit tests and passed after the TDLib
  request-shape fix.
- The controller keyboard has English, Russian and six emoji groups; L1/R1
  switch emoji pages. It feeds
  chat composer, local chat search and phone/code/password prompts.
- The host environment's SDL2 library has no working video driver. Use
  `--screenshot /tmp/tgmuos-preview.png` for a static host preview; live window
  input and rendering still need a working SDL2 desktop build.
- Device-only checks still needed: TDLib authorization, framebuffer colors,
  gamepad mappings, decoder availability, animation frame pacing, memory use,
  and complete session recovery.
