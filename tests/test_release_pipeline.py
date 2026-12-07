"""The v1 release pipeline: .github/workflows/release.yml (Mandy Setup, tools/mandy_setup.py) and the asset check.

    python -I tests/test_release_pipeline.py

Standard library only, no network: the workflow is read as text, and the asset check
runs on small files written to a temporary folder.
"""
import importlib.util
import os
import re
import sys
import tempfile
import unittest

REPO = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
WORKFLOW = os.path.join(REPO, ".github", "workflows", "release.yml")
CHECKER = os.path.join(REPO, "packaging", "windows", "check_release_assets.py")
VERSION_INFO = os.path.join(REPO, "packaging", "windows", "version_info.py")
ASSETS = ("Mandy-Setup-${TAG}.exe",)   # the one asset: no runtime is released, the launcher builds it on the PC
SDK_LIBRARIES = ("nvngx", "nvsdk_ngx", "sl.interposer", "amd_fidelityfx", "ffx_", "d3d12core")


def read(path):
    with open(path, encoding="utf-8") as f:
        return f.read()


def load_checker():
    spec = importlib.util.spec_from_file_location("check_release_assets", CHECKER)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def pe_bytes():
    """A minimal file the detector reads as a PE executable: MZ, e_lfanew at 0x40, PE\\0\\0 there."""
    head = bytearray(0x80)
    head[0:2] = b"MZ"
    head[0x3C:0x40] = (0x40).to_bytes(4, "little")
    head[0x40:0x44] = b"PE\0\0"
    return bytes(head)


class Workflow(unittest.TestCase):
    def setUp(self):
        self.text = read(WORKFLOW)

    def test_runs_on_a_v_tag_and_by_hand(self):
        self.assertRegex(self.text, r'tags:\s*\[\s*"v\*"\s*\]')
        self.assertIn("workflow_dispatch:", self.text)

    def test_the_release_is_a_draft(self):
        create = re.search(r"gh release create[^\n]*", self.text)
        self.assertIsNotNone(create)
        self.assertIn("--draft", create.group(0))
        self.assertNotIn("--draft=false", self.text)

    def test_attaches_only_the_installer(self):
        upload = self.text[self.text.index("gh release create"):]
        for name in ASSETS:
            self.assertIn(f"release/{name}", upload, name)
        for gone in ("leonida.exe", "leonida.exe.sha256", "build-info.json"):
            self.assertNotIn(f"release/{gone}", self.text, gone)

    def test_checks_every_asset_before_the_release(self):
        check = self.text.index("check_release_assets.py release dist/Mandy")
        self.assertLess(check, self.text.index("gh release create"))

    def test_no_runtime_and_no_sdk_library_is_built_or_attached(self):
        lowered = self.text.lower()
        for name in SDK_LIBRARIES:
            self.assertNotIn(name, lowered, name)
        self.assertNotIn("cargo build", self.text)
        self.assertNotIn("rustup", lowered)

    def test_write_permission_only_for_the_release_job(self):
        self.assertRegex(self.text, r"(?m)^permissions:\n  contents: read$")
        self.assertEqual(self.text.count("contents: write"), 1)

    def test_the_build_job_cannot_write_and_hands_over_a_checksum(self):
        build = self.text[self.text.index("  build:"):self.text.index("  draft:")]
        self.assertIn("contents: read", build)
        self.assertNotIn("contents: write", build)
        self.assertIn('sha256sum "Mandy-Setup-${TAG}.exe" > SHA256SUMS.txt', build)
        self.assertIn("actions/upload-artifact@", build)
        self.assertIn("if-no-files-found: error", build)

    def test_the_draft_job_verifies_the_checksum_before_it_publishes(self):
        draft = self.text[self.text.index("  draft:"):]
        self.assertIn("actions/download-artifact@", draft)
        self.assertIn("sha256sum --check SHA256SUMS.txt", draft)
        self.assertLess(draft.index("sha256sum --check"), draft.index("gh release create"))
        self.assertIn("contents: write", draft)

    def test_launcher_is_frozen_onedir_windowed_with_mandys_icon(self):
        freeze = self.text[self.text.index("python -m PyInstaller"):]
        freeze = freeze[:freeze.index("tools/leonida_launcher.py") + 1]
        for flag in ("--onedir", "--windowed", "--name Mandy", "--icon build/mandy.ico"):
            self.assertIn(flag, freeze, flag)
        self.assertIn("assets/mandy.png", self.text)
        self.assertIn("build/mandy.ico", self.text)
        # The picture lands at the bundle's root, where the launcher's icon_files looks first.
        self.assertIn('--add-data "assets/mandy.png;."', self.text)

    def test_build_tools_are_pinned(self):
        self.assertRegex(self.text, r'PYINSTALLER_VERSION: "\d+\.\d+\.\d+"')
        self.assertNotIn("pillow", self.text.lower())   # the icon is made with the standard library
        self.assertIn("d.png_to_ico(", self.text)

    def test_the_files_the_launcher_reads_beside_itself_are_frozen_with_it(self):
        for path in ("tools/launcher_i18n", "tools/bug_report_info.py", "tools/leonida_mods.py",
                     "tools/leonida_saves.py", "tools/mandy_deps.py", "assets/mandy.png"):
            self.assertIn(f"--add-data \"{path};", self.text, path)
            self.assertTrue(os.path.exists(os.path.join(REPO, *path.split("/"))), path)

    def test_the_bootloader_is_compiled_from_source(self):
        # Not the wheel's prebuilt bootloader, the same bytes in every PyInstaller program (antivirus ML verdicts).
        step = self.text[self.text.index("- name: Build tool"):self.text.index("- name: Icon")]
        self.assertIn('PYINSTALLER_COMPILE_BOOTLOADER: "1"', step)
        self.assertIn('pip install --no-binary pyinstaller "pyinstaller==${PYINSTALLER_VERSION}"', step)

    def test_the_launcher_carries_a_version_resource(self):
        freeze = self.text[self.text.index("- name: Freeze the launcher"):self.text.index("- name: Installer")]
        self.assertIn('version_info.py "$TAG" Mandy.exe', freeze)
        self.assertIn("--version-file build/mandy_version.txt", freeze)
        self.assertTrue(os.path.isfile(VERSION_INFO))

    def test_actions_are_pinned_by_commit(self):
        for use in re.findall(r"uses:\s*(\S+)", self.text):
            self.assertRegex(use, r"@[0-9a-f]{40}$", use)


