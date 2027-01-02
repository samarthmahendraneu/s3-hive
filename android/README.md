# S3-Hive Native Android App (Kotlin + Jetpack Compose + Embedded Rust JNI)

Runs the full pure-Rust S3-Hive storage engine (`crates/s3-fly-android` -> `libs3_fly_android.so`) natively on Android 8.0+ (`minSdk = 26`, `arm64-v8a`, `armeabi-v7a`, `x86_64`) with Material 3 Jetpack Compose UI:

- **My Drive**: Common, Private Lockbox (zero-knowledge 16-word Argon2id), and Local Only lanes, optimistic animated upload bars, system document/media picker, and `from Android` / `from Mac` / `from iPhone` device badges.
- **Hives & Sharing**: Create/Join Hives via passphrase, `s3fly://join?...` deep links, or live CameraX + ZXing QR scanner, storage breakdown bars, per-Hive storage caps, and `Your device` / `Other member` pills.
- **Identity & Safety**: Zero-server Option A Cryptographic User Identity QR pairing (scan from Mac/Linux/Windows/iPhone with automatic zero-loss Private Lockbox migration), WORM immutable snapshots, PoR audits, and the Poisson-Binomial Availability Lab.
- **Mobile Peer**: Live Android `BatteryManager` charging state and `WorkManager` overnight charging sync.

## Try it with Linux

Install the release APK, join a Hive created on Linux, and open a shared sample file. [Linux and Android quickstart](../docs/quickstart-linux-android.md)

## Permanent Release Keystore (Seamless In-Place Updates)

By default, builds without a release keystore fall back to a temporary debug key. To ensure every future GitHub Actions APK updates cleanly in-place without uninstalling:

1. Generate your personal keystore once (stored safely outside Git at `~/.s3hive-keys/s3hive-release.jks`):
   ```bash
   ./android/scripts/create_release_keystore.sh
   ```
2. Add the 4 printed values to **GitHub -> Settings -> Secrets and variables -> Actions**:
   - `ANDROID_KEYSTORE_BASE64`
   - `ANDROID_KEYSTORE_PASSWORD`
   - `ANDROID_KEY_ALIAS`
   - `ANDROID_KEY_PASSWORD`
3. Every future workflow run automatically increments `versionCode` (see below) and signs with your permanent key.

## APK version codes

CI (`.github/workflows/android-build.yml`, used both standalone and by the Release Binaries workflow) sets `ANDROID_VERSION_CODE` to seconds since 2024-01-01 UTC, so codes increase across both distribution paths instead of resetting with each caller workflow's run number. Values are far above previously published run-number codes (max 12) and stay below Android's `versionCode` limit (2,100,000,000) until the 2090s. Local builds without `ANDROID_VERSION_CODE` default to `versionCode` 1.

To verify a built APK's version code with the Android SDK build-tools `aapt`:

```bash
aapt dump badging S3Hive-Android-0.1.0.apk | grep '^package:'
# package: name='com.s3hive.app' versionCode='<code>' versionName='<release>' ...
```

The workflow also logs this line after building each APK.

## Building Locally

### Prerequisites

Versions match `.github/workflows/android-build.yml` (the repo has no Gradle wrapper, so use a system Gradle 8.7 or Android Studio's bundled Gradle):

| Tool | Version |
|---|---|
| JDK | 17 (e.g. Temurin) on `JAVA_HOME`/`PATH` |
| Gradle | 8.7 |
| Rust | stable, plus targets `aarch64-linux-android`, `armv7-linux-androideabi`, `x86_64-linux-android` |
| `cargo-ndk` | 4.1.2 (`cargo install cargo-ndk --version 4.1.2 --locked`) |
| Android SDK | platform `android-35` and build-tools `34.0.0` (AGP 8.5.2 default) |
| Android NDK | a current side-by-side NDK (tested with 29.0.14206865) |

Install the SDK packages with `sdkmanager "platforms;android-35" "build-tools;34.0.0" "ndk;29.0.14206865"` or via Android Studio's SDK Manager. Point the build at your SDK/NDK (CI derives `ANDROID_NDK_HOME` from the runner's `ANDROID_NDK_LATEST_HOME` the same way):

```bash
export ANDROID_HOME="$HOME/Android/Sdk"   # Windows: %LOCALAPPDATA%\Android\Sdk
export ANDROID_NDK_HOME="$ANDROID_HOME/ndk/29.0.14206865"
```

Gradle also accepts `sdk.dir=...` in `android/local.properties` (gitignored) instead of `ANDROID_HOME`.

### 1. Kotlin-only compile check (no Rust/NDK needed)

```bash
cd android && gradle :app:compileDebugKotlin
```

This compiles the Kotlin/Compose sources against SDK platform 35 only. It is a fast sanity check — it does **not** produce an installable APK, because the native `libs3_fly_android.so` is built separately below.

### 2. Build the embedded Rust JNI libraries

From the repository root:

```bash
rustup target add aarch64-linux-android armv7-linux-androideabi x86_64-linux-android
cargo install cargo-ndk --version 4.1.2 --locked
./android/scripts/build_android_jni.sh
```

This builds `s3-fly-android` in release mode for `arm64-v8a`, `armeabi-v7a`, and `x86_64` (set `ANDROID_TARGETS=arm64-v8a` to build one ABI) into `android/app/src/main/jniLibs/<abi>/` (gitignored).

### 3. Assemble the debug APK

```bash
cd android && gradle :app:assembleDebug
# APK: android/app/build/outputs/apk/debug/app-debug.apk (default debug signing)
adb install -r app/build/outputs/apk/debug/app-debug.apk   # optional: device/emulator
```

Local builds default to `versionCode` 1 when `ANDROID_VERSION_CODE` is unset (see [APK version codes](#apk-version-codes)). Or download the ready-to-install `S3HiveApp-Android-APK` artifact built automatically by `.github/workflows/android-build.yml`.
