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

# The screens as a person sees them, and the identity sealed on the device.
shots="$root/screenshots"
mkdir -p "$shots"
app=com.kutlusoy.indiemesh.debug
shot() {
    "$adb" exec-out screencap -p > "$shots/$1.png"
    test "$(stat -c %s "$shots/$1.png")" -gt 5000
}
"$adb" shell pm clear "$app"
"$adb" shell am start -W -n "$app/com.kutlusoy.indiemesh.SimpleActivity"
sleep 4
shot welcome
# Start is the first thing that takes focus: Tab, Enter.
"$adb" shell input keyevent KEYCODE_TAB
"$adb" shell input keyevent KEYCODE_ENTER
sleep 8
shot home
files=$("$adb" shell run-as "$app" ls files/indiemesh | tr -d '\r')
echo "$files"
grep -Fx identity.sealed <<< "$files"
grep -Fx datakey.bin <<< "$files"
if grep -Fx identity.key <<< "$files"; then
    echo "the identity is in a plain file" >&2
    exit 1
fi
if cmp -s "$shots/welcome.png" "$shots/home.png"; then
    echo "the screen did not change" >&2
    exit 1
fi

# More screens, as far as they can be reached by their texts. A step that finds no button only
# leaves its picture out; the checks above are what fails the run.
tap_text() {
    timeout 30 "$adb" shell uiautomator dump /sdcard/ui.xml >/dev/null 2>&1 || return 1
    point=$("$adb" exec-out cat /sdcard/ui.xml | python3 -c '
import re, sys, xml.etree.ElementTree as ET
want = sys.argv[1].lower()
for node in ET.fromstring(sys.stdin.read()).iter("node"):
    if node.get("text", "").strip().lower() == want or node.get("content-desc", "").lower() == want:
        m = re.match(r"\[(\d+),(\d+)\]\[(\d+),(\d+)\]", node.get("bounds", ""))
        if m:
            a, b, c, d = map(int, m.groups())
            print((a + c) // 2, (b + d) // 2)
            break
' "$1") || return 1
    [[ -n "$point" ]] || return 1
    "$adb" shell input tap $point
    sleep 2
}
more_screens() {
    tap_text "Contacts" && shot people
    tap_text "Add contact" && shot add
    "$adb" shell input keyevent KEYCODE_BACK
    sleep 1
    tap_text "Me" && shot me
    tap_text "Settings" && shot settings
    tap_text "What you offer" && shot offers
    "$adb" shell input keyevent KEYCODE_BACK
    sleep 1
    "$adb" shell input keyevent KEYCODE_BACK
    sleep 1
    tap_text "Chats" && tap_text "Save your account" && shot backup
}
more_screens || true
