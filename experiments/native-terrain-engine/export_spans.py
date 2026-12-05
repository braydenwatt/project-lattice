"""Export one experimental 4-block horizontal LOD from copied Java Anvil regions.

Usage: python export_spans.py COPY_OF_REGION_DIR BLUEMAP_EXPORT
Requires nbtlib 2.0.4 and NumPy.
"""
import gzip
import io
import json
import sys
import zlib
from pathlib import Path

import nbtlib
import numpy as np

ORIGIN = (128, -672)
WIDTH, DEPTH = 192, 176
STEP, Y0, Y1 = 4, 32, 240
MATERIALS = [
    ("stone", "stone", [255, 255, 255]), ("grass_block_top", "grass_block_side", [145, 190, 94]),
    ("dirt", "dirt", [255, 255, 255]), ("sand", "sand", [255, 255, 255]),
    ("water_still", "water_still", [68, 116, 218]), ("oak_log", "oak_log", [255, 255, 255]),
    ("oak_leaves", "oak_leaves", [117, 164, 83]), ("snow", "snow", [255, 255, 255]),
    ("gravel", "gravel", [255, 255, 255]), ("spruce_leaves", "spruce_leaves", [115, 154, 115]),
]


def classify(state):
    name = str(state if isinstance(state, str) else state.get("Name", state.get("id", state.get("", str(state))))).split("[",1)[0].split(":")[-1]
    if name in {"air", "cave_air", "void_air", "short_grass", "tall_grass", "fern", "large_fern",
                "seagrass", "tall_seagrass", "vine"} or name.endswith(("_flower", "_torch", "_sapling")):
        return 0
    if name == "water" or name in {"kelp", "kelp_plant"}:
        return 5
    for part, code in [("grass_block", 2), ("dirt", 3), ("gravel", 9), ("sand", 4),
                       ("_log", 6), ("_wood", 6), ("spruce_leaves", 10), ("_leaves", 7),
                       ("snow", 8), ("ice", 8)]:
        if part in name:
            return code
    return 1


def region_columns(region_dir):
    columns = np.zeros((DEPTH, WIDTH, Y1-Y0), dtype=np.uint8)
    covered = np.zeros((DEPTH, WIDTH), dtype=bool)
    stride = 16 // STEP
    shift = STEP // 2
    for path in sorted(region_dir.glob("r.*.*.mca")):
        with path.open("rb") as f:
            header = f.read(4096)
            rx, rz = (int(n) for n in path.stem.split(".")[1:])
            for index in range(1024):
                x = rx*512 + (index % 32)*16
                z = rz*512 + (index // 32)*16
                ox, oz = (x-ORIGIN[0])//STEP, (z-ORIGIN[1])//STEP
                if not (0 <= ox < WIDTH and 0 <= oz < DEPTH):
                    continue
                sector = int.from_bytes(header[index*4:index*4+3], "big")
                if not sector:
                    continue
                f.seek(sector*4096)
                size = int.from_bytes(f.read(4), "big")
                codec = f.read(1)
                if codec != b"\x02":
                    raise ValueError(f"Unsupported compression {codec} in {path}")
                chunk = nbtlib.File.parse(io.BytesIO(zlib.decompress(f.read(size-1))))
                covered[oz:oz+stride, ox:ox+stride] = True
                for section in chunk["sections"]:
                    y = int(section["Y"])*16
                    if not Y0 <= y < Y1 or "block_states" not in section:
                        continue
                    block = section["block_states"]
                    values = np.asarray([classify(s) for s in block["palette"]], dtype=np.uint8)
                    if len(values) == 1:
                        columns[oz:oz+stride, ox:ox+stride, y-Y0:y-Y0+16] = values[0]
                        continue
                    bits = max(4, (len(values)-1).bit_length())
                    per_long = 64//bits
                    ids = np.arange(4096, dtype=np.uint64)
                    packed = np.asarray(block["data"], dtype=np.int64).view(np.uint64)
                    samples = values[(packed[ids//per_long] >> ((ids % per_long)*bits)) & ((1<<bits)-1)]
                    # Use an actual block column through the interior of every 4×4 footprint.
                    sampled = samples.reshape(16,16,16)[:,shift::STEP,shift::STEP].transpose(1,2,0)
                    columns[oz:oz+stride, ox:ox+stride, y-Y0:y-Y0+16] = sampled
    return columns, covered


def main(region_dir, export):
    columns, covered = region_columns(region_dir)
    records = json.loads(gzip.decompress((export/"textures.json.gz").read_bytes()))
    indices = {t["resourcePath"]: i for i,t in enumerate(records)}
    palette = [(indices[f"minecraft:block/{top}"], indices[f"minecraft:block/{side}"], tint)
               for top,side,tint in MATERIALS]
    view = []
    for i, column in enumerate(columns.reshape(-1,Y1-Y0)):
        solid = np.flatnonzero(column)
        if not covered.flat[i] or not len(solid):
            view.append([])
            continue
        floor = max(0,int(solid[-1])-34)
        cuts = [floor] + (np.flatnonzero(np.diff(column[floor:]))+floor+1).tolist() + [len(column)]
        view.append([(a+Y0,b+Y0,int(column[a])-1) for a,b in zip(cuts,cuts[1:]) if column[a]])
    path = export/"terrain-spans.json.gz"
    path.write_bytes(gzip.compress(json.dumps(dict(origin=ORIGIN,size=[WIDTH,DEPTH],step=STEP,
          palette=palette,columns=view), separators=(",",":")).encode(), mtime=0))
    print(f"{sum(bool(c) for c in view)} saved columns, {sum(map(len,view))} spans, {path.stat().st_size} bytes")


if __name__ == "__main__":
    main(*(Path(p) for p in sys.argv[1:]))
