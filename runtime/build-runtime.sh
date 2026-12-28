#!/bin/bash
# Build and install Drunk's patched Android Translation Layer runtime from source.
#
# Usage: runtime/build-runtime.sh [--atl-only] [--jobs N] [--prefix DIR] [--work-dir DIR] [--clean-work]
set -euo pipefail

SCRIPT_DIR=$(cd "$(dirname "$(readlink -f "$0")")" && pwd)
PATCH_DIR="$SCRIPT_DIR/patches"
# shellcheck source=manifest.env
source "$SCRIPT_DIR/manifest.env"

SHARE=${XDG_DATA_HOME:-$HOME/.local/share}
CACHE=${XDG_CACHE_HOME:-$HOME/.cache}
RUNTIME="$SHARE/drunk/runtime"
WORK="$CACHE/drunk/runtime-build"
JOBS=$(nproc 2>/dev/null || echo 4)
ATL_ONLY=0
CLEAN_WORK=0

while [ $# -gt 0 ]; do
    case "$1" in
        --atl-only) ATL_ONLY=1; shift ;;
        --clean-work) CLEAN_WORK=1; shift ;;
        --jobs) JOBS="$2"; shift 2 ;;
        --prefix) RUNTIME="$2"; shift 2 ;;
        --work-dir) WORK="$2"; shift 2 ;;
        -h|--help)
            echo "Usage: $0 [--atl-only] [--jobs N] [--prefix DIR] [--work-dir DIR] [--clean-work]"
            exit 0
            ;;
        *) echo "Unknown option: $1" >&2; exit 1 ;;
    esac
done

[ -n "$RUNTIME" ] && [ -n "$WORK" ] || { echo "Invalid empty path" >&2; exit 1; }
[ "$(uname -m)" = "x86_64" ] || { echo "Drunk requires an x86_64 Linux system (found $(uname -m))." >&2; exit 1; }

find_jdk() {
    local want="$1"
    local d ver
    for d in /usr/lib/jvm/* /usr/lib64/jvm/* /usr/java/*; do
        [ -x "$d/bin/javac" ] || continue
        ver=$("$d/bin/javac" -version 2>&1 | sed -nE 's/.* ([0-9]+(\.[0-9]+)?).*/\1/p' | head -n1)
        if [ "$want" = "8" ]; then
            case "$ver" in 1.8*|8|8.*) echo "$d"; return 0 ;; esac
        else
            local major=${ver%%.*}
            if [ -n "$major" ] && [ "$major" -ge 11 ] 2>/dev/null; then
                echo "$d"
                return 0
            fi
        fi
    done
    return 1
}

find_java11_runtime() {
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
    if command -v java >/dev/null 2>&1; then
        ver=$(java -version 2>&1 | sed -nE 's/.*version "([0-9]+).*/\1/p' | head -n1)
        if [ -n "$ver" ] && [ "$ver" -ge 11 ] 2>/dev/null; then
            command -v java
            return 0
        fi
    fi
    return 1
}

JAVA8_HOME=${JAVA8_HOME:-$(find_jdk 8 || true)}
if [ -z "$JAVA8_HOME" ]; then
    echo "Java 8 JDK (javac 1.8) is required to build ART and ATL, but none was found under /usr/lib/jvm." >&2
    exit 1
fi

JAVA11_BIN=${JAVA11_BIN:-$(find_java11_runtime || true)}
if [ "$ATL_ONLY" = 0 ] && [ -z "$JAVA11_BIN" ]; then
    echo "A Java 11 or newer runtime (for D8 desugaring) is required, but none was found." >&2
    exit 1
fi

MESON=${MESON:-$(command -v meson || true)}
[ -n "$MESON" ] || { echo "meson not found in PATH." >&2; exit 1; }
command -v ninja >/dev/null || { echo "ninja not found in PATH." >&2; exit 1; }
command -v git >/dev/null || { echo "git not found in PATH." >&2; exit 1; }
command -v patch >/dev/null || { echo "patch not found in PATH." >&2; exit 1; }
command -v curl >/dev/null || { echo "curl not found in PATH." >&2; exit 1; }

SRC="$WORK/src"
PREFIX="$WORK/prefix"
TOOLS="$WORK/tools"
mkdir -p "$SRC" "$PREFIX" "$TOOLS"

