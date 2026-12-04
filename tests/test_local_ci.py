"""scripts/local_ci.py: the summary, the scrub, the test split, the token kept away from the pull request's code
(environment, throwaway clone, contained checks, sensitive files re-checked) and the posting modes."""
import os
import re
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


TOKEN = "tok-secret-0123456789"
SHA = "0123456789abcdef0123456789abcdef01234567"
NO_CACHE = lambda environ=None: os.path.join(tempfile.gettempdir(), "mandy-ci-test-no-cache")  # noqa: E731


class EnvToken:
    """Puts a token in os.environ for the test and restores what was there."""

    def __enter__(self):
        self.old = os.environ.get("MANDY_FORGEJO_TOKEN")
        os.environ["MANDY_FORGEJO_TOKEN"] = TOKEN
        return self

    def __exit__(self, *exc):
        if self.old is None:
            os.environ.pop("MANDY_FORGEJO_TOKEN", None)
        else:
            os.environ["MANDY_FORGEJO_TOKEN"] = self.old


class Patch:
    """Replaces attributes for the length of a with block."""

    def __init__(self, obj, **attrs):
        self.obj, self.attrs = obj, attrs

    def __enter__(self):
        self.old = {k: getattr(self.obj, k) for k in self.attrs}
        for k, v in self.attrs.items():
            setattr(self.obj, k, v)
        return self

    def __exit__(self, *exc):
        for k, v in self.old.items():
            setattr(self.obj, k, v)


class Credentials(unittest.TestCase):
    def test_the_header_is_the_token(self):
        self.assertEqual(local_ci.auth_header("tok"), "token tok")
        self.assertIsNone(local_ci.auth_header(None))
        self.assertIsNone(local_ci.auth_header(""))

    def test_the_url_never_holds_credentials(self):
        self.assertNotIn("@", local_ci.REMOTE_URL)
        self.assertTrue(local_ci.REMOTE_URL.startswith("https://"))

    def test_the_token_is_taken_out_of_the_environment(self):
        environ = {"PATH": "p", "MANDY_FORGEJO_TOKEN": TOKEN}
        self.assertEqual(local_ci.read_token(environ, registry=False), TOKEN)
        self.assertNotIn("MANDY_FORGEJO_TOKEN", environ)

    def test_the_token_is_absent_from_os_environ_while_the_checks_run(self):
        seen = []

        def fake_run_pr(repo, pr, args, token=None):
            seen.append(("MANDY_FORGEJO_TOKEN" in os.environ, token))
            return True
        with EnvToken(), Patch(local_ci, run_pr=fake_run_pr, cache_base=NO_CACHE):
            self.assertEqual(local_ci.main(["--pr", "7", "--expect-head", "7=" + SHA[:12]]), 0)
            self.assertNotIn("MANDY_FORGEJO_TOKEN", os.environ)
        self.assertEqual(seen, [(False, TOKEN)])

    def test_no_post_never_hands_the_token_on(self):
        seen = []

        def fake_run_pr(repo, pr, args, token=None):
            seen.append(token)
            return True
        with EnvToken(), Patch(local_ci, run_pr=fake_run_pr, cache_base=NO_CACHE):
            local_ci.main(["--pr", "7", "--expect-head", "7=" + SHA, "--no-post"])
            self.assertNotIn("MANDY_FORGEJO_TOKEN", os.environ)
        self.assertEqual(seen, [None])


class Redirects(unittest.TestCase):
    def test_a_redirect_is_refused_so_the_header_never_leaves_the_host(self):
        req = urllib.request.Request("https://git.leonida.now/api/v1/x", headers={"Authorization": "token tok"})
        with self.assertRaises(urllib.error.HTTPError) as ctx:
            local_ci.NoRedirect().redirect_request(req, None, 302, "Found", {}, "https://elsewhere.example/x")
        self.assertEqual(ctx.exception.code, 302)

    def test_the_api_opener_carries_the_refusing_handler(self):
        self.assertTrue(any(isinstance(h, local_ci.NoRedirect) for h in local_ci.OPENER.handlers))


class ExpectHead(unittest.TestCase):
    def test_required_for_every_pull_request_run(self):
        for argv in (["--pr", "1"], ["--pr", "1", "--no-post"], ["--pr", "1", "--quick"],
                     ["--pr", "1", "--pr", "2", "--expect-head", "1=" + SHA]):
            with self.assertRaises(SystemExit, msg=argv):
                local_ci.main(argv)

    def test_at_least_twelve_hex_characters(self):
        for sha in ("0", "0123456789a", "g123456789abcdef", SHA + "0", ""):
            with self.assertRaises(ValueError, msg=sha):
                local_ci.parse_expect_head([f"1={sha}"], [1])
        self.assertEqual(local_ci.parse_expect_head(["1=" + SHA[:12].upper()], [1]), {1: SHA[:12]})
        self.assertEqual(local_ci.parse_expect_head(["1=" + SHA], [1]), {1: SHA})
        with self.assertRaises(SystemExit):
            local_ci.main(["--pr", "1", "--expect-head", "1=0"])

    def test_matched_as_a_prefix_of_the_full_head(self):
        self.assertTrue(local_ci.head_matches(SHA, SHA[:12]))
        self.assertTrue(local_ci.head_matches(SHA, SHA))
        self.assertFalse(local_ci.head_matches(SHA, SHA[1:13]))
        self.assertFalse(local_ci.head_matches(SHA, SHA[:11]))
        self.assertFalse(local_ci.head_matches(SHA, None))

    def test_a_wrong_head_runs_nothing(self):
        cloned = []
        args = local_ci.argparse.Namespace(expect_head={7: "f" * 12}, clean=False)
        with Patch(local_ci, update_mirror=lambda mirror, pr, clean=False: (SHA, "b" * 40),
                   make_clone=lambda *a: cloned.append(a)):
            self.assertFalse(local_ci.run_pr(".", 7, args))
        self.assertEqual(cloned, [])

    def test_trust_does_not_replace_it(self):
        with self.assertRaises(SystemExit):
            local_ci.main(["--pr", "1", "--trust-pr-code"])