class Installer(unittest.TestCase):
    """Mandy Setup is our own installer (tools/mandy_setup.py), frozen around the frozen launcher."""

    def setUp(self):
        self.text = read(WORKFLOW)
        self.step = self.text[self.text.index("- name: Installer"):self.text.index("- name: Check the assets")]

    def test_the_setup_is_frozen_onefile_windowed_with_mandys_icon(self):
        for flag in ("--onefile", "--windowed", "--name Mandy-Setup", "--icon build/mandy.ico",
                     "tools/mandy_setup.py"):
            self.assertIn(flag, self.step, flag)

    def test_it_carries_the_launcher_its_icon_translations_and_version(self):
        self.assertIn("shutil.make_archive('build/mandy-app', 'zip', 'dist/Mandy')", self.step)
        self.assertIn("cp build/mandy.ico dist/Mandy/mandy.ico", self.step)
        for data in ("build/mandy-app.zip;.", "build/mandy.ico;.", "assets/mandy.png;.", "build/setup_version.txt;.",
                     "tools/mandy_setup_i18n;mandy_setup_i18n", "tools/mandy_deps.py;."):
            self.assertIn(f'--add-data "{data}"', self.step, data)
        self.assertTrue(os.path.isdir(os.path.join(REPO, "tools", "mandy_setup_i18n")))
        self.assertTrue(os.path.isfile(os.path.join(REPO, "tools", "mandy_setup.py")))

    def test_the_setup_is_named_after_the_tag(self):
        self.assertIn('cp build/setup/Mandy-Setup.exe "release/Mandy-Setup-${TAG}.exe"', self.step)

    def test_no_inno_setup_any_more(self):
        self.assertFalse(os.path.exists(os.path.join(REPO, "packaging", "windows", "mandy.iss")))
        self.assertNotIn("iscc", self.text.lower())


