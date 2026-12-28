[![Discord](https://img.shields.io/badge/Discord-Join%20Server-5865F2?logo=discord&logoColor=white)](https://discord.gg/Hp24EJksZG)
[![Platform](https://img.shields.io/badge/Platform-Linux%20(x86__64)-FCC624?logo=linux&logoColor=black)](#get-up-and-running)
[![Built with Rust](https://img.shields.io/badge/Built%20with-Rust-000000?logo=rust&logoColor=white)](#get-up-and-running)
[![UI](https://img.shields.io/badge/UI-GTK%204-4A86CF?logo=gtk&logoColor=white)](#what-is-drunk)
[![Stars](https://img.shields.io/github/stars/revxiz/Drunk)](https://github.com/revxiz/Drunk/stargazers)
[![License](https://img.shields.io/github/license/revxiz/Drunk)](LICENSE)

# Drunk: Run the official Roblox app on Linux.

> [!WARNING]
> **Disclaimer:** This project is **not affiliated with, endorsed by, or associated with Roblox Corporation**. Use this software at your own risk.

## What is Drunk?

**Drunk** is an open-source Linux launcher and patched runtime setup for the official Roblox Android application, powered by [Android Translation Layer](https://gitlab.com/android_translation_layer/android_translation_layer) (ATL). Built with Rust and GTK 4, it runs Roblox natively on Linux without a virtual machine or full Android container.

Drunk does not distribute any Roblox binaries or assets. It downloads x86_64 builds from mirrors or imports local bundles you provide, verifying every APK against Roblox Corporation's signing certificate (SHA-256 `2bebd189…a3d12a`) before installing.

- **One-shot interactive setup:** `./install.sh` checks your distro (Arch, Fedora, Debian/Ubuntu, openSUSE), installs missing dependencies with your confirmation, builds Drunk's patched ATL runtime (`wolfSSL`, `bionic_translation`, `art_standalone`, `libopensles-standalone`, and `android_translation_layer`), compiles the Rust launcher, and sets up desktop and browser URI handlers.
- **Verified APK management:** Checks mirrors for new x86_64 builds on startup and every 6 hours, verifying APK Signature Scheme v2/v3/v3.1 signatures before installation. If mirrors are behind, drop an x86_64 APKMirror bundle into your `Downloads` folder or run `drunk --install FILE.apkm`.
- **Browser launching:** Registers `roblox-player:` and `roblox:` URI handlers so clicking **Play** on `roblox.com` signs you in using the site's one-time ticket and joins the exact experience, friend's server, or private server.
- **Vulkan and OpenGL ES rendering:** Runs Roblox on Vulkan by default (with OpenGL ES fallback), including fast multithreaded ETC2/EAC-to-BC texture transcoding for desktop GPUs, frame rate caps up to 240 FPS (or matching your monitor), 3D render scaling, MSAA, texture detail controls, and Feral GameMode registration.
- **Desktop input and cursor handling:** Wayland pointer capture for Shift-Lock and right-drag camera, compositor-matched pointer speed, hardware keyboard scan codes, middle-click support, and hidden desktop cursor inside Roblox so only Roblox's own cursor is shown.
- **Fast Flags and game settings:** Edit Roblox's graphics quality, volume, sensitivity, and camera toggles from the launcher, add individual Fast Flags, or import a `ClientAppSettings.json` file (numeric and boolean flags, with or without type prefixes like `DFInt`).
- **Desktop integration and network tools:** Uses Roblox's extracted app icon, toggles fullscreen with `F11`, keeps your last 10 session logs in `~/.local/state/drunk/logs`, supports optional Mullvad VPN bypass (`mullvad-exclude`), and notifies you of the game server's location (`ipinfo.io`).

## Get up and running

### Requirements

- **x86_64 Linux** (Wayland and a Vulkan-capable GPU recommended)
- `git` and `sudo` (if you want the installer to install system packages for you)
- *(Optional)* `gamemode` for Feral GameMode and `mullvad-exclude` for Mullvad VPN split-tunneling

### Install

Clone the repository and run the interactive setup script:

```bash
git clone https://github.com/revxiz/Drunk
cd Drunk
./install.sh
```

The installer walks through:
1. Detecting your distribution and installing required build and runtime packages (with confirmation).
2. Installing Rust via `rustup` if `cargo` is missing.
3. Building and installing the patched ATL runtime into `~/.local/share/drunk/runtime` (takes roughly 5 to 15 minutes the first time).
4. Compiling and installing the `drunk` launcher into `~/.local/bin/drunk` along with the desktop entry and `roblox-player:` / `roblox:` URL handlers.
5. Downloading and verifying Roblox automatically (or installing a local `.apkm` / `.apks` / `.xapk` / `.apk` bundle).

#### Installer options

```bash
./install.sh                  # Interactive full setup
./install.sh BUNDLE.apkm      # Full setup + install a local Roblox bundle
./install.sh --yes            # Non-interactive setup using defaults
./install.sh --launcher-only  # Rebuild and install only the Rust launcher
./install.sh --runtime-only   # Rebuild and install only the ATL runtime
```

## CLI usage

```bash
drunk                         # Open the launcher
drunk --play                  # Launch Roblox directly
drunk --update                # Check for, verify, and install the latest x86_64 Roblox build
drunk --install FILE.apkm     # Verify and install a local Roblox bundle or APK
drunk --page performance      # Open a specific settings page (home, performance, game, flags, network, general)
```

## Troubleshooting and environment variables

- **Raw mouse input:** By default, captured mouse motion matches your desktop pointer speed. Launch with `ATL_RAW_MOUSE=1` to use raw unaccelerated mouse counts.
- **Show the desktop cursor:** Launch with `ATL_HIDE_CURSOR=0` if you want the system cursor visible inside Roblox.
- **Force OpenGL ES:** Switch **Renderer** to OpenGL ES on the Performance page, or launch with `ATL_DISABLE_VULKAN=1`.
- **Logs:** The last 10 session logs are saved in `~/.local/state/drunk/logs/`.

## License

Drunk is licensed under the GNU General Public License v3.0. See [LICENSE](LICENSE) and [THIRD_PARTY_LICENSES.md](THIRD_PARTY_LICENSES.md) for upstream runtime licenses.

### Credits
1. Me
2. Claude Opus 5.6
