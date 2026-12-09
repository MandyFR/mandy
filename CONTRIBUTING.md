# Contributing

Thanks for helping. A few rules keep the project safe to host:

- **No game data, ever.** That covers archives, the executable, carved files, shaders (DXBC, FSSM, disassembly,
  SPIR-V), textures, models, audio, videos, and reports or logs that quote them. `.gitignore` blocks the common
  types; check `git status` and run `python -I scripts/check_no_game_data.py` before committing.
- **No keys, decryption or protection workarounds**, and no links to where to get them. The tools only read files
  that are already plain on disk.
- **Nothing online:** no Xbox Live or Rockstar services or domains.
- Short excerpts needed to explain a format (a few header bytes, one instruction sequence) are fine in docs and
  comments.

## Before you start

Claim the work in [the coordination issue][claims] first: the open issue titled "Coordinating who works on what" (it
moves to a new issue when the thread gets long, so the link searches for it). Check its tables and the open pull
requests, post `claiming: <ID>` there (or a one-line description for something not listed yet), and put the ID in
your pull request. When the pull request is open, post `done: <ID> -> #<PR>` there. Found something that needs doing
but won't do it yourself? Post `finding: <one line>` there, with where it is and why it matters, and it goes on the
list for others. When two pull requests overlap anyway, the one that lands first is merged and the other is asked to
rebase or close. Pull requests target `main`.

