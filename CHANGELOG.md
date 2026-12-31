# Changelog

All notable changes to this project will be documented in this file.

## [0.2.1] - 2026-12-31

### Fixed

- First typed letter no longer gets deleted in chat or search boxes.
- In-game chat and app chat input bars now display, size, click, and copy/paste properly.
- `Enter` submits chat and search reliably; `Shift+Enter` adds a newline in multiline boxes without sending.
- `Escape` and clicking outside unfocus chat cleanly without opening the pause menu or sticking movement keys.
- Re-opening in-game chat with `/` works reliably after closing chat.
- Fixed password masking, text length limits, and cursor/emoji offsets in text fields.

## [0.2.0] - 2026-12-28

### Added

- GTK 4 launcher for running Roblox on x86_64 Linux via Android Translation Layer.
- Verified Roblox APK downloading, signature checks, and browser URI launching.
- Vulkan/OpenGL ES controls, FPS unlock, resolution scaling, GameMode, Fast Flags, and Mullvad VPN exclusion.
- Patched ATL runtime with Wayland pointer capture, Shift Lock, hardware keyboard support, Vulkan ETC2 emulation, and audio output.
