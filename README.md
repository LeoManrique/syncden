# Syncden

Syncden keeps folders in sync across your devices. You pick a folder on each device, and a change on one appears on the others within seconds; devices never need to be online at the same time, because a relay server holds every change until they catch up. Use the managed relay, or run your own.

It runs on:

- **macOS**: a native app (SwiftUI).
- **Linux and Windows**: a desktop app (Tauri).
- **Android and iPhone**: in development and not released yet; they build from source.

On the desktop, the app drives a background service, `syncdend`, that does the syncing. Closing the window does not stop sync.

## Install

On macOS or Linux, run:

```bash
curl -fsSL https://raw.githubusercontent.com/LeoManrique/syncden/HEAD/scripts/install.sh | bash
```

It downloads the latest release and installs `Syncden.app` into `/Applications` on macOS, or `syncden` and `syncdend` into `/usr/local/bin` with a desktop entry on Linux.

On Windows, or to install by hand, download a release from [github.com/LeoManrique/syncden/releases](https://github.com/LeoManrique/syncden/releases):

| Platform | Download |
| --- | --- |
| macOS | `Syncden-<version>-macOS-<arch>.zip` |
| Linux | `Syncden-<version>-linux-<arch>.tar.gz` |
| Windows | `Syncden-<version>-windows-<arch>-setup.exe` (installer), or the portable `.zip` |

The Windows builds are not signed, so SmartScreen warns about an unknown publisher.

Open Syncden, sign in with Google, and add a folder. On your other devices, sign in with the same account: Home lists the folders your other devices sync, each with **Add here**.

## Self-host

Every device talks to one relay, which stores the folders' state and file content. The apps use the managed relay, `https://relay.syncden.app`, unless told otherwise.

The relay's source is not published in this repository yet.

To point a desktop install at your own relay, set `SYNCDEN_RELAY_URL` to the relay's URL in the environment `syncdend` starts with. Without it, every build reaches the managed relay. The app shows the relay in Settings, read-only.

An app opened from Finder or a desktop menu has no shell environment, so the from-source install scripts (see below) write the URL into the app's launcher:

```bash
scripts/install_macos.sh --relay-url https://relay.example.com   # macOS: the app's Info.plist
scripts/install_arch.py --relay-url https://relay.example.com    # Linux: the .desktop launcher
```

Exporting `SYNCDEN_RELAY_URL` before running either script does the same. On Windows, set `SYNCDEN_RELAY_URL` as a user environment variable.

Start at login, which is on by default, starts `syncdend` without the launcher's environment. On a macOS or Linux install that uses the launcher, turn it off in Settings so the app starts `syncdend` with your relay's URL.

The Android and iPhone apps always use the managed relay.

## Build from source

| Path | What it is |
| --- | --- |
| `desktop/daemon/` | `syncdend`, the sync engine (Rust): `core/` is the library, `syncdend/` the binary, `uniffi/` the same core as a library the mobile apps load |
| `desktop/ipc-contract/` | The contract between `syncdend` and the apps (Rust), from which the Swift, TypeScript and Kotlin types are generated |
| `desktop/macos-app/` | The macOS app (SwiftUI, SwiftPM) |
| `desktop/tauri-app/` | The Linux and Windows app (Tauri: a Rust host and a Svelte UI) |
| `apple-kit/` | `SyncdenKit`, the Swift package the macOS and iPhone apps share |
| `ios-app/` | The iPhone and iPad app (SwiftUI, Xcode) |
| `android-app/` | The Android app (Kotlin, Compose, Gradle) |
| `web/ui/` | `@syncden/ui`, the Svelte package the web apps and the Tauri app share |
| `web/dashboard/`, `web/admin/` | The account dashboard and the operator console the relay serves (SvelteKit) |

The Rust crates form one Cargo workspace in `desktop/`, and the web projects one pnpm workspace at the repository root.

Requirements:

- Rust, through rustup: `desktop/rust-toolchain.toml` pins the version.
- Node 22.17 or later and pnpm 12 or later, for the web workspace and the Tauri app.
- The [Tauri prerequisites](https://tauri.app/start/prerequisites/) for your OS, for the Linux and Windows app.
- Xcode, for the macOS and iPhone apps.
- The Android SDK with NDK 29.0.14206865, and `cargo install cargo-ndk`, for the Android app.

### The daemon

```bash
cd desktop
cargo build --release -p syncdend   # desktop/target/release/syncdend
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
```

The generated contract files are committed. After changing `desktop/ipc-contract`, regenerate them with `scripts/gen_ipc_contract.sh`, which needs `cargo install typeshare-cli --version 1.13.4 --locked`.

### macOS app

```bash
(cd desktop/macos-app && swift build -c release)
(cd apple-kit && swift test)     # the shared Swift package
```

### Linux and Windows app

```bash
pnpm install                     # at the repository root
cd desktop/tauri-app
pnpm tauri dev                   # development build with hot reload
pnpm tauri build                 # release bundle
```

### Web apps

```bash
pnpm install
pnpm check                       # svelte-check in every project
pnpm test                        # Vitest in every project that has tests
python3 scripts/build_web.py     # builds the dashboard and console into relay/web-dist
```

### Android app

```bash
(cd desktop && rustup target add aarch64-linux-android)
cd android-app
./gradlew assembleDebug          # builds the core with cargo-ndk, then the app
./gradlew test
```

### iPhone app

```bash
(cd desktop && rustup target add aarch64-apple-ios)
scripts/build_ios_core.sh        # the core as an XCFramework, into ios-app/SyncdenCore/
xcodebuild -project ios-app/Syncden.xcodeproj -scheme Syncden \
  -destination 'generic/platform=iOS' -derivedDataPath ios-app/build \
  -allowProvisioningUpdates build
```

The app builds for a device only, with no simulator slice. Set your own signing team in Xcode.

### Install from source

Each script builds release binaries and installs the app with `syncdend` beside it, where the app looks for it. Pass `--no-build` (`-NoBuild` on Windows) to reuse a previous build.

```bash
scripts/install_macos.sh         # /Applications/Syncden.app
scripts/install_arch.py          # /usr/local/bin (Linux)
```

```powershell
powershell -ExecutionPolicy Bypass -File scripts\install_windows.ps1   # %LOCALAPPDATA%\Syncden
```

## License

Syncden is licensed under the [Functional Source License, Version 1.1, ALv2 Future License](LICENSE) (FSL-1.1-ALv2).
