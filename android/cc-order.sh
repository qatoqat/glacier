#!/bin/sh
# The Android linker (android/env.sh): link/cc-order.sh with the NDK's clang, nm and lld. Set here
# rather than in the environment, so that the host's build scripts keep linking with `cc`.
NDK=${ANDROID_TOOLS:-$HOME/Android}/android-ndk-r30/toolchains/llvm/prebuilt/linux-x86_64/bin
GLACIER_LINK_CC=$NDK/aarch64-linux-android31-clang GLACIER_LINK_NM=$NDK/llvm-nm GLACIER_LINK_LLD=1 \
    exec "$(dirname "$0")/../link/cc-order.sh" "$@"
