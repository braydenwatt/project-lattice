#!/usr/bin/env python3
"""Bundle an existing BlueMap Overworld render and read-only camera clearance data."""

import argparse
import gzip
import io
import json
import shutil
import struct
import zlib
from array import array
from datetime import datetime, timezone
from pathlib import Path

import nbtlib

ORIGIN = (224, -560)
SIZE = (576, 640)
MISSING = -32768
RENDER_BOUNDS = {"minX": 0, "maxX": 1023, "minZ": -768, "maxZ": 255}


def surface_fields(region_directory):
    """Extract WORLD_SURFACE and OCEAN_FLOOR from Java 26.3 chunks."""
    width, depth = SIZE
    surface = array("h", [MISSING]) * (width * depth)
    ground = array("h", surface)
    for rz in range(ORIGIN[1] // 512, (ORIGIN[1] + depth - 1) // 512 + 1):
        for rx in range(ORIGIN[0] // 512, (ORIGIN[0] + width - 1) // 512 + 1):
            region = region_directory / f"r.{rx}.{rz}.mca"
            if not region.is_file():
                continue
            with region.open("rb") as handle:
                table = struct.unpack(">1024I", handle.read(4096))
                for index, sector in enumerate(table):
                    if not sector:
                        continue
                    x = (rx * 32 + index % 32) * 16
                    z = (rz * 32 + index // 32) * 16
                    dx, dz = x - ORIGIN[0], z - ORIGIN[1]
                    if not (0 <= dx < width and 0 <= dz < depth):
                        continue
                    handle.seek((sector >> 8) * 4096)
                    length, compression = struct.unpack(">IB", handle.read(5))
                    if compression & 128:
                        compression &= 127
                        chunk = region.with_name(f"c.{x // 16}.{z // 16}.mcc").read_bytes()
                    else:
                        chunk = handle.read(length - 1)
                    readers = {1: gzip.decompress, 2: zlib.decompress, 3: bytes}
                    if compression not in readers:
                        raise ValueError(f"Unsupported Anvil compression {compression} at {x}, {z}")
                    record = nbtlib.File.parse(io.BytesIO(readers[compression](chunk)))
                    maps = record.get("Heightmaps", {})
                    base_y = 16 * int(record["yPos"])
                    for key, field in (("WORLD_SURFACE", surface), ("OCEAN_FLOOR", ground)):
                        heights = maps.get(key)
                        if heights is None:
                            continue
                        for i in range(256):
                            y = (int(heights[i // 7]) >> (9 * (i % 7))) & 511
                            field[dx + i % 16 + (dz + i // 16) * width] = base_y + y
    return surface, ground


def saved_player(world):
    candidates = sorted(world.joinpath("players").rglob("*.dat"), key=lambda item: item.stat().st_mtime, reverse=True)
    for candidate in candidates:
        if candidate.name.endswith(".dat_old"):
            continue
        player = nbtlib.load(candidate)
        if all(key in player for key in ("Pos", "Rotation", "Dimension")):
            return {
                "position": [float(n) for n in player["Pos"]],
                "rotation": [float(n) for n in player["Rotation"]],
                "dimension": str(player["Dimension"]),
            }
    return None


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("world", type=Path)
    parser.add_argument("rendered_overworld", type=Path)
    parser.add_argument("output", type=Path)
    args = parser.parse_args()
    world, rendered, destination = args.world.resolve(), args.rendered_overworld.resolve(), args.output.resolve()
    if destination.is_relative_to(world) or destination.is_relative_to(rendered):
        raise SystemExit("Choose an output directory outside both input directories.")

    level = nbtlib.load(world / "level.dat")["Data"]
    surface, floor = surface_fields(world / "dimensions/minecraft/overworld/region")
    player = saved_player(world)
    tiles = {
        p.relative_to(rendered).as_posix()
        for p in (rendered / "tiles").rglob("*")
        if p.is_file() and (p.name.endswith(".prbm.gz") or p.suffix == ".png")
    }
    if not tiles:
        raise SystemExit("No BlueMap tiles were found.")

    destination.mkdir(parents=True, exist_ok=True)
    for name in ("settings.json", "textures.json.gz", *sorted(tiles)):
        target = destination / name
        target.parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(rendered / name, target)

    geometry = {
        "bounds": RENDER_BOUNDS,
        "clearance": {"origin": ORIGIN, "size": SIZE},
        "minecraft": str(level["Version"]["Name"]),
        "gameType": int(level["GameType"]),
        "lastPlayed": datetime.fromtimestamp(int(level["LastPlayed"]) / 1000, tz=timezone.utc).isoformat(),
        "player": player,
        "tiles": sorted(tiles),
    }
    (destination / "snapshot.json").write_text(json.dumps(geometry, separators=(",", ":")) + "\n")
    with (destination / "clearance.bin").open("wb") as output:
        for field in (surface, floor):
            output.write(struct.pack(f"<{len(field)}h", *field))


if __name__ == "__main__":
    main()
