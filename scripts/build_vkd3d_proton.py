#!/usr/bin/env python3
"""Build the pinned VKD3D-Proton commit for Leonida's Linux package, from source.

VKD3D-Proton 3.1, the newest release (scripts/fetch_vkd3d_proton.py), translates DXIL to SPIR-V with dxil-spirv
8b48f0e0. Its structurizer turns some of the title's shaders into SPIR-V that spirv-val rejects ("Block N is already a
merge block for another header", "Function end cannot be called in blocks"). NVIDIA's Linux driver crashes inside
vkCreateGraphicsPipelines / vkCreateComputePipelines on them, which ends the game. dxil-spirv's rewritten structurizer
(the legacy one is gone since 2026-11-24) gives valid SPIR-V for every one of them, but no release carries it yet.
Until one does, this tool builds one pinned VKD3D-Proton commit and puts its 64-bit d3d12.dll and d3d12core.dll, the
license and a note on the source into the package folder, the same layout fetch_vkd3d_proton.py writes, so
scripts/play-linux.sh uses either.

Needs git, meson, ninja, glslangValidator (glslang) and MinGW-w64 (gcc, g++, widl; Debian/Ubuntu: mingw-w64,
mingw-w64-tools). The POSIX-thread compilers (x86_64-w64-mingw32-g++-posix) are used when they exist. Standard
library only.

    python -I scripts/build_vkd3d_proton.py --out dist/linux/vkd3d-proton
"""
import argparse
import os
import shutil
import subprocess
import sys
import tempfile

REPOSITORY = "https://github.com/HansKristian-Work/vkd3d-proton.git"
# vkd3d-proton master of 2026-12-01; its dxil-spirv is checked too, since it is the part that matters here.
COMMIT = "55a2e43b6048304aa3f4ef0f8b71c46762a926b6"
DXIL_SPIRV = "93ab44c5c735a410f1454b233e56d0a37fbc4378"
DLLS = ("d3d12.dll", "d3d12core.dll")
LICENSE_FILES = ("COPYING", "LICENSE")
TRIPLET = "x86_64-w64-mingw32"
TOOLS = ("git", "meson", "ninja", "glslangValidator")

# A probe for MinGW-w64 headers older than PATHCCH_NONE (vkd3d-proton uses it; older headers lack that enumerator).
PATHCCH_PROBE = "#include <windows.h>\n#include <pathcch.h>\nint probe = PATHCCH_NONE;\n"


def compiler(name):
    """The POSIX-thread MinGW compiler when there is one (std::mutex and std::thread need it on older GCC)."""
    for candidate in (f"{TRIPLET}-{name}-posix", f"{TRIPLET}-{name}"):
        if shutil.which(candidate):
            return candidate
    return None


def missing_tools():
    missing = [tool for tool in TOOLS if not shutil.which(tool)]
    missing += [f"{TRIPLET}-{name}" for name in ("gcc", "g++") if not compiler(name)]
    missing += [f"{TRIPLET}-{tool}" for tool in ("ar", "strip", "widl", "windres") if not shutil.which(f"{TRIPLET}-{tool}")]
    return missing


def cross_file(c, cpp, c_args):
    """meson cross file: vkd3d-proton's build-win64.txt, with the compilers found and any extra C/C++ flags."""
    args = ", ".join(repr(a) for a in c_args)
    return (
        "[binaries]\n"
        f"c = '{c}'\n"
        f"cpp = '{cpp}'\n"
        f"ar = '{TRIPLET}-ar'\n"
        f"strip = '{TRIPLET}-strip'\n"
        f"widl-mingw-tools-fallback = '{TRIPLET}-widl'\n"
        f"windres = '{TRIPLET}-windres'\n"
        "\n[built-in options]\n"
        f"c_args = [{args}]\n"
        f"cpp_args = [{args}]\n"
        "\n[properties]\nneeds_exe_wrapper = true\n"
        "\n[host_machine]\nsystem = 'windows'\ncpu_family = 'x86_64'\ncpu = 'x86_64'\nendian = 'little'\n"
    )


def needs_pathcch_define(c, work):
    probe = os.path.join(work, "pathcch-probe.c")
    with open(probe, "w", encoding="utf-8", newline="\n") as f:
        f.write(PATHCCH_PROBE)
    result = subprocess.run([c, "-c", probe, "-o", os.devnull], capture_output=True, text=True)
    return result.returncode != 0


