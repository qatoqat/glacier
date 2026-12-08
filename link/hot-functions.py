#!/usr/bin/env python3
"""Regenerate link/hot-functions.txt (the code layout used by link/cc-order.sh).

Record the functions that run while the client sits in a room, with branch records (LBR) so that
short and rarely called functions are seen too, on a release build (any features):

    cat /proc/PID/maps > maps.txt
    perf record -b -e cycles:u -c 20011 -p PID -o perf.data -- sleep 40   # include a GC (devtools `gc`)
    python3 link/hot-functions.py BIN maps.txt perf.data [more.data...] [-- BIN2 maps2.txt ...] > link/hot-functions.txt

Several recordings (of different builds) separated by `--` are summed.

Every function hit by a sample or a branch record is listed, hottest first, by demangled name.
Coverage check: after the switch, the resident pages of the binary's code mapping (smaps/pagemap)
should sit at the start of .text; folios touched further on are code the profile missed.
"""
import bisect
import collections
import os
import subprocess
import sys


def main():
    hits = collections.Counter()
    args = sys.argv[1:]
    while args:
        group = args[:args.index('--')] if '--' in args else args
        args = args[len(group) + 1:]
        record(group[0], group[1], group[2:], hits)
    print('# Functions that run in a room at rest, hottest first (link/hot-functions.py; used by link/cc-order.sh).')
    for name, _ in hits.most_common():
        print(name)


def record(binp, mapsf, datas, hits):
    path = os.path.realpath(binp)
    base = None
    for line in open(mapsf):
        p = line.split()
        if len(p) >= 6 and p[5] == path and int(p[2], 16) == 0:
            base = int(p[0].split('-')[0], 16)
            break
    if base is None:
        sys.exit(f'{binp} is not mapped in {mapsf}')
    nm = lambda *a: subprocess.run(['nm', '-p', '-S', '--defined-only', *a, binp], capture_output=True,
                                   text=True, check=True).stdout.splitlines()
    syms = []
    for m, d in zip(nm(), nm('-C')):
        p = m.split(' ', 3)
        if len(p) == 4 and p[2] in 'tTwW':
            syms.append((int(p[0], 16), int(p[1], 16), d.split(' ', 3)[3]))
    syms.sort()
    starts = [s[0] for s in syms]

    def add(addr, w):
        v = addr - base
        i = bisect.bisect_right(starts, v) - 1
        if i >= 0 and v < syms[i][0] + max(syms[i][1], 1):
            hits[syms[i][2]] += w

    for data in datas:
        pr = subprocess.Popen(['perf', 'script', '-i', data, '-F', 'ip,brstack'], stdout=subprocess.PIPE,
                              stderr=subprocess.DEVNULL, text=True)
        for line in pr.stdout:
            p = line.split()
            if not p:
                continue
            try:
                add(int(p[0], 16), 1.0)
            except ValueError:
                pass
            for b in p[1:]:
                for x in b.split('/')[:2]:
                    try:
                        add(int(x, 16), 0.001)
                    except ValueError:
                        pass


main()
