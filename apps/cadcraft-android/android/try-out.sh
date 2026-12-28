#!/usr/bin/env bash
# Install the viewer on an emulated phone, open a drawing, and keep screenshots and the log:
# try-out.sh APP.apk DRAWING OUT_DIR. Fails if the app stops. Needs the Android SDK and KVM.
set -euo pipefail
apk=$1; drawing=$2; out=$3
mkdir -p "$out"
sdk=$ANDROID_HOME; PATH=$sdk/cmdline-tools/latest/bin:$sdk/platform-tools:$sdk/emulator:$PATH
image="system-images;android-34;google_apis;x86_64"
app=org.cadcraft.viewer
sudo chmod 666 /dev/kvm
# avdmanager and the emulator can each take another place for the phone unless told.
export ANDROID_AVD_HOME=$HOME/.android/avd; mkdir -p "$ANDROID_AVD_HOME"
set +o pipefail; yes | sdkmanager --licenses >/dev/null; set -o pipefail
sdkmanager --install emulator platform-tools "$image" >/dev/null
echo no | avdmanager create avd --force -n phone -k "$image" -d pixel_6
emulator -avd phone -no-window -no-audio -no-boot-anim -no-snapshot -memory 4096 -gpu swiftshader_indirect >"$out/emulator.log" 2>&1 &
trap 'tail -n 20 "$out/emulator.log" || true; timeout 30 adb logcat -d >"$out/logcat.txt" 2>/dev/null || true
    grep -E "cadcraft|RustStdoutStderr|AndroidRuntime|FATAL|DEBUG  *:" "$out/logcat.txt" | tail -n 80 || true; timeout 20 adb emu kill >/dev/null 2>&1 || true' EXIT
timeout 300 adb wait-for-device shell 'while [ "$(getprop sys.boot_completed)" != 1 ]; do sleep 2; done'
adb root; sleep 5; adb wait-for-device
adb install "$apk"
shot() { sleep "${2:-3}"; adb exec-out screencap -p >"$out/$1.png"; echo "$1: $(adb shell pidof $app || echo stopped)"; }
adb shell am start -W -n $app/.MainActivity
shot 1-start 15
# A place the app can read, as the file picker would have handed it over.
name=$(basename "$drawing"); dir=/data/data/$app/files
adb shell mkdir -p $dir; adb push "$drawing" "$dir/$name"
adb shell "chown -R \$(stat -c %u:%g /data/data/$app) $dir && restorecon -R $dir"
adb shell am start -n $app/.MainActivity -a android.intent.action.VIEW -d "file://$dir/$name"
shot 2-opened 15
read -r w h < <(adb shell wm size | sed -n 's/.*: \([0-9]*\)x\([0-9]*\).*/\1 \2/p')
adb shell input swipe $((w / 2)) $((h / 2)) $((w / 4)) $((h / 3)) 400
shot 3-moved
adb shell input tap $((w / 2)) $((h / 2))
shot 4-tapped
adb shell dumpsys meminfo $app >"$out/memory.txt" || true
adb shell pidof $app >/dev/null
