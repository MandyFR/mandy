# Documentation

Start with the [README](../README.md): what Mandy is, what a PC needs, installing with the launcher, and building
from source.

## Playing

| Document | What it covers |
|---|---|
| [setup-and-quickstart.md](setup-and-quickstart.md) | the game folder, the `leonida.exe` folder layout, NVIDIA's shader heap, the first start, moving saves and caches. Written for the packaged folder with its `.cmd` starters; with the Mandy launcher, its PC Setup and Settings pages do the same |
| [macos.md](macos.md) | Mandy on an Apple Silicon Mac, not finished: how far it is, building it there, what D3DMetal and Wine do otherwise |
| [../launcher/README-LINUX.md](../launcher/README-LINUX.md) | the launcher on Linux: what it sets up by itself (Proton, umu-launcher, the Wine prefix), building it, troubleshooting |
| [recommended-settings.md](recommended-settings.md) | `leonida recommend` and the F1 menu's *Recommended for your PC*: the table by card family and video memory |
| [controls-and-input.md](controls-and-input.md), [controls.example.ini](controls.example.ini) | keyboard and mouse, pads, the F1 *Keys* tab, `controls.ini` |
| [launchers/README.md](launchers/README.md) | `.bat` starters for keyboard and mouse, Xbox and PlayStation pads, without the Mandy launcher |
| [frame-generation.md](frame-generation.md) | frame generation, and the third-party tools MFG Unlocker and OptiScaler on RTX 20 and 30 cards |
| [mod-menu.md](mod-menu.md) | the F4 trainer menu |
| [online.md](online.md) | F1 > Online: playing with others, what it touches, the saves |
| [mod-sources.md](mod-sources.md) | Mod sources a player adds in the launcher, and how to write a catalogue |
| [lua-modding.md](lua-modding.md) | Lua mods: the API, the sandbox, the mods kept with the source |
| [faq.md](faq.md) | common questions |
| [troubleshooting-and-crashes.md](troubleshooting-and-crashes.md) | exit codes, crashes, the page file and memory warnings, how to report a bug |
| [releases.md](releases.md) | release files, verifying a download, the shader cache labels `NONE` / `PARTIAL` / `FULL` |

## Contributing and the code

| Document | What it covers |
|---|---|
| [../CONTRIBUTING.md](../CONTRIBUTING.md) | the rules, the claim before a pull request, the tests to run |
| [../AGENTS.md](../AGENTS.md) | what a coding agent must know before changing anything |
| [asset-policy.md](asset-policy.md) | what may and may not be in the repository, and how it is enforced |
| [architecture.md](architecture.md) | the crates, how imports are resolved, the shader translator, the graphics layer |
| [pipeline-recipes.md](pipeline-recipes.md) | the shipped pipeline list, the first start, when it runs again, the file's format |
| [environment-variables.md](environment-variables.md) | every `leonida.exe` subcommand and `LEONIDA_*` variable |
| [dstorage-submit-benchmark.md](dstorage-submit-benchmark.md) | a DirectStorage submission benchmark |
| [where-is-mandy.md](where-is-mandy.md), [where-is-mandy.example.json](where-is-mandy.example.json) | where the launcher finds Mandy when the forge or GitHub is gone: the address book, its places, what to do at each release |
| [launcher-message.md](launcher-message.md), [launcher-message.example.json](launcher-message.example.json) | the team's message to every player in the launcher: the file, its limits, how to publish one |
| [mandy-restore.md](mandy-restore.md) | (in French) the features of Mandy's earlier runtime and whether each is back in this version, with measurements |
| [superpowers/specs/2026-12-10-launcher-sunrise-design.md](superpowers/specs/2026-12-10-launcher-sunrise-design.md) | the design notes of the launcher's look |

Code-level details are in each module's own documentation (`//!` at the top of the file); the documents above point
to the file a statement comes from.
