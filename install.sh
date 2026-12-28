#!/bin/bash
# Interactive one-shot installer and setup script for Drunk.
#
# Installs system dependencies (with confirmation), builds Drunk's patched ATL runtime
# from pinned upstream sources + runtime/patches/, builds the Rust GTK4 launcher,
# sets up desktop/URI integration, and optionally downloads or installs Roblox.
#
# Usage:
#   ./install.sh                  interactive setup
#   ./install.sh BUNDLE.apkm      interactive setup + install a local Roblox bundle
#   ./install.sh --yes            non-interactive setup using defaults
#   ./install.sh --launcher-only  rebuild and install only the Rust launcher
#   ./install.sh --runtime-only   rebuild and install only the ATL runtime
set -euo pipefail

REPO_DIR=$(cd "$(dirname "$(readlink -f "$0")")" && pwd)
SHARE=${XDG_DATA_HOME:-$HOME/.local/share}
CACHE=${XDG_CACHE_HOME:-$HOME/.cache}
BIN="$HOME/.local/bin/drunk"
RUNTIME="$SHARE/drunk/runtime"

AUTO_YES=0
LAUNCHER_ONLY=0
RUNTIME_ONLY=0
SKIP_DEPS=0
BUNDLE_ARG=""

while [ $# -gt 0 ]; do
    case "$1" in
        -y|--yes) AUTO_YES=1; shift ;;
        --launcher-only) LAUNCHER_ONLY=1; shift ;;
        --runtime-only) RUNTIME_ONLY=1; shift ;;
        --skip-deps) SKIP_DEPS=1; shift ;;
        -h|--help)
            sed -n '2,13p' "$0" | sed 's/^# \{0,1\}//'
            exit 0
            ;;
        -*)
            echo "Unknown option: $1" >&2
            exit 1
            ;;
        *)
            BUNDLE_ARG="$1"
            shift
            ;;
    esac
done

if [ ! -t 0 ]; then
    AUTO_YES=1
fi

say()  { printf '\n\033[1;34m==>\033[0m \033[1m%s\033[0m\n' "$*"; }
info() { printf '    %s\n' "$*"; }
warn() { printf '\033[1;33m[note]\033[0m %s\n' "$*"; }
err()  { printf '\033[1;31m[error]\033[0m %s\n' "$*" >&2; }

ask_yes_no() {
    local prompt="$1" default="${2:-y}" reply
    if [ "$AUTO_YES" = 1 ]; then
        [ "$default" = "y" ]
        return
    fi
    local hint="[Y/n]"
    [ "$default" = "n" ] && hint="[y/N]"
    while true; do
        printf '%s %s ' "$prompt" "$hint"
        read -r reply || return 1
        reply=${reply:-$default}
        case "${reply,,}" in
            y|yes) return 0 ;;
            n|no)  return 1 ;;
            *)     echo "Please answer y or n." ;;
        esac
    done
}

detect_distro() {
    if [ -r /etc/os-release ]; then
        # shellcheck disable=SC1091
        . /etc/os-release
        local ids="${ID:-} ${ID_LIKE:-}"
        case " $ids " in
            *" arch "*|*" cachyos "*|*" endeavouros "*|*" manjaro "*|*" steamos "*) echo "arch"; return ;;
            *" fedora "*|*" rhel "*|*" centos "*|*" nobara "*|*" bazzite "*) echo "fedora"; return ;;
            *" ubuntu "*|*" debian "*|*" pop "*|*" linuxmint "*) echo "debian"; return ;;
            *" opensuse "*|*" suse "*) echo "opensuse"; return ;;
        esac
    fi
    echo "unknown"
}

find_jdk8() {
    local d ver
    for d in /usr/lib/jvm/* /usr/lib64/jvm/* /usr/java/*; do
        [ -x "$d/bin/javac" ] || continue
        ver=$("$d/bin/javac" -version 2>&1 | sed -nE 's/.* ([0-9]+(\.[0-9]+)?).*/\1/p' | head -n1)
        case "$ver" in 1.8*|8|8.*) echo "$d"; return 0 ;; esac
    done
    return 1
}

find_java11() {
    local d ver major
    for d in /usr/lib/jvm/* /usr/lib64/jvm/* /usr/java/*; do
        [ -x "$d/bin/java" ] || continue
        ver=$("$d/bin/java" -version 2>&1 | sed -nE 's/.*version "([0-9]+).*/\1/p' | head -n1)
        major=${ver%%.*}
        if [ -n "$major" ] && [ "$major" -ge 11 ] 2>/dev/null; then
            echo "$d/bin/java"
            return 0
        fi
    done
    return 1
}

