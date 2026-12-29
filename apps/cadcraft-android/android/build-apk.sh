#!/usr/bin/env bash
# Build the viewer's APK: build-apk.sh OUT.apk [TARGET...] (default: aarch64-linux-android).
# Needs the Android SDK (ANDROID_HOME: build-tools, a platform), the NDK (ANDROID_NDK_HOME or the
# newest under the SDK), a JDK and the Rust targets. Signs with the key in ANDROID_KEYSTORE
# (alias `viewer`, password `android`), made on first use: Android updates an installed app only
# with one signed by the same key.
set -euo pipefail
out=$(realpath -m "$1"); shift
targets=("$@"); [ ${#targets[@]} -gt 0 ] || targets=(aarch64-linux-android)
here=$(cd "$(dirname "$0")" && pwd); root=$(cd "$here/../../.." && pwd)
api=28
newest() { ls -d "$1"/*/ | sort -V | tail -1; }
ndk=${ANDROID_NDK_HOME:-$(newest "$ANDROID_HOME/ndk")}
bin=$(ls -d "${ndk%/}"/toolchains/llvm/prebuilt/*/bin)
tools=$(newest "$ANDROID_HOME/build-tools"); platform=$(newest "$ANDROID_HOME/platforms")
key=${ANDROID_KEYSTORE:-$HOME/.cadcraft-viewer.keystore}
version=$(sed -n '/^\[workspace.package\]/,/^\[/s/^version = "\(.*\)"/\1/p' "$root/Cargo.toml")
work=$(mktemp -d); trap 'rm -rf "$work"' EXIT

# The quick steps come first: what is wrong with them shows before the long build.
mkdir -p "$work/classes" "$work/apk"
javac --release 8 -Xlint:-options -classpath "$platform/android.jar" -d "$work/classes" $(find "$here/java" -name '*.java')
"$tools/d8" --release --min-api $api --lib "$platform/android.jar" --output "$work/apk" $(find "$work/classes" -name '*.class')
mkdir -p "$work/res"; cp -r "$here/res/." "$work/res"
mkdir -p "$work/res/drawable-nodpi"
cp "$root/assets/app-icon/hicolor/512x512/apps/ai.storyteller.cadcraft.png" "$work/res/drawable-nodpi/cadcraft.png"
"$tools/aapt2" compile --dir "$work/res" -o "$work/res.zip"
"$tools/aapt2" link -o "$work/base.apk" "$work/res.zip" -I "$platform/android.jar" --manifest "$here/AndroidManifest.xml" \
    --version-code "${VERSION_CODE:-1}" --version-name "$version"

for target in "${targets[@]}"; do
    case $target in
        aarch64-linux-android) abi=arm64-v8a ;;
        x86_64-linux-android) abi=x86_64 ;;
        *) echo "unknown target $target" >&2; exit 2 ;;
    esac
    under=${target//-/_}; upper=$(tr a-z A-Z <<<"$under")
    export "CC_$under=$bin/$target$api-clang" "CXX_$under=$bin/$target$api-clang++" "AR_$under=$bin/llvm-ar"
    export "CARGO_TARGET_${upper}_LINKER=$bin/$target$api-clang"
    # 16 KB pages: newer devices load nothing else.
    export "CARGO_TARGET_${upper}_RUSTFLAGS=-C link-arg=-Wl,-z,max-page-size=16384"
    (cd "$root" && cargo build --locked --release -p cadcraft-android --target "$target")
    mkdir -p "$work/apk/lib/$abi"
    built=${CARGO_TARGET_DIR:-$root/target}/$target/release
    "$bin/llvm-strip" -o "$work/apk/lib/$abi/libcadcraft_android.so" "$built/libcadcraft_android.so"
    # A program, under a library's name: Android unpacks nothing else.
    "$bin/llvm-strip" -o "$work/apk/lib/$abi/libdwg_worker.so" "$built/dwg_worker"
done

# Android unpacks the libraries (`extractNativeLibs`), so they are packed here.
(cd "$work/apk" && zip -q -r "$work/base.apk" classes.dex lib)
"$tools/zipalign" -f -P 16 4 "$work/base.apk" "$work/aligned.apk"
[ -f "$key" ] || keytool -genkeypair -keystore "$key" -alias viewer -storepass android -keypass android \
    -keyalg RSA -keysize 3072 -validity 10000 -dname "CN=CADCraft Viewer test build"
mkdir -p "$(dirname "$out")"
"$tools/apksigner" sign --ks "$key" --ks-pass pass:android --out "$out" "$work/aligned.apk"
"$tools/apksigner" verify "$out"
ls -l "$out"
