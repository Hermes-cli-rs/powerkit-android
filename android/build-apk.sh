#!/usr/bin/env bash
# Build Lobotomy Labs Powerkit Android APK — native Rust (eframe/egui) + aapt2 packaging,
# no Gradle, no Java code, no Python.
#
# Needs: Android SDK (~/Android/Sdk or ANDROID_HOME), NDK, rust target
# aarch64-linux-android, and a debug keystore (~/.android/debug.keystore).
set -euo pipefail

APP="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
SDK="${ANDROID_HOME:-${ANDROID_SDK_ROOT:-$HOME/Android/Sdk}}"
NDK="${ANDROID_NDK_HOME:-$(ls -d "$SDK"/ndk/* 2>/dev/null | sort -V | tail -1)}"
BT="$(ls -d "$SDK"/build-tools/* 2>/dev/null | sort -V | tail -1)"
PLATFORM_JAR="$(ls "$SDK"/platforms/android-*/android.jar 2>/dev/null | sort -V | tail -1)"
OUT="${OUT:-$APP/build/powerkit-android.apk}"
ABI="${ABI:-arm64-v8a}"
TARGET="${TARGET:-aarch64-linux-android}"
API="${API:-26}"

[ -d "$SDK" ] || { echo "Android SDK not found: set ANDROID_HOME" >&2; exit 1; }
[ -d "$NDK" ] || { echo "Android NDK not found under $SDK/ndk" >&2; exit 1; }
[ -f "$PLATFORM_JAR" ] || { echo "no platforms/android-*/android.jar under $SDK" >&2; exit 1; }
for t in aapt2 zipalign apksigner; do [ -x "$BT/$t" ] || { echo "missing $BT/$t" >&2; exit 1; }; done

TOOLCHAIN="$NDK/toolchains/llvm/prebuilt/linux-x86_64/bin"
CC="$TOOLCHAIN/${TARGET}${API}-clang"
[ -x "$CC" ] || CC="$TOOLCHAIN/aarch64-linux-android${API}-clang"
[ -x "$CC" ] || { echo "NDK clang not found under $TOOLCHAIN" >&2; exit 1; }
AR="$TOOLCHAIN/llvm-ar"

echo "== cargo build ($TARGET, release)"
(
  cd "$APP"
  export CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER="$CC"
  export CC_aarch64_linux_android="$CC"
  export AR_aarch64_linux_android="$AR"
  cargo build --release --target "$TARGET"
)
SO="$APP/target/$TARGET/release/libpowerkit_android.so"
[ -f "$SO" ] || { echo "missing built library: $SO" >&2; exit 1; }

BUILD="${BUILD_DIR:-$APP/build}"
rm -rf "$BUILD"
mkdir -p "$BUILD/apk/lib/$ABI"

RES="$APP/res"
if [ -d "$RES" ]; then
  echo "== aapt2 compile res"
  "$BT/aapt2" compile --dir "$RES" -o "$BUILD/res.zip"
fi

echo "== aapt2 link"
LINK_RES=()
[ -f "$BUILD/res.zip" ] && LINK_RES=(-R "$BUILD/res.zip")
"$BT/aapt2" link \
  -o "$BUILD/unsigned.apk" \
  -I "$PLATFORM_JAR" \
  --manifest "$APP/AndroidManifest.xml" \
  "${LINK_RES[@]}" \
  --auto-add-overlay

echo "== package native library"
cp "$SO" "$BUILD/apk/lib/$ABI/libpowerkit_android.so"
(cd "$BUILD/apk" && zip -q -r "$BUILD/unsigned.apk" lib)

echo "== zipalign + sign"
"$BT/zipalign" -f 4 "$BUILD/unsigned.apk" "$BUILD/aligned.apk"
KEYSTORE="${ANDROID_DEBUG_KEYSTORE:-$HOME/.android/debug.keystore}"
KEYTOOL="$(dirname "$(readlink -f "$(command -v javac)")")/keytool"
[ -x "$KEYTOOL" ] || KEYTOOL="$(command -v keytool || true)"
mkdir -p "$(dirname "$KEYSTORE")"
if [ ! -f "$KEYSTORE" ]; then
  "$KEYTOOL" -genkeypair -keystore "$KEYSTORE" -storepass android -alias androiddebugkey \
    -keypass android -dname "CN=Android Debug,O=Android,C=US" -keyalg RSA -keysize 2048 \
    -validity 10000 >/dev/null 2>&1
fi
"$BT/apksigner" sign --ks "$KEYSTORE" --ks-pass pass:android --key-pass pass:android \
  --out "$OUT" "$BUILD/aligned.apk"
"$BT/apksigner" verify --print-certs "$OUT" >/dev/null

echo "== done: $OUT ($(stat -c%s "$OUT") bytes)"
"$BT/aapt2" dump badging "$OUT" | grep -E "^package:|^application-label:|uses-permission: name='android.permission.INTERNET'|native-code:" || true