export JAVA_HOME="$JAVA8_HOME"
export PATH="$PREFIX/bin:$JAVA_HOME/bin:$PATH"
export PKG_CONFIG_PATH="$PREFIX/lib/pkgconfig${PKG_CONFIG_PATH:+:$PKG_CONFIG_PATH}"
export LIBRARY_PATH="$PREFIX/lib${LIBRARY_PATH:+:$LIBRARY_PATH}"
export CPATH="$PREFIX/include${CPATH:+:$CPATH}"
export LD_LIBRARY_PATH="$PREFIX/lib${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"

fetch_repo() {
    local name="$1" url="$2" commit="$3"
    local dir="$SRC/$name"
    if [ ! -d "$dir/.git" ]; then
        echo "Cloning $name..."
        git clone --filter=blob:none "$url" "$dir"
    fi
    if ! git -C "$dir" cat-file -e "${commit}^{commit}" 2>/dev/null; then
        git -C "$dir" fetch origin "$commit" --depth=1 || git -C "$dir" fetch --all --tags
    fi
    git -C "$dir" reset --hard "$commit"
    git -C "$dir" clean -fdx -e build -e build-drunk -e out
}

apply_patches() {
    local dir="$1" glob="$2"
    local p
    shopt -s nullglob
    for p in "$PATCH_DIR"/$glob; do
        echo "  Applying $(basename "$p")"
        patch -d "$dir" -p1 --batch --forward < "$p"
    done
    shopt -u nullglob
}

ensure_vulkan_headers() {
    if [ -f /usr/include/vulkan/vulkan.h ] || [ -f "$PREFIX/include/vulkan/vulkan.h" ]; then
        return 0
    fi
    echo "Vulkan headers not installed on system; fetching Khronos Vulkan-Headers ($VULKAN_HEADERS_TAG)..."
    local dir="$SRC/vulkan-headers"
    if [ ! -d "$dir/.git" ]; then
        git clone --depth=1 --branch "$VULKAN_HEADERS_TAG" "$VULKAN_HEADERS_REPO" "$dir"
    fi
    mkdir -p "$PREFIX/include"
    cp -a "$dir/include/vulkan" "$dir/include/vk_video" "$PREFIX/include/"
}

ensure_r8() {
    local jar="$TOOLS/r8.jar"
    if [ -f "$jar" ]; then
        if echo "$R8_SHA256  $jar" | sha256sum -c --status; then
            return 0
        fi
        rm -f "$jar"
    fi
    echo "Downloading Google R8/D8..."
    curl -fsSL --retry 3 -o "$jar.tmp" "$R8_URL"
    echo "$R8_SHA256  $jar.tmp" | sha256sum -c -
    mv "$jar.tmp" "$jar"
}

desugar_art_core() {
    local obj="$SRC/art_standalone/out/host/common/obj/JAVA_LIBRARIES"
    local tmp
    tmp=$(mktemp -d)
    trap 'rm -rf "$tmp"' RETURN

    redex() {
        local m="$1" cp_mod="$2"
        mkdir -p "$tmp/$m"
        "$JAVA11_BIN" -Xmx3g -cp "$TOOLS/r8.jar" com.android.tools.r8.D8 \
            --release --min-api 26 --output "$tmp/$m" \
            --classpath "$obj/$cp_mod-hostdex_intermediates/classes.jar" \
            "$obj/$m-hostdex_intermediates/classes.jar"
        cp "$obj/$m-hostdex_intermediates/javalib.jar" "$tmp/$m.jar"
        (cd "$tmp/$m" && zip -q -d "$tmp/$m.jar" 'classes*.dex' && zip -q -0 "$tmp/$m.jar" classes*.dex)
        install -m644 "$tmp/$m.jar" "$PREFIX/lib/java/dex/art/$m-hostdex.jar"
    }
    echo "Desugaring ART boot classpath with D8..."
    redex core-oj core-libart
    redex core-libart core-oj
    rm -rf "${XDG_CACHE_HOME:-$HOME/.cache}/art"
}

ensure_vulkan_headers

