#!/bin/bash
set -euo pipefail

root=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
cd "$root"
sdk=${ANDROID_HOME:?Set ANDROID_HOME}
adb="$sdk/platform-tools/adb"
emulator="$sdk/emulator/emulator"
avd=indiemesh-ci
image='system-images;android-36;google_apis;x86_64'
export ANDROID_USER_HOME="$HOME/.android"
export ANDROID_AVD_HOME="$ANDROID_USER_HOME/avd"
mkdir -p "$ANDROID_AVD_HOME"
printf 'no\n' | avdmanager create avd --force --name "$avd" --package "$image" \
  --path "$ANDROID_AVD_HOME/$avd.avd"
test -f "$ANDROID_AVD_HOME/$avd.ini"
"$emulator" -list-avds | grep -Fx "$avd"
"$emulator" -avd "$avd" -port 5554 -no-window -no-audio -no-snapshot -wipe-data \
  -gpu swiftshader_indirect -accel on > emulator.log 2>&1 &
pid=$!
export ANDROID_SERIAL=emulator-5554
cleanup() {
    status=$?
    if (( status != 0 )); then
        cat emulator.log >&2
    fi
    "$adb" emu kill >/dev/null 2>&1 || true
    kill "$pid" 2>/dev/null || true
}
trap cleanup EXIT
booted=false
for ((i = 0; i < 180; i++)); do
    kill -0 "$pid" || exit 1
    state=$(timeout 5 "$adb" shell getprop sys.boot_completed 2>/dev/null | tr -d '\r' || true)
    if [[ "$state" == 1 ]]; then
        booted=true
        break
    fi
    sleep 2
done
"$booted"
"$adb" install app/build/outputs/apk/debug/app-debug.apk
"$adb" install app/build/outputs/apk/androidTest/debug/app-debug-androidTest.apk
for stage in first second; do
    "$adb" shell am force-stop com.kutlusoy.indiemesh.debug
    timeout 90 "$adb" shell am instrument -w -e stage "$stage" \
      com.kutlusoy.indiemesh.debug.test/com.kutlusoy.indiemesh.DeviceSmoke | tr -d '\r' | tee "$stage-smoke.txt"
    grep -Fx 'INSTRUMENTATION_RESULT: smoke=passed' "$stage-smoke.txt"
    grep -Fx 'INSTRUMENTATION_CODE: -1' "$stage-smoke.txt"
done
