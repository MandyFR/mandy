"""Whether this session can show a window, which is not the same as "Tk starts".

A service window station — a run under a service, a CI agent, a Windows session 0 — lets ``tk.Tk()`` succeed, and
``winfo_screenwidth`` answers 1024x768 whatever the real display is, while every window it makes stays unmapped:
``state=normal`` with ``winfo_ismapped() == 0``. A test that drives such a window (``event_generate``, ``focus_force``,
``wait_window``) then has nothing to deliver to, and it hangs or takes the interpreter with it instead of skipping.

That is what happened to ``tests/test_leonida_launcher.py`` on the machine this was written on: 41 tests pass, then
``Windows fatal exception: code 0x80000003`` inside ``tkinter``, or a hang at 13 % of the file past three minutes. Its guard at
the time was ``try: tk.Tk() / except tk.TclError: skipTest(…)``, which never fired: ``tk.Tk()`` succeeds.

``shows_windows()`` answers the question those tests need, and asks it the same way the runtime already does in C++
(``title_window``, ``xgameruntime_offline``) and in Rust (``leonida-hle``'s borderless test): the flags of the process window
station, and whether ``WSF_VISIBLE`` is among them. On a platform that is not Windows there is no window station to ask, so it
answers True and a caller keeps whatever behaviour it had.

    from session_display import shows_windows
    ...
    if not shows_windows():
        self.skipTest("this session shows no window (a service window station)")
"""

import sys

# Win32 constants, spelled out so this file needs no bindings on a machine without them.
WSF_VISIBLE = 0x0001
UOI_FLAGS = 1


def shows_windows() -> bool:
    """True when this session's window station can show a window.

    Answers True on every platform that is not Windows, and whenever the question cannot be asked, so that a caller never
    skips a test on a machine that could run it.
    """
    if sys.platform != "win32":
        return True
    import ctypes
    from ctypes import wintypes

    class UserObjectFlags(ctypes.Structure):
        _fields_ = (
            ("fInherit", wintypes.DWORD),
            ("fReserved", wintypes.DWORD),
            ("dwFlags", wintypes.DWORD),
        )

    try:
        user32 = ctypes.WinDLL("user32", use_last_error=True)
        get_window_station = user32.GetProcessWindowStation
        get_window_station.restype = wintypes.HANDLE
        query = user32.GetUserObjectInformationW
        query.argtypes = (wintypes.HANDLE, ctypes.c_int, ctypes.c_void_p, wintypes.DWORD,
                          ctypes.POINTER(wintypes.DWORD))
        query.restype = wintypes.BOOL

        station = get_window_station()
        if not station:
            return True
        flags = UserObjectFlags()
        needed = wintypes.DWORD(0)
        answered = query(station, UOI_FLAGS, ctypes.byref(flags), ctypes.sizeof(flags), ctypes.byref(needed))
    except (AttributeError, OSError, ValueError):
        return True
    if not answered:
        return True
    return bool(flags.dwFlags & WSF_VISIBLE)


def visible_root():
    """A withdrawn Tk root, or None when Tk or its display is unavailable.

    Useful for a test that wants to skip for the other reason (no Tk at all) without repeating the three-line guard.
    """
    try:
        import tkinter
    except ImportError:
        return None
    try:
        root = tkinter.Tk()
    except tkinter.TclError:
        return None
    root.withdraw()
    return root
