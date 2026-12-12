#!/bin/sh
# release/build.sh [linux] [android] [windows]: builds them into release/out, in a container (podman)
# with this machine's Rust, Android tools and downloaded crates under neutral paths: what it makes
# names no folder of this computer. Ubuntu 22.04, so that the Linux build runs on newer systems too.
set -eu
here=$(cd "$(dirname "$0")/.." && pwd)
seaweed=$(cd "$here/../seaweed-merged" && pwd -P)
# ANGLE's libEGL.dll, libGLESv2.dll and LICENSE-ANGLE.txt for the Windows zip (OpenGL ES over
# Direct3D 11): seaweed's tools/release/angle.cmd builds them on Windows, its release workflow's
# `angle-x64` artifact has them. Without them Glacier on Windows draws on the CPU.
angle=${ANGLE_DIR:-$here/release/angle}
tools=${ANDROID_TOOLS:-$HOME/Android}
version=$(sed -n 's/^version = "\(.*\)"/\1/p' "$here/Cargo.toml" | head -n1)
out=$here/release/out
mkdir -p "$out"
podman build -q -t glacier-build - <<'END' >/dev/null
FROM docker.io/library/ubuntu:22.04
RUN apt-get update && apt-get install -y --no-install-recommends gcc g++ make cmake perl pkg-config libasound2-dev libssl-dev ca-certificates git python3 zip g++-mingw-w64-x86-64
END
run() {
  podman run --rm --security-opt label=disable --cpus="${CORES:-3}" \
    -v "$(rustc --print sysroot)":/rust:ro -v "${CARGO_HOME:-$HOME/.cargo}/registry":/cargo/registry:O -v "${CARGO_HOME:-$HOME/.cargo}/git":/cargo/git:O \
    -v "$here":/src/glacier:ro -v "$seaweed":/src/seaweed-merged:ro -v "$angle":/angle:ro -v "$tools":/android:ro -v "$out":/out -v glacier-target:/target \
    -e HOME=/tmp -e CARGO_HOME=/cargo -e CARGO_TARGET_DIR=/target -e CARGO_BUILD_JOBS="${CORES:-3}" -e VERSION="$version" -e GLACIER_RELEASE=1 \
    -e CARGO_PROFILE_RELEASE_DEBUG=0 -e CARGO_PROFILE_RELEASE_STRIP=symbols \
    -e PATH=/rust/bin:/usr/bin:/bin -w /src/glacier glacier-build nice sh -euc "$1"
}
# notices SYSTEM FILE
notices='notices() { (cd web && cargo run -q --locked -- licenses "$1" "$2"); }; '

for system in "${@:-linux}"; do case $system in
linux)
  run "$notices"'
    cargo build --release --locked
    root=/tmp/deb; lib=$root/usr/lib/glacier; doc=$root/usr/share/doc/glacier
    install -D -m 755 -t $lib /target/release/glacier /target/release/glacier-captcha
    mkdir -p $root/usr/bin $doc; ln -s ../lib/glacier/glacier $root/usr/bin/glacier
    install -D -m 644 release/glacier.desktop $root/usr/share/applications/glacier.desktop
    install -D -m 644 assets/default-server-icon.png $root/usr/share/icons/hicolor/64x64/apps/glacier.png
    notices linux $doc/copyright
    tar czf /out/glacier-$VERSION-linux-files.tar.gz --owner=0 --group=0 -C $root usr
    mkdir $root/DEBIAN
    cat > $root/DEBIAN/control <<END
Package: glacier
Version: $VERSION
Architecture: amd64
Maintainer: Qatoqat <39856402+qatoqat@users.noreply.github.com>
Section: games
Priority: optional
Homepage: https://github.com/qatoqat/glacier
Installed-Size: $(du -sk $root/usr | cut -f1)
Depends: libc6 (>= 2.35), libssl3t64 | libssl3, libasound2t64 | libasound2 (>= 1.2), libgcc-s1
Recommends: mesa-vulkan-drivers | libgl1, libsecret-tools
Description: Club Penguin private-server client
 Plays Flash Club Penguin servers natively, without Flash Player.
 Unofficial: not affiliated with any organizations. Contains no game files.
END
    dpkg-deb --root-owner-group --build $root /out/glacier-debian-ubuntu.deb
    objdump -T /target/release/glacier | grep -o "GLIBC_[0-9.]*" | sort -Vu | tail -1; objdump -p /target/release/glacier | grep NEEDED'
  # The same files as an Arch package, in Arch: a package tells what its builder had installed.
  podman run --rm --security-opt label=disable -v "$here/release":/release:ro -v "$out":/out -e VERSION="$version" docker.io/library/archlinux:base-devel sh -euc '
    useradd builder; mkdir /build; cp /release/PKGBUILD /build/; cp "/out/glacier-$VERSION-linux-files.tar.gz" /build/; chown -R builder /build
    cd /build; su builder -c "PACKAGER=\"Qatoqat <39856402+qatoqat@users.noreply.github.com>\" VERSION=$VERSION makepkg --nodeps --skipinteg"; cp ./*.pkg.tar.zst /out/glacier-arch.pkg.tar.zst'
  rm "$out/glacier-$version-linux-files.tar.gz"
  ;;
android)
  run "$notices"'
    ANDROID_TOOLS=/android GLACIER_KEY=/android/glacier.keystore CFLAGS_aarch64_linux_android="-g0" android/build.sh --locked
    cp /target/apk/glacier.apk /out/glacier-android.apk
    notices android /out/glacier-android-licenses.txt'
  ;;
windows)
  run "$notices"'
    cargo build --release --locked --target x86_64-pc-windows-gnu
    d=/tmp/Glacier; mkdir $d; cp /target/x86_64-pc-windows-gnu/release/glacier.exe /target/x86_64-pc-windows-gnu/release/glacier-captcha.exe $d/
    if [ -f /angle/libEGL.dll ]; then cp /angle/libEGL.dll /angle/libGLESv2.dll /angle/LICENSE-ANGLE.txt $d/
    else echo "no ANGLE in ANGLE_DIR: the Windows zip draws on the CPU only" >&2; fi
    notices windows $d/licenses.txt
    (cd /tmp && rm -f /out/glacier-windows.zip && zip -qr /out/glacier-windows.zip Glacier)
    x86_64-w64-mingw32-objdump -p $d/glacier.exe | grep "DLL Name"'
  ;;
esac; done
ls -l "$out"
