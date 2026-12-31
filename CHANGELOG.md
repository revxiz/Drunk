# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.0.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Fixed

- First typed character no longer gets selected and overwritten when typing into
  in-game chat, app chat, or search fields.
- In-game chat and app chat input bars now lay out, resize, style, and accept
  mouse click cursor placement and copy/paste properly.
- Pressing `Enter` submits chat/search fields reliably, `Shift+Enter` inserts a
  newline in multiline fields without submitting, and clicking the send or clear
  buttons works as expected.
- Pressing `Escape` unfocuses chat without opening the pause menu, and clicking
  outside or closing chat cleanly releases focus and restores movement keys.
- Re-opening in-game chat with `/` works reliably after closing chat instead of
  getting stuck as a repeated key event.
- Fixed `TextWatcher` UTF-16 diffs, UTF-8 selection offsets (including emoji),
  `InputFilter.LengthFilter`, password input masking, and `AppCompatEditText`
  `getEditableText()` recursion.

## [0.2.0] - 2026-12-28

### Added

- Rust/GTK 4 desktop launcher for running the official Roblox Android app on
  x86_64 Linux via Android Translation Layer (ATL).
- Automatic Roblox APK discovery, download, and cryptographic signature
  verification against Roblox's official signing certificate, plus local bundle
  fallback from `Downloads`.
- `roblox:` and `roblox-player:` URI handler support for joining experiences,
  friends, and private servers directly from the browser.
- Performance and graphics controls (Vulkan and OpenGL ES selection, frame rate
  unlock up to 240 FPS, 3D render scaling, anti-aliasing, texture quality,
  GameMode integration, and custom Fast Flags import/editing).
- Reproducible ATL runtime build pipeline with patches for hardware keyboard
  keycodes/scancodes, Wayland pointer capture and Shift Lock, Vulkan ETC2/EAC
  transcoding, audio output, WebView cookie persistence, and host networking.
- Optional Mullvad VPN split-tunneling (`mullvad-exclude`) and server-location
  join notifications.

[unreleased]: https://github.com/revxiz/Drunk/compare/b76093e...HEAD
[0.2.0]: https://github.com/revxiz/Drunk/commit/b76093e
