"""scripts/local_ci.py: the summary, the scrub of paths and user names, the test split and the credential header."""
import base64
import os
import subprocess
import sys
import tempfile
import unittest
import urllib.error
import urllib.request

sys.path.insert(0, os.path.join(os.path.dirname(os.path.dirname(os.path.abspath(__file__))), "scripts"))
import local_ci  # noqa: E402


class Scrub(unittest.TestCase):
    def test_windows_and_posix_paths_go(self):
        text = r"error in C:\Users\alice\Documents\mandy\tools\x.py and /home/alice/mandy/tests/t.py line 3"
        out = local_ci.scrub(text, user="alice")
        self.assertNotIn("alice", out)
        self.assertNotIn("C:\\", out)
        self.assertNotIn("/home/", out)
        self.assertIn("line 3", out)

    def test_the_user_name_goes_anywhere(self):
        self.assertEqual(local_ci.scrub("hello Alice", user="alice"), "hello <user>")

    def test_known_folders_are_replaced_whole(self):
        out = local_ci.scrub("in /tmp/mandy-ci/wt-2/tests", user="", extra_paths=("/tmp/mandy-ci/wt-2",))
        self.assertEqual(out, "in <path>/tests")

    def test_relative_paths_stay(self):
        self.assertEqual(local_ci.scrub("tests/test_x.py failed", user="bob"), "tests/test_x.py failed")


class Split(unittest.TestCase):
    def test_ci_predicate(self):
        files = {"tests/test_a.py": "import unittest\nif __name__ == '__main__':\n    pass\n",
                 "tests/test_b.py": "import pytest\n",
                 "tests/test_c.py": "def test_x():\n    pass\n",
                 "tests/test_d.py": "HAVE_NUMPY = True\nif __name__ == '__main__':\n    pass\n"}
        standalone, pytest_files = local_ci.select_tests(files, files.__getitem__)
        self.assertEqual(standalone, ["tests/test_a.py"])
        self.assertEqual(pytest_files, ["tests/test_b.py", "tests/test_c.py", "tests/test_d.py"])


class Credentials(unittest.TestCase):
    def test_the_token_first(self):
        user, password = local_ci.parse_credential("protocol=https\nhost=x\nusername=bob\npassword=s3cret\n")
        self.assertEqual(local_ci.auth_header(user, password, "tok"), "token tok")

    def test_git_credentials_when_there_is_no_token(self):
        user, password = local_ci.parse_credential("protocol=https\nhost=x\nusername=bob\npassword=s3cret\n")
        header = local_ci.auth_header(user, password, None)
        self.assertEqual(header, "Basic " + base64.b64encode(b"bob:s3cret").decode())

    def test_with_a_token_git_is_never_asked(self):
        calls = []
        header = local_ci.credentials("repo", {"MANDY_FORGEJO_TOKEN": "tok"}, run=lambda *a, **k: calls.append(a))
        self.assertEqual(header, "token tok")
        self.assertEqual(calls, [])

    def test_without_a_token_nothing_and_git_is_never_asked(self):
        calls = []
        self.assertIsNone(local_ci.credentials("repo", {"PATH": "x"}, run=lambda *a, **k: calls.append(a)))
        self.assertEqual(calls, [])

    def test_token_when_git_has_none(self):
        self.assertEqual(local_ci.auth_header(None, None, "tok"), "token tok")

    def test_nothing_when_neither(self):
        self.assertIsNone(local_ci.auth_header(None, None, None))

    def test_the_url_never_holds_credentials(self):
        self.assertNotIn("@", local_ci.REMOTE_URL)
        self.assertTrue(local_ci.REMOTE_URL.startswith("https://"))


class Redirects(unittest.TestCase):
    def test_a_redirect_is_refused_so_the_header_never_leaves_the_host(self):
        req = urllib.request.Request("https://git.leonida.now/api/v1/x", headers={"Authorization": "token tok"})
        with self.assertRaises(urllib.error.HTTPError) as ctx:
            local_ci.NoRedirect().redirect_request(req, None, 302, "Found", {}, "https://elsewhere.example/x")
        self.assertEqual(ctx.exception.code, 302)

    def test_the_api_opener_carries_the_refusing_handler(self):
        self.assertTrue(any(isinstance(h, local_ci.NoRedirect) for h in local_ci.OPENER.handlers))


