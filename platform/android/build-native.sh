#!/bin/sh
set -eu

root=$(CDPATH= cd -- "$(dirname -- "$0")/../.." && pwd)
ndk=${ANDROID_NDK_HOME:?Set ANDROID_NDK_HOME to an installed Android NDK r28 or newer}
case "$(uname -s)" in
    Linux) host=linux-x86_64 ;;
    Darwin) host=darwin-x86_64 ;;
    *) echo "Unsupported build host" >&2; exit 1 ;;
esac
toolchain="$ndk/toolchains/llvm/prebuilt/$host/bin"
source_dir="$root/platform/android/app/src/main"
build_dir="$root/target/android-native"

build() {
    target=$1
    abi=$2
    clang="$toolchain/$target"26-clang
    [ -x "$clang" ] || { echo "Missing NDK compiler: $clang" >&2; exit 1; }
    cargo_target=$(printf '%s' "$target" | tr '[:lower:]-' '[:upper:]_')
    env "CARGO_TARGET_${cargo_target}_LINKER=$clang" CARGO_TARGET_DIR="$build_dir" \
        cargo rustc --manifest-path "$root/Cargo.toml" --locked --release \
        --target "$target" -p im-mobile --features ffi --lib --crate-type staticlib
    mkdir -p "$source_dir/jniLibs/$abi"
    "$clang" -std=c11 -O2 -Wall -Wextra -Werror -fPIC -fvisibility=hidden \
        -shared "$source_dir/cpp/bridge.c" "$build_dir/$target/release/libim_mobile.a" \
        -Wl,--exclude-libs,ALL -Wl,--no-undefined -Wl,-z,max-page-size=16384 \
        -ldl -llog -lm -latomic -o "$source_dir/jniLibs/$abi/libindiemesh.so"
}

build aarch64-linux-android arm64-v8a
build x86_64-linux-android x86_64
