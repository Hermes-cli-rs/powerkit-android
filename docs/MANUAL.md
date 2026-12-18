# powerkit-hub + powerkit-android manual

## Hub

`powerkit-hub` is a std-only Rust HTTP server on port `8788` (configurable).

```sh
cargo build --manifest-path hub/Cargo.toml --release --locked
./hub/target/release/powerkit-hub --bind 0.0.0.0 --port 8788
```

Routes:

| Method | Route | Response |
|---|---|---|
| GET | `/` | Mobile-friendly HTML button page (plain form POST, no JS) plus a Tiny models section |
| GET | `/health` | `ok` |
| GET | `/api/actions` | Tab-separated `id`, `label`, `description`, `1`/`0` availability |
| POST | `/run/<id>` | Runs the fixed action and returns an HTML result page |
| POST | `/api/run/<id>` | Runs the fixed action and returns text output for the Android app |
| GET | `/api/littlebit?status=1` | JSON summary of LittleBit compound packs, seats and pack verify |

Actions are a fixed argv table in `hub/src/main.rs`: `knowledge`, `consolidate`, `usage`, `packs`,
`verify-models`, `sync-souls`, `organize-skills`, `free-council`, `council-seats`, `doctor`,
`tiny-status`, `small-models-report`. Request data never enters a command line. Missing binaries
show as `not installed` (probe result cached for 10 s).

`/api/run/<id>` responses carry `X-Powerkit-Ok: 1` when the command succeeded.

## Android app

`android/` builds a `cdylib` (`libpowerkit_android.so`) with eframe/egui and a `NativeActivity`
manifest; there is no Java code, WebView or Gradle. Screens:

- **Buttons** — fetch `/api/actions`, tap an action to `POST /api/run/<id>`, show output below.
- **Lobby Group** — post a question, user count and effort to `lobby-hub` on port `8790`
  (`POST /ask`), then show the summary and receipt path.

Host and port fields are editable. Defaults are `127.0.0.1:8788` (hub) and `127.0.0.1:8790`
(lobby); set the hub machine's LAN or tailnet address on the phone.

## Android build

```sh
ANDROID_HOME=~/Android/Sdk ./android/build-apk.sh
adb -s <serial> install -r android/build/powerkit-android.apk
adb -s <serial> shell am start -n dev.hunter.powerkit/android.app.NativeActivity
```

`build-apk.sh` needs NDK clang, `aapt2`, `zipalign`, `apksigner`, `zip` and the
`aarch64-linux-android` Rust target. It links the shared library, packages it into the APK, aligns
and signs with a debug keystore (`ANDROID_DEBUG_KEYSTORE` overrides the default).

## Tests and gates

```sh
cargo fmt --manifest-path hub/Cargo.toml --all -- --check
cargo clippy --manifest-path hub/Cargo.toml --locked --all-targets -- -D warnings
cargo test --manifest-path hub/Cargo.toml --locked
RUSTDOCFLAGS='-D warnings' cargo doc --manifest-path hub/Cargo.toml --locked --no-deps --document-private-items
cargo fmt --manifest-path android/Cargo.toml --all -- --check
cargo clippy --manifest-path android/Cargo.toml --locked --all-targets -- -D warnings
cargo test --manifest-path android/Cargo.toml --locked
RUSTDOCFLAGS='-D warnings' cargo doc --manifest-path android/Cargo.toml --locked --no-deps --document-private-items
```

Host builds of the Android crate allow dead code because the `android_main` entry point only
compiles for the Android target; formatting, lints, tests and docs still run on the host.

## Security

The hub has no authentication. Bind `127.0.0.1` for local-only access or expose it over a private
LAN/tailnet. It only runs the compiled-in action table and never accepts command text or arguments
from requests.
