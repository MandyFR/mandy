"""Writes the Windows version resource PyInstaller puts into an executable such as Mandy.exe (--version-file).

    python -I packaging/windows/version_info.py <tag> <file name> <description> <out>

An executable with no version resource (no product, publisher or version in its Properties) is one of the things
antivirus heuristics count against it: Microsoft Defender's machine-learning verdicts ("...!ml") hit the unsigned,
unnamed PyInstaller launcher. The resource names Mandy, its version (from the release tag) and what the file is.

Standard library only. The output is the text form PyInstaller reads (VSVersionInfo(...)); every string is written
with repr(), so a tag or a description cannot break it.
"""
import re
import sys

PRODUCT = "Mandy"
COMPANY = "Mandy contributors"
COPYRIGHT = "Mandy contributors, GNU GPL v3"


def version_numbers(tag):
    """v1.0.2 -> (1, 0, 2, 0); v1.2.3.4-beta5 -> (1, 2, 3, 4). Four fields of 0..65535, padded with 0."""
    match = re.match(r"v?(\d+(?:\.\d+){0,3})", tag)
    numbers = [int(n) for n in match.group(1).split(".")] if match else []
    numbers = [min(n, 0xFFFF) for n in numbers] + [0] * (4 - len(numbers))
    return tuple(numbers[:4])


def version_file(tag, file_name, description):
    numbers = version_numbers(tag)
    strings = (
        ("CompanyName", COMPANY),
        ("FileDescription", description),
        ("FileVersion", ".".join(map(str, numbers))),
        ("InternalName", file_name.rsplit(".", 1)[0]),
        ("LegalCopyright", COPYRIGHT),
        ("OriginalFilename", file_name),
        ("ProductName", PRODUCT),
        ("ProductVersion", tag),
    )
    table = ",\n          ".join(f"StringStruct({key!r}, {value!r})" for key, value in strings)
    return f"""VSVersionInfo(
  ffi=FixedFileInfo(
    filevers={numbers!r},
    prodvers={numbers!r},
    mask=0x3f,
    flags=0x0,
    OS=0x40004,
    fileType=0x1,
    subtype=0x0,
    date=(0, 0)
  ),
  kids=[
    StringFileInfo([
      StringTable(
        '040904B0',
        [{table}])
    ]),
    VarFileInfo([VarStruct('Translation', [1033, 1200])])
  ]
)
"""


def main(argv):
    if len(argv) != 4:
        print(__doc__.strip().splitlines()[2].strip(), file=sys.stderr)
        return 2
    tag, file_name, description, out = argv
    with open(out, "w", encoding="utf-8", newline="\n") as f:
        f.write(version_file(tag, file_name, description))
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