def source_note():
    return (f"VKD3D-Proton {COMMIT[:7]} (master, not a release), 64-bit d3d12.dll and d3d12core.dll built from source\n"
            f"by scripts/build_vkd3d_proton.py: {REPOSITORY} commit {COMMIT}\n"
            f"with dxil-spirv {DXIL_SPIRV}, for the valid SPIR-V of its new structurizer (the script's docstring).\n"
            f"Licensed under the GNU Lesser General Public License 2.1 or later (LICENSE, COPYING).\n"
            f"Source: https://github.com/HansKristian-Work/vkd3d-proton/tree/{COMMIT}\n")


def build_commands(src, build, prefix, cross):
    return [
        ["git", "init", "-q", src],
        ["git", "-C", src, "fetch", "-q", "--depth", "1", REPOSITORY, COMMIT],
        ["git", "-C", src, "checkout", "-q", "FETCH_HEAD"],
        ["git", "-C", src, "submodule", "update", "-q", "--init", "--recursive", "--depth", "1"],
        # nodownload: nothing beyond the submodules pinned by the commit is fetched.
        ["meson", "setup", "--wrap-mode", "nodownload", "--cross-file", cross, "--buildtype", "release", "--strip",
         "--prefix", prefix, "--bindir", "x64", "--libdir", "x64", build, src],
        ["ninja", "-C", build, "install"],
    ]


def run(command):
    print("+ " + " ".join(command), flush=True)
    subprocess.run(command, check=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--out", default=os.path.join("dist", "linux", "vkd3d-proton"),
                        help="folder for the DLLs, license and source note (created)")
    parser.add_argument("--work", help="folder for the checkout and the build (default: a temporary one, removed)")
    parser.add_argument("--dry-run", action="store_true", help="print the pinned source and the commands, build nothing")
    args = parser.parse_args()

    work = args.work or tempfile.mkdtemp(prefix="leonida-vkd3d-")
    src, build, prefix = (os.path.join(work, name) for name in ("src", "build", "install"))
    cross = os.path.join(work, "cross-win64.txt")
    if args.dry_run:
        sys.stdout.write(source_note())
        for command in build_commands(src, build, prefix, cross):
            print("+ " + " ".join(command))
        if not args.work:
            shutil.rmtree(work, ignore_errors=True)
        return 0

    missing = missing_tools()
    if missing:
        raise SystemExit("Missing: " + ", ".join(missing) + " (git, meson, ninja, glslang, mingw-w64, mingw-w64-tools)")
    if os.path.exists(src):
        raise SystemExit(f"{src} already exists: pass another --work, or remove it")
    try:
        os.makedirs(work, exist_ok=True)
        c, cpp = compiler("gcc"), compiler("g++")
        c_args = ["-DPATHCCH_NONE=0"] if needs_pathcch_define(c, work) else []
        with open(cross, "w", encoding="utf-8", newline="\n") as f:
            f.write(cross_file(c, cpp, c_args))
        commands = build_commands(src, build, prefix, cross)
        for command in commands[:4]:
            run(command)
        got = subprocess.run(["git", "-C", os.path.join(src, "subprojects", "dxil-spirv"), "rev-parse", "HEAD"],
                             check=True, capture_output=True, text=True).stdout.strip()
        if got != DXIL_SPIRV:
            raise SystemExit(f"dxil-spirv is {got}, expected {DXIL_SPIRV}; not used")
        for command in commands[4:]:
            run(command)

        os.makedirs(args.out, exist_ok=True)
        for name in DLLS:
            shutil.copyfile(os.path.join(prefix, "x64", name), os.path.join(args.out, name))
        for name in LICENSE_FILES:
            shutil.copyfile(os.path.join(src, name), os.path.join(args.out, name))
        with open(os.path.join(args.out, "SOURCE.txt"), "w", encoding="utf-8", newline="\n") as note:
            note.write(source_note())
    finally:
        if not args.work:
            shutil.rmtree(work, ignore_errors=True)
    print(f"VKD3D-Proton {COMMIT[:7]}: {', '.join(DLLS)}, LICENSE, COPYING and SOURCE.txt in {args.out}")
    return 0


if __name__ == "__main__":
    sys.stdout.reconfigure(errors="replace")
    sys.exit(main())