install_system_deps() {
    local distro="$1"
    local cmd=()
    case "$distro" in
        arch)
            cmd=(sudo pacman -S --needed --noconfirm
                base-devel git curl patch meson ninja pkgconf python zip unzip
                rust jdk8-openjdk jdk21-openjdk
                gtk4 webkitgtk-6.0 wayland wayland-protocols libportal sqlite
                ffmpeg libdrm libgudev libsecret fontconfig alsa-lib
                vulkan-icd-loader vulkan-headers openxr
                libbsd libelf libunwind valgrind icu openssl expat lz4 xz libcap
                autoconf automake libtool m4)
            ;;
        fedora)
            cmd=(sudo dnf install -y
                gcc gcc-c++ make git curl patch meson ninja-build pkgconf-pkg-config python3 zip unzip
                rust cargo java-1.8.0-openjdk-devel java-21-openjdk-headless
                gtk4-devel webkitgtk6.0-devel wayland-devel wayland-protocols-devel libportal-devel
                sqlite-devel ffmpeg-free-devel libdrm-devel libgudev-devel libsecret-devel
                fontconfig-devel alsa-lib-devel vulkan-loader-devel vulkan-headers openxr-devel
                libbsd-devel elfutils-libelf-devel libunwind-devel valgrind-devel
                libicu-devel openssl-devel expat-devel lz4-devel xz-devel libcap-devel
                autoconf automake libtool m4)
            ;;
        debian)
            cmd=(sudo apt-get update "&&" sudo apt-get install -y
                build-essential git curl patch meson ninja-build pkg-config python3 zip unzip
                openjdk-8-jdk openjdk-21-jre-headless
                libgtk-4-dev libwebkitgtk-6.0-dev libwayland-dev wayland-protocols libportal-dev
                libsqlite3-dev libavcodec-dev libswscale-dev libdrm-dev libgudev-1.0-dev
                libsecret-1-dev libfontconfig-dev libasound2-dev libvulkan-dev libopenxr-dev
                libbsd-dev libelf-dev libunwind-dev valgrind libicu-dev libssl-dev
                libexpat1-dev liblz4-dev liblzma-dev libcap-dev
                autoconf automake libtool m4)
            ;;
        opensuse)
            cmd=(sudo zypper install -y
                gcc gcc-c++ make git curl patch meson ninja pkg-config python3 zip unzip
                rust cargo java-1_8_0-openjdk-devel java-21-openjdk-headless
                gtk4-devel webkitgtk6-devel wayland-devel wayland-protocols-devel libportal-devel
                sqlite3-devel ffmpeg-6-libavcodec-devel ffmpeg-6-libswscale-devel libdrm-devel
                libgudev-1_0-devel libsecret-devel fontconfig-devel alsa-devel
                vulkan-devel vulkan-headers openxr-devel
                libbsd-devel libelf-devel libunwind-devel valgrind-devel
                libicu-devel libopenssl-devel libexpat-devel liblz4-devel xz-devel libcap-devel
                autoconf automake libtool m4)
            ;;
        *)
            warn "Unrecognized distribution. Install these manually before continuing:"
            info "gcc, g++, make, autoconf, automake, libtool, git, curl, patch, meson, ninja, pkg-config, zip, unzip"
            info "Rust/Cargo, OpenJDK 8 (JDK), OpenJDK 11+ (JRE/JDK)"
            info "Dev headers: gtk4 (>=4.14), webkitgtk-6.0, wayland, wayland-protocols, libportal, sqlite3,"
            info "             libavcodec, libswscale, libdrm, gudev-1.0, libsecret-1, fontconfig, alsa,"
            info "             vulkan, openxr, libbsd, libelf, libunwind, valgrind, icu, openssl, expat, lz4, xz, libcap"
            return 0
            ;;
    esac

    say "Step 1: System dependencies ($distro)"
    info "Command to run:"
    if [ "$distro" = "debian" ]; then
        info "  sudo apt-get update && sudo apt-get install -y ..."
    else
        info "  ${cmd[*]}"
    fi
    if ask_yes_no "Install required build and runtime packages now?" y; then
        if [ "$distro" = "debian" ]; then
            sudo apt-get update
            sudo apt-get install -y \
                build-essential git curl patch meson ninja-build pkg-config python3 zip unzip \
                openjdk-8-jdk openjdk-21-jre-headless \
                libgtk-4-dev libwebkitgtk-6.0-dev libwayland-dev wayland-protocols libportal-dev \
                libsqlite3-dev libavcodec-dev libswscale-dev libdrm-dev libgudev-1.0-dev \
                libsecret-1-dev libfontconfig-dev libasound2-dev libvulkan-dev libopenxr-dev \
                libbsd-dev libelf-dev libunwind-dev valgrind libicu-dev libssl-dev \
                libexpat1-dev liblz4-dev liblzma-dev libcap-dev \
                autoconf automake libtool m4
        else
            "${cmd[@]}"
        fi
    else
        warn "Skipping system package installation. Missing dependencies may stop the build."
    fi

    if ! command -v gamemoderun >/dev/null 2>&1 && [ "$distro" != "unknown" ]; then
        if ask_yes_no "Install optional Feral GameMode (recommended for lower latency)?" n; then
            case "$distro" in
                arch)     sudo pacman -S --needed --noconfirm gamemode ;;
                fedora)   sudo dnf install -y gamemode ;;
                debian)   sudo apt-get install -y gamemode ;;
                opensuse) sudo zypper install -y gamemode ;;
            esac
        fi
    fi
}

