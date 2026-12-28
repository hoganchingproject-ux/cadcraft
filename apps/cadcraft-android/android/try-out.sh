#!/usr/bin/env bash
# Install the viewer on an emulated phone, open a drawing as DWG and as DXF, and keep screenshots
# and the log: try-out.sh APP.apk DRAWING.dxf OUT_DIR. Fails if one does not open or the app stops. Needs the Android SDK and KVM.
set -euo pipefail
apk=$1; dxf=$2; out=$3; here=$(cd "$(dirname "$0")" && pwd)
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
shot 1-start 20
read -r w h < <(adb shell wm size | sed -n 's/.*: \([0-9]*\)x\([0-9]*\).*/\1 \2/p')
# The button on the start page shows Android's file picker.
adb shell input tap $((w / 2)) $((h * 517 / 1000))
shot 1b-picker 8
adb shell dumpsys window | grep mCurrentFocus | grep -i documentsui || { echo "no file picker"; exit 1; }
adb shell input keyevent KEYCODE_BACK; sleep 3
# A place the app can read, as the file picker would have handed it over.
name=$(basename "$dxf" .dxf).dwg; dir=/data/data/$app/files; tmp=/data/local/tmp
worker=$(adb shell "find /data/app -name libdwg_worker.so" | tr -d '\r')
python3 "$here/dwg-of.py" request "$dxf" /tmp/request; adb push /tmp/request $tmp/request
adb shell "$worker --dwg-worker <$tmp/request >$tmp/reply"; adb pull $tmp/reply /tmp/reply
python3 "$here/dwg-of.py" reply /tmp/reply "/tmp/$name"
adb shell mkdir -p $dir; adb push "/tmp/$name" "$dir/$name"; adb push "$dxf" "$dir/plan.dxf"
opened() {
    adb logcat -d | grep -F "opened $1" >/dev/null || {
        echo "$1 did not open"
        # What each of its threads waits for.
        adb shell "debuggerd -b \$(pidof $app)" >"$out/threads.txt" || true
        exit 1
    }
}
adb shell "chown -R \$(stat -c %u:%g /data/data/$app) $dir && restorecon -R $dir"
adb shell am start -n $app/.MainActivity -a android.intent.action.VIEW -d "file://$dir/$name"
shot 2-opened 15
opened "$name"
adb shell input swipe $((w / 2)) $((h / 2)) $((w / 4)) $((h / 3)) 400
shot 3-moved
adb shell input tap $((w / 2)) $((h / 2))
shot 4-tapped
adb shell dumpsys meminfo $app >"$out/memory.txt" || true
# "Open with": every name file and chat apps have for a DWG has to lead here.
for type in application/acad application/x-autocad application/octet-stream image/vnd.dwg drawing/dwg; do
    adb shell cmd package query-activities --brief -a android.intent.action.VIEW -t "$type" -d content://chat.app/item/7 | grep "$app" >/dev/null \
        || { echo "not offered for $type"; exit 1; }
done
adb shell cmd package query-activities --brief -a android.intent.action.SEND -t application/octet-stream | grep "$app" >/dev/null
# Started by a drawing whose name has lost its ending, with the app not running.
adb shell am force-stop $app
adb shell "cp $dir/$name $dir/item7 && chown \$(stat -c %u:%g /data/data/$app) $dir/item7 && restorecon $dir/item7"
adb shell am start -W -n $app/.MainActivity -a android.intent.action.VIEW -d "file://$dir/item7"
shot 5-opened-by-another-app 15
opened item7
adb shell am start -n $app/.MainActivity -a android.intent.action.VIEW -d "file://$dir/plan.dxf"
shot 6-dxf 15
opened plan.dxf
# A new system theme makes every activity anew: the app comes back with its drawing.
was=$(adb shell pidof $app)
adb shell cmd overlay enable-exclusive --category com.android.internal.systemui.navbar.threebutton
shot 7-made-anew 25
if [ "$(adb shell pidof $app)" = "$was" ]; then
    echo "not made anew"
elif [ "$(adb logcat -d | grep -cF "opened plan.dxf")" -lt 2 ]; then
    echo "the drawing did not come back"; exit 1
fi
adb shell pidof $app >/dev/null