class PullRequestCode(unittest.TestCase):
    def test_its_environment_has_no_token_password_or_game_folder(self):
        env = local_ci.safe_env({"PATH": "p", "MANDY_FORGEJO_TOKEN": "t", "GITHUB_TOKEN": "g", "GH_TOKEN": "h",
                                 "LEONIDA_GAME_DIR": "D:/game", "LEONIDA_MOVIE": "m", "SOME_PASSWORD": "x",
                                 "GCM_INTERACTIVE": "never", "FORGEJO_PAT": "f", "GITEA_PAT": "g",
                                 "AWS_SECRET_ACCESS_KEY": "a", "HTTPS_PROXY": "http://u:p@proxy",
                                 "GIT_CONFIG_PARAMETERS": "x", "SystemRoot": "C:/Windows", "CARGO_HOME": "c",
                                 "INCLUDE": "i", "LEONIDA_LOG": "1"})
        self.assertEqual(env, {"PATH": "p", "SystemRoot": "C:/Windows", "CARGO_HOME": "c", "INCLUDE": "i",
                               "PYTHONDONTWRITEBYTECODE": "1"})

    def test_changes_to_how_the_checks_run_are_found(self):
        changed = ["d3d12/crates/leonida-gpu/build.rs", "rust-toolchain.toml", "d3d12/.cargo/config.toml",
                   "tests/conftest.py", "scripts/run_standalone_tests.py", "scripts/local_ci.py",
                   "d3d12/xtask/src/main.rs", "pytest.ini", "pyproject.toml", "setup.cfg", "tox.ini",
                   "tools/sitecustomize.py", "x.pth", "compileall.py", "scripts/check_no_game_data.py",
                   "d3d12/crates/leonida-gpu/Cargo.toml",
                   "tools/leonida_launcher.py", "d3d12/crates/leonida-gpu/src/hwrt.rs", "docs/build.rs.md",
                   "tests/test_local_ci.py"]
        self.assertEqual(local_ci.sensitive_changes(changed), changed[:16])

    def test_trust_needs_the_head_that_was_read(self):
        with self.assertRaises(SystemExit):
            local_ci.main(["--pr", "1", "--trust-pr-code"])

    def test_the_token_never_reaches_a_comment(self):
        old = os.environ.get("MANDY_FORGEJO_TOKEN")
        os.environ["MANDY_FORGEJO_TOKEN"] = "abcdef0123456789"
        try:
            self.assertEqual(local_ci.scrub("leaked abcdef0123456789 here", user=""), "leaked <token> here")
        finally:
            if old is None:
                os.environ.pop("MANDY_FORGEJO_TOKEN", None)
            else:
                os.environ["MANDY_FORGEJO_TOKEN"] = old

    def test_an_existing_remote_for_the_project_is_reused(self):
        calls = []

        def run_git(repo, *args):
            calls.append(args)
            out = "leonidanow\thttps://git.leonida.now/leonida/mandy (fetch)\n" if args == ("remote", "-v") else ""
            return subprocess.CompletedProcess(args, 0, out, "")
        self.assertEqual(local_ci.pick_remote("repo", run_git), "leonidanow")
        self.assertEqual(calls, [("remote", "-v")])

    def test_steps_run_in_the_safe_environment_by_default(self):
        seen = {}
        real = local_ci.subprocess.run

        def run(cmd, **kw):
            seen.update(kw["env"])
            return subprocess.CompletedProcess(cmd, 0, "", "")
        old = os.environ.get("MANDY_FORGEJO_TOKEN")
        os.environ["MANDY_FORGEJO_TOKEN"] = "secret-for-test"
        local_ci.subprocess.run = run
        try:
            with tempfile.TemporaryDirectory() as logs:
                local_ci.Run(logs, logs, ()).step("x", ["x"])
        finally:
            local_ci.subprocess.run = real
            if old is None:
                os.environ.pop("MANDY_FORGEJO_TOKEN", None)
            else:
                os.environ["MANDY_FORGEJO_TOKEN"] = old
        self.assertNotIn("MANDY_FORGEJO_TOKEN", seen)