if [ "$ATL_ONLY" = 0 ]; then
    echo "[1/5] Building wolfSSL..."
    fetch_repo wolfssl "$WOLFSSL_REPO" "$WOLFSSL_COMMIT"
    (
        cd "$SRC/wolfssl"
        [ -x ./configure ] || ./autogen.sh
        ./configure --prefix="$PREFIX" --enable-shared --disable-opensslall --disable-opensslextra \
            --enable-aescbc-length-checks --enable-curve25519 --enable-ed25519 --enable-ed25519-stream \
            --enable-oldtls --enable-base64encode --enable-tlsx --enable-scrypt --disable-examples \
            --enable-crl --enable-jni --enable-sessioncerts
        make -j"$JOBS"
        make install
    )

    echo "[2/5] Building bionic_translation..."
    fetch_repo bionic_translation "$BIONIC_REPO" "$BIONIC_COMMIT"
    apply_patches "$SRC/bionic_translation" "bionic-*.patch"
    rm -rf "$SRC/bionic_translation/build"
    "$MESON" setup "$SRC/bionic_translation/build" "$SRC/bionic_translation" \
        --prefix="$PREFIX" --libdir=lib --buildtype=release
    "$MESON" compile -C "$SRC/bionic_translation/build" -j"$JOBS"
    "$MESON" install -C "$SRC/bionic_translation/build"

    echo "[3/5] Building art_standalone..."
    ensure_r8
    fetch_repo art_standalone "$ART_REPO" "$ART_COMMIT"
    apply_patches "$SRC/art_standalone" "art-*.patch"
    (
        cd "$SRC/art_standalone"
        make -j"$JOBS" ____PREFIX="$PREFIX" ____LIBDIR=lib
        make ____PREFIX="$PREFIX" ____INSTALL_ETC="$PREFIX/etc" ____LIBDIR=lib install
    )
    desugar_art_core

    echo "[4/5] Building libopensles-standalone..."
    fetch_repo libopensles-standalone "$OPENSLES_REPO" "$OPENSLES_COMMIT"
    rm -rf "$SRC/libopensles-standalone/build"
    "$MESON" setup "$SRC/libopensles-standalone/build" "$SRC/libopensles-standalone" \
        --prefix="$PREFIX" --libdir=lib --buildtype=release
    "$MESON" compile -C "$SRC/libopensles-standalone/build" -j"$JOBS"
    "$MESON" install -C "$SRC/libopensles-standalone/build"
else
    [ -f "$PREFIX/lib/pkgconfig/art-standalone.pc" ] || {
        echo "--atl-only requires an existing runtime build in $WORK (run without --atl-only first)." >&2
        exit 1
    }
fi

echo "[5/5] Building android_translation_layer..."
fetch_repo android_translation_layer "$ATL_REPO" "$ATL_COMMIT"
apply_patches "$SRC/android_translation_layer" "atl-*.patch"
rm -rf "$SRC/android_translation_layer/build-drunk"
"$MESON" setup "$SRC/android_translation_layer/build-drunk" "$SRC/android_translation_layer" \
    --prefix="$RUNTIME" --libdir=lib --buildtype=debugoptimized \
    -Dc_link_args="-L$PREFIX/lib" \
    -Dpkg_config_path="$PREFIX/lib/pkgconfig"
"$MESON" compile -C "$SRC/android_translation_layer/build-drunk" -j"$JOBS"

NEW="$RUNTIME.new"
OLD="$RUNTIME.old"
STAGE=$(mktemp -d)
trap 'rm -rf "$STAGE" "$NEW"' EXIT

rm -rf "$NEW" "$OLD"
mkdir -p "$(dirname "$RUNTIME")"
cp -a "$PREFIX" "$NEW"
"$MESON" install -C "$SRC/android_translation_layer/build-drunk" --destdir "$STAGE" >/dev/null
cp -a "$STAGE$RUNTIME/." "$NEW/"
rm -rf "$NEW/include" "$NEW/lib/pkgconfig" "$NEW/lib/libwolfssl.la"

if [ -d "$RUNTIME" ]; then
    mv "$RUNTIME" "$OLD"
fi
mv "$NEW" "$RUNTIME"
rm -rf "$OLD"

if [ "$CLEAN_WORK" = 1 ]; then
    rm -rf "$WORK"
fi

echo "Runtime installed to $RUNTIME ($(du -sh "$RUNTIME" | cut -f1))."