The original repository (`ItsNotRexed/Leonida`) went private on 23 November 2026, and its issues and pull requests
went with it. A `#N` from before that date is an **old** number and links nowhere now (including old #166 and #313):

- Old open issues are indexed by title in [#18](https://git.leonida.now/leonida/mandy/issues/18); open a new issue
  here and link the index to carry one on.
- Old open pull requests are kept as `old-pr/<old number>` branches in
  [#17](https://git.leonida.now/leonida/mandy/issues/17); rebase on `main`, keep the author's commits and open a
  pull request here.
- A GPU test result is a pull request adding a file to [`gpu-test-results/`](gpu-test-results);
  [docs/testing.md](docs/testing.md) covers how to run the suite.
- The plan and status of the D3D12 → Vulkan layer are in [docs/d3d12_vulkan.md](docs/d3d12_vulkan.md).

[claims]: https://git.leonida.now/leonida/mandy/issues?state=open&q=Coordinating+who+works+on+what

## Working on the code

- **Engineering bar:** fix root causes instead of stacking workarounds, and keep changes simple, clean, modular,
  maintainable and performant (see [AGENTS.md](AGENTS.md#engineering-bar)).
- **Python tools:** run with `python -I` and use only the standard library unless noted in
  [AGENTS.md](AGENTS.md#conventions).
- **Deterministic line endings:** every text file a tool writes (JSON, CSV, manifests, assembly listings) must pass
  `encoding="utf-8", newline="\n"` (`open`, `Path.open`, `Path.write_text`, text-mode `NamedTemporaryFile`) so Windows
  and Unix produce identical bytes. `tests/test_text_write_line_endings.py` enforces this.
- **Report paths:** a report writer refuses an output naming one of its inputs or another output via
  `tools/report_paths.same_report_path(a, b)` (`tests/test_report_paths.py`).
- **Submodule:** `tools/rpf9dump` needs `git submodule update --init`.
- **Shader-translator rules:** add every new rule to the contract table in `docs/design.md` with how it was confirmed
  (GPU test, Mesa/LLVM reference, or corpus count), plus a small hand-written `.asm` fixture in `tests/semantic/` (see
  `tests/semantic/README.md`).
- **Running no-game-files tests:** see [AGENTS.md](AGENTS.md#test-without-the-game-first) for the full command
  reference covering Python stdlib (`python -I tests/test_<name>.py`) vs `pytest` (`python -m pytest` for files using
  `tests/requirements.txt` or without `__main__`), docs checks, viewer `.cjs` tests, the semantic translator suite,
  `rpf9dump`, `runtime/` CMake/CTest, `d3d12/` Cargo, and `launcher/native/`.
- **Local test hygiene:** keep test state out of the real user profile. Use a throw-away `APPDATA`, `LOCALAPPDATA`,
  `XDG_CONFIG_HOME` (copy the setup in `tests/test_leonida_launcher.py`) and pass an explicit temporary
  desktop to shortcut tests as `DesktopShortcutTests` does; never let a test write
  `%APPDATA%\Leonida\launcher.json` or a Desktop shortcut for the person running it. Tk tests need a display: report
  "skipped (no display)", not “passed”. Keep caches, work folders and logs outside the repository, and run
  `python -I scripts/check_no_game_data.py` before and after.
- **GPU and pipeline tests:** small hand-written RDNA2 programs in `runtime/test/shaders` (`build.py` with `llvm-mc`
  from LLVM 21+, `check.py` on your GPU; see [docs/testing.md](docs/testing.md)). The optional
  `vk_pipeline_check <spirv dir> [cache.bin] [--jobs N]` builds a module (and compute pipeline) for every translated
  shader and reports failures.

## AI-assisted contributions

Read [AGENTS.md](AGENTS.md) before letting an agent edit the repository. Match the model to the work and review its
output independently:

- **New code and reviews:** Claude Opus or Fable; GPT Sol or Astra; Gemini Neon or Carbon.
- **Documentation and simple fixes:** at least Claude Sonnet or better, GPT Terra or better, Gemini Hydrogen or better,
  Muse Wonder or better, DeepSeek v4.1 or better, Kimi K3.1 Pro or better, or Qwen 4 Max or better.
- **Separate reviewer agent:** Always run a separate, read-only reviewer agent (using one of the models listed for new
  code and reviews above) to independently audit diffs, edge cases, tests and clean-room rules before opening or
  updating a pull request.
- **Disclosure and verification:** Note in the pull request that the change was AI-assisted and which specific models
  were used (including the reviewer agent), along with what you tested and on which GPU and driver.

## Pull requests

- **Never push directly to `main`.** Nobody (human or agent) pushes directly to `main` — always create a separate
  branch and open a pull request so every change goes through CI and review.
- One topic per pull request, based on current `main`. Follow-up work goes in a new pull request, not into an open
  one.
- Fill in the [template](.github/pull_request_template.md): the claim, `Depends on:`, `Fixes: #N` for an issue it
  closes, what you tested, `GPUs tested:` (vendor, model, driver and OS) and whether it was AI-assisted.
- A pull request that conflicts with `main` is labeled `needs rebase` (`tools/pr_conflict_label.py`, run
  hourly). Rebase it on `main` yourself; the label goes within the hour once it merges cleanly.
  Reviews start with the pull requests that do.

### Local CI while there are no runners

The Forgejo at git.leonida.now has no CI runners yet. Until it does, run the checks of the old GitHub workflows on
your own PC and let the script post the result on the pull request:

```powershell
.\scripts\run_ci_local.ps1 -Pr 3381 -ExpectHead 3381=<head sha>                 # one pull request
.\scripts\run_ci_local.ps1 -Pr 3381,3382 -ExpectHead 3381=<sha>,3382=<sha> -NoPost   # summary files only
```

`-ExpectHead <PR>=<sha>` is required for every pull request: 12 to 40 hex characters of the head you read (the
full SHA is best). A pull request whose head does not start with it is not run, so the code that runs is the code you
read.

It keeps a bare mirror of the project in `%LOCALAPPDATA%\mandy-ci` (your checkout is never touched), makes a
throwaway clone of it for each pull request, merges the head into `main` there, runs the checks and deletes the clone.
A pull request that only changes the launcher, the Setup, scripts or docs gets the quick run by default: the
no-game-data checks, the docs checks and the test files related to the changed files. Anything else gets the normal
run: every Python test (`ci.yml`'s split between standalone and pytest files) and, when it changes Rust, `cargo test`
and clippy for the changed crates and the crates that depend on them (the whole workspace for a `Cargo.toml`,
`Cargo.lock` or other runtime file outside a crate; none for `d3d12/docs/` or `d3d12/scripts/`). The shipped build of
`leonida` runs only when the app crate, a build script or a cargo file changed. `-Quick` forces the quick run, `-Full`
runs everything, translator suite included.

It uses the whole PC: every logical CPU but one or two, Python tests and Rust steps at the same time, Rust jobs capped
by the free memory (about 1.5 GB each), rust-lld as the linker on Windows when it links here. It prints what it picked
at the start; `-Jobs N` sets the number instead. Each pull request has its own Rust build cache
(`%LOCALAPPDATA%\mandy-ci\cargo-target\pr-<N>`, deleted after 14 days unused), so no build output of one pull request
reaches another; the price is that a pull request's first Rust run builds its dependencies from scratch
(on an Intel Core Ultra 7 155H, 14 jobs: whole-workspace `cargo test` 831 s on a new cache; a later head of the same
pull request rebuilt the workspace crates in 97 s). `-Clean` fetches the mirror over again. It never starts the game. The comment lists each step, the SHAs
and the machine; full logs stay in `%TEMP%\mandy-ci\`.

**Posting.** The normal mode is one comment on the pull request, nothing else. It needs `MANDY_FORGEJO_TOKEN`: in
git.leonida.now (Settings > Applications) make a token with only the *issue* scope set to read and write. Adding the
*user* scope set to read lets it update its own earlier comment for the same head instead of adding one. `-SetStatus`
also sets a `local-ci` commit status on the head; on Forgejo that needs the *repository* scope set to write, and a
token with repository write can also push to every repository its account can write to. That mode is meant for a
future runner server with a bot account the admins manage, not for contributors' PCs: do not make a repository-write
token for the local CI. Git's stored password is never used. The script never follows a redirect, posts only on an
open pull request whose head is the commit it checked, sends the token only to write, removes it from any text it
quotes, and never edits a comment someone else wrote.

It runs the pull request's code with your rights, so **read the diff first**: that is the only real barrier. Hostile
code can read what your account can read on this PC, Git's stored credentials included, and the token wherever you
keep it (a user environment variable is in the registry). It can also **write** what your account can write, so that
it lasts after the run: a Run key that starts it at the next logon, a hook in one of your checkouts' `.git/hooks`,
`scripts/local_ci.py` itself. What the script does against that: the token is taken out of its own environment when it
starts, used only after every check has ended and dropped right after the last comment; each check runs in a Windows
job object that is killed when it ends, with a short allowed list of environment variables (exact names: no token,
password, proxy or game folder); every git call runs with hooks, `core.fsmonitor` and replace refs off, and the
mirror loses its hooks, alternates, grafts and replace refs on every run; the clone is made in a folder of its own,
new for each run, and the head is fetched by its SHA; Python runs isolated and writes no bytecode; and a pull request
that changes how the checks run (build.rs, any Cargo.toml, rust-toolchain, .cargo/, conftest.py, pytest.ini,
.pytest.ini, pytest.toml, .pytest.toml, pyproject.toml, setup.cfg, tox.ini, sitecustomize.py, a .pth file, a .py file
at the top of the repository, the test runners, `scripts/check_no_game_data.py`, the CI script, xtask) is refused
unless you add `-TrustPrCode` after reading those changes. Those files are compared again after the checks, in the
clone and in every folder above it (`.cargo/config.toml`, `rust-toolchain.toml` and the pytest config files there): if
a check created or changed one, the run fails and nothing is posted. The ones above the clone, up to
`%LOCALAPPDATA%\mandy-ci`, are also deleted before and after each run.

Limits only a separate Windows account for the CI would close: the token stays in the script's memory until the last
comment is posted and, as a user variable, in the registry, where the checks can read it; and a process a check starts
through WMI or a scheduled task is not its child, so it escapes the job object and can outlive the check.

After opening (or updating) a pull request on git.leonida.now, run `scripts/run_ci_local.ps1` on it (it needs the
pull request's number): it posts a comment on the head. Do not ask for a merge while it is red. Whoever merges a pull request runs the local CI
themselves on its current head merged into current `main` (`run_ci_local.ps1 -Pr <N> -ExpectHead <N>=<full head
sha>`) right before merging, and merges only if that run passes; a contributor's posted run is useful information
but never replaces it.

## Maintainer quick guide

How maintainers review and merge pull requests.

**Before you start**

- Read every comment on the pull request first. An open request from a maintainer means waiting for the author.
- Check the pull request's head right before you act: authors often push while you review.

**Is it mergeable?**

- It is claimed in [the coordination issue][claims] by the pull request's author.
- One topic, not a duplicate of another open pull request. If two fix the same thing, the better one wins.
- A new test that fails on `main` and passes with the pull request.
- No game data: `python -I scripts/check_no_game_data.py <files>`.

**Test it yourself**

- Merge `main` into the branch. Never rebase, never force-push.
- Run the pull request's own tests, then the full suite once, and compare with plain `main`.
- Don't wait for GitHub CI: the queue takes hours.

**Then**

- Ready: merge it (one pull request at a time) with a short comment saying what you tested and on which GPU.
  Then add one line to [CHANGELOG.md](CHANGELOG.md) under today's heading (UTC, written as "December 4, 2026";
  start the day's section if it is not there yet): what changes for players, in plain words, and the pull request
  number. A merge into `main` reaches players at their next *Update Mandy*, so the
  changelog goes by day, not by version.
- Not ready: comment with each blocker, one line each.
- A duplicate, or already in `main`: close it with a kind comment that links what landed.

**The beta branch**

- `beta` is `main` plus pull requests under test, for players to try. How it is filled, checked and kept in step
  with `main`: [docs/beta.md](docs/beta.md). A pull request merged into beta is closed at that moment (the beta merge
  commit and its `BETA.md` row take over); it still needs its own gate before `main`, and it is reopened rather than
  doubled if it has to change.

**Don't**

- Push directly to `main`; every change lands through a branch and pull request.
- Merge a pull request that changes the launcher (`tools/leonida_launcher.py`, `tools/launcher_i18n/`,
  `Launcher.bat`, `docs/launcher.md`, `launcher/`, the launcher workflow and tests) without
  @OreoFR's review or written OK.
- Merge your own pull request (exceptions: a fix for a regression a merge just caused, or something important).
- Post game content (logs, screenshots, shader dumps).
- Forget to say you used AI.
