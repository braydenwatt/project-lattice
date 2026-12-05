#!/usr/bin/env python3
"""Measure the existing LivingRenderer in a standalone WKWebView at a fixed pixel size."""
import argparse
import ctypes
from ctypes import byref, c_int, c_ubyte, c_uint32, c_uint64, c_void_p
from http.server import SimpleHTTPRequestHandler, ThreadingHTTPServer
import functools
import json
import subprocess
import threading
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
HERE = Path(__file__).parent.resolve()


class RusagePrefix(ctypes.Structure):
    _fields_ = [
        ("uuid", c_ubyte * 16), ("user", c_uint64), ("system", c_uint64),
        ("pkg_idle", c_uint64), ("interrupt", c_uint64), ("page_in", c_uint64),
        ("wired", c_uint64), ("resident", c_uint64), ("physical", c_uint64),
    ]


LIB = ctypes.CDLL("/usr/lib/libproc.dylib")
LIB.proc_pid_rusage.argtypes = [c_int, c_int, c_void_p]
LIB.proc_pid_rusage.restype = c_int
TIMEBASE = (c_uint32 * 2)()
ctypes.CDLL("/usr/lib/libSystem.B.dylib").mach_timebase_info(byref(TIMEBASE))
TICK_MS = TIMEBASE[0] / TIMEBASE[1] / 1e6


def webkit_processes():
    output = subprocess.check_output(["ps", "-axo", "pid=,comm="], text=True)
    return {
        int(pid): Path(command).name
        for pid, command in (line.strip().split(maxsplit=1) for line in output.splitlines() if line.strip())
        if Path(command).name in {"com.apple.WebKit.WebContent", "com.apple.WebKit.GPU", "com.apple.WebKit.Networking"}
    }


def resources(names):
    processes = {}
    for pid, name in names.items():
        storage = ctypes.create_string_buffer(512)
        if LIB.proc_pid_rusage(pid, 4, byref(storage)) != 0:
            continue
        info = RusagePrefix.from_buffer(storage)
        processes[str(pid)] = {
            "name": name, "cpu_ms": (info.user + info.system) * TICK_MS,
            "resident_bytes": info.resident, "physical_bytes": info.physical,
        }
    return {
        "physical_bytes": sum(p["physical_bytes"] for p in processes.values()),
        "resident_bytes": sum(p["resident_bytes"] for p in processes.values()),
        "cpu_ms": sum(p["cpu_ms"] for p in processes.values()), "processes": processes,
    }


class QuietHandler(SimpleHTTPRequestHandler):
    def log_message(self, _format, *args):
        pass


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--camera", choices=["overview", "waterfront"], default="overview")
    parser.add_argument("--frames", type=int, default=150)
    parser.add_argument("--hz", type=int, default=30)
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--snapshot", type=Path, required=True)
    parser.add_argument("--port", type=int, default=0)
    parser.add_argument("--skip-context-loss", action="store_true")
    parser.add_argument("--trace", type=Path, help="Capture a targeted Metal System Trace of the new WebKit GPU process.")
    args = parser.parse_args()

    work = HERE.parent / "run" / "baseline"
    work.mkdir(parents=True, exist_ok=True)
    (work / "index.html").write_bytes((HERE / "index.html").read_bytes())
    world = work / "world"
    if not world.is_symlink():
        world.symlink_to(ROOT / "public" / "world", target_is_directory=True)
    esbuild = next((ROOT / "node_modules" / ".pnpm").glob("esbuild@*/node_modules/esbuild/bin/esbuild"))
    subprocess.run([esbuild, HERE / "benchmark.ts", "--bundle", "--format=esm", "--target=safari17", f"--outfile={work / 'benchmark.js'}"], check=True)
    host = work / "LivingHeroHost"
    if not host.exists() or host.stat().st_mtime < (HERE / "Host.swift").stat().st_mtime:
        subprocess.run(["swiftc", "-O", str(HERE / "Host.swift"), "-o", str(host)], check=True)

    prior = webkit_processes()
    captured = {}
    trace = None
    handler = functools.partial(QuietHandler, directory=work)
    with ThreadingHTTPServer(("127.0.0.1", args.port), handler) as server:
        serving = threading.Thread(target=server.serve_forever, daemon=True)
        serving.start()
        url = f"http://127.0.0.1:{server.server_port}/?camera={args.camera}&frames={args.frames}&hz={args.hz}"
        if args.skip_context_loss:
            url += "&skipContextLoss"
        with subprocess.Popen([host, url, args.snapshot.resolve()], stdout=subprocess.PIPE, text=True) as process:
            tracked = {process.pid: "LivingHeroHost"}
            for line in process.stdout:
                try:
                    data = json.loads(line)
                except json.JSONDecodeError:
                    continue
                phase = data["phase"]
                if phase == "error":
                    raise RuntimeError(data["message"])
                if phase != "app_start":
                    tracked.update({pid: name for pid, name in webkit_processes().items() if pid not in prior})
                data["resources"] = resources(tracked)
                captured[phase] = data
                print(phase, flush=True)
                if "frames" in captured:
                    start = captured["before_benchmark"]["resources"]
                    end = captured["after_benchmark"]["resources"]
                    cpu_percent = 100 * (end["cpu_ms"] - start["cpu_ms"]) / captured["frames"]["duration_ms"]
                    result = {"camera": args.camera, "frames": args.frames, "hz": args.hz, "cpu_percent_of_one_core": cpu_percent, "phases": captured}
                    args.output.write_text(json.dumps(result, indent=2) + "\n")
                if phase == "before_benchmark" and args.trace:
                    gpu = next((pid for pid, name in tracked.items() if name == "com.apple.WebKit.GPU"), None)
                    if gpu is not None:
                        trace = subprocess.Popen([
                            "/Applications/Xcode.app/Contents/Developer/usr/bin/xctrace", "record",
                            "--template", "Metal System Trace", "--attach", str(gpu), "--no-prompt",
                            "--time-limit", "6s", "--output", str(args.trace.resolve()),
                        ])
            if process.wait() or "after_close_1500ms" not in captured:
                raise RuntimeError("WKWebView measurement did not reach normal completion")
        server.shutdown()
    if trace:
        print(f"xctrace exit status: {trace.wait(timeout=15)}", flush=True)


if __name__ == "__main__":
    main()