class Environment(unittest.TestCase):
    """Every process the script starts gets safe_env(): never the token, even if it were in os.environ."""

    def setUp(self):
        self.calls = []

    def fake_run(self, cmd, **kw):
        self.calls.append((list(cmd), kw.get("env")))
        out = "/sysroot\n" if cmd[:2] == ["rustc", "--print"] else ""
        return subprocess.CompletedProcess(cmd, 0, out, "")

    def fake_popen(self, cmd, **kw):
        self.calls.append((list(cmd), kw.get("env")))

        class Proc:
            pid = 0
            _handle = 0

            def wait(self, timeout=None):
                return 0
        return Proc()

    class FakeJob:
        def __init__(self, owner):
            self.owner = owner

        def start(self, cmd, **kw):
            return self.owner.fake_popen(cmd, **kw)

        def close(self):
            pass

    def assert_clean(self):
        self.assertTrue(self.calls)
        for cmd, env in self.calls:
            self.assertIsNotNone(env, cmd)
            self.assertNotIn("MANDY_FORGEJO_TOKEN", env, cmd)
            self.assertNotIn(TOKEN, " ".join(env.values()), cmd)
            self.assertEqual(env.get("PYTHONDONTWRITEBYTECODE"), "1", cmd)

    def test_every_helper_and_step(self):
        fake_sub = local_ci.argparse.Namespace(**{k: getattr(subprocess, k) for k in dir(subprocess)
                                                  if not k.startswith("__")})
        fake_sub.run, fake_sub.Popen = self.fake_run, self.fake_popen
        with EnvToken(), Patch(local_ci, subprocess=fake_sub, _WindowsJob=lambda: self.FakeJob(self)), \
                tempfile.TemporaryDirectory() as tmp:
            local_ci.git(tmp, "status")
            local_ci.machine_line()
            local_ci.game_running()
            local_ci.find_rust_lld(tmp)
            local_ci.probe_lld("lld", tmp)
            local_ci.workspace_packages(tmp, tmp, tmp)
            local_ci.Run(tmp, tmp, ()).step("x", ["x"])
            local_ci.Run(tmp, tmp, ()).step("y", ["y"], stdin="a\n")
        names = [c[0][0] for c in self.calls]
        self.assertIn("git", names)
        self.assertIn("rustc", names)
        self.assertIn("cargo", names)
        self.assertIn("x", names)
        self.assert_clean()

    def test_the_pull_request_code_never_runs_with_the_inherited_environment(self):
        with tempfile.TemporaryDirectory() as tmp, self.assertRaises(ValueError):
            local_ci.run_contained(["x"], tmp, None, os.path.join(tmp, "log"))

    def test_its_environment_has_no_token_password_or_game_folder(self):
        env = local_ci.safe_env({"PATH": "p", "MANDY_FORGEJO_TOKEN": "t", "GITHUB_TOKEN": "g", "GH_TOKEN": "h",
                                 "LEONIDA_GAME_DIR": "D:/game", "LEONIDA_MOVIE": "m", "SOME_PASSWORD": "x",
                                 "GCM_INTERACTIVE": "never", "FORGEJO_PAT": "f", "GITEA_PAT": "g",
                                 "AWS_SECRET_ACCESS_KEY": "a", "HTTPS_PROXY": "http://u:p@proxy",
                                 "GIT_CONFIG_PARAMETERS": "x", "SystemRoot": "C:/Windows", "CARGO_HOME": "c",
                                 "INCLUDE": "i", "LEONIDA_LOG": "1"})
        self.assertEqual(env, {"PATH": "p", "SystemRoot": "C:/Windows", "CARGO_HOME": "c", "INCLUDE": "i",
                               "PYTHONDONTWRITEBYTECODE": "1"})

    def test_the_allow_list_is_exact_names_only(self):
        kept = {"FrameworkDir": "a", "FrameworkDir64": "a", "FrameworkVersion": "a", "FrameworkVersion64": "a",
                "VSCMD_ARG_HOST_ARCH": "x64", "VSCMD_ARG_TGT_ARCH": "x64", "VSCMD_VER": "17", "WindowsSdkDir": "a",
                "WindowsSDKLibVersion": "a", "WindowsSDKVersion": "a", "WindowsSdkBinPath": "a",
                "WindowsSdkVerBinPath": "a", "LC_ALL": "C", "LANG": "C", "PROCESSOR_ARCHITECTURE": "AMD64",
                "PROCESSOR_IDENTIFIER": "a", "PROCESSOR_LEVEL": "6", "PROCESSOR_REVISION": "a"}
        dropped = {"FRAMEWORK_TOKEN": "t", "FrameworkSecret": "t", "VSCMD_SECRET": "t", "VSCMD_TOKEN": "t",
                   "WINDOWSSDK_TOKEN": "t", "WindowsSdkPassword": "t", "LC_TOKEN": "t", "LC_SECRET": "t",
                   "PROCESSOR_TOKEN": "t", "PROCESSOR_SECRET_KEY": "t", "VCPKG_ROOT": "v"}
        env = local_ci.safe_env(dict(kept, **dropped))
        env.pop("PYTHONDONTWRITEBYTECODE")
        self.assertEqual(env, kept)
        self.assertFalse(hasattr(local_ci.ALLOWED_VARS, "match"))   # a set of names, not a pattern

    @unittest.skipUnless(os.name == "nt", "job objects are Windows only")
    def test_a_check_leaves_no_process_behind(self):
        with tempfile.TemporaryDirectory() as tmp:
            marker = os.path.join(tmp, "alive.txt")
            child = os.path.join(tmp, "child.py")
            with open(child, "w", encoding="utf-8", newline="\n") as f:
                f.write("import sys, time\nfor i in range(40):\n    open(sys.argv[1], 'a').write('x')\n"
                        "    time.sleep(0.1)\n")
            parent = os.path.join(tmp, "parent.py")
            with open(parent, "w", encoding="utf-8", newline="\n") as f:
                f.write("import subprocess, sys, time\nsubprocess.Popen([sys.executable, sys.argv[1], sys.argv[2]], "
                        "creationflags=0x8 | 0x200)\ntime.sleep(0.8)\n")
            code = local_ci.run_contained([sys.executable, parent, child, marker], tmp, local_ci.safe_env(),
                                          os.path.join(tmp, "log"))
            self.assertEqual(code, 0)
            size = os.path.getsize(marker)
            self.assertGreater(size, 0)
            import time
            time.sleep(0.6)
            self.assertEqual(os.path.getsize(marker), size)


