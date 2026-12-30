#!/usr/bin/env python3
"""Put desktop files on a PIFS card image: pifs.py card.img name=path ...   (the image must have been made by mkfs)"""
import struct, sys, zlib
def add(img, files):
    f = open(img, "r+b")
    def slot(s):
        f.seek(s * 512); d = bytearray(f.read(32768)); c = struct.unpack_from("<I", d, 24)[0]; d[24:28] = bytes(4)
        return (struct.unpack_from("<Q", d, 8)[0], s, d) if d[:8] == b"PIFS0001" and zlib.crc32(d) == c else (0, s, None)
    a, b = sorted([slot(8), slot(72)], key=lambda x: x[0]); seq, _, d = b; assert d, "no PIFS on this image"
    n, blocks = struct.unpack_from("<II", d, 16); ents = {}
    for i in range(n):
        e = d[64 + i * 96:160 + i * 96]; ents[bytes(e[:64]).split(b"\0")[0].decode()] = struct.unpack_from("<III", e, 64)
    at = max([s + -(-z // 4096) for s, z, _ in ents.values()] + [0])
    for name, data in files.items():
        f.seek((2048 + at * 8) * 512); f.write(data + bytes(-len(data) % 512)); ents[name] = (at, len(data), zlib.crc32(data)); at += -(-len(data) // 4096)
    assert at <= blocks and len(ents) <= 340
    o = bytearray(32768); o[:8] = b"PIFS0001"; struct.pack_into("<QII", o, 8, seq + 1, len(ents), blocks)
    for i, (name, e) in enumerate(ents.items()): o[64 + i * 96:64 + i * 96 + len(name)] = name.encode(); struct.pack_into("<III", o, 128 + i * 96, *e)
    struct.pack_into("<I", o, 24, zlib.crc32(o)); f.seek(a[1] * 512); f.write(o); f.close()
if __name__ == "__main__": add(sys.argv[1], {k: open(v, "rb").read() for k, v in (x.split("=", 1) for x in sys.argv[2:])})
