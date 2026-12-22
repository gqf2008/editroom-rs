#!/usr/bin/env python3
"""Pixel measurements on 2400x1602 window screenshots (1200x801 points).
Usage: pix.py vboundary IMG | cliptop IMG | cropborders IMG | pdiff A B"""
import sys
from PIL import Image


def load(path):
    im = Image.open(path).convert("RGB")
    return im.resize((1200, 801), Image.BOX)


def vboundary(path):
    im = load(path)
    for x in range(220, 400):
        c = im.getpixel((x, 300))
        if 26 <= c[0] <= 32 and abs(c[0] - c[1]) < 2 and abs(c[0] - c[2]) < 2:
            return x
    return None


def cliptop(path):
    im = load(path)
    for y in range(520, 760):
        sat = sum(1 for x in range(200, 900, 7) if (lambda c: max(c) - min(c) > 60)(im.getpixel((x, y))))
        if sat > 30:
            return y
    return None


def cropborders(path):
    im = load(path)
    cols = [x for x in range(130, 485)
            if sum(1 for y in range(245, 435)
                   if (lambda c: min(c) > 140 and max(c) - min(c) < 80)(im.getpixel((x, y)))) > 80]
    return cols


def pdiff(a, b):
    ia, ib = load(a), load(b)
    tot = n = 0
    for y in range(320, 430, 2):
        for x in range(890, 1190, 2):
            ca, cb = ia.getpixel((x, y)), ib.getpixel((x, y))
            tot += sum(abs(ca[i] - cb[i]) for i in range(3))
            n += 3
    return tot / n


def ldiff(a, b):
    ia, ib = load(a), load(b)
    tot = n = 0
    for y in range(90, 330, 2):
        for x in range(0, 252, 2):
            ca, cb = ia.getpixel((x, y)), ib.getpixel((x, y))
            tot += sum(abs(ca[i] - cb[i]) for i in range(3))
            n += 3
    return tot / n


if __name__ == "__main__":
    cmd = sys.argv[1]
    if cmd == "vboundary":
        print(vboundary(sys.argv[2]))
    elif cmd == "cliptop":
        print(cliptop(sys.argv[2]))
    elif cmd == "cropborders":
        print(" ".join(str(c) for c in cropborders(sys.argv[2])))
    elif cmd == "pdiff":
        print(round(pdiff(sys.argv[2], sys.argv[3]), 3))
    elif cmd == "ldiff":
        print(round(ldiff(sys.argv[2], sys.argv[3]), 3))
