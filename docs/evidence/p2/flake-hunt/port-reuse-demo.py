#!/usr/bin/env python3
"""Does the kernel hand a just-released ephemeral port to the next
`bind(127.0.0.1:0)`? This is the mechanism behind the provider-check flake:
the test dropped its listener and asserted the port was closed, while other
tests in the same binary were binding `127.0.0.1:0` at the same time.

Usage: python3 -I port-reuse-demo.py [rounds]
Prints the ephemeral port range (macOS sysctl), then for N rounds binds a
listener, releases it, and binds a fresh one right away, counting how often
the fresh bind received the released port.
"""
import socket
import subprocess
import sys

rounds = int(sys.argv[1]) if len(sys.argv) > 1 else 2000
try:
    rng = subprocess.run(
        ["sysctl", "-n", "net.inet.ip.portrange.first", "net.inet.ip.portrange.last"],
        capture_output=True, text=True, check=True).stdout.split()
    print(f"ephemeral range: {rng[0]}..{rng[1]}")
except Exception as exc:  # not macOS
    print(f"ephemeral range: unknown ({exc})")

reused = 0
first_examples = []
for i in range(rounds):
    a = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
    a.bind(("127.0.0.1", 0))
    port = a.getsockname()[1]
    a.close()  # released: nothing listens on `port` now
    b = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
    b.bind(("127.0.0.1", 0))
    got = b.getsockname()[1]
    b.close()
    if got == port:
        reused += 1
        if len(first_examples) < 5:
            first_examples.append((i, port))
print(f"rounds={rounds} released port handed to the very next bind(0): {reused} "
      f"({100.0 * reused / rounds:.2f}%) examples={first_examples}")