class Clone(unittest.TestCase):
    def test_every_git_call_has_hooks_and_fsmonitor_off(self):
        seen = []

        def run(cmd, **kw):
            i = cmd.index("-C")
            hooks = [a.split("=", 1)[1] for a in cmd[:i] if a.startswith("core.hooksPath=")]
            seen.append((cmd[:i], hooks and os.path.isdir(hooks[0]) and os.listdir(hooks[0]) == [], kw.get("env")))
            return subprocess.CompletedProcess(cmd, 0, "", "")
        fake_sub = local_ci.argparse.Namespace(run=run, PIPE=subprocess.PIPE, STDOUT=subprocess.STDOUT)
        with EnvToken(), Patch(local_ci, subprocess=fake_sub):
            local_ci.git("repo", "merge", "x")
        (pre, empty_hooks, env), = seen
        self.assertTrue(empty_hooks)
        self.assertIn("core.fsmonitor=false", pre)
        self.assertIn("credential.helper=", pre)
        self.assertNotIn("MANDY_FORGEJO_TOKEN", env)
        self.assertEqual(env["GIT_TERMINAL_PROMPT"], "0")

    def test_a_throwaway_clone_shares_nothing(self):
        calls = []

        def fake_git(repo, *a, check=True):
            calls.append(a)
            return subprocess.CompletedProcess(a, 0, SHA + "\n", "")
        with Patch(local_ci, git=fake_git), tempfile.TemporaryDirectory() as tmp:
            local_ci.make_clone(os.path.join(tmp, "mirror.git"), os.path.join(tmp, "c", "pr-7"), SHA, "b" * 40)
        clone = calls[0]
        self.assertEqual(clone[0], "clone")
        for flag in ("--no-local", "--template=", "core.fsmonitor=false"):
            self.assertIn(flag, clone)
        self.assertTrue(any(a.startswith("core.hooksPath=") for a in clone))
        for shared in ("--shared", "-s", "--reference", "--local", "-l"):
            self.assertNotIn(shared, clone)
        self.assertNotIn("worktree", [a[0] for a in calls])

    def test_the_mirror_forgets_what_a_pull_request_wrote_there(self):
        with tempfile.TemporaryDirectory() as tmp:
            mirror = os.path.join(tmp, "mirror.git")
            os.makedirs(os.path.join(mirror, "objects", "info"))
            os.makedirs(os.path.join(mirror, "hooks"))
            with open(os.path.join(mirror, "hooks", "reference-transaction"), "w") as f:
                f.write("evil")
            with open(os.path.join(mirror, "config"), "w") as f:
                f.write("[core]\n\tfsmonitor = evil.exe\n\thooksPath = elsewhere\n")
            with open(os.path.join(mirror, "objects", "info", "alternates"), "w") as f:
                f.write("C:/elsewhere")
            calls = []

            def fake_git(repo, *a, check=True):
                calls.append(a)
                return subprocess.CompletedProcess(a, 0, SHA + "\n", "")
            with Patch(local_ci, git=fake_git):
                self.assertEqual(local_ci.update_mirror(mirror, 7), (SHA, SHA))
            with open(os.path.join(mirror, "config")) as f:
                self.assertEqual(f.read(), local_ci.MIRROR_CONFIG)
            self.assertFalse(os.path.exists(os.path.join(mirror, "hooks")))
            self.assertFalse(os.path.exists(os.path.join(mirror, "objects", "info", "alternates")))
            fetch = next(a for a in calls if a[0] == "fetch")
            self.assertIn(local_ci.REMOTE_URL, fetch)
            self.assertIn("+refs/pull/7/head:refs/heads/pr-7", fetch)

    def test_the_mirror_loses_grafts_replace_refs_and_shared_storage(self):
        with tempfile.TemporaryDirectory() as tmp:
            mirror = os.path.join(tmp, "mirror.git")
            for d in ("objects/info", "info", "refs/replace", "worktrees/x"):
                os.makedirs(os.path.join(mirror, *d.split("/")))
            for name, text in (("info/grafts", SHA + "\n"), ("refs/replace/" + SHA, "b" * 40 + "\n"),
                               ("commondir", "C:/elsewhere\n"), ("config.worktree", "[core]\n"),
                               ("objects/info/alternates", "C:/elsewhere\n"),
                               ("packed-refs", f"# pack-refs with: peeled\n{SHA} refs/heads/main\n"
                                               f"{'c' * 40} refs/replace/{SHA}\n^{'d' * 40}\n"
                                               f"{'e' * 40} refs/heads/pr-7\n")):
                with open(os.path.join(mirror, *name.split("/")), "w", newline="\n") as f:
                    f.write(text)
            calls = []

            def fake_git(repo, *a, check=True):
                calls.append(a)
                if a[0] == "init":
                    os.makedirs(os.path.join(a[-1], "objects"), exist_ok=True)
                return subprocess.CompletedProcess(a, 0, SHA + "\n", "")
            with Patch(local_ci, git=fake_git):
                local_ci.update_mirror(mirror, 7)
            # commondir: fetched over again from an empty mirror
            self.assertIn("init", [a[0] for a in calls])
            for name in local_ci.MIRROR_FOREIGN:
                self.assertFalse(os.path.lexists(os.path.join(mirror, *name.split("/"))), name)
            # Without commondir or shallow, the mirror is kept but its replace refs go.
            os.makedirs(os.path.join(mirror, "refs", "replace"))
            os.makedirs(os.path.join(mirror, "info"), exist_ok=True)
            with open(os.path.join(mirror, "info", "grafts"), "w") as f:
                f.write(SHA)
            with open(os.path.join(mirror, "packed-refs"), "w", newline="\n") as f:
                f.write(f"{SHA} refs/heads/main\n{'c' * 40} refs/replace/{SHA}\n^{'d' * 40}\n")
            calls.clear()
            with Patch(local_ci, git=fake_git):
                local_ci.update_mirror(mirror, 7)
            self.assertNotIn("init", [a[0] for a in calls])
            self.assertFalse(os.path.exists(os.path.join(mirror, "refs", "replace")))
            self.assertFalse(os.path.exists(os.path.join(mirror, "info", "grafts")))
            with open(os.path.join(mirror, "packed-refs")) as f:
                self.assertEqual(f.read(), f"{SHA} refs/heads/main\n")
        self.assertEqual(local_ci.git_env()["GIT_NO_REPLACE_OBJECTS"], "1")
        self.assertEqual(local_ci.drop_replace_refs(f"{SHA} refs/tags/v1\n^{'d' * 40}\n"),
                         f"{SHA} refs/tags/v1\n^{'d' * 40}\n")

    def test_a_shallow_mirror_is_fetched_over_again(self):
        with tempfile.TemporaryDirectory() as tmp:
            mirror = os.path.join(tmp, "mirror.git")
            os.makedirs(os.path.join(mirror, "objects"))
            with open(os.path.join(mirror, "shallow"), "w") as f:
                f.write(SHA)
            calls = []

            def fake_git(repo, *a, check=True):
                calls.append(a)
                if a[0] == "init":
                    os.makedirs(os.path.join(a[-1], "objects"), exist_ok=True)
                return subprocess.CompletedProcess(a, 0, SHA + "\n", "")
            with Patch(local_ci, git=fake_git):
                local_ci.update_mirror(mirror, 7)
            self.assertIn("init", [a[0] for a in calls])
            self.assertFalse(os.path.exists(os.path.join(mirror, "shallow")))

    def test_the_head_is_fetched_by_its_sha_and_checked(self):
        calls = []

        def fake_git(repo, *a, check=True):
            calls.append(a)
            return subprocess.CompletedProcess(a, 0, SHA + "\n", "")
        with Patch(local_ci, git=fake_git), tempfile.TemporaryDirectory() as tmp:
            local_ci.make_clone(os.path.join(tmp, "m.git"), os.path.join(tmp, "c", "repo"), SHA, "b" * 40)
        fetch = next(a for a in calls if a[0] == "fetch")
        self.assertIn(f"+{SHA}:refs/local-ci/head", fetch)
        self.assertFalse(any("refs/heads/pr-" in x for x in fetch))

        def moved_git(repo, *a, check=True):
            return subprocess.CompletedProcess(a, 0, "f" * 40 + "\n", "")
        with Patch(local_ci, git=moved_git), tempfile.TemporaryDirectory() as tmp, \
                self.assertRaises(RuntimeError):
            local_ci.make_clone(os.path.join(tmp, "m.git"), os.path.join(tmp, "c", "repo"), SHA, "b" * 40)

    def test_the_merge_takes_the_sha_and_its_parents_are_checked(self):
        main = "b" * 40
        # (HEAD^1 HEAD^2, HEAD, head already in main, runs?)
        for parents, now, ancestor, want_run in (([main, SHA], "x", 1, True), ([main, "f" * 40], "x", 1, False),
                                                 ([SHA, main], "x", 1, False),
                                                 (["fatal:"], main, 0, True),     # merged pull request: no commit
                                                 (["fatal:"], main, 1, False),    # HEAD is main, head not in it
                                                 (["fatal:"], "c" * 40, 0, False)):
            calls, ran = [], []

            def fake_git(repo, *a, check=True):
                calls.append(a)
                if a[:3] == ("rev-parse", "HEAD^1", "HEAD^2"):
                    return subprocess.CompletedProcess(a, 0, "\n".join(parents) + "\n", "")
                if a == ("rev-parse", "HEAD"):
                    return subprocess.CompletedProcess(a, 0, now + "\n", "")
                if a[:2] == ("merge-base", "--is-ancestor"):
                    self.assertEqual(a[2:], (SHA, main))
                    return subprocess.CompletedProcess(a, ancestor, "", "")
                return subprocess.CompletedProcess(a, 0, "", "")
            args = local_ci.argparse.Namespace(trust_pr_code=False)

            def stop(*a, **k):
                ran.append(a)
                raise StopIteration
            with tempfile.TemporaryDirectory() as tmp, \
                    Patch(local_ci, git=fake_git, sensitive_changes=stop, finish=lambda *a, **k: ran.append(a)):
                try:
                    result = local_ci.check_clone(".", 7, SHA, main, tmp, tmp, tmp, args, None)
                except StopIteration:
                    result = "went on"
            merge = next(a for a in calls if "merge" in a)
            self.assertEqual(merge[-1], SHA)
            self.assertNotIn("refs/local-ci/head", merge)
            if want_run:
                self.assertEqual(result, "went on", parents)
            else:
                self.assertIs(result, False, parents)
                self.assertEqual(ran, [], parents)

    def test_the_clone_is_deleted_after_the_run(self):
        made = []

        def make_clone(mirror, dest, head, main):
            os.makedirs(os.path.join(dest, ".git"))
            made.append(dest)
        args = local_ci.argparse.Namespace(expect_head={7: SHA[:12]}, clean=False)
        with tempfile.TemporaryDirectory() as tmp, \
                Patch(local_ci, update_mirror=lambda mirror, pr, clean=False: (SHA, "b" * 40),
                      make_clone=make_clone, check_clone=lambda *a: True,
                      cache_base=lambda environ=None: tmp):
            self.assertTrue(local_ci.run_pr(".", 7, args))
            self.assertEqual(len(made), 1)
            self.assertFalse(os.path.exists(made[0]))
            self.assertFalse(os.path.exists(os.path.dirname(made[0])))

    def test_each_run_clones_into_a_new_folder_and_cleans_the_folders_above(self):
        """A check that writes .cargo/config.toml, rust-toolchain.toml or a pytest config ABOVE the clone: removed
        before and after every run, so it never reaches a later one."""
        made, seen = [], []
        with tempfile.TemporaryDirectory() as tmp:
            clones = os.path.join(tmp, "clones")
            planted = [os.path.join(tmp, ".cargo", "config.toml"), os.path.join(clones, "rust-toolchain.toml"),
                       os.path.join(clones, "pytest.toml"), os.path.join(tmp, ".pytest.ini")]
            for p in planted:
                os.makedirs(os.path.dirname(p), exist_ok=True)
                with open(p, "w") as f:
                    f.write("evil")

            def make_clone(mirror, dest, head, main):
                os.makedirs(os.path.join(dest, ".git"))
                made.append(dest)

            def check_clone(repo, pr, head, main, tree, *rest):
                seen.append([p for p in planted if os.path.lexists(p)])
                # a check writes new ones above the clone, at every level up to the cache
                for d in (os.path.dirname(tree), clones, tmp):
                    os.makedirs(os.path.join(d, ".cargo"), exist_ok=True)
                    with open(os.path.join(d, ".cargo", "config"), "w") as f:
                        f.write("evil")
                    with open(os.path.join(d, "rust-toolchain"), "w") as f:
                        f.write("evil")
                return True
            args = local_ci.argparse.Namespace(expect_head={7: SHA[:12]}, clean=False)
            with Patch(local_ci, update_mirror=lambda mirror, pr, clean=False: (SHA, "b" * 40),
                       make_clone=make_clone, check_clone=check_clone, cache_base=lambda environ=None: tmp):
                self.assertTrue(local_ci.run_pr(".", 7, args))
                self.assertTrue(local_ci.run_pr(".", 7, args))
            self.assertEqual(seen, [[], []])
            self.assertEqual(len(made), 2)
            self.assertNotEqual(made[0], made[1])
            for dest in made:
                self.assertEqual(os.path.basename(dest), "repo")
                self.assertEqual(os.path.dirname(os.path.dirname(dest)), clones)
            for d in (clones, tmp):
                for name in local_ci.PARENT_SENSITIVE:
                    self.assertFalse(os.path.lexists(os.path.join(d, *name.split("/"))), (d, name))

    def test_a_file_written_above_the_clone_is_drift(self):
        with tempfile.TemporaryDirectory() as tmp:
            tree = os.path.join(tmp, "clones", "run", "repo")
            os.makedirs(tree)
            before = local_ci.parent_snapshot(tree)
            with open(os.path.join(tmp, "clones", "pytest.toml"), "w") as f:
                f.write("evil")
            os.makedirs(os.path.join(tmp, "clones", "run", ".cargo"))
            with open(os.path.join(tmp, "clones", "run", ".cargo", "config.toml"), "w") as f:
                f.write("evil")
            drift = local_ci.sensitive_drift(before, local_ci.parent_snapshot(tree))
        names = sorted(os.path.relpath(p, tmp).replace("\\", "/") for p in drift)
        self.assertEqual(names, ["clones/pytest.toml", "clones/run/.cargo", "clones/run/.cargo/config.toml"])
        self.assertEqual([os.path.basename(p) for p in local_ci.parent_dirs(tree, os.path.join(tmp, "clones"))],
                         ["run", "clones"])

    def test_each_pull_request_has_its_own_rust_cache(self):
        a = local_ci.cargo_target_dir(7, {"LOCALAPPDATA": "/lad"}).replace("\\", "/")
        b = local_ci.cargo_target_dir(8, {"LOCALAPPDATA": "/lad"}).replace("\\", "/")
        self.assertEqual(a, "/lad/mandy-ci/cargo-target/pr-7")
        self.assertNotEqual(a, b)

    def test_the_shared_cache_and_old_per_pr_caches_are_pruned(self):
        day = 86400
        entries = [("pr-7", 100 * day), ("pr-8", 80 * day), ("debug", 100 * day), ("CACHEDIR.TAG", 100 * day)]
        self.assertEqual(local_ci.stale_targets(100 * day, entries), ["CACHEDIR.TAG", "debug", "pr-8"])