class VersionInfo(unittest.TestCase):
    """packaging/windows/version_info.py: the text PyInstaller's --version-file reads, checked without PyInstaller."""

    def setUp(self):
        spec = importlib.util.spec_from_file_location("version_info", VERSION_INFO)
        self.module = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(self.module)

    @staticmethod
    def strings(text):
        """Evaluates the file with stand-ins for PyInstaller's classes; returns (filevers, prodvers, strings)."""
        names = ("VSVersionInfo", "FixedFileInfo", "StringFileInfo", "StringTable", "StringStruct", "VarFileInfo",
                 "VarStruct")
        scope = {name: (lambda name: lambda *a, **k: (name, a, k))(name) for name in names}
        name, _, info = eval(text, {"__builtins__": {}}, scope)
        assert name == "VSVersionInfo", name
        fixed = info["ffi"][2]
        string_file_info = info["kids"][0]          # ("StringFileInfo", ([table],), {})
        table = string_file_info[1][0][0]           # ("StringTable", ("040904B0", [structs]), {})
        pairs = dict(struct[1] for struct in table[1][1])
        return fixed["filevers"], fixed["prodvers"], pairs

    def test_numbers_come_from_the_tag(self):
        numbers = self.module.version_numbers
        self.assertEqual(numbers("v1.0.2"), (1, 0, 2, 0))
        self.assertEqual(numbers("v1.2.3.4-beta5"), (1, 2, 3, 4))
        self.assertEqual(numbers("v2"), (2, 0, 0, 0))
        self.assertEqual(numbers("v70000.1"), (65535, 1, 0, 0))
        self.assertEqual(numbers("nightly"), (0, 0, 0, 0))

    def test_the_file_names_mandy_its_version_and_the_file(self):
        filevers, prodvers, s = self.strings(self.module.version_file("v1.0.2", "Mandy.exe", "Mandy, the launcher"))
        self.assertEqual(filevers, (1, 0, 2, 0))
        self.assertEqual(prodvers, (1, 0, 2, 0))
        self.assertEqual(s["ProductName"], "Mandy")
        self.assertEqual(s["ProductVersion"], "v1.0.2")
        self.assertEqual(s["FileVersion"], "1.0.2.0")
        self.assertEqual(s["OriginalFilename"], "Mandy.exe")
        self.assertEqual(s["InternalName"], "Mandy")
        self.assertEqual(s["FileDescription"], "Mandy, the launcher")
        self.assertTrue(s["CompanyName"])
        self.assertIn("GPL", s["LegalCopyright"])

    def test_quotes_in_a_description_do_not_break_it(self):
        description = "it's \"quoted\" \\ here"
        self.assertEqual(self.strings(self.module.version_file("v1", "a.exe", description))[2]["FileDescription"],
                         description)

    def test_main_writes_the_file(self):
        with tempfile.TemporaryDirectory() as folder:
            out = os.path.join(folder, "v.txt")
            self.assertEqual(self.module.main(["v1.0.2", "Mandy.exe", "Mandy, the launcher", out]), 0)
            with open(out, "rb") as f:
                data = f.read()
        self.assertNotIn(b"\r\n", data)
        self.assertEqual(self.strings(data.decode("utf-8"))[0], (1, 0, 2, 0))
        self.assertEqual(self.module.main(["v1"]), 2)


class AssetCheck(unittest.TestCase):
    def setUp(self):
        self.checker = load_checker()
        self.folder = tempfile.TemporaryDirectory()
        self.addCleanup(self.folder.cleanup)

    def write(self, name, data):
        path = os.path.join(self.folder.name, *name.split("/"))
        os.makedirs(os.path.dirname(path), exist_ok=True)
        with open(path, "wb") as f:
            f.write(data)
        return path

    def test_built_executables_and_text_assets_pass(self):
        self.write("leonida.exe", pe_bytes())
        self.write("Mandy/_internal/python312.dll", pe_bytes())
        self.write("Mandy/_internal/select.pyd", pe_bytes())
        self.write("build-info.json", b'{"commit": "0"}\n')
        self.assertEqual(self.checker.problems([self.folder.name]), [])

    def test_a_renamed_executable_fails(self):
        path = self.write("Mandy/_internal/data.bin", pe_bytes())
        self.assertEqual(self.checker.problems([self.folder.name]), [(path, "PE executable")])

    def test_game_data_fails(self):
        path = self.write("Mandy/_internal/blob.dat", b"DDS " + bytes(124))
        self.assertEqual(self.checker.problems([self.folder.name]), [(path, "DDS texture")])

    def test_sdk_libraries_fail_whatever_they_hold(self):
        names = ("nvngx_dlss.dll", "sl.interposer.dll", "amd_fidelityfx_dx12.dll", "D3D12Core.dll")
        paths = [self.write(f"Mandy/{name}", pe_bytes()) for name in names]
        found = dict(self.checker.problems([self.folder.name]))
        self.assertEqual(sorted(found), sorted(paths))

    def test_main_exit_codes(self):
        self.write("leonida.exe", pe_bytes())
        self.assertEqual(self.checker.main([self.folder.name]), 0)
        self.write("x.dds.bin", b"DDS " + bytes(124))
        self.assertEqual(self.checker.main([self.folder.name]), 1)
        self.assertEqual(self.checker.main([os.path.join(self.folder.name, "missing")]), 2)


if __name__ == "__main__":
    sys.exit(unittest.main(verbosity=1))
