# IndieMesh for Android

Experimental manual peer endpoint. The app shares the Rust identity, authentication, fragmentation and reliable UDP implementation with the rest of the repository. It is not a general-purpose mesh router or production messenger.

## Application identity

| Build | Launcher name | Application ID |
| --- | --- | --- |
| Release | IndieMesh | `com.kutlusoy.indiemesh` |
| Debug | IndieMesh (Debug) | `com.kutlusoy.indiemesh.debug` |

Both variants have separate private app data and Android Keystore identities. The shared Java and JNI namespace is `com.kutlusoy.indiemesh`, with sources in `app/src/main/java/com/kutlusoy/indiemesh/`. The debug application ID uses the `.debug` suffix without duplicating Java sources. The old experimental ID `org.indiemesh.reference` is not an update target.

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

## Test on two devices

1. Install the debug build on both devices.
2. Connect both to the same permitted WLAN or a manually enabled hotspot with client-to-client reachability.
3. Exchange displayed peer identifiers through a trusted channel and enter the expected peer identifier on each device.
4. Enter each device's own assigned IPv4 address and chosen UDP port, plus the other device's address and port.
5. Press Start on both devices, allowing notification permission if requested.
6. Press Receive on one device first, then Send on the other with a nonempty UTF-8 message no larger than 4096 bytes.

Start opens the local foreground service for manually configured transfers. Pause and Stop deny new transfers and wait for an admitted bounded native operation to finish before reporting completion. Resume re-enables manual transfers. The persistent notification offers Stop. The service is not automatically restarted after process death.

The device policy admits only foreground transfers on an observed unmetered WLAN or Ethernet connection, subject to battery, thermal, saver, pacing and payload reservation limits. See [IM-0021](../../doc/im-0021.md). Policy changes block new transfers but do not interrupt an admitted operation. The default-route observation is not a network binding.

On Android 14 and newer, Nearby can browse on the approved default WLAN or Ethernet for unverified TCP hints matching a manually pinned peer identifier. It runs only in the foreground for up to 30 seconds; Stop, Pause, network or policy changes and manual transfers cancel discovery. It never uses the hints for the manual UDP connection or advertises the device during browsing. Connect first Nearby hint selects the first currently displayed candidate and performs the pinned TCP handshake; it does not automatically retry. See [IM-0024](../../doc/im-0024.md). The app does not create a hotspot, enable forwarding, alter system routes or operate as a VPN. The receiver remains active briefly to recover from a lost completion acknowledgment. A delivery error may be ambiguous; do not treat it as proof that the peer did not receive data. No application-level delivery guarantee is provided across sessions.

The native bridge also supports one persistent authenticated ordered TCP association over a connected platform socket, with records up to 4080 bytes. On Android 14+, the service worker opens scoped TCP sockets from explicit UI actions. A discovered hint is not trusted until the pinned handshake succeeds. See [IM-0025](../../doc/im-0025.md).

To test persistent TCP on two Android 14+ devices, exchange peer IDs and enter both IPv4 addresses and the same listener port. Start both nodes, press Listen for pinned TCP peer on one, and promptly press Connect pinned TCP peer on the other (the listener has a three-second accept timeout). After authentication, use Send TCP and Receive TCP repeatedly, respecting the device policy pacing. TCP send success does not confirm remote application receipt. Pause, Stop, Disconnect TCP, leaving the foreground, a scope change detected by the service poll, or environmental policy denial revoke the association. For Nearby interoperability, use Advertise ID and listen (30 seconds) on the receiving device and confirm the explicit stable identity disclosure. On the other device, select Find pinned peer, then Connect first Nearby hint. The advertising listener accepts one socket and withdraws the announcement before authentication. The manual listener remains private. Android publishes the canonical lowercase hex identity and accepts both hex and binary identities; the host browser accepts both as well. See [IM-0026](../../doc/im-0026.md).

After a successful manual TCP connection, Renew TCP closes the old association and establishes a fresh pinned handshake on the same network and endpoint. The optional reconnect checkbox, selected before manual connect or listen, permits up to three automatic attempts after detected disconnection or native expiry, with 1, 2 and 4 second backoffs. It does not apply to Nearby or advertised listeners. Disconnect TCP, Pause, Stop, leaving the foreground, scope changes and device policy denial discard the remembered endpoint. An explicit Renew TCP resets the automatic attempt budget. No application data is replayed. A remote listener must be available; idle TCP liveness is not actively probed. See [IM-0027](../../doc/im-0027.md).

The native C/JNI bridge exposes bounded multipath attach, snapshot, selected close, send and receive, and round-robin send functions. The Android service owns each connected socket separately and keeps its native path ID. After the first authenticated TCP connection, edit the local/remote endpoint fields and use Listen for additional TCP path on the receiver and Connect additional TCP path on the initiator. Use a distinct listener port for each path. The expected peer ID remains locked; up to four paths can be retained. Select a path to send, receive or close it, or use Send TCP round-robin to select outgoing paths successively. These operations remain serialized and do not establish physical path diversity or cross-path message ordering. Adding a second authenticated path disables the previous single-path renewal plan. Disconnect TCP clears all paths. The current scope permits only the authorized default network. IDs are local to each device. The native functions return nonnegative local path IDs or negative errors. See [IM-0028](../../doc/im-0028.md).

The path summary additionally displays local handshake time, record and byte counters, send/receive errors, idle timeouts and a recent local write estimate when available. Send TCP preferred path uses the bounded native adaptive selector. It does not measure remote receipt, RTT or end-to-end throughput, or send on multiple paths simultaneously. See [IM-0031](../../doc/im-0031.md).

Native status codes:

| Code | Meaning |
| --- | --- |
| -1 | Invalid input |
| -2 | Invalid identity |
| -3 | Socket setup failure |
| -4 | Handshake failure |
| -5 | Delivery or protocol failure |
| -6 | Operation timeout |
| -7 | Native internal error |
| -8 | Service stopped, paused, stopping or busy |
| -9 | Device policy denied the operation |
| -10 | No live TCP association or path |
| -11 | TCP path capacity reached |
| -12 | TCP path identity binding mismatch |
| -13 | TCP path identifier space exhausted |

## Automated Android validation

CI checks APK identity, signatures, the absence of registration challenges, both ELF architectures, 16 KiB ELF segment alignment and APK ZIP alignment. It builds a separate debug instrumentation APK and runs it twice on a fresh API 36 x86_64 emulator. The second invocation verifies peer identity stability across a process restart. The test exercises the native identity vector, rejected input, guarded exchange denial, supervisor commands through JNI, Nearby TXT/subnet checks and connected TCP descriptor rejection without closing the original socket. It does not start the real Android foreground service, exchange peer traffic or validate 16 KiB runtime behavior.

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

The C smoke command is for Linux. It validates the C ABI, not Android JNI execution. The Android APK, permission behavior, Keystore persistence and physical device interoperability require separate validation. Do not deploy the unaudited reference for real communication.
