#!/usr/bin/env python3
"""Have the DWG reader, which also writes, make a DWG of a DXF for the try-out:
`dwg-of.py request IN.dxf REQUEST`, run the worker on REQUEST, `dwg-of.py reply REPLY OUT.dwg`.
The messages are those of `craft_dwg::worker`, protocol 2."""
import struct
import sys

what, read, write = sys.argv[1:]
with open(read, "rb") as f:
    data = f.read()
if what == "request":
    version = b"AC1032"
    data = struct.pack("<BBQQB", 2, 2, 1 << 30, 1 << 30, len(version)) + version + b"\0" + data
else:
    if data[:1] != b"\0":
        sys.exit(f"no DWG was written: {data[1:300]!r}")
    at = 5
    for _ in range(struct.unpack_from("<I", data, 1)[0]):
        at += 4 + struct.unpack_from("<I", data, at)[0]
    data = data[at + 8:]
with open(write, "wb") as f:
    f.write(data)