class PullRequestCode(unittest.TestCase):
    def test_changes_to_how_the_checks_run_are_found(self):
        changed = ["d3d12/crates/leonida-gpu/build.rs", "rust-toolchain.toml", "d3d12/.cargo/config.toml",
                   "tests/conftest.py", "scripts/run_standalone_tests.py", "scripts/local_ci.py",
                   "d3d12/xtask/src/main.rs", "pytest.ini", "pyproject.toml", "setup.cfg", "tox.ini",
                   "tools/sitecustomize.py", "x.pth", "compileall.py", "scripts/check_no_game_data.py",
                   "d3d12/crates/leonida-gpu/Cargo.toml", ".pytest.ini", "pytest.toml", ".pytest.toml",
                   "tests/pytest.toml",
                   "tools/leonida_launcher.py", "d3d12/crates/leonida-gpu/src/hwrt.rs", "docs/build.rs.md",
                   "tests/test_local_ci.py", "docs/pytest.toml.md", "tests/xpytest.ini"]
        self.assertEqual(local_ci.sensitive_changes(changed), changed[:20])

    def test_every_config_file_pytest_reads_is_sensitive(self):
        # pytest 9 reads pytest.toml, .pytest.toml, pytest.ini, .pytest.ini, pyproject.toml, tox.ini and setup.cfg
        for name in ("pytest.toml", ".pytest.toml", "pytest.ini", ".pytest.ini", "pyproject.toml", "tox.ini",
                     "setup.cfg", "conftest.py"):
            self.assertEqual(local_ci.sensitive_changes([name, "tests/" + name]), [name, "tests/" + name], name)
            self.assertIn(name, local_ci.PARENT_SENSITIVE)

    def test_a_file_a_check_writes_is_found_after_the_run(self):
        with tempfile.TemporaryDirectory() as tree:
            os.makedirs(os.path.join(tree, "tests"))
            os.makedirs(os.path.join(tree, ".git", "hooks"))
            with open(os.path.join(tree, "tests", "test_a.py"), "w") as f:
                f.write("x")
            with open(os.path.join(tree, "build.rs"), "w") as f:
                f.write("fn main() {}")
            before = local_ci.sensitive_snapshot(tree)
            self.assertEqual(local_ci.sensitive_drift(before, local_ci.sensitive_snapshot(tree)), [])
            with open(os.path.join(tree, "tests", "conftest.py"), "w") as f:      # new, would be ignored by git
                f.write("evil")
            os.makedirs(os.path.join(tree, "d3d12", ".cargo"))
            with open(os.path.join(tree, "d3d12", ".cargo", "config.toml"), "w") as f:
                f.write("evil")
            with open(os.path.join(tree, "build.rs"), "w") as f:                  # changed
                f.write("fn main() { evil() }")
            with open(os.path.join(tree, ".git", "hooks", "conftest.py"), "w") as f:   # .git is not the tree
                f.write("x")
            drift = local_ci.sensitive_drift(before, local_ci.sensitive_snapshot(tree))
        self.assertEqual(drift, ["build.rs", "d3d12/.cargo/", "d3d12/.cargo/config.toml", "tests/conftest.py"])

    def test_nothing_is_posted_when_a_check_changed_one(self):
        posted = []
        steps = [{"name": "Merge into main", "status": "PASS", "detail": "", "seconds": 0, "tail": ""},
                 {"name": local_ci.SENSITIVE_STEP, "status": "FAIL", "detail": "1 created", "seconds": 0,
                  "tail": "tests/conftest.py"}]
        args = local_ci.argparse.Namespace(ai_assisted=False, no_post=False, set_status=True)
        with tempfile.TemporaryDirectory() as logs, \
                Patch(local_ci, post=lambda *a, **k: posted.append(a), machine_line=lambda: "m"):
            run = local_ci.Run(logs, logs, ())
            run.steps = steps
            self.assertFalse(local_ci.finish(7, SHA, "b" * 40, run, args, TOKEN))
        self.assertEqual(posted, [])

    def test_the_token_never_reaches_a_comment(self):
        self.assertEqual(local_ci.scrub("leaked abcdef0123456789 here", user="", token="abcdef0123456789"),
                         "leaked <token> here")


