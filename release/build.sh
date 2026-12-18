#!/bin/sh
# release/build.sh [linux] [android] [windows]: builds them into release/out, in a container (podman)
# with this machine's Rust, Android tools and downloaded crates under neutral paths: what it makes
# names no folder of this computer. Ubuntu 22.04, so that the Linux build runs on newer systems too.
set -eu
here=$(cd "$(dirname "$0")/.." && pwd)
ruffle=$(cd "$here/../ruffle" && pwd)
tools=${ANDROID_TOOLS:-$HOME/Android}
version=$(sed -n 's/^version = "\(.*\)"/\1/p' "$here/Cargo.toml" | head -n1)
out=$here/release/out
mkdir -p "$out"
podman build -q -t glacier-build - <<'END' >/dev/null
FROM docker.io/library/ubuntu:22.04
RUN apt-get update && apt-get install -y --no-install-recommends gcc g++ make cmake perl pkg-config libasound2-dev libssl-dev ca-certificates git python3 zip g++-mingw-w64-x86-64 libclang-dev
END
# The crate caches are lent to the container unchanged (an overlay), where this system can.
cache=O; grep -qw overlay /proc/filesystems || modprobe -n overlay 2>/dev/null || cache=rw
run() {
  podman run --rm --security-opt label=disable --cpus="${CORES:-3}" \
    -v "$(rustc --print sysroot)":/rust:ro -v "${CARGO_HOME:-$HOME/.cargo}/registry":/cargo/registry:$cache -v "${CARGO_HOME:-$HOME/.cargo}/git":/cargo/git:$cache \
    -v "$here":/src/glacier:ro -v "$ruffle":/src/ruffle:ro -v "$tools":/android:ro -v "$out":/out -v glacier-target:/target \
    -e HOME=/tmp -e CARGO_HOME=/cargo -e CARGO_TARGET_DIR=/target -e CARGO_BUILD_JOBS="${CORES:-3}" -e VERSION="$version" -e GLACIER_RELEASE=1 -e GLACIER_BUILT="$(date +%s)" \
    -e CARGO_PROFILE_RELEASE_DEBUG=0 -e CARGO_PROFILE_RELEASE_STRIP=symbols \
    -e PATH=/rust/bin:/usr/bin:/bin -w /src/glacier glacier-build nice sh -euc "$1"
}
# notices SYSTEM FILE
notices='notices() { (cd web && cargo run -q --locked -- licenses "$1" "$2"); }; '

for system in "${@:-linux}"; do case $system in
linux)
  run "$notices"'
    cargo build --release --locked
    root=/tmp/deb; doc=$root/usr/share/doc/glacier
    # The program and its captcha helper side by side in /usr/bin (glacier finds the helper next to itself).
    install -D -m 755 -t $root/usr/bin /target/release/glacier /target/release/glacier-captcha
    mkdir -p $doc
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
    notices windows $d/licenses.txt
    (cd /tmp && rm -f /out/glacier-windows.zip && zip -qr /out/glacier-windows.zip Glacier)
    x86_64-w64-mingw32-objdump -p $d/glacier.exe | grep "DLL Name"'
  ;;
esac; done
ls -l "$out"
