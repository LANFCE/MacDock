"""Run one trusted MacDock libtest case on a temporary, never-activated Windows desktop.

This isolates windows and test data, not arbitrary code or machine-wide API calls.
Use only the locally built test executable, never the MacDock application.
"""
import argparse
import ctypes as ct
from ctypes.wintypes import BOOL, DWORD, HANDLE, LPWSTR, WORD
import mmap
import os
from pathlib import Path
import secrets
import subprocess
import sys
import tempfile
import time

ENDURANCE = "stage::overdrive::flow::endurance::native_endurance"
CASES = (
    ENDURANCE,
    "stage::tests::stage_live",
    "stage::input::capture_ownership_live",
    "stage::overdrive::entry::native_entry",
    "stage::overdrive::entry::native_dpi",
    "stage::overdrive::entry::native_edge_resize",
    "stage::overdrive::entry::native_reduce_motion",
    "stage::overdrive::native_arc",
    "stage::overdrive::native_switch",
    "stage::overdrive::native_profile",
    "stage::overdrive::native_trace",
    "stage::overdrive::native_fold",
    "stage::overdrive::native_fold_reorder",
    "stage::overdrive::native_row_clock",
    "stage::overdrive::native_pixels",
    "stage::overdrive::native_reveal",
    "stage::overdrive::flow::native_flow",
    "stage::overdrive::flow::zoom::native_zoom",
    "stage::overdrive::flow::zoom::native_badge_targets",
)
TIMEOUT_MS = 120_000
PTR = ct.c_void_p
SIZE = ct.c_size_t


class PerformanceInfo(ct.Structure):
    _fields_ = [
        ("size", DWORD), ("commit", SIZE), ("limit", SIZE), ("peak", SIZE),
        ("physical", SIZE), ("available", SIZE), ("cache", SIZE), ("kernel", SIZE),
        ("paged", SIZE), ("nonpaged", SIZE), ("page", SIZE),
        ("handles", DWORD), ("processes", DWORD), ("threads", DWORD),
    ]


def observe_memory(wait, process, timeout_ms, path):
    """Only the optional endurance parent wakes every five seconds."""
    get_info = api(ct.WinDLL("psapi", use_last_error=True), "GetPerformanceInfo",
                   BOOL, ct.POINTER(PerformanceInfo), DWORD)
    info = PerformanceInfo()
    info.size = ct.sizeof(info)
    deadline = time.monotonic_ns() + timeout_ms * 1_000_000
    with path.open("x", encoding="ascii", newline="") as file:
        file.write("unix_ms,commit_bytes,limit_bytes,physical_free_bytes,peak_commit_bytes\n")
        status = 258  # WAIT_TIMEOUT
        while True:
            check(get_info(ct.byref(info), info.size))
            file.write(f"{time.time_ns() // 1_000_000},{info.commit * info.page},"
                       f"{info.limit * info.page},{info.available * info.page},"
                       f"{info.peak * info.page}\n")
            file.flush()
            if status != 258:
                return status
            left = (deadline - time.monotonic_ns() + 999_999) // 1_000_000
            if left <= 0:
                return wait(process, 0)
            status = wait(process, min(5000, left))
            if status not in (0, 258):
                raise ct.WinError(ct.get_last_error())


class StartupInfoEx(ct.Structure):
    _fields_ = [
        ("cb", DWORD), ("lpReserved", LPWSTR), ("lpDesktop", LPWSTR), ("lpTitle", LPWSTR),
        ("dwX", DWORD), ("dwY", DWORD), ("dwXSize", DWORD), ("dwYSize", DWORD),
        ("dwXCountChars", DWORD), ("dwYCountChars", DWORD), ("dwFillAttribute", DWORD),
        ("dwFlags", DWORD), ("wShowWindow", WORD), ("cbReserved2", WORD), ("lpReserved2", PTR),
        ("hStdInput", HANDLE), ("hStdOutput", HANDLE), ("hStdError", HANDLE),
        ("lpAttributeList", PTR),
    ]


class ProcessInfo(ct.Structure):
    _fields_ = [
        ("hProcess", HANDLE), ("hThread", HANDLE), ("dwProcessId", DWORD), ("dwThreadId", DWORD),
    ]


def api(dll, name, result, *args):
    fn = getattr(dll, name)
    fn.restype, fn.argtypes = result, args
    return fn