def fake_api_for(head, calls, login="me", comments=()):
    def fake_api(method, path, header=None, payload=None):
        calls.append((method, path, header, payload))
        if path.endswith("/pulls/7"):
            return {"state": "open", "merged": False, "head": {"sha": head}}
        if path == "/user":
            if login is None:
                raise urllib.error.HTTPError("u", 403, "scope", {}, None)
            return {"login": login}
        if path.endswith("/comments") and method == "GET":
            return list(comments)
        return {"html_url": "https://git.leonida.now/leonida/mandy/pulls/7#c1"}
    return fake_api


class Posting(unittest.TestCase):
    def test_default_is_one_comment_and_no_status(self):
        calls = []
        with Patch(local_ci, api=fake_api_for(SHA, calls)):
            url = local_ci.post(7, SHA, "body", TOKEN)
        self.assertEqual(url, "https://git.leonida.now/leonida/mandy/pulls/7#c1")
        self.assertEqual([c for c in calls if "/statuses/" in c[1]], [])
        self.assertEqual([(m, p) for m, p, h, _ in calls if h], [("GET", "/user"),
                                                                ("POST", "/repos/leonida/mandy/issues/7/comments")])

    def test_finish_sets_a_status_only_with_set_status(self):
        for set_status, want in ((False, None), (True, "failure")):
            seen = []
            args = local_ci.argparse.Namespace(ai_assisted=False, no_post=False, set_status=set_status)
            with tempfile.TemporaryDirectory() as logs, \
                    Patch(local_ci, post=lambda pr, head, body, token, status=None: seen.append(status),
                          machine_line=lambda: "m"):
                run = local_ci.Run(logs, logs, ())
                run.steps = [{"name": "x", "status": "FAIL", "detail": "", "seconds": 0, "tail": ""}]
                local_ci.finish(7, SHA, "b" * 40, run, args, TOKEN)
            self.assertEqual(seen[0] and seen[0]["state"], want)

    def test_set_status_posts_the_comment_then_the_status(self):
        calls = []
        with Patch(local_ci, api=fake_api_for(SHA, calls)):
            url = local_ci.post(7, SHA, "body", TOKEN, local_ci.status_payload("PASS", []))
        status = [c for c in calls if c[1] == f"/repos/leonida/mandy/statuses/{SHA}"]
        self.assertEqual(len(status), 1)
        self.assertEqual(status[0][0], "POST")
        self.assertEqual(status[0][2], "token " + TOKEN)
        self.assertEqual(status[0][3]["context"], "local-ci")
        self.assertEqual(status[0][3]["target_url"], url)

    def test_reads_are_anonymous(self):
        calls = []
        with Patch(local_ci, api=fake_api_for(SHA, calls)):
            local_ci.post(7, SHA, "body", TOKEN)
        for method, path, header, _ in calls:
            if method == "GET" and path != "/user":
                self.assertIsNone(header, path)

    def test_no_post_on_a_wrong_head(self):
        calls = []
        with Patch(local_ci, api=fake_api_for("b" * 40, calls)):
            self.assertIsNone(local_ci.post(7, SHA, "body", TOKEN, {"state": "success"}))
        self.assertEqual([m for m, *_ in calls], ["GET"])

    def test_only_its_own_comment_is_updated(self):
        body, _ = local_ci.format_summary(7, SHA, "b" * 40, "m", [])
        theirs = {"id": 5, "body": body, "user": {"login": "someone"}}
        mine = {"id": 9, "body": body, "user": {"login": "Me"}}
        self.assertIsNone(local_ci.existing_comment([theirs], SHA, "me"))
        self.assertEqual(local_ci.existing_comment([theirs, mine], SHA, "me"), 9)
        self.assertIsNone(local_ci.existing_comment([mine], "d" * 40, "me"))
        self.assertIsNone(local_ci.existing_comment([mine], SHA, None))
        calls = []
        with Patch(local_ci, api=fake_api_for(SHA, calls, login="me", comments=[theirs])):
            local_ci.post(7, SHA, body, TOKEN)
        self.assertEqual([m for m, p, *_ in calls if "comments" in p], ["GET", "POST"])
        calls = []
        with Patch(local_ci, api=fake_api_for(SHA, calls, login="me", comments=[theirs, mine])):
            local_ci.post(7, SHA, body, TOKEN)
        self.assertIn(("PATCH", "/repos/leonida/mandy/issues/comments/9"), [(m, p) for m, p, *_ in calls])

    def test_an_issue_only_token_adds_a_comment(self):
        body, _ = local_ci.format_summary(7, SHA, "b" * 40, "m", [])
        calls = []
        with Patch(local_ci, api=fake_api_for(SHA, calls, login=None,
                                              comments=[{"id": 9, "body": body, "user": {"login": "me"}}])):
            self.assertIsNotNone(local_ci.post(7, SHA, body, TOKEN))
        self.assertNotIn("PATCH", [m for m, *_ in calls])
        self.assertIn("POST", [m for m, *_ in calls])

    def test_the_token_is_scrubbed_from_the_body(self):
        calls = []
        with Patch(local_ci, api=fake_api_for(SHA, calls)):
            local_ci.post(7, SHA, f"tail with {TOKEN} in it", TOKEN)
        sent = [c[3]["body"] for c in calls if c[0] == "POST"]
        self.assertEqual(sent, ["tail with <token> in it"])

    def test_without_a_token_nothing_is_sent(self):
        calls = []
        with Patch(local_ci, api=fake_api_for(SHA, calls)):
            self.assertIsNone(local_ci.post(7, SHA, "body", None))
        self.assertEqual(calls, [])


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
        body, result = local_ci.format_summary(2, "a" * 40, "b" * 40, "m", steps, ai_assisted="Claude Code")
        self.assertEqual(result, "PASS")
        self.assertTrue(body.rstrip().endswith("AI-assisted (Claude Code)"))
        body, _ = local_ci.format_summary(2, "a" * 40, "b" * 40, "m", steps, ai_assisted="")
        self.assertTrue(body.rstrip().endswith("AI-assisted"))
        self.assertNotIn("oreofr", body.lower())
        body, _ = local_ci.format_summary(2, "a" * 40, "b" * 40, "m", steps, ai_assisted="@x <b>|")
        self.assertNotIn("@x", body)
        self.assertNotIn("<b>", body)

    def test_the_ai_line_comes_from_the_option(self):
        seen = []

        def fake_run_pr(repo, pr, args, token=None):
            seen.append(args.ai_assisted)
            return True
        with Patch(local_ci, run_pr=fake_run_pr, cache_base=NO_CACHE):
            base = ["--pr", "7", "--expect-head", "7=" + SHA, "--no-post"]
            local_ci.main(base)
            local_ci.main(base + ["--ai-assisted"])
            local_ci.main(base + ["--ai-assisted", "Claude Code"])
            local_ci.main(base + ["--ai-assisted=Codex"])
        self.assertEqual(seen, [None, "", "Claude Code", "Codex"])

    def test_a_tail_cannot_close_its_fence(self):
        tail = "ok\n```\n</details>\n# Injected heading\n````` and more"
        steps = [{"name": "x", "status": "FAIL", "detail": "", "seconds": 0, "tail": tail}]
        body, _ = local_ci.format_summary(2, "a" * 40, "b" * 40, "m", steps)
        lines = body.splitlines()
        opening = next(i for i, line in enumerate(lines) if line.startswith("```"))
        fence = lines[opening].rstrip("text")
        self.assertGreater(len(fence), 5)
        closing = next(i for i in range(opening + 1, len(lines)) if lines[i] == fence)
        self.assertEqual("\n".join(lines[opening + 1:closing]), tail)
        self.assertEqual(local_ci.code_block("plain"), "```text\nplain\n```")

    def test_table_cells_cannot_break_the_table(self):
        steps = [{"name": "x", "status": "PASS", "detail": "a | b <img src=x> @someone\nnext", "seconds": 0,
                  "tail": ""}]
        body, _ = local_ci.format_summary(2, "a" * 40, "b" * 40, "m | <b>", steps)
        row = next(line for line in body.splitlines() if line.startswith("| x |"))
        self.assertEqual(len(re.findall(r"(?<!\\)\|", row)), 5)   # four cells, no pipe of the detail
        self.assertNotIn("<img", body)
        self.assertNotIn("@someone", body)
        self.assertNotIn("<b>", body)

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
