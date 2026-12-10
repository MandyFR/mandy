# Releases — which one do I download?

**Mandy** releases are on [GitHub](https://git.leonida.now/leonida/mandy/releases) and mirrored (same files) on the [Mandy mirror on Codeberg](https://codeberg.org/gamingwithhomie/leonida/releases). Current Mandy builds show `Mandy vX.Y.Z` after the game's title in the window's title bar (Mandy releases before v1.2.4 showed `leonida NN fps` with no version; a build you compile yourself shows `Mandy dev`). Builds of the original author's original `leonida` and of other forks (`leonida-amd`, `VIda-LEONIDA`, `leonida-amd-linux`, Darner, ...) are published by their own projects, not here.

## Channels

| Channel | Release title looks like | Who it's for |
|---|---|---|
| **Stable** | `vX.Y.Z - Windows (NVIDIA) + Linux/Proton [Stable]` (marked **Latest**) | NVIDIA on Windows, and Linux/Proton (both NVIDIA and Linux zips are attached to this same release) |
| **AMD test** | `vX.Y.Z-amd - Windows (AMD Radeon) [Pre-release Test]` (marked **Pre-release**) | AMD Radeon on Windows — includes AMD-specific shader/heap/compiler fixes (`LEONIDA_NO_LIVE_QUADS`, `LEONIDA_HEAP_FIRST_LANE`, `LEONIDA_COMPILER_GUARD`, `LEONIDA_ANTILAG2`, `LEONIDA_LOOP_EXIT`, `LEONIDA_EVEN_PACING`). **AMD users should use this one, not the NVIDIA Stable `leonida.exe`.** |
| **Linux test** | `vX.Y.Z - Linux/Proton [Test]` (marked **Pre-release**, when shipped ahead of Stable) | Linux / SteamOS / Proton + `vkd3d-proton` users testing early Linux/RADV fixes |
| **Previous** | the two releases below the current pair | Rollback/bisecting only. **Don't use these for playing.** |
| **Archive** | *(not on the Releases page)* | Older builds (`v1.0.6`–`v1.0.11`, the date-based `Enhanced` builds, the DualSense test build, stock `1c2a608`) were removed from the Releases page to keep it readable. Their **git tags and source remain** in the repo (e.g. tag `v1c2a608-stock-original`, branch `stock-original`) — build from the tag if you ever need one. |

Version numbers are `MAJOR.MINOR.PATCH`: patch = fixes, minor = new features, major = breaking changes.

## Files in each release

| File | Use it when |
|---|---|
| `leonida-vX.Y.Z-windows-nvidia-FULL.zip` | NVIDIA, first install — complete ready-to-run `Leonida\` folder |
| `leonida-vX.Y.Z-windows-nvidia-UPDATE.zip` | NVIDIA, updating an existing `Leonida\` folder (replaces `bin\leonida.exe` and `bin\shipped-pipelines.bin`) |
| `leonida-vX.Y.Z-linux-proton-FULL.zip` / `-UPDATE.zip` | Same, for Linux/Proton |
| `leonida-vX.Y.Z-windows-amd-FULL.zip` / `-UPDATE.zip` | Same, in the **AMD** release |

The FULL zip is the whole package (`configure.cmd`, `series-x.cmd`, `series-s.cmd`, `bin\leonida.exe`, `bin\shipped-pipelines.bin`, `bin\dlss\`, `bin\fsr\`, `bin\D3D12\`, `bin\shader-replace\`). `bin\shipped-pipelines.bin` is the repository's `pipelines\shipped-pipelines.bin` (the title's pipelines our runs saw, so a first start makes them before the title: keys, states and container hashes, no shader bytes); every zip, UPDATE included, carries it beside `leonida.exe`, or an updated folder keeps the list of the release it was installed from. **It is Mandy's own complete package: no the original author base package or files from another fork are needed, and no game files are included** — you supply your own game folder.

## Updating without recompiling shaders

Extract a new FULL zip to a *new* folder, then copy `cache\`, `data\` and `game-dir.txt` from the old folder — or simply extract the **UPDATE** zip over your existing folder. Starting from an empty `cache\` forces a full shader recompile.

Since **v1.1.7 (PR #376)**, native Windows pipeline blobs are stored per adapter, driver version, and PIX mode (`cache\pipelines\blobs-windows-v1-<adapter>-<driver>-plain`), so driver updates automatically start a clean cache folder without colliding with older driver blobs. You can also relocate `cache\pipelines` to another drive with `LEONIDA_PIPELINE_CACHE_DIR` or `pipeline_cache_dir` in `settings.ini` (**#512**).

**Release policy:** Patch releases (`v1.1.x`) stay **Cache: NONE** whenever possible; shader-translator upgrades are batched together into major milestones (such as `v1.2.0`) so users only recompile once.

## Shader/pipeline cache label (in every release's notes)

Every release states, right under its title, what updating from the previous release does to your cache — so you can skip an update if you don't want to recompile:

| Label | Meaning |
|---|---|
| **NONE** | No shader/pipeline recompile. Drop-in `leonida.exe` update; cached CPU translations (`cache\shaders\`) and driver PSO blobs (`cache\pipelines\blobs-*`) stay valid, and any warm-manifest rebuild reuses those caches without re-translating DXIL or recompiling driver PSOs. |
| **PARTIAL** | Only affected shaders and/or pipelines invalidate and rebuild (for example, per-hash rule changes, scoped subsystem edits, replacement-shader updates, or localized pipeline/descriptor changes). Unaffected shaders in `cache\shaders\` and unaffected driver PSO blobs in `cache\pipelines\blobs-*` are reused. |
| **FULL** | Core shader-translator/optimizer code, global shader-cache settings (such as descriptor view-heap limits or `shader_cache::build()`), or global pipeline state/root-signature hashing changed, causing cached CPU translations (`cache\shaders\`) and/or all driver PSO blobs (`cache\pipelines\blobs-*`) to miss on first launch. Where translated DXIL bytes do not change, existing driver PSO blobs keyed by DXIL bytes are still reused. Keep your `cache\` folder — it is invalidated automatically, deleting it changes nothing. |

The label is per file when a release ships different builds (e.g. the NVIDIA zip can be **NONE** while the Linux zip in the same release is **FULL**). Maintainers:
- Check `git diff <prev-tag>..<tag> -- crates/leonida-shader crates/leonida-gpu/src/shader_cache.rs crates/leonida-gpu/src/shader_replace.rs crates/leonida-gpu/src/pipeline crates/leonida-gpu/src/descriptor shaders`:
  - **NONE**: no runtime shader/pipeline code or cache-key inputs changed — including non-translator edits, runtime-only GPU/HLE/input changes, tests, a package version bump (not in the translator key since #3099), or edits strictly inside `leonida_shader::aux_sources()` (`buffer_tests.rs`, `host.rs`, `validator.rs`, and `emit/rect.rs` when `rect_list_gs`'s emitted DXIL is unchanged).
  - **PARTIAL**: changes are confined to scoped subsystems (`leonida_shader::scoped_sources()`), per-hash data tables (`emit/by_hash/*.rs`, `emit/sites/table.rs`), `emit/rect.rs` when `rect_list_gs`'s emitted DXIL changes (invalidating only rectangle-list PSO blobs while `cache\shaders\` stays valid), `shaders/replace/`, `shader_replace.rs`, or localized `pipeline/` / `descriptor/` changes that do not alter `shader_cache::build()` or every pipeline's blob key.
  - **FULL**: core translator/optimizer sources in `leonida_shader::sources()`, `crates/leonida-gpu/src/shader_cache.rs`, descriptor view-heap limits (`view_heap_limit()` / `view_title_limit()` in `crates/leonida-gpu/src/descriptor/host.rs`), or global pipeline root-signature/state hashing affecting all `blobs-*` keys changed.

## Verifying a download

Every release lists the SHA-256 of its zips and of `bin\leonida.exe` in its notes. In PowerShell: `Get-FileHash .\the-file.zip -Algorithm SHA256`.