ensure_rust() {
    if command -v cargo >/dev/null 2>&1; then
        return 0
    fi
    if [ -x "$HOME/.cargo/bin/cargo" ]; then
        export PATH="$HOME/.cargo/bin:$PATH"
        return 0
    fi
    say "Rust / Cargo not found"
    info "Drunk's launcher is written in Rust (edition 2024, requires rustc 1.85+)."
    if ask_yes_no "Install Rust via rustup (https://rustup.rs) now?" y; then
        curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y
        export PATH="$HOME/.cargo/bin:$PATH"
    else
        err "Cargo is required to build Drunk. Install Rust and re-run ./install.sh."
        exit 1
    fi
}

install_launcher() {
    say "Building and installing the Drunk launcher"
    ensure_rust
    (cd "$REPO_DIR" && cargo build --release --locked -p drunk)

    mkdir -p "$(dirname "$BIN")" "$SHARE/applications" "$SHARE/icons/hicolor/scalable/apps"
    install -m755 "$REPO_DIR/target/release/drunk" "$BIN.new"
    mv -f "$BIN.new" "$BIN"
    rm -rf "$SHARE/drunk/app"

    sed "s|@BIN@|$BIN|g" "$REPO_DIR/data/io.github.revxiz.Drunk.desktop" \
        > "$SHARE/applications/io.github.revxiz.Drunk.desktop"
    install -m644 "$REPO_DIR/data/io.github.revxiz.Drunk.svg" \
        "$SHARE/icons/hicolor/scalable/apps/"

    update-desktop-database "$SHARE/applications" 2>/dev/null || true
    xdg-mime default io.github.revxiz.Drunk.desktop x-scheme-handler/roblox-player x-scheme-handler/roblox 2>/dev/null || true
    gtk-update-icon-cache -q -t "$SHARE/icons/hicolor" 2>/dev/null || true

    info "Installed launcher to $BIN"
}

setup_runtime() {
    say "Step 2: Patched Android Translation Layer (ATL) runtime"
    local mode="full"
    if [ -x "$RUNTIME/bin/android-translation-layer" ]; then
        info "Existing runtime found at $RUNTIME ($(du -sh "$RUNTIME" | cut -f1))."
        if [ "$AUTO_YES" = 1 ]; then
            mode="keep"
        else
            echo "  1) Keep existing runtime (fastest)"
            echo "  2) Rebuild ATL only (requires previous build cache)"
            echo "  3) Full rebuild from source (wolfSSL, bionic, ART, OpenSL ES, ATL)"
            local choice
            printf 'Choose [1-3] (default 1): '
            read -r choice || choice=1
            case "${choice:-1}" in
                1) mode="keep" ;;
                2) mode="atl" ;;
                3) mode="full" ;;
                *) mode="keep" ;;
            esac
        fi
    else
        info "No ATL runtime installed yet at $RUNTIME."
        info "Building from source takes about 5-15 minutes and uses ~2.5 GB of temporary space in $CACHE/drunk/runtime-build."
        if ! ask_yes_no "Build and install the patched ATL runtime now?" y; then
            warn "Skipped runtime setup. You can build it later with: ./runtime/build-runtime.sh"
            return 0
        fi
    fi

    [ "$mode" = "keep" ] && { info "Keeping existing runtime."; return 0; }

    local default_jobs
    default_jobs=$(nproc 2>/dev/null || echo 4)
    local mem_kb
    mem_kb=$(awk '/MemTotal:/ {print $2}' /proc/meminfo 2>/dev/null || echo 8388608)
    if [ "$mem_kb" -lt 8000000 ] && [ "$default_jobs" -gt 4 ]; then
        default_jobs=4
    fi

    local jobs="$default_jobs"
    local clean_flag=()
    if [ "$AUTO_YES" = 0 ]; then
        printf 'Parallel build jobs (default %s): ' "$default_jobs"
        read -r reply || reply=""
        if [[ "$reply" =~ ^[0-9]+$ ]] && [ "$reply" -ge 1 ]; then
            jobs="$reply"
        fi
        if ask_yes_no "Delete temporary build files after installing (~2 GB freed)?" n; then
            clean_flag=(--clean-work)
        fi
    fi

    local extra=()
    [ "$mode" = "atl" ] && extra=(--atl-only)
    bash "$REPO_DIR/runtime/build-runtime.sh" --jobs "$jobs" --prefix "$RUNTIME" "${extra[@]}" "${clean_flag[@]}"
}

