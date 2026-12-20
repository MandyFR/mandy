# Contributing

Thanks for helping. Mandy runs on players' PCs from their own copy of the game, so a few rules keep the project safe
to host. They hold for everyone, people and coding agents alike; agents also read [AGENTS.md](AGENTS.md).

## Hard rules

- **No game data, ever.** No archives, executables or parts of them, carved files, shaders in any form (DXBC, DXIL,
  FSSM, disassembly, SPIR-V, compiled pipelines), textures, models, audio, video, saves, screenshots, or logs and
  reports that quote them: not in commits, issues, pull requests, test fixtures or the files a test writes. What is
  allowed and what is not, and the one exception: [docs/asset-policy.md](docs/asset-policy.md). Before each commit:

  ```powershell
  python -I tools/no-game-data/check_no_game_data.py              # every tracked file
  python -I tools/no-game-data/check_no_game_data.py <file> ...   # only these files
  ```

  It reads the first bytes of each file (and inside zip, tar, gzip, bzip2 and xz files), so it catches a renamed file
  the extension check of `.github/workflows/no-game-data.yml` misses.
- **No keys, decryption or protection workarounds**, and no links to where to get them or to repacks. Mandy only reads
  files that are already plain on disk. If a format turns out to be encrypted, write that down and stop there.
- **Nothing online:** no Xbox Live or Rockstar services or domains. The game runs as an offline console.
- **Fix, don't disable.** A shader the translator gets wrong gets a rule or a fix at its cause, not a skip list; a
  crash gets its cause fixed, not the feature turned off. A switch that only hides a problem is not a fix.
- **No binaries** (`.exe`, `.dll`, `.pdb`, `.zip` and the like) and no proprietary SDK files. NVIDIA, AMD and Intel
  files are downloaded by the launcher from their publishers, never committed. The CI refuses them in a pull request.
- Short excerpts needed to explain a format (a few header bytes, one instruction sequence) are fine in docs and
  comments. Per-build offsets and byte patterns that locate functions are allowed as the asset policy says.

All contributions are licensed under **GPL-3.0-or-later** ([LICENSE](LICENSE)).

## Before you start

Claim the work in [the coordination issue][claims] first: the open issue titled "Coordinating who works on what" (it
moves to a new issue when the thread gets long, so the link searches for it). Check its tables and the open pull
requests, post `claiming: <ID>` there (or a one-line description for something not listed yet), and put the ID in
your pull request. When the pull request is open, post `done: <ID> -> #<PR>` there. Found something that needs doing
but won't do it yourself? Post `finding: <one line>` there, with where it is (file and line), why it matters and
whether it needs game files or particular hardware. When two pull requests overlap anyway, the one that lands first
is merged and the other is asked to rebase or close.

