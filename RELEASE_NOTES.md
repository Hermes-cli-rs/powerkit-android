# powerkit-android v0.1.0

First tagged release of the one-click Powerkit buttons for desktop and phone.

## Added

- **powerkit-hub** — std-only Rust HTTP hub on `:8788` with fixed action buttons,
  `/api/actions`, `/api/run/<id>`, `/api/littlebit`, `/health` and optional
  shared-secret token auth (`X-Powerkit-Token` / `?token=`).
- **powerkit-android** — native Rust/egui Android app (Buttons + Lobby Group screens),
  packaged by `android/build-apk.sh` with aapt2, zipalign and apksigner; no Gradle or
  Java sources.
- Tests for hub JSON parsing/round-trip, token auth and Android response parsing.
- CI (fmt, clippy `-D warnings`, tests, release build for hub; fmt, clippy, check for
  the Android lib), weekly cargo audit, and tag-triggered release workflow.

## Artifacts

- `powerkit-hub-v0.1.0-x86_64-linux.tar.gz` — release binary for Linux x86_64
- `powerkit-android-v0.1.0-arm64-v8a.apk` — debug-signed ARM64 APK
- `SHA256SUMS.txt` — checksums for both

## Requirements

- Hub: Linux x86_64, no runtime dependencies.
- APK: Android 8.0+ (API 26), arm64-v8a.
