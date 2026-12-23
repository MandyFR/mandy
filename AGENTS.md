# Guide for coding agents

Read this before changing anything here, together with [CONTRIBUTING.md](CONTRIBUTING.md) (the rules for every
contributor, the claim before a pull request and the tests to run) and [docs/architecture.md](docs/architecture.md)
(how the crates fit together). This file adds what an agent tends to get wrong.

## What this is

Mandy runs the Xbox Series build of the game natively on Windows, on Direct3D 12, from the player's own copy.
`leonida.exe` (`apps/leonida` and the crates under `crates/`, Rust) maps the game's executable, binds its imports to
our implementation of the console's system APIs, translates its shaders to DXIL and runs its Direct3D 12 work on the
PC's. The Mandy launcher (`launcher/`, Tauri 2) installs, configures, updates and starts it. Nothing of the game is
in the repository. Version 2 is developed on the `beta` branch; `main` holds the earlier runtime.

## Hard rules

These are CONTRIBUTING.md's, restated because an agent breaks them most easily:

- **No game data, ever**: no archives, executables, carved files, shaders in any binary form (DXBC, DXIL, FSSM,
  SPIR-V, compiled pipelines), textures, audio, saves, screenshots, or logs and reports that quote them, in commits,
  issues, pull requests or test fixtures. The title's disassembled or decompiled code may be quoted. A test that needs
  a shader builds its input by hand; a test that needs the game reads `LEONIDA_GAME_DIR` and skips when it is unset.
  Before every commit, run `python -I tools/no-game-data/check_no_game_data.py` (or pass the files): it reads the
  first bytes of each file, so it catches a renamed file the extension check in CI misses. The rules in full:
  [docs/asset-policy.md](docs/asset-policy.md).
- **No keys, decryption or protection workarounds.** If a format turns out to be encrypted, write that down and stop
  there.
- **Nothing online**: no Xbox Live or Rockstar services or domains.
- **Fix, don't disable**: a shader the translator gets wrong gets a rule or a fix at its cause, not a skip list; a
  crash gets its cause found, not the feature switched off.
- **Never push directly to `beta` or `main`**, and never merge your own pull request. Every change goes through a
  branch and a pull request.
- **No binaries and no proprietary SDK files** in the repository: the launcher downloads them from their publishers.

## Claim before you start