def check(ok):
    if not ok:
        raise ct.WinError(ct.get_last_error())
    return ok


def report_cpu(kernel, process):
    """Only after exit, so measuring does not wake the runner while sampling."""
    time_type = ct.c_ulonglong  # local FILETIME storage in 100 ns units
    times = api(kernel, "GetProcessTimes", BOOL, HANDLE, *([ct.POINTER(time_type)] * 4))
    values = [time_type() for _ in range(4)]
    if not times(process, *(ct.byref(v) for v in values)):
        print("isolated_process_cpu unavailable", file=sys.stderr)
        return
    start, end, system, user = [v.value for v in values]
    print(f"isolated_process wall_ms={(end-start)/10000:.3f} "
          f"kernel_ms={system/10000:.3f} user_ms={user/10000:.3f} "
          f"cpu_ms={(system+user)/10000:.3f}")


def launch(exe, case, name, directory, streams, args):
    import msvcrt

    kernel = ct.WinDLL("kernel32", use_last_error=True)
    init = api(kernel, "InitializeProcThreadAttributeList", BOOL, PTR, DWORD, DWORD, PTR)
    update = api(kernel, "UpdateProcThreadAttribute", BOOL, PTR, DWORD, SIZE, PTR, SIZE, PTR, PTR)
    delete = api(kernel, "DeleteProcThreadAttributeList", None, PTR)
    create = api(kernel, "CreateProcessW", BOOL, LPWSTR, LPWSTR, PTR, PTR, BOOL, DWORD, PTR,
                 LPWSTR, ct.POINTER(StartupInfoEx), ct.POINTER(ProcessInfo))
    wait = api(kernel, "WaitForSingleObject", DWORD, HANDLE, DWORD)
    terminate = api(kernel, "TerminateProcess", BOOL, HANDLE, DWORD)
    code = api(kernel, "GetExitCodeProcess", BOOL, HANDLE, ct.POINTER(DWORD))
    close = api(kernel, "CloseHandle", BOOL, HANDLE)

    # Suppress optional legacy capture and input paths, even in a developer shell.
    env = {k: v for k, v in os.environ.items() if not k.upper().startswith("STAGE_") and k.upper() != "ARC_QUICK"}
    for key in ("APPDATA", "LOCALAPPDATA", "TEMP", "TMP"):
        folder = directory / key
        folder.mkdir()
        env[key] = str(folder)
    env["OD_TEST_DESKTOP"] = name
    timeout = TIMEOUT_MS
    if case == ENDURANCE:
        env["OD_BLOCKS"] = str(args.blocks)
        env["OD_PERIOD"] = str(args.period)
        env["OD_STOP"] = str(args.trace.with_suffix(".stop").resolve())
        timeout += args.blocks * args.period * 1000
    block = ct.create_unicode_buffer("".join(f"{k}={v}\0" for k, v in sorted(env.items())))
    cmd = ct.create_unicode_buffer(subprocess.list2cmdline(
        [exe, "--exact", case, "--ignored", "--nocapture", "--test-threads=1"]
    ))

    # Restrict inheritance to temporary stdio. An inherited desktop handle could
    # take precedence over lpDesktop when the child first connects to USER32.
    handles = (HANDLE * 3)(*(msvcrt.get_osfhandle(f.fileno()) for f in streams))
    for handle in handles:
        os.set_handle_inheritable(handle, True)
    si = StartupInfoEx(cb=ct.sizeof(StartupInfoEx), lpDesktop=name, dwFlags=0x100)  # USESTDHANDLES
    si.hStdInput, si.hStdOutput, si.hStdError = handles
    pi = ProcessInfo()
    size = SIZE()
    init(None, 1, 0, ct.byref(size))  # Size query intentionally returns FALSE.
    attrs = ct.create_string_buffer(size.value)
    check(init(attrs, 1, 0, ct.byref(size)))
    try:
        check(update(attrs, 0, 0x20002, handles, ct.sizeof(handles), None, None))  # HANDLE_LIST
        si.lpAttributeList = ct.addressof(attrs)
        flags = subprocess.CREATE_NO_WINDOW | 0x400 | 0x80000  # UNICODE_ENVIRONMENT, EXTENDED_STARTUPINFO
        check(create(exe, cmd, None, None, True, flags, block, str(directory), ct.byref(si), ct.byref(pi)))
    finally:
        delete(attrs)

    try:
        if getattr(args, "observe", None):
            status = args.observe(wait, pi.hProcess, pi.dwProcessId, timeout, streams[1].name)
        elif args.host_memory:
            status = observe_memory(wait, pi.hProcess, timeout, args.trace.with_suffix(".host.csv"))
        else:
            status = wait(pi.hProcess, timeout)
        if status == 258:  # WAIT_TIMEOUT
            print(f"{case} timed out after {timeout // 1000}s", file=sys.stderr)
            return 124
        if status != 0:
            raise ct.WinError(ct.get_last_error())
        result = DWORD()
        check(code(pi.hProcess, ct.byref(result)))
        report_cpu(kernel, pi.hProcess)
        return result.value
    finally:
        try:
            if wait(pi.hProcess, 0) == 258:
                check(terminate(pi.hProcess, 124))
                if wait(pi.hProcess, 5000) != 0:
                    raise RuntimeError("test process did not exit after termination")
        finally:
            close(pi.hThread)
            close(pi.hProcess)


