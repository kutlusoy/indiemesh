# IndieMesh for Android

The Android app is a thin renderer of the simple mode: the Rust node (`im-simple`, `im-desktop`) runs inside the app and the screens only show its answers ([Android Simple Mode App](../../doc/IM-Clients.md#android-simple-mode-app)).

## Application identity

| Build | Launcher name | Application ID |
| --- | --- | --- |
| Release | IndieMesh | `com.kutlusoy.indiemesh` |
| Debug | IndieMesh (Debug) | `com.kutlusoy.indiemesh.debug` |

Both variants have separate private app data and identities. The shared Java and JNI namespace is `com.kutlusoy.indiemesh`, with sources in `app/src/main/java/com/kutlusoy/indiemesh/`. The debug application ID uses the `.debug` suffix without duplicating Java sources. The old experimental ID `org.indiemesh.reference` is not an update target.

See the [distribution and signing guideline](guideline-distribution-and-signing.md) for registration, offline key generation, signing, verification and distribution.

## Build

Required: Android SDK platform 36, Build Tools 36.0.0, Android NDK r28 or newer, JDK 17, Gradle 8.13, Rust and the Android Rust targets. The native build script supports Linux x86_64 and macOS NDK hosts. No Gradle wrapper or APK is checked in.

From the repository root:

```sh
rustup target add aarch64-linux-android x86_64-linux-android
export ANDROID_NDK_HOME=/path/to/installed/ndk
sh platform/android/build-native.sh
cd platform/android
gradle :app:assembleDebug :app:assembleRelease
```

Set `ANDROID_HOME` or the normal Android SDK configuration for Gradle. The build script links a Rust static library into a JNI shared library for each ABI. The Gradle build requires both generated shared libraries. Outputs: `app/build/outputs/apk/debug/app-debug.apk` and `app/build/outputs/apk/release/app-release.apk`. Both are signed with the public test key `app/test-signing/indiemesh-test.jks` unless the release key is given through the environment (`INDIEMESH_KEYSTORE`, `INDIEMESH_KEYSTORE_PASSWORD`, `INDIEMESH_KEY_ALIAS`, `INDIEMESH_KEY_PASSWORD`), which only the release workflow does. CI publishes no files. The release key must never be supplied to routine CI.

## Use

The launcher opens the simple screens ([Simple Mode and Expert Mode](../../doc/IM-Clients.md#simple-mode-and-expert-mode), [Android Simple Mode App](../../doc/IM-Clients.md#android-simple-mode-app)): welcome, home, add contact, contact, backup, restore and settings. The node finds neighbours by beacons on the local network ([Scope Review and Refocus](../../doc/IM-Architecture.md#scope-review-and-refocus) section 5) and runs in the foreground; the setting "keep running in the background" starts a foreground service with a notification. The expert screen (settings) shows the raw state and offers `connect`, `expose` and `dial`.

## Automated Android validation

CI checks APK identity, signatures, the absence of registration challenges, both ELF architectures, 16 KiB ELF segment alignment and APK ZIP alignment. It builds a separate debug instrumentation APK and runs it twice on a fresh API 36 x86_64 emulator. The second invocation verifies peer identity stability across a process restart. The test checks the application identity, the native identity vector, rejected input, starting the node in a private folder, a `version` and `home` request and the stable `.indie` address across the restart. It does not start the real Android foreground service, exchange peer traffic or validate 16 KiB runtime behavior.

To reproduce on a disposable Linux KVM runner with the required SDK image installed:

```sh
cd platform/android
gradle :app:assembleDebug :app:assembleDebugAndroidTest
bash tests/emulator-smoke.sh
```

The script wipes its dedicated CI AVD on start. Do not run it against a real device or an AVD containing valuable data.

## Host validation

```sh
cargo test --workspace --all-features --locked
cargo rustc -p im-mobile --features ffi --release --locked --lib --crate-type staticlib
cc -std=c11 -Wall -Wextra -Werror platform/android/tests/ffi_smoke.c \
  target/release/libim_mobile.a -ldl -lpthread -lm -o target/ffi_smoke
target/ffi_smoke
```

The C smoke command is for Linux. It validates the C ABI, not Android JNI execution. The APK, permission behavior and physical device interoperability require separate validation. Do not deploy the unaudited reference for real communication.
