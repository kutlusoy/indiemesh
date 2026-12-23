# IndieMesh Android Distribution, Signing and Developer Verification

Status: draft. The Android app is experimental and unaudited. Registration does not establish production readiness.

## 1. Application identity

| Item | Release | Debug |
| --- | --- | --- |
| Application ID | `com.kutlusoy.indiemesh` | `com.kutlusoy.indiemesh.debug` |
| Launcher and notification name | IndieMesh | IndieMesh (Debug) |
| Signing | Maintainer-owned release key (public test key if the release workflow has none) | Public test key |
| Intended distribution | GitHub, direct APK, proposed F-Droid and Google Play | Development and CI |
| Registration | Required for intended public distribution | Only if this variant is distributed and requires registration |

Keep the release ID stable after registration. The debug ID is a build-type suffix, not a different network or a security profile. The two variants do not share app data, peer identity keys or Android Keystore entries. The shared Java/JNI namespace is `com.kutlusoy.indiemesh`; both variants use the source directory `app/src/main/java/com/kutlusoy/indiemesh/`. Installations using the former application ID cannot be upgraded in place; do not assume their identities migrate.

IndieMesh Lite is not a separate Android application at present.

## 2. Build

Follow the [Android README](README.md) to build the native libraries and both APKs. CI builds both and checks the package names and labels in the compiled manifest. It also runs a debug instrumentation test in a disposable emulator. It requires that the debug and the release APK carry the public test key. CI uploads no APK; only the release workflow produces files. Debug builds use the same public test key, so a debug build can be updated in place. Never use a public or CI-generated debug key to register the release ID.

Gradle signs the release with the release key when the environment variables of section 7 are set and with the public test key `app/test-signing/indiemesh-test.jks` otherwise (never unsigned). The test key is public by design: its password is in `build.gradle`, so it proves nothing. Signing with the real key happens either on a trusted maintainer machine (section 4) or in the release workflow with the key held as protected secrets (section 7). No release key, password or verification challenge belongs in Git or in the routine `CI` workflow, which never sees the key.

## 3. Generate and protect the release key

Run once on a trusted machine with JDK 17. Choose a secure directory outside the clone and use strong passwords entered at the prompts. The following commands are examples for a POSIX shell:

```sh
umask 077
mkdir -p "$HOME/indiemesh-signing"
keytool -genkeypair -v \
  -keystore "$HOME/indiemesh-signing/indiemesh-release.p12" \
  -storetype PKCS12 -alias indiemesh-release \
  -keyalg RSA -keysize 4096 -validity 10000
keytool -list -v \
  -keystore "$HOME/indiemesh-signing/indiemesh-release.p12" \
  -alias indiemesh-release
```

Record the SHA-256 certificate fingerprint (not the keystore file hash). Keep encrypted offline backups of the private key and store passwords separately. Do not generate a replacement key for later builds. The developer signing key is unrelated to IndieMesh peer identity keys.

## 4. Sign and verify a release or proof APK

After building both JNI libraries, from `platform/android`:

```sh
gradle --no-daemon :app:assembleRelease
BT="$ANDROID_HOME/build-tools/36.0.0"
OUT="$HOME/indiemesh-signing"
"$BT/zipalign" -P 16 -f -v 4 \
  app/build/outputs/apk/release/app-release-unsigned.apk \
  "$OUT/indiemesh-aligned.apk"
"$BT/apksigner" sign \
  --ks "$OUT/indiemesh-release.p12" \
  --ks-key-alias indiemesh-release \
  --out "$OUT/IndieMesh-release.apk" "$OUT/indiemesh-aligned.apk"
"$BT/apksigner" verify --verbose --print-certs "$OUT/IndieMesh-release.apk"
"$BT/zipalign" -c -P 16 -v 4 "$OUT/IndieMesh-release.apk"
"$BT/aapt" dump badging "$OUT/IndieMesh-release.apk"
```

Check the exact application ID, label and expected certificate fingerprint. Never modify a signed APK. Verify the SHA-256 checksum with `sha256sum` (Linux) or `shasum -a 256` (macOS). CI checks both packaged native ELF LOAD segments and APK ZIP alignment and rejects ordinary builds containing a registration challenge. A 16 KiB runtime test is still required.

## 5. Android developer verification

