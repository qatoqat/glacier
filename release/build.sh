#!/bin/sh
# release/build.sh [linux] [android] [windows]: builds Glacier on seaweed into release/out, in a container
# (podman) with this machine's Rust, Android tools and downloaded crates under neutral paths: what it
# makes names no folder of this computer. Ubuntu 22.04, so that the Linux build runs on newer systems too.
# Its files are named glacier-seaweed-*, to sit on the same release as Glacier on Ruffle's glacier-*, and
# it installs beside that: package glacier-seaweed, program /usr/bin/glacier-seaweed.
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
case " ${*:-linux} " in *" windows "*)
  [ -f "$angle/libEGL.dll" ] && [ -f "$angle/libGLESv2.dll" ] && [ -f "$angle/LICENSE-ANGLE.txt" ] || {
    echo "no ANGLE in $angle (set ANGLE_DIR): the Windows zip would draw on the CPU only" >&2; exit 1; }
esac
podman build -q -t glacier-build - <<'END' >/dev/null
FROM docker.io/library/ubuntu:22.04
RUN apt-get update && apt-get install -y --no-install-recommends gcc g++ make cmake perl pkg-config libasound2-dev libssl-dev ca-certificates git python3 zip g++-mingw-w64-x86-64 libclang-dev
END
# The crate caches are lent to the container unchanged (an overlay), where this system can.
cache=O; grep -qw overlay /proc/filesystems || modprobe -n overlay 2>/dev/null || cache=rw
# run SCRIPT: runs it in the container; ANGLE's folder is lent to it where there is one. A target
# volume of its own: Ruffle Glacier's release/build.sh builds the same crate names in glacier-target.
run() {
  script=$1; shift
  if [ -d "$angle" ]; then set -- "$@" -v "$angle":/angle:ro; fi
  podman run --rm --security-opt label=disable --cpus="${CORES:-3}" \
    -v "$(rustc --print sysroot)":/rust:ro -v "${CARGO_HOME:-$HOME/.cargo}/registry":/cargo/registry:$cache -v "${CARGO_HOME:-$HOME/.cargo}/git":/cargo/git:$cache \
    -v "$here":/src/glacier:ro -v "$seaweed":/src/seaweed-merged:ro -v "$tools":/android:ro -v "$out":/out -v glacier-seaweed-target:/target \
    "$@" \
    -e HOME=/tmp -e CARGO_HOME=/cargo -e CARGO_TARGET_DIR=/target -e CARGO_BUILD_JOBS="${CORES:-3}" -e VERSION="$version" -e GLACIER_RELEASE=1 -e GLACIER_BUILT="$(date +%s)" \
    -e CARGO_PROFILE_RELEASE_DEBUG=0 -e CARGO_PROFILE_RELEASE_STRIP=symbols \
    -e PATH=/rust/bin:/usr/bin:/bin -w /src/glacier glacier-build nice sh -euc "$script"
}
# notices SYSTEM FILE
notices='notices() { (cd web && cargo run -q --locked -- licenses "$1" "$2"); }; '

for system in "${@:-linux}"; do case $system in
linux)
  run "$notices"'
    cargo build --release --locked
    root=/tmp/deb; doc=$root/usr/share/doc/glacier-seaweed
    # The program and its captcha helper side by side in /usr/bin: it finds the helper next to itself,
    # by its own name (glacier-seaweed-captcha).
    install -D -m 755 /target/release/glacier $root/usr/bin/glacier-seaweed
    install -D -m 755 /target/release/glacier-captcha $root/usr/bin/glacier-seaweed-captcha
    mkdir -p $doc
    install -D -m 644 release/glacier-seaweed.desktop $root/usr/share/applications/glacier-seaweed.desktop
    install -D -m 644 assets/default-server-icon.png $root/usr/share/icons/hicolor/64x64/apps/glacier-seaweed.png
    notices linux $doc/copyright
    tar czf /out/glacier-seaweed-$VERSION-linux-files.tar.gz --owner=0 --group=0 -C $root usr
    mkdir $root/DEBIAN
    cat > $root/DEBIAN/control <<END
Package: glacier-seaweed
Version: $VERSION
Architecture: amd64
Maintainer: Qatoqat <39856402+qatoqat@users.noreply.github.com>
Section: games
Priority: optional
Homepage: https://github.com/qatoqat/glacier
Installed-Size: $(du -sk $root/usr | cut -f1)
Depends: libc6 (>= 2.35), libssl3t64 | libssl3, libasound2t64 | libasound2 (>= 1.2), libgcc-s1
Recommends: mesa-vulkan-drivers, libegl1, libgles2, libsecret-tools
Description: Club Penguin private-server client on seaweed
 Plays Flash Club Penguin servers natively, without Flash Player, on the seaweed
 SWF engine. Installs beside Glacier on Ruffle (package glacier).
 Unofficial: not affiliated with any organizations. Contains no game files.
END
    dpkg-deb --root-owner-group --build $root /out/glacier-seaweed-debian-ubuntu.deb
    objdump -T /target/release/glacier | grep -o "GLIBC_[0-9.]*" | sort -Vu | tail -1; objdump -p /target/release/glacier | grep NEEDED'
  # The same files as an Arch package, in Arch: a package tells what its builder had installed.
  podman run --rm --security-opt label=disable -v "$here/release":/release:ro -v "$out":/out -e VERSION="$version" docker.io/library/archlinux:base-devel sh -euc '
    useradd builder; mkdir /build; cp /release/PKGBUILD /build/; cp "/out/glacier-seaweed-$VERSION-linux-files.tar.gz" /build/; chown -R builder /build
    cd /build; su builder -c "PACKAGER=\"Qatoqat <39856402+qatoqat@users.noreply.github.com>\" VERSION=$VERSION makepkg --nodeps --skipinteg"; cp ./*.pkg.tar.zst /out/glacier-seaweed-arch.pkg.tar.zst'
  rm "$out/glacier-seaweed-$version-linux-files.tar.gz"
  ;;
android)
  run "$notices"'
    ANDROID_TOOLS=/android GLACIER_KEY=/android/glacier.keystore CFLAGS_aarch64_linux_android="-g0" android/build.sh --locked
    cp /target/apk/glacier-seaweed.apk /out/glacier-seaweed-android.apk
    notices android /out/glacier-seaweed-android-licenses.txt'
  ;;
windows)
  run "$notices"'
    cargo build --release --locked --target x86_64-pc-windows-gnu
    d="/tmp/Glacier Seaweed"; mkdir "$d"; cp /target/x86_64-pc-windows-gnu/release/glacier.exe /target/x86_64-pc-windows-gnu/release/glacier-captcha.exe "$d"/
    cp /angle/libEGL.dll /angle/libGLESv2.dll /angle/LICENSE-ANGLE.txt "$d"/
    notices windows "$d/licenses.txt"
    (cd /tmp && rm -f /out/glacier-seaweed-windows.zip && zip -qr /out/glacier-seaweed-windows.zip "Glacier Seaweed")
    x86_64-w64-mingw32-objdump -p "$d/glacier.exe" | grep "DLL Name"'
  ;;
esac; done
ls -l "$out"
