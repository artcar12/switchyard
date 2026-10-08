#!/usr/bin/env python3
"""Crop a PNG in place to its top-right corner (stdlib only; GNOME screenshots are 8-bit RGB/RGBA).
Used by shots.sh for the tray shot: keeps the top bar's right end and the menu under it, drops the
rest of the screen (terminal prompt, other windows).

  scripts/crop_png.py FILE [--width-frac 0.45] [--height-frac 0.5]
  scripts/crop_png.py FILE --box X,Y,W,H     any rectangle (e.g. a window and its popup menu)
"""
import argparse
import struct
import zlib


def chunks(data):
    i = 8
    while i < len(data):
        n, = struct.unpack(">I", data[i:i + 4])
        yield data[i + 4:i + 8], data[i + 8:i + 8 + n]
        i += 12 + n


def unfilter(raw, w, h, bpp):
    stride = w * bpp
    rows, prev, i = [], bytearray(stride), 0
    for _ in range(h):
        f, line = raw[i], bytearray(raw[i + 1:i + 1 + stride])
        i += 1 + stride
        for x in range(stride):
            a = line[x - bpp] if x >= bpp else 0
            b = prev[x]
            c = prev[x - bpp] if x >= bpp else 0
            if f == 1:
                line[x] = (line[x] + a) & 255
            elif f == 2:
                line[x] = (line[x] + b) & 255
            elif f == 3:
                line[x] = (line[x] + (a + b) // 2) & 255
            elif f == 4:
                p = a + b - c
                pa, pb, pc = abs(p - a), abs(p - b), abs(p - c)
                line[x] = (line[x] + (a if pa <= pb and pa <= pc else b if pb <= pc else c)) & 255
        rows.append(line)
        prev = line
    return rows


def chunk(tag, body):
    return struct.pack(">I", len(body)) + tag + body + struct.pack(">I", zlib.crc32(tag + body) & 0xFFFFFFFF)


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("file")
    ap.add_argument("--width-frac", type=float, default=0.45)
    ap.add_argument("--height-frac", type=float, default=0.5)
    ap.add_argument("--box", help="X,Y,W,H in pixels instead of the top-right corner")
    a = ap.parse_args()
    data = open(a.file, "rb").read()
    ihdr, idat = None, b""
    for tag, body in chunks(data):
        if tag == b"IHDR":
            ihdr = body
        elif tag == b"IDAT":
            idat += body
    w, h, depth, ctype, _, _, interlace = struct.unpack(">IIBBBBB", ihdr)
    if depth != 8 or ctype not in (2, 6) or interlace:
        raise SystemExit(f"unsupported PNG (depth {depth}, type {ctype}, interlace {interlace}); crop it by hand")
    bpp = 3 if ctype == 2 else 4
    rows = unfilter(zlib.decompress(idat), w, h, bpp)
    if a.box:
        x0, y0, cw, ch = (int(v) for v in a.box.split(","))
        if not (0 <= x0 < w and 0 <= y0 < h and cw > 0 and ch > 0):
            raise SystemExit(f"box {a.box} is outside the {w}x{h} image")
        cw, ch = min(cw, w - x0), min(ch, h - y0)
    else:
        cw, ch = int(w * a.width_frac), int(h * a.height_frac)
        x0, y0 = w - cw, 0
    raw = b"".join(b"\0" + bytes(r[x0 * bpp:(x0 + cw) * bpp]) for r in rows[y0:y0 + ch])
    out = (b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", cw, ch, 8, ctype, 0, 0, 0))
           + chunk(b"IDAT", zlib.compress(raw, 6)) + chunk(b"IEND", b""))
    open(a.file, "wb").write(out)
    print(f"cropped {a.file} to {cw}x{ch} at {x0},{y0} of {w}x{h}")


if __name__ == "__main__":
    main()
