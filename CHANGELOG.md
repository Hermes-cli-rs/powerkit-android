# Changelog

All notable changes to `powerkit-android` and `powerkit-hub`.

## [Unreleased] - 2026-12-18

### Added

- Initial public release: std-only Rust `powerkit-hub` HTTP server on `:8788` with fixed action
  buttons, `/api/actions`, `/api/run/<id>`, `/api/littlebit` and `/health`.
- Native Rust/egui Android app with Buttons and Lobby Group screens, plus `android/build-apk.sh`
  packaging (aapt2, zipalign, apksigner; no Gradle or Java sources).
- Tests for hub JSON parsing/round-trip and Android response parsing/JSON escaping.
- MIT license, README with badges, hero screenshot and manual.