class Summary(unittest.TestCase):
    STEPS = [{"name": "Merge into main", "status": "PASS", "detail": "clean", "seconds": 0, "tail": ""},
             {"name": "Python tests (standard library)", "status": "FAIL", "detail": "10 files, 1 failed",
              "seconds": 42, "tail": "FAIL: test_x"},
             {"name": "Python tests (pytest)", "status": "SKIP", "detail": "pytest not installed", "seconds": 0,
              "tail": ""}]

    def test_fail_when_one_step_fails(self):
        body, result = local_ci.format_summary(2, "a" * 40, "b" * 40, "CPU, GPU", self.STEPS)
        self.assertEqual(result, "FAIL")
        self.assertIn("Local CI (run_ci_local.ps1): FAIL", body)
        self.assertIn("`aaaaaaaaa`", body)
        self.assertIn("`bbbbbbbbb`", body)
        self.assertIn("| Python tests (standard library) | FAIL | 10 files, 1 failed | 42 s |", body)
        self.assertIn("FAIL: test_x", body)
        self.assertNotIn("AI-assisted", body)

    def test_pass_and_ai_line(self):
        steps = [s for s in self.STEPS if s["status"] != "FAIL"]
        body, result = local_ci.format_summary(2, "a" * 40, "b" * 40, "m", steps, ai_assisted=True)
        self.assertEqual(result, "PASS")
        self.assertTrue(body.rstrip().endswith("AI-assisted (oreofr-agent)"))

    def test_marker_finds_the_earlier_comment(self):
        body, _ = local_ci.format_summary(2, "c" * 40, "b" * 40, "m", self.STEPS)
        comments = [{"id": 5, "body": "unrelated"}, {"id": 9, "body": body}]
        self.assertEqual(local_ci.existing_comment(comments, "c" * 40), 9)
        self.assertIsNone(local_ci.existing_comment(comments, "d" * 40))

    def test_posts_only_on_an_open_pull_request_at_the_checked_head(self):
        head = "e" * 40
        self.assertEqual(local_ci.post_problem({"state": "open", "merged": False, "head": {"sha": head}}, head), "")
        self.assertIn("merged", local_ci.post_problem({"state": "closed", "merged": True, "head": {"sha": head}},
                                                      head))
        self.assertIn("closed", local_ci.post_problem({"state": "closed", "head": {"sha": head}}, head))
        self.assertIn("no longer", local_ci.post_problem({"state": "open", "head": {"sha": "f" * 40}}, head))
        self.assertEqual(local_ci.post_problem({"message": "not found"}, head), "not a pull request")

    def test_status_payload(self):
        ok = local_ci.status_payload("PASS", [s for s in self.STEPS if s["status"] != "FAIL"])
        self.assertEqual((ok["state"], ok["context"]), ("success", "local-ci"))
        bad = local_ci.status_payload("FAIL", self.STEPS * 20)
        self.assertEqual(bad["state"], "failure")
        self.assertLessEqual(len(bad["description"]), 140)

    def test_post_sends_the_comment_then_the_commit_status(self):
        head = "a" * 40
        calls = []

        def fake_api(method, path, header, payload=None):
            calls.append((method, path, header, payload))
            if path.endswith("/pulls/7"):
                return {"state": "open", "merged": False, "head": {"sha": head}}
            if path.endswith("/comments") and method == "GET":
                return []
            return {"html_url": "https://git.leonida.now/leonida/mandy/pulls/7#c1"}

        real_api, real_cred = local_ci.api, local_ci.credentials
        local_ci.api, local_ci.credentials = fake_api, lambda repo: "Basic xyz"
        try:
            url = local_ci.post(".", 7, head, "body", local_ci.status_payload("PASS", []))
        finally:
            local_ci.api, local_ci.credentials = real_api, real_cred
        self.assertEqual(url, "https://git.leonida.now/leonida/mandy/pulls/7#c1")
        status = [c for c in calls if c[1] == f"/repos/leonida/mandy/statuses/{head}"]
        self.assertEqual(len(status), 1)
        self.assertEqual(status[0][0], "POST")
        self.assertEqual(status[0][3]["context"], "local-ci")
        self.assertEqual(status[0][3]["target_url"], url)
        self.assertTrue(all(c[2] == "Basic xyz" for c in calls))

    def test_no_post_on_a_wrong_head(self):
        calls = []

        def fake_api(method, path, header, payload=None):
            calls.append((method, path))
            return {"state": "open", "merged": False, "head": {"sha": "b" * 40}}

        real_api, real_cred = local_ci.api, local_ci.credentials
        local_ci.api, local_ci.credentials = fake_api, lambda repo: "Basic xyz"
        try:
            self.assertIsNone(local_ci.post(".", 7, "a" * 40, "body", {"state": "success"}))
        finally:
            local_ci.api, local_ci.credentials = real_api, real_cred
        self.assertEqual([m for m, _ in calls], ["GET"])

    def test_tail_keeps_the_last_lines(self):
        text = "\n".join(f"line {i}" for i in range(40))
        self.assertEqual(local_ci.last_lines(text, 3), "line 37\nline 38\nline 39")