- Work is claimed in the coordination issue before a pull request is opened: the open issue titled "Coordinating
  who works on what". It moves to a new issue when the thread gets long, so look it up instead of using an old
  number. The forge is Forgejo (Gitea's API; `gh` does not reach it), and reading needs no account:

  ```sh
  curl -s "https://clearfieldswimming.com/api/v1/repos/leonida/mandy/issues?state=open&type=issues&q=Coordinating%20who%20works%20on%20what" |
    python -I -c "import json, sys; [print(i['number'], i['title']) for i in json.load(sys.stdin)]"
  ```

  The search reads whole issues, not titles alone: the coordination issue is the open one whose title starts with
  "Coordinating who works on what". If you cannot reach the forge, say so to the user rather than guessing that a
  thing is unclaimed.
- Check its tables and the open pull requests first. If someone has claimed the item or has a pull request for it,
  stop and tell the user instead of writing it a second time.
- Put the item ID in the pull request, and `Depends on: #N` for every pull request yours builds on.
- Found work you won't do yourself? Post it in the coordination issue as `finding: <one line>`, with where it is
  (file and line), why it matters, and whether it needs game files or particular hardware.
- **The launcher goes through OreoFR.** A pull request that changes `launcher/` is claimed with him in the
  coordination issue first and needs his review or written OK before it is merged.
- The original repository (`ItsNotRexed/Leonida`) went private on 23 November 2026. A `#N` written before that is an
  old number and links nowhere: do not cite one as if it could be read. Numbers quoted in comments of code taken from
  other projects are those projects' numbers, not this forge's.

## Before you guess, look

- What a switch, file or format does may already be written: [docs/environment-variables.md](docs/environment-variables.md)
  for every `LEONIDA_*` variable and subcommand, the module documentation (`//!`) of the file you touch, and the
  other notes indexed by [docs/README.md](docs/README.md). Quote the file a claim comes from, or call it a hypothesis.
- Show that a new test **fails without the fix**, not just that it passes with it: run it on `beta`, or revert only
  the source the change touches and run it again. Say which you did.
- **Say which GPU answered.** When no card is named, `D3D12CreateDevice(None, ..)` takes Windows' default adapter,
  which on a PC whose monitor hangs off the motherboard is the processor's integrated graphics. Print the adapter's
  vendor id in a GPU test's output, or name the card: a number that does not say which card produced it is not a
  measurement of a card.
- Measure a performance change against the same build with the change switched off, on the same PC, place and
  settings, and give the numbers (frame rate, frame-time percentiles, memory). The first runs after a new
  `leonida.exe` folder or an empty cache are slower: compare warm runs.

## Test without the game first

None of these need game files. Run one crate while you iterate (`cargo test -p <crate>`), and the whole set once
before the pull request:

```powershell
cargo test --workspace
cargo check --workspace --features diagnostics
cargo test -p leonida-gpu --lib -- pipeline::blobs pipeline::library
cargo test -p leonida-shader --features diagnostics
cargo build --release -p leonida
python -I tools/no-game-data/check_no_game_data.py
```

The toolchain is pinned in [`rust-toolchain.toml`](rust-toolchain.toml) and the build is Windows (MSVC). GPU tests
that need a Direct3D 12 device with shader model 6.6 are `#[ignore]`d: run them with `-- --ignored` on a PC with one
and say which card it was. A skipped or ignored test is not a pass, and CI has no GPU.

For the launcher, from `launcher/`: `pnpm install --frozen-lockfile`, then `pnpm check`, `pnpm lint`, `pnpm test`,
`pnpm i18n`, and `cargo test` in `launcher/src-tauri`.

## Traps

- **Shader cache impact.** A change to `crates/leonida-shader/`, `shaders/` or `crates/leonida-gpu/src/shader_cache.rs`,
  or to what a pipeline's key is made of, makes every player translate or compile again. State `NONE`, `PARTIAL` or
  `FULL` in the pull request ([docs/releases.md](docs/releases.md)). A new module of the translator that changes its
  output is registered in `leonida_shader::sources()` (`crates/leonida-shader/src/lib.rs`), so a stale translation is
  never reused.
- **Compiled pipelines are kept per card and driver** (`crates/leonida-gpu/src/pipeline/blobs.rs`); keep that scoping
  and its tests.
- **Vendor workarounds stay gated** (`is_amd()`, `on_wine()`): what NVIDIA cards on Windows do must not change.
- **The first start is required.** `leonida.exe run` makes the pipeline list before the title when it is due
  (`apps/leonida/src/first_start.rs`); a change there decides how long every new player waits. Read
  [docs/pipeline-recipes.md](docs/pipeline-recipes.md) first.
- **New switches**: a new `LEONIDA_*` variable comes with its line in [docs/environment-variables.md](docs/environment-variables.md)
  and a plan to make it the default or remove it.
- **Public text**: the README and what players see call this version "version 2" or "V2".

## Conventions

- Python tools run with `python -I` and use only the standard library.
- A text file a tool writes names its encoding and line ending (`encoding="utf-8", newline="\n"`), so the same
  input gives the same bytes on every platform. `locales/*.json` stays valid UTF-8 JSON.
- Format Rust with `cargo fmt` (the repository's [`rustfmt.toml`](rustfmt.toml)).
- In the pull request, say that it was AI-assisted and which models were used, what you tested, and on which GPU and
  driver. Have a separate, read-only reviewer go over the diff before opening or updating it.
