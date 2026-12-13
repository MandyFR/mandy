Claimed in the coordination issue as: <!-- the item ID from the open "Coordinating who works on what" issue, or a
     link to your claim (CONTRIBUTING.md) -->

Depends on: <!-- #N for every pull request this one builds on or conflicts with; delete the line if none -->

Fixes: <!-- #N for each issue this closes; delete the line if none -->

### What and why

<!-- What this changes and the problem it solves. For a bug: the code path, D3D12 rule or driver behaviour that
     caused it, and how you reproduced it on current `beta`. Why this is the simplest fix. -->

### New switches

<!-- None, or each new LEONIDA_* variable or settings line, with its line in docs/environment-variables.md and the
     plan to make it the default or remove it. -->

### Shader / pipeline cache impact

<!-- Check one (docs/releases.md says what each means). -->
- [ ] **NONE**: does not change `crates/leonida-shader/`, `shaders/`, `crates/leonida-gpu/src/shader_cache.rs` or
      what a pipeline's key is made of
- [ ] **PARTIAL**: some shaders or pipelines are translated or compiled again
- [ ] **FULL**: every player translates or compiles again

### Tested

<!-- What you ran (CONTRIBUTING.md, "Testing"), whether it ran in the game, and the test that fails without the change.
     For a perf change: numbers before and after on the same PC, place and settings. -->

GPUs tested: <!-- vendor, model, driver and Windows version of each card it ran on, or "unit-tested only" -->

AI-assisted: <!-- no, or yes and which models (the reviewer included) -->

### Checklist

- [ ] Based on current `beta` and merges cleanly; one topic, follow-up work goes in a new pull request.
- [ ] No game data, keys or decryption, including in logs, screenshots or reports quoted here
      (`python -I tools/no-game-data/check_no_game_data.py` passes).
- [ ] No binaries (`.exe`, `.dll`, `.pdb`, archives) and no proprietary SDK files.
- [ ] Vendor-specific changes are gated (`is_amd()`, `on_wine()`) and leave NVIDIA on Windows as it was.
- [ ] A launcher change (`launcher/`) has OreoFR's review or written OK.
