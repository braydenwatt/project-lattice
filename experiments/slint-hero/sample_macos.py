"""Sample a local app process without including WindowServer or web helper processes."""
import ctypes
import json
import sys
import time

class Usage(ctypes.Structure):
    _fields_ = [
        ("uuid", ctypes.c_ubyte * 16),
        *[(name, ctypes.c_uint64) for name in
          ("user", "system", "idle", "interrupt", "page_in", "wired", "resident", "physical")],
    ]

lib = ctypes.CDLL("/usr/lib/libproc.dylib")
lib.proc_pid_rusage.argtypes = [ctypes.c_int, ctypes.c_int, ctypes.c_void_p]
ratio = (ctypes.c_uint32 * 2)()
ctypes.CDLL("/usr/lib/libSystem.B.dylib").mach_timebase_info(ctypes.byref(ratio))

def sample(pid):
    buf = ctypes.create_string_buffer(512)
    if lib.proc_pid_rusage(pid, 4, ctypes.byref(buf)):
        raise SystemExit("Process is unavailable.")
    value = Usage.from_buffer_copy(buf)
    return (value.user + value.system) * ratio[0] / ratio[1] / 1e9, value.physical

if __name__ == "__main__":
    pid = int(sys.argv[1])
    start = time.monotonic()
    before, _ = sample(pid)
    time.sleep(2)
    after, memory = sample(pid)
    print(json.dumps({"pid": pid, "seconds": time.monotonic()-start,
        "cpu_percent_of_one_core": 100*(after-before)/(time.monotonic()-start),
        "physical_mib": memory/1048576}))
