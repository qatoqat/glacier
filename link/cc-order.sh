#!/bin/sh
# Linker wrapper (set in .cargo/config.toml, and for Android through android/cc-order.sh): links as `cc`
# would, but first places the functions of link/functions.txt together at the start of .text, in
# its order (lld --symbol-ordering-file).
#
# Why: the kernel maps a file's page-cache folios whole (64-128 KB) on a code fault, so one hot
# function in a folio of cold code keeps the whole folio resident. Unordered, the code a room runs
# lies all over the 17 MB of .text.
#
# The list holds mangled (v0) names without the crates' hashes (`Cs<hash>_`) or `.llvm.` suffixes,
# so it survives rebuilds with other features or dependency versions; here they are matched to the
# symbols of the objects being linked. Anything unexpected (no lld, no nm, no list) links without
# ordering. Making the list again: link/README.md.
dir=$(dirname "$0")
list=$dir/functions.txt
cc=${GLACIER_LINK_CC:-cc}
nm=${GLACIER_LINK_NM:-nm}

# lld: rustc asks for it on x86-64 Linux; the NDK's clang uses it without being asked
# (GLACIER_LINK_LLD=1, android/cc-order.sh).
case " $* " in *" -fuse-ld=lld "*) ;; *) [ "${GLACIER_LINK_LLD:-}" = 1 ] || exec $cc "$@" ;; esac
# Release links only (debug and test builds have hundreds of objects to scan and no use for it).
# Cargo's objects are in target/[TRIPLE/]release/deps or, since its build-dir layout,
# target/[TRIPLE/]release/build/CRATE/HASH/out.
case " $* " in *"/release/"*) ;; *) exec $cc "$@" ;; esac
[ -r "$list" ] && command -v "$nm" >/dev/null 2>&1 || exec $cc "$@"

tmp=$(mktemp -d "${TMPDIR:-/tmp}/glacier-order.XXXXXX") || exec $cc "$@"
trap 'rm -rf "$tmp"' EXIT
for a in "$@"; do
  case $a in *.o | *.rlib | *.a) [ -f "$a" ] && printf '%s\0' "$a" ;; esac
done | xargs -0 -r "$nm" --defined-only -j 2>/dev/null | awk -v list="$list" '
    BEGIN { while ((getline l < list) > 0) rank[l] = ++n }
    /^[_A-Za-z]/ {
      name = $0
      gsub(/Cs[0-9A-Za-z]+_/, "C", name)
      sub(/\.llvm\.[0-9]+$/, "", name)
      if (name in rank && !seen[$0]++) print rank[name] "\t" $0
    }' | sort -n -s -k1,1 | cut -f2 > "$tmp/order"

if [ -s "$tmp/order" ]; then
  $cc "$@" -Wl,--symbol-ordering-file="$tmp/order" -Wl,--no-warn-symbol-ordering
else
  $cc "$@"
fi
