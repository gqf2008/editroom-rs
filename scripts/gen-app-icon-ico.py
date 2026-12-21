#!/usr/bin/env python3
"""Builds AppIcon.ico (Windows) from the bundled Editroom AppIcon PNGs.

    scripts/gen-app-icon-ico.py            # rewrite assets/app-icon/AppIcon.ico
    scripts/gen-app-icon-ico.py --check    # exit 1 if the committed .ico is stale

The .ico is a plain "Vista+" container: one ICONDIRENTRY per image, each image
payload the PNG file as-is (Windows supports PNG-compressed icon entries for
every size since Vista). Entries: 16, 32, 48, 64, 128 and 256 px.

Sources (all under crates/editroom-app/assets/app-icon/):
  16   AppIcon.appiconset/icon_16x16@1x.png
  32   AppIcon.appiconset/icon_32x32@1x.png
  48   icon_48x48.png            (derived from 256 px with sips, see README.md)
  64   AppIcon.appiconset/icon_32x32@2x.png
  128  AppIcon.appiconset/icon_128x128@1x.png
  256  AppIcon.appiconset/icon_256x256@1x.png

Zero dependencies, offline, deterministic: the output depends only on the PNG
bytes.
"""

from __future__ import annotations

import struct
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
ASSETS = ROOT / "crates/editroom-app/assets/app-icon"
OUT = ASSETS / "AppIcon.ico"

# (pixel size, source PNG relative to ASSETS); order is smallest first.
IMAGES = [
    (16, "AppIcon.appiconset/icon_16x16@1x.png"),
    (32, "AppIcon.appiconset/icon_32x32@1x.png"),
    (48, "icon_48x48.png"),
    (64, "AppIcon.appiconset/icon_32x32@2x.png"),
    (128, "AppIcon.appiconset/icon_128x128@1x.png"),
    (256, "AppIcon.appiconset/icon_256x256@1x.png"),
]


def png_size(data: bytes) -> tuple[int, int]:
    """Width/height from a PNG's IHDR chunk (signature + length + type + data)."""
    if len(data) < 24 or data[:8] != b"\x89PNG\r\n\x1a\n" or data[12:16] != b"IHDR":
        raise ValueError("not a PNG")
    return struct.unpack(">II", data[16:24])


def build() -> bytes:
    payloads: list[tuple[int, bytes]] = []
    for size, rel in IMAGES:
        data = (ASSETS / rel).read_bytes()
        width, height = png_size(data)
        if (width, height) != (size, size):
            raise ValueError(f"{rel}: expected {size}x{size}, got {width}x{height}")
        payloads.append((size, data))

    header = struct.pack("<HHH", 0, 1, len(payloads))  # reserved, type=1 (icon), count
    offset = len(header) + 16 * len(payloads)
    entries = b""
    blobs = b""
    for size, data in payloads:
        dim = 0 if size >= 256 else size  # 0 means 256 in ICONDIRENTRY
        entries += struct.pack("<BBBBHHII", dim, dim, 0, 0, 1, 32, len(data), offset)
        blobs += data
        offset += len(data)
    return header + entries + blobs


def main(argv: list[str]) -> int:
    ico = build()
    if "--check" in argv:
        if not OUT.exists() or OUT.read_bytes() != ico:
            print(f"{OUT.relative_to(ROOT)} is stale: run scripts/gen-app-icon-ico.py", file=sys.stderr)
            return 1
        print(f"{OUT.relative_to(ROOT)} is up to date ({len(ico)} bytes)")
        return 0
    OUT.write_bytes(ico)
    print(f"wrote {OUT.relative_to(ROOT)} ({len(ico)} bytes)")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