class Mode(unittest.TestCase):
    def test_launcher_setup_scripts_docs_get_the_quick_run(self):
        for changed in (["tools/leonida_launcher.py", "tools/launcher_i18n/fr.json"],
                        ["tools/mandy_setup.py", "packaging/windows/README.md"],
                        ["scripts/run_ci_local.ps1", "tests/test_local_ci.py"],
                        ["docs/launcher.md", "README.md"]):
            self.assertEqual(local_ci.select_mode(changed), "quick", changed)

    def test_anything_else_gets_the_normal_run(self):
        self.assertEqual(local_ci.select_mode(["tools/leonida_launcher.py", "d3d12/crates/x/src/lib.rs"]), "normal")
        self.assertEqual(local_ci.select_mode(["tools/rdna2spirv.py"]), "normal")
        self.assertEqual(local_ci.select_mode([]), "normal")

    def test_flags_win(self):
        self.assertEqual(local_ci.select_mode(["d3d12/x.rs"], quick=True), "quick")
        self.assertEqual(local_ci.select_mode(["docs/a.md"], full=True), "full")
        self.assertEqual(local_ci.select_mode(["docs/a.md"], quick=True, full=True), "full")

    def test_related_tests(self):
        texts = {"tests/test_leonida_launcher.py": "import leonida_launcher\n",
                 "tests/test_mandy_setup.py": "import mandy_setup\n",
                 "tests/test_other.py": "import something_else\nleonida_launcherx = 1\n",
                 "tests/test_docs_links.py": "", "tests/test_text_write_line_endings.py": ""}
        picked = local_ci.related_tests(["tools/launcher_i18n/fr.json"], list(texts), texts.__getitem__)
        self.assertIn("tests/test_leonida_launcher.py", picked)
        self.assertNotIn("tests/test_mandy_setup.py", picked)
        self.assertNotIn("tests/test_other.py", picked)
        self.assertIn("tests/test_docs_links.py", picked)
        picked = local_ci.related_tests(["tests/test_other.py"], list(texts), texts.__getitem__)
        self.assertIn("tests/test_other.py", picked)

    def test_cargo_cache_is_kept_in_local_app_data(self):
        path = local_ci.cargo_target_dir({"LOCALAPPDATA": "/lad"})
        self.assertEqual(path.replace("\\", "/"), "/lad/mandy-ci/cargo-target")

    def test_the_work_tree_is_reused_from_the_cache(self):
        self.assertEqual(local_ci.work_tree_dir({"LOCALAPPDATA": "/lad"}).replace("\\", "/"), "/lad/mandy-ci/work")
        self.assertEqual(local_ci.work_tree_dir({"XDG_CACHE_HOME": "/xdg"}).replace("\\", "/"), "/xdg/mandy-ci/work")


GB = local_ci.GB


class Resources(unittest.TestCase):
    def test_a_big_pc_leaves_two_threads_and_splits_python_and_rust(self):
        plan = local_ci.plan_jobs(24, 40 * GB)
        self.assertEqual(plan["usable"], 22)
        self.assertEqual(plan["python"], 7)
        self.assertEqual(plan["rust"], 15)
        self.assertEqual(plan["test_threads"], 15)

    def test_a_small_pc_leaves_one_thread(self):
        plan = local_ci.plan_jobs(4, 16 * GB)
        self.assertEqual(plan["usable"], 3)
        self.assertEqual((plan["python"], plan["rust"]), (1, 2))

    def test_little_free_ram_caps_rust_jobs(self):
        plan = local_ci.plan_jobs(16, 3 * GB)        # 3 GB / 1.5 GB = 2 jobs at most
        self.assertEqual(plan["rust"], 2)
        plan = local_ci.plan_jobs(16, 1 * GB)        # never below one
        self.assertEqual(plan["rust"], 1)

    def test_python_alone_gets_every_usable_thread(self):
        plan = local_ci.plan_jobs(12, 32 * GB, rust=False)
        self.assertEqual((plan["python"], plan["rust"]), (10, 0))

    def test_rust_alone_gets_every_usable_thread_within_ram(self):
        plan = local_ci.plan_jobs(12, 32 * GB, python=False)
        self.assertEqual((plan["python"], plan["rust"]), (0, 10))

    def test_jobs_override_and_unknown_values(self):
        self.assertEqual(local_ci.plan_jobs(24, 40 * GB, override=6)["usable"], 6)
        plan = local_ci.plan_jobs(None, None)
        self.assertEqual(plan["usable"], 1)
        self.assertEqual((plan["python"], plan["rust"]), (1, 1))


