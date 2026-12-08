#!/bin/bash
# build.sh [cargo options]: builds OUT/glacier.apk (OUT: the cargo target folder's apk folder).
set -e
cd "$(dirname "$0")"; . ./env.sh
export CARGO_TARGET_DIR=${CARGO_TARGET_DIR:-$PWD/../target-android}
OUT=$CARGO_TARGET_DIR/apk; KEY=${GLACIER_KEY:-$T/glacier.keystore}
cargo build --release --target aarch64-linux-android "$@"
mkdir -p $OUT/classes $OUT/lib/arm64-v8a
"$NDK/llvm-strip" -o $OUT/lib/arm64-v8a/libglacier.so $CARGO_TARGET_DIR/aarch64-linux-android/release/libglacier.so
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -n1)
# Builds that are no release say when they were made.
[ -n "${GLACIER_RELEASE:-}" ] || version="$version ($(date +%y%m%d%H%M%S))"
aapt2 compile --dir res -o $OUT/res.zip
aapt2 link -o $OUT/raw.apk -I $ANDROID_JAR --manifest AndroidManifest.xml --version-code $(date +%s) --version-name "$version" $OUT/res.zip
javac -nowarn --release 17 -cp $ANDROID_JAR -d $OUT/classes $(find java -name '*.java')
d8 --release --min-api 31 --lib $ANDROID_JAR --output $OUT $(find $OUT/classes -name '*.class')
# The library is stored uncompressed: the system maps it straight from the package.
(cd $OUT && python3 -I -c "
import zipfile
with zipfile.ZipFile('raw.apk', 'a') as apk:
    apk.write('classes.dex', compress_type=zipfile.ZIP_DEFLATED)
    apk.write('lib/arm64-v8a/libglacier.so', compress_type=zipfile.ZIP_STORED)")
zipalign -f -P 16 4 $OUT/raw.apk $OUT/glacier.apk
# A key of this computer's own, made once: updates must be signed with the same one.
[ -f "$KEY" ] || keytool -genkeypair -keystore "$KEY" -storepass glacier -alias glacier -keyalg EC -groupname secp256r1 -validity 10000 -dname CN=glacier 2>/dev/null
apksigner sign --ks "$KEY" --ks-pass pass:glacier --ks-key-alias glacier $OUT/glacier.apk
ls -l $OUT/glacier.apk