def run(exe, case, args):
    user = ct.WinDLL("user32", use_last_error=True)
    create = api(user, "CreateDesktopW", HANDLE, LPWSTR, LPWSTR, PTR, DWORD, DWORD, PTR)
    close = api(user, "CloseDesktop", BOOL, HANDLE)
    name = "ODStage_" + secrets.token_hex(16)
    desk = check(create(name, None, None, 0, 0x0002, None))  # DESKTOP_CREATEWINDOW only
    try:
        with tempfile.TemporaryDirectory(prefix="ODStage-") as tmp:
            root = Path(tmp)
            recording = args.trace if case == ENDURANCE else root / "out"
            with open(os.devnull, "rb") as inp, recording.open("x+b") as out, (root / "err").open("w+b") as err:
                try:
                    status = launch(str(exe), case, name, root, (inp, out, err), args)
                finally:
                    out.seek(0)
                    err.seek(0)
                    output = out.read()
                    sys.stdout.buffer.write(output[-1200:] if case == ENDURANCE else output)
                    sys.stderr.buffer.write(err.read())
                # libtest exits successfully even when the filter matched zero tests.
                if status == 0 and b"1 passed; 0 failed" not in output:
                    raise RuntimeError("expected exactly one passing ignored test")
                return status
    finally:
        check(close(desk))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("exe", type=Path)
    parser.add_argument("case", choices=CASES)
    parser.add_argument("--trace", type=Path, help="New local .log for the endurance test only")
    parser.add_argument("--host-memory", action="store_true",
                        help="Log host capacity in the endurance parent at 5 s intervals")
    parser.add_argument("--blocks", type=int, default=8)
    parser.add_argument("--period", type=int, default=5, help="Seconds per endurance block")
    args = parser.parse_args()
    if args.case == ENDURANCE:
        if args.trace is None or args.trace.suffix != ".log" or str(args.trace.resolve()).startswith("\\\\"):
            parser.error("Endurance requires a new local .log trace")
        if args.host_memory and args.trace.with_suffix(".host.csv").exists():
            parser.error("Choose a new host memory trace name")
        if args.trace.exists() or args.trace.with_suffix(".stop").exists():
            parser.error("Choose a new trace name")
        if not 5 <= args.period <= 60 or not 1 <= args.blocks <= 28800 // args.period:
            parser.error("Require 5 to 60 s per block, total at most eight hours")
    elif args.trace is not None or args.host_memory:
        parser.error("--trace and --host-memory are only valid for endurance")
    if sys.platform != "win32":
        parser.error("Windows is required")
    exe = args.exe.resolve()
    if str(exe).startswith("\\\\") or exe.suffix.lower() != ".exe" or not exe.is_file():
        parser.error("expected an existing local test .exe")
    # Prevent accidentally launching the product binary, which ignores libtest flags.
    with exe.open("rb") as file:
        if file.read(2) != b"MZ":
            parser.error("expected a Windows test executable")
        with mmap.mmap(file.fileno(), 0, access=mmap.ACCESS_READ) as image:
            if image.find(args.case.encode()) < 0 or image.find(b"test-threads") < 0:
                parser.error("test case or Rust libtest harness missing from executable")
    return run(exe, args.case, args)


if __name__ == "__main__":
    try:
        sys.exit(main())
    except (OSError, RuntimeError) as error:
        sys.exit(f"isolated test failed: {error}")
