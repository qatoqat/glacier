"""Sends control-socket commands to glacier (one per argument) and prints the answers.

Usage: python3 -I ctl.py SOCKET 'cmd one' 'cmd two' ...
"""
import socket
import sys

s = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
s.settimeout(120)
s.connect(sys.argv[1])
f = s.makefile("rw")
for cmd in sys.argv[2:]:
    f.write(cmd + "\n")
    f.flush()
    print(cmd, "=>", f.readline().strip())