setup_roblox_apk() {
    if [ -n "$BUNDLE_ARG" ]; then
        say "Installing Roblox package from $BUNDLE_ARG"
        "$BIN" --install "$BUNDLE_ARG"
        return 0
    fi
    if [ -f "$SHARE/drunk/roblox/current/com.roblox.client.apk" ]; then
        info "Roblox APK is already installed."
        return 0
    fi
    say "Step 4: Install Roblox APK"
    info "Drunk downloads and cryptographically verifies the official x86_64 Roblox Android build."
    if [ "$AUTO_YES" = 1 ]; then
        "$BIN" --update || warn "Automatic download failed; install a bundle later via Drunk or 'drunk --install FILE.apkm'."
        return 0
    fi
    echo "  1) Download and verify Roblox automatically now (recommended)"
    echo "  2) Install from a local .apkm / .apks / .xapk / .apk file"
    echo "  3) Skip for now (install inside the Drunk launcher later)"
    local choice
    printf 'Choose [1-3] (default 1): '
    read -r choice || choice=3
    case "${choice:-1}" in
        1)
            "$BIN" --update || warn "Automatic download was not available right now. Open Drunk or pass a downloaded APKMirror bundle to 'drunk --install FILE.apkm'."
            ;;
        2)
            local apk_path
            printf 'Path to Roblox bundle or APK: '
            read -r apk_path || apk_path=""
            apk_path="${apk_path/#\~/$HOME}"
            if [ -n "$apk_path" ] && [ -f "$apk_path" ]; then
                "$BIN" --install "$apk_path"
            else
                warn "File not found: $apk_path. Run 'drunk --install FILE' later."
            fi
            ;;
        *)
            info "Skipped APK installation. You can install Roblox from the Drunk launcher."
            ;;
    esac
}

# --- Main flow ---

if [ "$(uname -m)" != "x86_64" ]; then
    err "Drunk requires an x86_64 Linux system (detected: $(uname -m))."
    exit 1
fi

say "Drunk setup (Roblox on Linux via ATL)"
DISTRO=$(detect_distro)
info "Detected distribution family: $DISTRO"
info "Install prefix: $BIN (launcher), $RUNTIME (runtime)"

if [ "$LAUNCHER_ONLY" = 1 ]; then
    install_launcher
    [ -n "$BUNDLE_ARG" ] && "$BIN" --install "$BUNDLE_ARG"
    exit 0
fi

if [ "$RUNTIME_ONLY" = 1 ]; then
    [ "$SKIP_DEPS" = 0 ] && install_system_deps "$DISTRO"
    setup_runtime
    exit 0
fi

if [ "$SKIP_DEPS" = 0 ]; then
    # Check if core tools/deps are already present before prompting
    missing_hint=0
    for tool in git curl patch meson ninja pkg-config gcc g++ cargo; do
        command -v "$tool" >/dev/null 2>&1 || missing_hint=1
    done
    pkg-config --exists gtk4 webkitgtk-6.0 wayland-protocols libportal libsecret-1 2>/dev/null || missing_hint=1
    find_jdk8 >/dev/null 2>&1 || missing_hint=1
    find_java11 >/dev/null 2>&1 || missing_hint=1
    if [ "$missing_hint" = 1 ]; then
        install_system_deps "$DISTRO"
    else
        info "Core build and runtime dependencies appear to be installed."
        if [ "$AUTO_YES" = 0 ] && ask_yes_no "Run the system dependency check/install anyway?" n; then
            install_system_deps "$DISTRO"
        fi
    fi
fi

setup_runtime

say "Step 3: Drunk launcher and desktop integration"
install_launcher

setup_roblox_apk

say "Setup complete"
if [[ ":$PATH:" != *":$HOME/.local/bin:"* ]]; then
    warn "$HOME/.local/bin is not in your PATH."
    info "Add this line to ~/.bashrc or ~/.zshrc and open a new terminal:"
    info "  export PATH=\"\$HOME/.local/bin:\$PATH\""
fi
info "Open Drunk from your application menu, or run: drunk"

if [ "$AUTO_YES" = 0 ] && [ -n "${WAYLAND_DISPLAY:-}${DISPLAY:-}" ]; then
    if ask_yes_no "Launch Drunk now?" n; then
        nohup "$BIN" >/dev/null 2>&1 &
    fi
fi
