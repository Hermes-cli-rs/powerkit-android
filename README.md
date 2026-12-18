<div align="center">

<pre>
█▀█ █▀█ █░█░█ █▀▀ █▀█ █▄▀ █ ▀█▀
█▀▀ █▄█ ▀▄▀▄▀ ██▄ █▀▄ █░█ █ ░█░
</pre>

**One-click Powerkit buttons for the desktop and phone: a std-only Rust HTTP hub plus a native Rust/egui Android app.**

[![Rust](https://img.shields.io/badge/rust-2021-orange?style=flat-square&logo=rust&logoColor=white)](https://www.rust-lang.org)
[![license](https://img.shields.io/badge/license-MIT-blue?style=flat-square)](LICENSE)
[![platform](https://img.shields.io/badge/platform-Linux%20%2B%20Android-9aa7b4?style=flat-square&logo=linux&logoColor=white)](#requirements)
[![Hermes](https://img.shields.io/badge/for-Hermes%20Agent-8a5cf6?style=flat-square)](https://hermes-agent.nousresearch.com/docs)
[![Android](https://img.shields.io/badge/Android-native%20Rust%2Fegui-3ddc84?style=flat-square&logo=android&logoColor=white)](android/src/lib.rs)

<img src="docs/img/hero.png" width="860" alt="powerkit-hub button page with ready actions including knowledge, consolidate, usage, packs, doctor and Lobby Group">

</div>

---

## What this part is

**What:** Two Rust pieces: powerkit-hub, a std-only HTTP server on port 8788 serving a big-button page and a JSON action API; and powerkit-android, a native egui Android app that renders those buttons and a Lobby Group screen.
**Why:** Makes installed stack actions reachable from a phone, a desktop page and the Hermes Desktop plugin without typing commands, using fixed argv actions only.
**Interfaces:** CLI `powerkit-hub --bind HOST --port 8788`, `powerkit-hub --list-actions`, `android/build-apk.sh`; HTTP `GET http://127.0.0.1:8788/health`, `GET http://127.0.0.1:8788/ (button page)`, `GET http://127.0.0.1:8788/api/actions`, `POST http://127.0.0.1:8788/run/<id>`; plugins Hermes Desktop Powerkit plugin (external glue in ~/.hermes/desktop-plugins/powerkit/plugin.js)
**Health:** `curl -fsS http://127.0.0.1:8788/health`
**Depends on:** hermes-powerkit, littlebit-hermes-rs, free-council-rs, lobby-multiplayer-rs, lobby-hub-rs · **Used by:** hermes-powerkit, hermes-tui-rs, audit-agent-rs · self-description: `stack-part.json`

## About

Three pieces, all Rust where the logic lives:

1. **`hub/` — `powerkit-hub`** (Rust, std only, no crates): tiny HTTP server on port `8788`.
   Serves a mobile-friendly page of big plain-form buttons (`POST /run/<id>`) and a text API
   (`GET /api/actions`, `GET /api/littlebit?status=1`, `POST /api/run/<id>`) used by the Android app. Each button runs a fixed
   argv list of the installed Rust CLI tools (`hermes-powerkit`, `free-council`) and shows the
   real stdout+stderr. No request ever supplies command text. The HTML page also renders a
   **Tiny models** section (compound packs + seats from `littlebit compound list --json` /
   `multi status --json`, 4 s timeout per command).
2. **`android/` — `powerkit-android`**: native Rust/egui Android app (eframe `android-native-activity`,
   arm64-v8a `NativeActivity`, **no Java code, no WebView, no Gradle**). It fetches the action list
   from the hub and renders big one-tap buttons; output appears under the buttons. Host/port fields
   are editable (default `127.0.0.1:8788`; set the hub machine's LAN or tailnet IP on the phone).
   It also includes a **Lobby Group** screen that posts a question to `lobby-hub` on port `8790`.
3. **Hermes Desktop glue** (outside this repo):
   - `~/.hermes/desktop-plugins/powerkit/plugin.js` — SDK-only plugin: sidebar nav row + route
     `/powerkit` (page embedding the hub page in a `SandboxedFrame`), status-bar chip, ⌘K command.
   - `~/.local/share/applications/hermes-powerkit.desktop` — launches the powerkit egui app
     (`hermes-powerkit gui`), which has its own one-click buttons and token graph.
   - `~/.config/systemd/user/powerkit-hub.service` — keeps the hub running on `0.0.0.0:8788`.

## Quick start

```sh
cd hub && cargo build --release
./target/release/powerkit-hub --bind 0.0.0.0 --port 8788
# open http://<hub-host>:8788/ on the desktop or phone browser
```

## Install

```sh
git clone https://github.com/hunterlaidlawwork/powerkit-android
cd powerkit-android

# hub
cd hub && cargo build --release --locked
install -m 755 target/release/powerkit-hub ~/.local/bin/powerkit-hub

# Android APK (needs Android SDK + NDK 27 + rust target aarch64-linux-android)
cd ..
./android/build-apk.sh
adb -s <serial> install -r android/build/powerkit-android.apk
adb -s <serial> shell am start -n dev.hunter.powerkit/android.app.NativeActivity
```

Example systemd user service for the hub:

```ini
# ~/.config/systemd/user/powerkit-hub.service
[Service]
ExecStart=%h/.local/bin/powerkit-hub --bind 0.0.0.0 --port 8788
Restart=on-failure
[Install]
WantedBy=default.target
```

`build-apk.sh` uses NDK clang for linking, then `aapt2 link` (NativeActivity manifest),
`zip` the `.so`, `zipalign`, and `apksigner` with a debug keystore (`ANDROID_DEBUG_KEYSTORE`
overrides `~/.android/debug.keystore`). No Gradle, no Java sources, no Python.

## How to reach the buttons

- **Hermes Desktop app**: sidebar row **Powerkit** (⚡ icon) → page with the big buttons; or bottom
  status-bar chip **⚡ Powerkit**; or ⌘K → `Powerkit: Open one-click buttons`.
- **Desktop (egui)**: app menu **Hermes Powerkit**.
- **Android**: **Hermes Powerkit** app (`dev.hunter.powerkit`). Set Host to the hub machine's
  LAN or Tailscale address and tap **Refresh buttons**.
- **Phone browser (PWA-ish page)**: `http://<hub-host>:8788/`. Plain HTML + form POST buttons, no JS.

## Buttons (12)

| id | runs | purpose |
|----|------|---------|
| `knowledge` | `hermes-powerkit knowledge ingest -y` | compressed local knowledge base |
| `consolidate` | `hermes-powerkit consolidate -y` | merge skills + refresh KB index |
| `usage` | `hermes-powerkit usage` | token/cost report + compression savings |
| `packs` | `hermes-powerkit littlebit-packs -y` | per-profile local-model packs |
| `verify-models` | `hermes-powerkit verify-models` | audit gate for local models |
| `sync-souls` | `hermes-powerkit sync-souls -y` | rebase profile SOULs on default |
| `organize-skills` | `hermes-powerkit organize-skills -y` | category folders for shared skills |
| `free-council` | `free-council daily` | refresh free models + today's suggestions |
| `council-seats` | `free-council seats list` | ready/keyless seats |
| `doctor` | `hermes-powerkit doctor -y` | tool/config/LSP/plugin/tiny/stack checks |
| `tiny-status` | `hermes-powerkit tiny status` | **Tiny models** — compound packs + seats + pack verify |
| `small-models-report` | `hermes-powerkit tiny status --json` | same as JSON (compound packs, seats, pack verify) |

The compound/seats section on the HTML page calls `littlebit compound list --json` and
`littlebit multi status --json` with a 4 s timeout; `GET /api/littlebit?status=1` returns the same
data as JSON (`ok`, `littlebit`, `compounds`, `packs_dir`, `seats`, `state_file`, `count`,
`up_count`, `errors`). Start/stop actions are intentionally not on the hub: seat start needs a
model path, so use `hermes-powerkit tiny seats start --seat name=/path/model.gguf[:port]`
(CLI or egui app).

Buttons whose binary or subcommand is missing show a grey `not installed` state (probed via
`--help`, cached 10 s) and come alive as soon as the tool lands on PATH.

## Stack

| Piece | Language | Role |
|---|---|---|
| `hub/` (`powerkit-hub`) | Rust std only | HTTP server on `:8788`: button page, `/health`, `/api/actions`, `/api/run/<id>`, `/api/littlebit` |
| `android/` (`powerkit-android`) | Rust + egui/eframe + winit | Native Android app (cdylib + `NativeActivity`), buttons + Lobby Group screens |
| `hermes-powerkit` | Rust CLI | Commands behind the buttons (`knowledge`, `consolidate`, `usage`, `packs`, `doctor`, …) |
| `free-council` | Rust CLI | Daily free-model refresh and ready-seat list |
| `littlebit` | Rust CLI | Compound packs and multi-seat status shown in the Tiny models section |
| `lobby-hub` | Rust server (`:8790`) | Group-ask backend used by the Lobby Group screen |

## Requirements

- **Hub**: Rust stable (2021 edition), Linux x86_64. No crates to fetch; the hub is std-only.
- **Android build**: Rust stable with the `aarch64-linux-android` target, Android SDK with
  build-tools (`aapt2`, `zipalign`, `apksigner`) and a platform `android.jar`, NDK 27 with clang,
  `zip`, `adb` for installing, and a debug keystore (`keytool`).
- Optional: `hermes-powerkit`, `free-council` and `littlebit` on `PATH` for live buttons.

## Tests

```sh
cargo fmt --manifest-path hub/Cargo.toml --all -- --check
cargo clippy --manifest-path hub/Cargo.toml --locked --all-targets -- -D warnings
cargo test --manifest-path hub/Cargo.toml --locked
RUSTDOCFLAGS='-D warnings' cargo doc --manifest-path hub/Cargo.toml --locked --no-deps --document-private-items
cargo build --manifest-path hub/Cargo.toml --release --locked

cargo fmt --manifest-path android/Cargo.toml --all -- --check
cargo clippy --manifest-path android/Cargo.toml --locked --all-targets -- -D warnings
cargo test --manifest-path android/Cargo.toml --locked
RUSTDOCFLAGS='-D warnings' cargo doc --manifest-path android/Cargo.toml --locked --no-deps --document-private-items
cargo build --manifest-path android/Cargo.toml --locked
```

Host checks cover formatting, lints, JSON parsing/escaping tests and documentation. Cross-compiling
the APK with `android/build-apk.sh` additionally verifies the `aarch64-linux-android` build, APK
packaging and signature.

## Security note

`powerkit-hub` binds `0.0.0.0:8788` so the phone can reach it over Tailscale/LAN. It has no auth,
but it only accepts `POST /run/<id>` for the fixed action table above (no arbitrary commands, no
arguments from the request). Stop it with `systemctl --user stop powerkit-hub.service` or bind
`--bind 127.0.0.1` if you only want local desktop access.

## Docs

- [docs/MANUAL.md](docs/MANUAL.md) — commands, hub routes, Android build flow
- [CHANGELOG.md](CHANGELOG.md) — history

## License

MIT — see [LICENSE](LICENSE).

## Credits

README presentation inspired by [@noname-tools/noname](https://github.com/noname-tools/noname).
Not affiliated.