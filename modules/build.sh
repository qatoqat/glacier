#!/bin/sh
# Compiles glacier's modules (SWFs it loads over the game, see src/modules.rs) with asc-rs, as
# launcher/build.sh does the launcher and UI. A test build started with GLACIER_MODULES=<this
# folder> swaps a module in as its SWF changes: no Rust build.
set -eu
cd "$(dirname "$0")"
ruffle=${RUFFLE:-../../ruffle}
cargo build -q --release --manifest-path "$ruffle/Cargo.toml" -p asc_compiler --bin asc
target=$(cargo metadata -q --format-version 1 --no-deps --manifest-path "$ruffle/Cargo.toml" | sed 's/.*"target_directory":"\([^"]*\)".*/\1/')
globals=${PLAYERGLOBAL:-$(ls -t ../target/*/build/ruffle_core-*/out/playerglobal_import.abc 2>/dev/null | head -n1)}
[ -n "$globals" ] || { echo "run cargo build first (needs ruffle_core's playerglobal)" >&2; exit 1; }
# build <Class> <out.swf>
build() {
    "$target/release/asc" -AS3 -strict -import "$globals" -swf "$1,760,480,30" "$1.as"
    mv "$1.swf" "$2"
    rm -f "$1.abc"
    echo "$2: $(wc -c < "$2") bytes"
}
build SideBar side_bar.swf