The repository lives at [clearfieldswimming.com/leonida/mandy](https://clearfieldswimming.com/leonida/mandy), a
Forgejo forge. **Pull requests for version 2 target the `beta` branch**; `main` holds the earlier runtime.

[claims]: https://clearfieldswimming.com/leonida/mandy/issues?state=open&q=Coordinating+who+works+on+what

## Where things are

| Path | What it is |
|---|---|
| `apps/leonida` | `leonida.exe`: the command line, `run`, the first start and the precompile (`first_start.rs`, `warm.rs`), the native mod loader |
| `crates/leonida-loader`, `leonida-pe` | map the game's executable, bind its imports, run it; PE analysis |
| `crates/leonida-hle` | the console's system APIs, the F1 settings menu and its settings files |
| `crates/leonida-gpu` | the console's Direct3D 12 on the PC's Direct3D 12: memory, descriptors, pipelines and their cache, upscalers and frame generation, the overlays |
| `crates/leonida-shader` | the console's shaders to DXIL |
| `crates/leonida-formats`, `leonida-game`, `leonida-pipeline` | texture layouts and codecs; the title's own formats and hooks; conversions into the cache |
| `crates/leonida-menu`, `leonida-lua` | the F3 panel and F4 trainer menu; the Lua mods |
| `shaders/replace` | hand-written replacement shaders (shipped compiled in `shader-replace`; `LEONIDA_SHADER_REPLACE=0` turns them off) |
| `pipeline-recipes.bin` | the shipped pipeline recipes: keys, states and hashes only ([docs/pipeline-recipes.md](docs/pipeline-recipes.md)) |
| `launcher/` | the Mandy launcher (Tauri 2: Svelte in `src/`, Rust in `src-tauri/`) |
| `locales/` | the runtime's translations (JSON) |
| `mods/` | Lua mods kept with the source (example, autopilot, benchmark, test driver) |
| `tools/` | `no-game-data`, the shader-replacement checks, measuring and report tools |
| `docs/` | the documentation, indexed by [docs/README.md](docs/README.md) |

How the pieces fit: [docs/architecture.md](docs/architecture.md).

## Working on the code

- **Engineering bar:** fix root causes instead of stacking workarounds, and keep changes simple, modular and fast on
  the hot paths (frame submission, descriptor management, shader translation). One focused change per pull request
  so `git bisect` stays clean.
- **Look before you guess:** what a switch or format does may already be written in [docs/](docs/README.md) or in a
  module's own documentation. Quote the file a claim comes from, or call it a hypothesis.
- **Switches:** a new `LEONIDA_*` variable or settings line comes with a plan to make it the default or remove it,
  and with its line in [docs/environment-variables.md](docs/environment-variables.md).
- **Platform gating:** a workaround for one vendor stays behind its check (`is_amd()` in `leonida-gpu`, `on_wine()`
  for Wine and Proton) and must not change what NVIDIA cards on Windows do.
- **Pipeline blobs:** compiled pipelines are kept per card and driver (`crates/leonida-gpu/src/pipeline/blobs.rs`);
  keep that scoping (`folders_differ_by_card_and_driver`,
  `an_earlier_drivers_folder_of_this_card_is_removed_and_others_stay`).
- **Shader cache impact:** a change to `crates/leonida-shader/`, `shaders/`, `crates/leonida-gpu/src/shader_cache.rs`
  or a pipeline's key makes players translate or compile again. Say in the pull request whether it is `NONE`,
  `PARTIAL` or `FULL`; what each means is in [docs/releases.md](docs/releases.md).
- **Text files** written by a tool name their encoding and line ending (`encoding="utf-8", newline="\n"` in Python),
  so every platform writes the same bytes. `locales/*.json` must stay valid UTF-8 JSON.
- **Python tools** run with `python -I` and use only the standard library.
- **Tests that need the game** read its folder from `LEONIDA_GAME_DIR` and skip when it is unset; they check
  properties, never snapshots of game data. Keep caches, work folders and logs outside the repository.

## Testing

None of these need game files. Run the tests of the crate you change while you iterate, and the whole set once before
the pull request. From the repository root:

```powershell
cargo test --workspace
cargo check --workspace --features diagnostics
cargo test -p leonida-gpu --lib -- pipeline::blobs pipeline::library
cargo test -p leonida-shader --features diagnostics
cargo build --release -p leonida
python -I tools/no-game-data/check_no_game_data.py
```

`cargo test -p <crate>` runs one crate. Some GPU tests need a Direct3D 12 card with shader model 6.6 and are marked
`#[ignore]`: run them with `-- --ignored` on a PC that has one, and say which card answered (Windows' default adapter
can be a processor's integrated graphics).

For the launcher, from `launcher/`:

```powershell
pnpm install --frozen-lockfile
pnpm check        # svelte-check
pnpm lint         # eslint and prettier
pnpm test         # vitest
pnpm i18n         # the language files match the code that uses them
cd src-tauri; cargo test
```

Say in the pull request what you ran, whether it was tested in the game, and on which GPU, driver and Windows
version; or "unit-tested only". A skipped test is not a pass. Perf changes come with numbers measured before and
after on the same PC (frame rate or frame-time percentiles, memory), and say which card produced them.

## AI-assisted contributions

Read [AGENTS.md](AGENTS.md) before letting an agent edit the repository, and review its output yourself: you sign
for every line. Have a separate, read-only reviewer go over the diff, the tests and the rules above before opening or
updating a pull request. Say in the pull request that the change was AI-assisted and which models were used, along
with what you tested and on which GPU and driver.

## Pull requests

- **Never push directly to `beta` or `main`.** Every change goes through a branch and a pull request.
- One topic per pull request, based on current `beta`. Follow-up work goes in a new pull request.
- Fill in the [template](.github/PULL_REQUEST_TEMPLATE.md): the claim, `Depends on:`, what you tested and on which
  GPU, the shader cache impact, and whether it was AI-assisted.
- Add a test that fails without the change and passes with it (not needed for documentation or translations).
- Changes to the launcher (`launcher/`) need OreoFR's review or written OK before they are merged.
- Don't merge your own pull request, and don't post game content (logs that quote it, screenshots, shader dumps).

## Reporting a bug

Search the open and recently closed issues first; if one matches, add your details there instead of opening another.
A useful report gives the Mandy version, the GPU and driver, the Windows version, the console profile and settings,
whether the shader cache was new, and the zip of PC Setup's *Export logs* (or `leonida.exe zip-logs`), checked
first: it must not hold game files. For a card reset (`0x887A0005`, `0x887A0006`), run once with
`LEONIDA_D3D12_DRED=1`. See [docs/troubleshooting-and-crashes.md](docs/troubleshooting-and-crashes.md).
