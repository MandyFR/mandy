"""Mandy 1.5's launcher, kept as a pointer to Mandy 2.

Mandy 2's launcher (Mandy.exe, launcher/) replaces the Python launcher this file used to be. Mandy 1.5 installs still
update by pulling main and then start this file: the installed Mandy.exe runs it with the Python it carries once the
copy has scripts/play-d3d12.ps1 and d3d12/scripts/play-nvidia.ps1, and Launcher.bat runs it with the PC's Python.
So it only shows where to get Mandy 2 and opens that page on a click. It builds nothing, updates nothing and starts
no game.

Standard library only, Python 3.8 or newer. Mandy 1.5's frozen Python has tkinter and ctypes but no webbrowser.
"""
import os
import sys

RELEASES_URL = "https://clearfieldswimming.com/leonida/mandy/releases/latest"

ENGLISH = ("Mandy 2 is out: the new launcher replaces this one. Download Mandy.exe from the releases page and run it. "
           "Your saves are not moved automatically: use Import saves in the new launcher.")
FRENCH = ("Mandy 2 est sortie : le nouveau launcher remplace celui-ci. Téléchargez Mandy.exe depuis la page des "
          "versions et lancez-le. Vos sauvegardes ne sont pas déplacées automatiquement : utilisez Importer les "
          "sauvegardes dans le nouveau launcher.")
OPEN_LABEL = "Open the releases page  /  Ouvrir la page des versions"
CLOSE_LABEL = "Close  /  Fermer"

# Mandy 1.5's update (--update) reads this line to start the launcher again: it then opens the window below.
LAUNCHER_UPDATED = "@@launcher-updated"

BG = "#14121f"
TEXT = "#ecebf3"
MUTED = "#a9a6bd"
VIOLET = "#8b5cf6"
RAISED = "#2c2940"


def french_first() -> bool:
    """Whether the player's Windows shows French (then French comes first)."""
    try:
        import ctypes
        return ctypes.windll.kernel32.GetUserDefaultUILanguage() & 0x3FF == 0x0C
    except (AttributeError, ImportError, OSError):
        return os.environ.get("LANG", "").lower().startswith("fr")


def texts() -> tuple:
    return (FRENCH, ENGLISH) if french_first() else (ENGLISH, FRENCH)


def open_releases() -> bool:
    """The releases page in the default browser."""
    if sys.platform == "win32":
        try:
            os.startfile(RELEASES_URL)  # noqa: S606 (a fixed page, on the player's click)
            return True
        except OSError:
            pass
    try:
        import webbrowser
        return bool(webbrowser.open(RELEASES_URL))
    except Exception:  # noqa: BLE001 (no webbrowser in Mandy 1.5's frozen Python)
        return False


def message_box() -> int:
    """Without Tk: Windows' own message box (OK opens the page), else the text on the console."""
    first, second = texts()
    if sys.platform == "win32":
        try:
            import ctypes
            answer = ctypes.windll.user32.MessageBoxW(
                None, first + "\n\n" + second + "\n\nOK: " + RELEASES_URL, "Mandy", 0x01 | 0x40)   # OKCANCEL, INFO
            if answer == 1:
                open_releases()
            return 0
        except (AttributeError, ImportError, OSError):
            pass
    print(first + "\n\n" + second + "\n\n" + RELEASES_URL)
    return 0


def window() -> int:
    try:
        import tkinter as tk
        root = tk.Tk()
    except Exception:  # noqa: BLE001 (no tkinter, or no display)
        return message_box()
    root.title("Mandy")
    root.configure(bg=BG)
    root.resizable(False, False)
    frame = tk.Frame(root, bg=BG, padx=28, pady=24)
    frame.pack(fill="both", expand=True)
    tk.Label(frame, text="Mandy 2", bg=BG, fg=TEXT, font=("Segoe UI Semibold", 18)).pack(anchor="w")
    first, second = texts()
    tk.Label(frame, text=first, bg=BG, fg=TEXT, font=("Segoe UI", 11), wraplength=520, justify="left").pack(
        anchor="w", pady=(12, 0))
    tk.Label(frame, text=second, bg=BG, fg=MUTED, font=("Segoe UI", 10), wraplength=520, justify="left").pack(
        anchor="w", pady=(12, 0))
    buttons = tk.Frame(frame, bg=BG)
    buttons.pack(anchor="w", pady=(20, 0))
    tk.Button(buttons, text=OPEN_LABEL, command=open_releases, bg=VIOLET, fg="white", activebackground=VIOLET,
              activeforeground="white", relief="flat", padx=16, pady=8, cursor="hand2",
              font=("Segoe UI Semibold", 10)).pack(side="left")
    tk.Button(buttons, text=CLOSE_LABEL, command=root.destroy, bg=RAISED, fg=TEXT, activebackground=RAISED,
              activeforeground=TEXT, relief="flat", padx=16, pady=8, font=("Segoe UI", 10)).pack(
        side="left", padx=(12, 0))
    root.bind("<Escape>", lambda _event: root.destroy())
    root.update_idletasks()
    x = max(0, (root.winfo_screenwidth() - root.winfo_reqwidth()) // 2)
    y = max(0, (root.winfo_screenheight() - root.winfo_reqheight()) // 3)
    root.geometry("+%d+%d" % (x, y))
    root.lift()
    root.focus_force()
    root.mainloop()
    return 0


def main(argv) -> int:
    if "--update" in argv[1:]:
        # Mandy 1.5's Update Mandy run on a copy that already has this file: nothing to pull or build. Its window
        # shows these lines (read as UTF-8 from a pipe), then starts the launcher again, which is this window.
        try:
            if not sys.stdout.isatty():
                sys.stdout.reconfigure(encoding="utf-8", errors="replace")
        except (AttributeError, ValueError, OSError):
            pass
        print(ENGLISH)
        print(FRENCH)
        print(RELEASES_URL)
        print(LAUNCHER_UPDATED, flush=True)
        return 0
    return window()


if __name__ == "__main__":
    raise SystemExit(main(sys.argv))
