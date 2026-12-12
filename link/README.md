# link

`cc-order.sh` links release builds with the functions of `functions.txt` first, in its order:
the code a room runs then lies in few pages (see the script).

`functions.txt` is made with seaweed's `tools/order` (trace.py, merge.py): first the functions a
desktop Glacier ran, in the order of their first call, from start to Town and three rooms on an
offline server; then seaweed's own list (tools/order/functions.txt), for the engine's code that
run did not reach. Android uses the same list: its Rust names are the same where the code is.

## Making the list again

With a release build of Glacier at `B` and seaweed at `S`:

```sh
# Glacier starts itself again to set GLIBC_TUNABLES; set it first, or the trace ends there.
GLIBC_TUNABLES=glibc.malloc.mmap_threshold=65536:glibc.malloc.arena_max=2 \
    python3 -I $S/tools/order/trace.py -o glacier.trace $B
# ... log in, go to Town and a few rooms, quit (Glacier must exit for the trace to be written)
python3 -I $S/tools/order/merge.py glacier.trace -- -- $S/tools/order/functions.txt > link/functions.txt
```

Check a build: seaweed's check.py reads the list beside it, so copy both to a scratch folder:
`cp $S/tools/order/check.py link/functions.txt /tmp/o/ && python3 -I /tmp/o/check.py BINARY`.
It reports how many listed functions the program has (about 80% on the desktop, 55% on Android:
the seaweed part holds functions of seaweed's own programs) and how many of those lie at the start
of its code: 99-100% when the order took, about 20% when it did not.
