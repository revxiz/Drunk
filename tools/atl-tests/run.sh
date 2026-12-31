#!/bin/bash
# Compile Drunk's patched ATL CookieManager against host stubs and run the jar
# tests over it, then ATL's ETC2 transcoder. The real sources are compiled, so a
# test fails when the patch regresses rather than when a copy of it drifts.
set -eu
HERE=$(cd "$(dirname "$0")" && pwd)
CACHE=${XDG_CACHE_HOME:-$HOME/.cache}
RUNTIME_BUILD=${RUNTIME_BUILD:-$CACHE/drunk/runtime-build}
ATL=${ATL:-$RUNTIME_BUILD/src/android_translation_layer}
SRC=$ATL/src/api-impl/android/webkit/CookieManager.java
[ -f "$SRC" ] || { echo "no ATL checkout at $ATL (set ATL=/path/to/android_translation_layer)" >&2; exit 1; }
OUT=$(mktemp -d)
trap 'rm -rf "$OUT"' EXIT
javac -nowarn -d "$OUT" $(find "$HERE/stubs" -name '*.java') "$HERE/test/CookieManagerTest.java" "$SRC"
java -cp "$OUT" test.CookieManagerTest

# ETC2/EAC to BC transcoder of ATL's Vulkan bridge
gcc -std=gnu11 -O2 -I"$ATL/src/libandroid" "$HERE/etc2/etc2_test.c" "$ATL/src/libandroid/etc2_transcode.c" -o "$OUT/etc2_test" -lm
"$OUT/etc2_test"

# Vulkan ETC2 layer lifecycle, handle recycling, concurrency, and flush-before-unmap tests
VK_CFLAGS=""
[ -d "$RUNTIME_BUILD/prefix/include" ] && VK_CFLAGS="-I$RUNTIME_BUILD/prefix/include"
gcc -std=gnu11 -O2 -Wall -Wextra -Wno-unused-parameter -I"$ATL/src/libandroid" $VK_CFLAGS \
    $(pkg-config --cflags glib-2.0) \
    "$HERE/etc2/vulkan_etc2_lifecycle_test.c" \
    "$ATL/src/libandroid/vulkan_etc2.c" \
    "$ATL/src/libandroid/etc2_transcode.c" \
    -o "$OUT/vulkan_etc2_lifecycle_test" \
    $(pkg-config --libs glib-2.0) -lpthread -lm
"$OUT/vulkan_etc2_lifecycle_test"

# Pointer-capture state machine, sub-pixel accumulator, and viewport edge clamping tests
gcc -std=gnu11 -O2 -Wall -Wextra -I"$ATL/src/api-impl-jni" \
    "$HERE/cursor_capture/pointer_capture_logic_test.c" \
    -o "$OUT/pointer_capture_logic_test" -lm
"$OUT/pointer_capture_logic_test"

# EditText UTF-8/UTF-16 offsets, TextWatcher diffs, InputType, and Gravity tests
gcc -std=gnu11 -O2 -Wall -Wextra -I"$ATL/src/api-impl-jni" \
    "$HERE/text_input/edittext_logic_test.c" \
    -o "$OUT/edittext_logic_test"
"$OUT/edittext_logic_test"

# View pointer-icon and EditText/TextView/LengthFilter tests against ATL's hax.jar
HAX_JAR="$ATL/build-drunk/src/api-impl/hax.jar"
if [ -f "$HAX_JAR" ]; then
    JAVAC=${JAVA_HOME:+${JAVA_HOME}/bin/}javac
    JAVA=${JAVA_HOME:+${JAVA_HOME}/bin/}java
    command -v "$JAVAC" >/dev/null 2>&1 || JAVAC=/usr/lib/jvm/java-8-openjdk/bin/javac
    command -v "$JAVA" >/dev/null 2>&1 || JAVA=/usr/lib/jvm/java-8-openjdk/bin/java
    "$JAVAC" -nowarn -cp "$HAX_JAR" -d "$OUT" \
        "$ATL/src/api-impl/android/util/SparseArray.java" \
        "$HERE/cursor_capture/ViewPointerIconTest.java" \
        "$HERE/text_input/VMRuntime.java" \
        "$HERE/text_input/EmptyArray.java" \
        "$HERE/text_input/EditTextViewTest.java"
    "$JAVA" -cp "$OUT:$HAX_JAR" android.view.ViewPointerIconTest
    "$JAVA" -cp "$OUT:$HAX_JAR" android.widget.EditTextViewTest
fi
