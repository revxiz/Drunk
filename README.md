<!-- Replace with your project banner image -->
<!-- [![Drunk — Roblox on Linux](assets/drunk-cover.png)](https://github.com/<your-username>/drunk) -->

[![Discord](https://img.shields.io/badge/Discord-Join%20Server-5865F2?logo=discord&logoColor=white)](https://discord.gg/Hp24EJksZG)
[![Platform](https://img.shields.io/badge/Platform-Linux%20(x86__64)-FCC624?logo=linux&logoColor=black)](#get-up-and-running)
[![Built with Rust](https://img.shields.io/badge/Built%20with-Rust-000000?logo=rust&logoColor=white)](#building-from-source)
[![UI](https://img.shields.io/badge/UI-GTK%204-4A86CF?logo=gtk&logoColor=white)](#repository-layout)
<!-- Uncomment and update once your repository is public:
[![Stars](https://img.shields.io/github/stars/<your-username>/drunk)](https://github.com/<your-username>/drunk/stargazers)
[![License](https://img.shields.io/github/license/<your-username>/drunk)](LICENSE)
-->

# Drunk: Run the official Roblox app on Linux.

> [!WARNING]
> **Disclaimer:** This project is **not affiliated with, endorsed by, or associated with Roblox Corporation**. Use this software at your own risk.

## What is Drunk?

**Drunk** is a Linux launcher and runner for the official Roblox Android application, powered by [Android Translation Layer](https://gitlab.com/android_translation_layer/android_translation_layer) (ATL). Built with Rust and GTK 4, it provides a native desktop experience for playing Roblox on Linux without needing a virtual machine or full Android container.

Drunk handles downloading Roblox APKs from mirrors, strictly verifying their cryptographic signature against Roblox Corporation's official signing certificate (SHA-256 `2bebd189…a3d12a`), and launching the app with desktop-friendly integrations and performance controls.

- **Verified APK management:** Automatically checks mirrors for new x86_64 builds on startup and every 6 hours, verifying APK Signature Scheme v2/v3/v3.1 signatures before installation. If mirrors are behind, drop an x86_64 APKMirror bundle into your `Downloads` folder and Drunk will install it.
- **Seamless browser launching:** Registers `roblox-player:` and `roblox:` URI handlers so clicking **Play** on `roblox.com` signs you in via the site's one-time ticket and drops you directly into the exact experience, friend's server, or private server.
- **Performance tuning:** Choose between **Vulkan** (default) and **OpenGL ES**, unlock frame rates up to Roblox's 240 FPS cap (or match your display), scale 3D render resolution while keeping UI and text crisp, adjust anti-aliasing and texture detail, and enable Feral GameMode (`gamemoderun`).
- **Fast Flags support:** Add custom Fast Flags individually or import a `ClientAppSettings.json` object (with or without type prefixes like `DFInt`). Supports numeric and boolean (`true`/`false`) flags and overrides built-in Performance presets.
- **Native desktop integration:** Uses Roblox's own extracted app icon, enables Shift Lock Switch automatically on first launch, supports `F11` fullscreen toggling, and keeps your last five session logs accessible at `~/.local/state/drunk/logs`.
- **Network utilities:** Optionally bypass Mullvad VPN via `mullvad-exclude` for lower ping, and receive desktop notifications showing your game server's geographic location (via `ipinfo.io`) upon joining.

## See Drunk in action

<!-- Replace with a screenshot or GIF of the GTK 4 launcher and Roblox running on Linux -->
<p align="center">
  <img width="75%" src="assets/demo.gif" alt="Drunk Launcher Demo">
</p>

## Get up and running

### Prerequisites

- A Linux distribution on **x86_64**
- **Rust / Cargo** (e.g., `sudo pacman -S rust` on Arch-based distros)
- The **Android Translation Layer (ATL)**
- *(Optional)* `gamemoderun` for Feral GameMode and `mullvad-exclude` for Mullvad VPN split-tunneling

### Install the launcher

```bash
git clone https://github.com/revxiz/Drunk
cd Drunk
./install.sh
```

### Credits
1. Me
2. Claude Opus 5.6


