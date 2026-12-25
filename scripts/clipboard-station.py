"""Run ignored Windows clipboard tests in a fresh noninteractive station.

Usage: python scripts/clipboard-station.py PATH_TO_AIRHAND_LIB_TEST_EXE
The test executable also checks its actual window station before writing.
"""
import ctypes as c
from ctypes import wintypes as w
import msvcrt
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import uuid

user = c.WinDLL("user32", use_last_error=True)
kernel = c.WinDLL("kernel32", use_last_error=True)


def api(lib, name, ret, *params):
    f = getattr(lib, name)
    f.argtypes = params
    f.restype = ret
    return f


class Startup(c.Structure):
    _fields_ = [
        ("size", w.DWORD), ("reserved", w.LPWSTR), ("desktop", w.LPWSTR),
        ("title", w.LPWSTR), ("geometry", w.DWORD * 7), ("flags", w.DWORD),
        ("show", w.WORD), ("extra", w.WORD), ("padding", w.LPVOID),
        ("stdin", w.HANDLE), ("stdout", w.HANDLE), ("stderr", w.HANDLE),
    ]


class Process(c.Structure):
    _fields_ = [("process", w.HANDLE), ("thread", w.HANDLE), ("pid", w.DWORD), ("tid", w.DWORD)]


def check(result):
    if not result:
        raise c.WinError(c.get_last_error())
    return result


def run(name, args):
    create = api(kernel, "CreateProcessW", w.BOOL, w.LPCWSTR, w.LPWSTR, w.LPVOID, w.LPVOID,
                 w.BOOL, w.DWORD, w.LPVOID, w.LPCWSTR, c.POINTER(Startup), c.POINTER(Process))
    close = api(kernel, "CloseHandle", w.BOOL, w.HANDLE)
    info = Startup()
    info.size = c.sizeof(info)
    info.desktop = name + r"\Test"
    info.flags = 0x100
    process = Process()
    os.environ["SNV_CLIPBOARD_TEST_STATION"] = name
    with tempfile.TemporaryFile() as output, open(os.devnull, "rb") as null:
        info.stdout = info.stderr = msvcrt.get_osfhandle(output.fileno())
        info.stdin = msvcrt.get_osfhandle(null.fileno())
        for handle in [info.stdin, info.stdout]:
            os.set_handle_inheritable(handle, True)
        cmd = c.create_unicode_buffer(subprocess.list2cmdline(args))
        check(create(args[0], cmd, None, None, True, subprocess.CREATE_NO_WINDOW,
                     None, None, c.byref(info), c.byref(process)))
        try:
            wait = api(kernel, "WaitForSingleObject", w.DWORD, w.HANDLE, w.DWORD)
            if wait(process.process, 180000) != 0:
                api(kernel, "TerminateProcess", w.BOOL, w.HANDLE, w.DWORD)(process.process, 1)
                raise TimeoutError(args[-1])
            code = w.DWORD()
            check(api(kernel, "GetExitCodeProcess", w.BOOL, w.HANDLE, c.POINTER(w.DWORD))(
                process.process, c.byref(code)))
            output.seek(0)
            log = output.read().decode(errors="replace")
            print(log, flush=True)
            if code.value:
                raise RuntimeError(args[-1])
            return log
        finally:
            close(process.thread)
            close(process.process)


def isolated(test):
    name = "SnvClipboardTest" + uuid.uuid4().hex
    create = api(user, "CreateWindowStationW", w.HANDLE, w.LPCWSTR, w.DWORD, w.DWORD, w.LPVOID)
    original = check(api(user, "GetProcessWindowStation", w.HANDLE)())
    use = api(user, "SetProcessWindowStation", w.BOOL, w.HANDLE)
    station = check(create(name, 0, 0x000F037F, None))
    desktop = None
    try:
        check(use(station))
        make = api(user, "CreateDesktopW", w.HANDLE, w.LPCWSTR, w.LPCWSTR,
                   w.LPVOID, w.DWORD, w.DWORD, w.LPVOID)
        desktop = check(make("Test", None, None, 0, 0x000F01FF, None))
        probe = run(name, [sys.executable, "-c", """
import ctypes as c
u = c.windll.user32
u.GetProcessWindowStation.restype = c.c_void_p
b = c.create_unicode_buffer(256)
if not u.GetUserObjectInformationW(c.c_void_p(u.GetProcessWindowStation()), 2, b, c.sizeof(b), None):
    raise RuntimeError("cannot verify clipboard isolation")
print(b.value)
"""])
        if probe.strip() != name:
            raise RuntimeError("wrong station, refusing to run")
        if test:
            log = run(name, [str(Path(sys.argv[1]).resolve(strict=True)), "--ignored", "--exact", test])
            if "1 passed" not in log:
                raise RuntimeError("test was not executed")
    finally:
        check(use(original))
        if desktop:
            api(user, "CloseDesktop", w.BOOL, w.HANDLE)(desktop)
        api(user, "CloseWindowStation", w.BOOL, w.HANDLE)(station)


if __name__ == "__main__":
    if len(sys.argv) == 1:
        isolated(None)
    else:
        for test in ["clipboard::image::tests::system_clipboard_roundtrips_a_bitmap",
                     "clipfiles::windows::tests::the_clipboard_offers_virtual_files",
                     "clipboard::tests::system_clipboard_utf8_boundary",
                     "clipboard::image::tests::large_png_roundtrip"]:
            isolated(test)
