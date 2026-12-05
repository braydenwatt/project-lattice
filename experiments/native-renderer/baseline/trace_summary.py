#!/usr/bin/env python3
"""Summarize active terrain GPU spans from targeted instruments tables."""

import argparse
import json
import statistics
import xml.etree.ElementTree as ET
from collections import defaultdict
from pathlib import Path


def rows(path):
    tree = ET.parse(path)
    ids = {element.get("id"): element for element in tree.iter() if "id" in element.attrib}

    def read(element):
        element = ids.get(element.get("ref"), element)
        if element.tag == "process":
            pid = element.find("pid")
            return int(ids.get(pid.get("ref"), pid).text) if pid is not None else None
        return element.text

    yield from ([read(element) for element in row] for row in tree.iter("row"))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("assignments", type=Path)
    parser.add_argument("intervals", type=Path)
    parser.add_argument("pid", type=int)
    args = parser.parse_args()
    submissions = sorted((int(row[0]), row[1]) for row in rows(args.assignments) if row[14] == args.pid)
    # The WebKit harness submits terrain first, then small presentation buffers immediately afterward.
    # A 20 ms gap separates the 1 Hz trace's bursts. Only target-process active geometry buffers count.
    by_buffer = defaultdict(list)
    for row in rows(args.intervals):
        if row[10] == args.pid and row[7] == "Active" and row[2] in {"Vertex", "Fragment"}:
            start = int(row[0])
            by_buffer[row[15]].append((row[2], start, start + int(row[1])))
    starts = [entry for i, entry in enumerate(submissions) if i == 0 or entry[0] - submissions[i - 1][0] > 20_000_000]
    spans, timestamps = [], []
    for when, identity in starts:
        execution = by_buffer[identity]
        if {stage for stage, _, _ in execution} != {"Vertex", "Fragment"}:
            continue
        start = min(start for _, start, _ in execution)
        end = max(end for _, _, end in execution)
        spans.append((end - start) / 1e6)
        timestamps.append(when / 1e9)
    if not spans:
        raise SystemExit("No complete target GPU terrain buffers.")
    period = statistics.median([b - a for a, b in zip(timestamps, timestamps[1:])]) if len(timestamps) > 1 else None
    print(json.dumps({
        "pid": args.pid, "complete_buffers": len(spans), "approx_interval_s": period,
        "active_gpu_span_ms_p50": statistics.median(spans),
        "active_gpu_span_ms_min": min(spans), "active_gpu_span_ms_max": max(spans), "samples_ms": spans,
    }, indent=2))


if __name__ == "__main__":
    main()
