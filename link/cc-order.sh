#!/bin/sh
# Linker wrapper (set in .cargo/config.toml): links as `cc` would, but first places the functions
# listed in link/hot-functions.txt together at the start of .text (lld --symbol-ordering-file).
#
# Why: the kernel maps a file's page-cache folios whole (64-128 KB) on a code fault, so one hot
# function in a folio of cold code keeps the whole folio resident. Without ordering, the code that
# runs every frame in a room is spread over almost all of the 17 MB .text, and ~9-11 MB of it stays
# resident even though media_cache::release_code drops clean code pages every 20 s.
#
# The list holds demangled names (no crate hashes or .llvm suffixes, so it survives rebuilds with
# other features or dependency versions); here they are resolved to the mangled symbols of the
# objects being linked. Anything unexpected (no lld, no nm, no list) links without ordering.
# Regenerate the list with link/hot-functions.py (see there).
dir=$(dirname "$0")
list=$dir/hot-functions.txt
cc=${GLACIER_LINK_CC:-cc}

case " $* " in *" -fuse-ld=lld "*) ;; *) exec $cc "$@" ;; esac
# Release links only (debug and test builds have hundreds of objects to scan and no use for it).
case " $* " in *"/release/deps/"*) ;; *) exec $cc "$@" ;; esac
[ -r "$list" ] && command -v nm >/dev/null 2>&1 || exec $cc "$@"

objs=
for a in "$@"; do
  case "$a" in *.o | *.rlib | *.a) [ -f "$a" ] && objs="$objs $a" ;; esac
done
[ -n "$objs" ] || exec $cc "$@"

tmp=$(mktemp -d "${TMPDIR:-/tmp}/glacier-order.XXXXXX") || exec $cc "$@"
trap 'rm -rf "$tmp"' EXIT
# shellcheck disable=SC2086 # word splitting of the object list is intended (rustc's temp paths have no spaces)
# nm fails on archive members it can't read (an rlib's metadata), so its status is ignored: both
# listings skip the same members and stay line-aligned.
nm -p --defined-only $objs 2>/dev/null > "$tmp/m"
nm -p -C --defined-only $objs 2>/dev/null > "$tmp/d"
[ -s "$tmp/m" ] && paste "$tmp/m" "$tmp/d" | awk -F'\t' -v list="$list" '
    BEGIN { while ((getline l < list) > 0) if (l != "" && l !~ /^#/ && !(l in rank)) rank[l] = ++n }
    {
      # "ADDR TYPE NAME<TAB>ADDR TYPE DEMANGLED": function symbols only.
      i = index($1, " "); rest = substr($1, i + 1); t = substr(rest, 1, 1)
      if (t != "t" && t != "T" && t != "W" && t != "w") next
      j = index($2, " "); dem = substr($2, j + 1); dem = substr(dem, index(dem, " ") + 1)
      if (dem in rank) print rank[dem] "\t" substr(rest, 3)
    }' | sort -n -s -k1,1 | cut -f2 > "$tmp/order" || { rm -rf "$tmp"; exec $cc "$@"; }

if [ -s "$tmp/order" ]; then
  $cc "$@" -Wl,--symbol-ordering-file="$tmp/order" -Wl,--no-warn-symbol-ordering
else
  $cc "$@"
fi
