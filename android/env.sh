# Sourced by build.sh: the Android tools, in ~/Android unless ANDROID_TOOLS says otherwise.
T=${ANDROID_TOOLS:-$HOME/Android}
NDK=$T/android-ndk-r30/toolchains/llvm/prebuilt/linux-x86_64/bin
export JAVA_HOME=$T/jdk PATH=$T/jdk/bin:$T/build-tools/android-37.0:$PATH
# Android 12 (API 31) and later.
# Linked through link/cc-order.sh (functions in link/functions.txt's order; the NDK's clang
# links with lld).
export CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)/link/cc-order.sh
export GLACIER_LINK_CC=$NDK/aarch64-linux-android31-clang GLACIER_LINK_NM=$NDK/llvm-nm GLACIER_LINK_LLD=1
export CC_aarch64_linux_android=$NDK/aarch64-linux-android31-clang CXX_aarch64_linux_android=$NDK/aarch64-linux-android31-clang++ AR_aarch64_linux_android=$NDK/llvm-ar
export ANDROID_JAR=$T/platforms/android-36/android.jar