Use the [Android Developer Console guide](https://developer.android.com/developer-verification/guides/android-developer-console) for distribution outside Play, or the verification page in Play Console if applicable. Consult the current requirements rather than assuming fixed rollout dates.

1. Complete developer identity verification with the appropriate Google account.
2. On the package registration page, enter `com.kutlusoy.indiemesh`.
3. Supply the SHA-256 fingerprint of the maintainer's release signing certificate. A new package may require only registration of the public certificate; the console determines additional requirements.
4. If proof of ownership is requested, create `app/src/release/assets/adi-registration.properties` under `platform/android` and copy the exact snippet supplied by Google into the file. Do not invent a token. The file is ignored by Git.
5. Build and sign with the registered key as in section 4. Confirm the file is in the APK at `assets/adi-registration.properties` (for example with `unzip -l`). Upload the signed proof APK to the console and wait for confirmation. Use a distinct local filename for the proof.
6. Remove the local challenge file and rebuild before ordinary distribution. A normal release must not accidentally contain a registration challenge.
7. Register a separately distributed debug variant only if required. Register its own legitimate signing certificate, never the CI test key.

See the [official package registration API guide](https://developer.android.com/developer-verification/guides/developer-console-api) for the ownership challenge format and eligibility rules. No Google account, registration or key has been provisioned by this repository.

## 6. Distribution and updates

- GitHub and direct APKs: publish only maintainer-signed, reviewed builds with the source commit, version, SHA-256 checksum and signing certificate fingerprint. Never publish unsigned or debug builds as releases.
- F-Droid: evaluate a source build recipe and reproducibility before submission. If F-Droid uses its own certificate, cross-channel upgrades may require reinstallation; prefer upstream-signature reproducible builds where supported.
- Google Play: evaluate Play App Signing before first publication. To retain cross-channel updates, prefer enrolling with the existing app signing key if applicable, and use a separate upload key. Play-generated app signing keys and other independently signed builds can prevent cross-channel updates. The release APK and Play upload bundle have distinct signing procedures.
- Update the version code monotonically for each public release. The current development value is 1. The application does not implement self-updates.
- Before a Play submission, prepare accurate privacy disclosures, foreground service declarations, current target API checks and device tests. A developer verification registration alone is not Play approval.

## 8. Release checklist

- [ ] Developer identity and release package registered.
- [ ] Release key created offline, backed up securely and fingerprint published.
- [ ] Version code increased and source revision recorded.
- [ ] Host and Android CI green; device behavior validated.
- [ ] Reproducibility and native page-size compatibility checked.
- [ ] Signed APK verified; no registration challenge in ordinary release.
- [ ] Checksums and signing certificate published.
- [ ] Independent security review and public distribution readiness established.
- [ ] Store-specific requirements addressed where applicable.

## References

- [Android application ID](https://developer.android.com/build/configure-app-module)
- [Android app signing](https://developer.android.com/studio/publish/app-signing)
- [Android developer verification](https://developer.android.com/developer-verification)
- [Elektron Net Mobile distribution guideline](https://github.com/kutlusoy/elektron-net-mobile/blob/main/doc-elektron/guideline-distribution-and-signing.md)

## 7. Signing in the release workflow

Pushing a tag `v<version>` starts the workflow `Release (all platforms)` ([Versions and Releases](../../doc/IM-Releases.md#versions-and-releases)), which builds the signed Android APK and, with the release key, the app bundle. The key is held in an environment so that only approved runs can use it.

1. In the repository settings create the environment `android-release` and add **required reviewers** (the maintainer). Optionally restrict it to release tags.
2. Add these as **environment secrets** (not repository secrets):
   - `ANDROID_KEYSTORE_BASE64`: the keystore from section 3, encoded with `base64 -w0 indiemesh-release.p12`
   - `ANDROID_KEYSTORE_PASSWORD`, `ANDROID_KEY_ALIAS`, and `ANDROID_KEY_PASSWORD` (omit if it equals the store password)
3. Add the environment **variable** `ANDROID_CERT_SHA256` with the fingerprint recorded in section 3. The workflow fails if the signing certificate differs, so a wrong or replaced key never reaches a release.
4. Push the tag. The job waits for approval; Gradle then signs the APK (`assembleRelease`) and the bundle (`bundleRelease`) with the release key (zipalign for 16 KiB is part of the Android build). The workflow verifies the signature, checks application ID and version, rejects a registration challenge file and prints the certificate fingerprint in the job summary. The keystore is written to a temporary file on the runner.

The same key serves **Google**: its fingerprint is what the developer verification of section 5 registers for `com.kutlusoy.indiemesh`, and it is the upload key for a Google Play listing (with Play App Signing, Google keeps the app signing key and this key proves the uploads; upload the `.aab`).

**Without the secrets** the workflow signs with the public test key (`app/test-signing/indiemesh-test.jks`, the same key that signs debug builds and CI builds), names the file `IndieMesh-<version>-testkey.apk`, publishes the release as a pre-release and says so in its notes. Such a file installs and runs for testing, but it is not the project's release key: do not distribute it as the release and never register its certificate with Google. A pull request or a fork cannot reach the secrets: the workflow only starts from tags and by hand.

Risk to accept: anyone who can approve a run or edit the workflow on the release branch can use the key. Keep the offline backup of section 3 either way, and keep the proof APK for the developer verification of section 5 as a separate local build.

