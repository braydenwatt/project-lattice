"""Catalog material IDs across a local BlueMap PRBM export."""
import argparse
import gzip
import json
import struct
from pathlib import Path


def materials(path):
    with gzip.open(path, "rb") as source:
        data = source.read()
    if data[0] != 1 or data[1] & 0x20:
        raise ValueError(f"Unsupported PRBM: {path}")
    vertices = int.from_bytes(data[2:5], "little")
    indices = int.from_bytes(data[5:8], "little")
    widths = {b"position": 12, b"normal": 3, b"color": 3, b"uv": 8,
              b"ao": 1, b"blocklight": 1, b"sunlight": 1}
    offset = 8
    for _ in range(data[1] & 31):
        end = data.index(0, offset)
        offset = ((end + 5) & ~3) + vertices * widths[data[offset:end]]
    offset = ((offset + 3) & ~3) + indices * (4 if data[1] & 0x40 else 2)
    offset = (offset + 3) & ~3
    while (material := struct.unpack_from("<I", data, offset)[0]) != 0xffffffff:
        yield material
        offset += 12


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("export", type=Path)
    args = parser.parse_args()
    ids = sorted({i for path in (args.export / "tiles/0").rglob("*.prbm.gz") for i in materials(path)})
    (args.export / "terrain-materials.json").write_text(json.dumps(ids) + "\n")
    print(f"{len(ids)} materials")