DIRS = {"leonida-gpu": "d3d12/crates/leonida-gpu", "leonida-shader": "d3d12/crates/leonida-shader",
        "leonida": "d3d12/apps/leonida", "xtask": "d3d12/xtask"}
DEPS = {"leonida": ["leonida-gpu", "leonida-shader"], "leonida-gpu": ["leonida-shader"], "leonida-shader": [],
        "xtask": []}


class Scope(unittest.TestCase):
    def test_docs_and_scripts_need_no_rust(self):
        self.assertEqual(local_ci.rust_scope(["d3d12/docs/switches.md", "README.md", "d3d12/scripts/play.ps1",
                                              "tools/leonida_launcher.py"], DIRS, DEPS), ("none", []))

    def test_one_crate_and_its_dependents(self):
        self.assertEqual(local_ci.rust_scope(["d3d12/crates/leonida-gpu/src/hwrt.rs"], DIRS, DEPS),
                         ("crates", ["leonida", "leonida-gpu"]))
        self.assertEqual(local_ci.rust_scope(["d3d12/crates/leonida-shader/src/a.rs"], DIRS, DEPS),
                         ("crates", ["leonida", "leonida-gpu", "leonida-shader"]))

    def test_cargo_files_and_stray_runtime_files_test_the_workspace(self):
        for path in ("d3d12/Cargo.lock", "d3d12/Cargo.toml", "d3d12/crates/leonida-gpu/Cargo.toml",
                     "d3d12/.cargo/config.toml", "d3d12/shaders/x.hlsl", "mods/a/b.rs"):
            self.assertEqual(local_ci.rust_scope([path], DIRS, DEPS), ("workspace", []), path)

    def test_without_crate_folders_any_runtime_file_is_workspace_wide(self):
        self.assertEqual(local_ci.rust_scope(["d3d12/crates/leonida-gpu/src/a.rs"], {}), ("workspace", []))
        self.assertEqual(local_ci.rust_scope(["d3d12/docs/x.md"], {}), ("none", []))

    def test_launcher_only_pull_request(self):
        changed = ["tools/leonida_launcher.py", "tools/launcher_i18n/fr.json", "tests/test_leonida_launcher.py"]
        self.assertEqual(local_ci.rust_scope(changed, DIRS, DEPS), ("none", []))
        self.assertFalse(local_ci.build_needed(changed))

    def test_the_shipped_build_runs_only_for_the_app_build_scripts_or_cargo_files(self):
        self.assertTrue(local_ci.build_needed(["d3d12/apps/leonida/src/main.rs"]))
        self.assertTrue(local_ci.build_needed(["d3d12/scripts/build-nvidia.ps1"]))
        self.assertTrue(local_ci.build_needed(["d3d12/Cargo.lock"]))
        self.assertFalse(local_ci.build_needed(["d3d12/crates/leonida-gpu/src/a.rs"]))
        self.assertFalse(local_ci.build_needed(["d3d12/scripts/play-nvidia.ps1"]))


class Linker(unittest.TestCase):
    def test_rust_lld_when_found_and_the_probe_links(self):
        env = local_ci.linker_env(True, r"C:\rust\rust-lld.exe", True)
        self.assertEqual(env["CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_LINKER"], r"C:\rust\rust-lld.exe")
        self.assertIn("lld-link", env["CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_RUSTFLAGS"])

    def test_default_linker_otherwise(self):
        self.assertEqual(local_ci.linker_env(True, None, False), {})
        self.assertEqual(local_ci.linker_env(True, r"C:\rust\rust-lld.exe", False), {})
        self.assertEqual(local_ci.linker_env(False, "/usr/bin/rust-lld", True), {})


if __name__ == "__main__":
    unittest.main()
