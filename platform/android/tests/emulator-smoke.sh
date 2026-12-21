#!/bin/bash
set -euo pipefail

root=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
cd "$root"
sdk=${ANDROID_HOME:?Set ANDROID_HOME}
adb="$sdk/platform-tools/adb"
emulator="$sdk/emulator/emulator"
avd=indiemesh-ci
image='system-images;android-36;google_apis;x86_64'
printf 'no\n' | avdmanager create avd --force --name "$avd" --package "$image"
"$emulator" -avd "$avd" -port 5554 -no-window -no-audio -no-snapshot -wipe-data \
  -gpu swiftshader_indirect -accel on > emulator.log 2>&1 &
pid=$!
export ANDROID_SERIAL=emulator-5554
trap '"$adb" emu kill >/dev/null 2>&1 || true; kill "$pid" 2>/dev/null || true' EXIT
timeout 240 "$adb" wait-for-device
for ((i = 0; i < 120; i++)); do
    if [[ $("$adb" shell getprop sys.boot_completed | tr -d '\r') == 1 ]]; then
        break
    fi
    sleep 2
done
[[ $("$adb" shell getprop sys.boot_completed | tr -d '\r') == 1 ]]
"$adb" install app/build/outputs/apk/debug/app-debug.apk
"$adb" install app/build/outputs/apk/androidTest/debug/app-debug-androidTest.apk
for stage in first second; do
    "$adb" shell am force-stop com.kutlusoy.indiemesh.debug
    timeout 90 "$adb" shell am instrument -w -e stage "$stage" \
      com.kutlusoy.indiemesh.debug.test/com.kutlusoy.indiemesh.DeviceSmoke | tr -d '\r' | tee "$stage-smoke.txt"
    grep -Fx 'INSTRUMENTATION_RESULT: smoke=passed' "$stage-smoke.txt"
    grep -Fx 'INSTRUMENTATION_CODE: -1' "$stage-smoke.txt"
done
