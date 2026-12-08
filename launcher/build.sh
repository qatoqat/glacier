#!/bin/sh
# Compiles the launcher and in-game UI SWFs with asc-rs, the Rust port of the ASC compiler in
# Ruffle's tree (tools/asc_rs), against Ruffle's own playerglobal (from the cargo build).
# No Java needed. RUFFLE overrides the Ruffle checkout (default: ../ruffle next to glacier),
# PLAYERGLOBAL the playerglobal_import.abc to compile against.
set -eu
cd "$(dirname "$0")"
ruffle=${RUFFLE:-../../ruffle}
cargo build -q --release --manifest-path "$ruffle/Cargo.toml" -p asc_compiler --bin asc
target=$(cargo metadata -q --format-version 1 --no-deps --manifest-path "$ruffle/Cargo.toml" | sed 's/.*"target_directory":"\([^"]*\)".*/\1/')
asc="$target/release/asc"
globals=${PLAYERGLOBAL:-$(ls -t ../target/*/build/ruffle_core-*/out/playerglobal_import.abc 2>/dev/null | head -n1)}
[ -n "$globals" ] || { echo "run cargo build first (needs ruffle_core's playerglobal)" >&2; exit 1; }
# build <class> <width> <height> <out.swf> [more .as files the class uses]
build() {
    class=$1 width=$2 height=$3 out=$4
    shift 4
    includes=""
    for f in "$@"; do includes="$includes -in $f"; done
    # shellcheck disable=SC2086
    "$asc" -AS3 -strict -import "$globals" $includes -swf "$class,$width,$height,30" "$class.as"
    mv "$class.swf" "$out"
    rm -f "$class.abc"
    echo "$out: $(wc -c < "$out") bytes"
}
build Launcher 950 600 launcher.swf AddServerForm.as LoadingCover.as
build Ui 760 480 ui.swf Pieces.as Frames.as Console.as Buddies.as BuddyPanel.as Slider.as Search.as SettingsTabs.as Level.as PopupMenu.as InputLock.as BestTip.as FriendImages.as Notice.as
