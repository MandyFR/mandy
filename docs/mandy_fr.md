# About Mandy FR

[Français](fr/README.md)

An unofficial French-speaking community copy of [ProjectLeonida/mandy](https://github.com/ProjectLeonida/mandy).

- The same base with its whole history: every author keeps their commits.
- GPL v3, unchanged. The licences of `third_party/` and `d3d12/` stay in place.
- No game data, no keys, nothing online: [AGENTS.md](../AGENTS.md) and [CONTRIBUTING.md](../CONTRIBUTING.md) apply.

## What we work on

**The Direct3D 12 runtime in `d3d12/`, and what it needs** (its launcher, its scripts, its documentation, the CI). Nothing
else. The old C++ runtime and its Vulkan layer (`runtime/`), the SPIR-V translator and the asset export (`make_game.py`,
`tools/rdna2spirv.py` and the like, `tests/semantic/`) stay as they came from Mandy: no pull request here other than a sync,
send those to Mandy. A tool the D3D12 runtime or its launcher uses is in scope. The pages about them
in `docs/` are kept for the record.

## Where to start

| I want to | I read |
| --- | --- |
| Play | [README.md](../README.md#playing-it) |
| Propose a change | [CONTRIBUTING.md](../CONTRIBUTING.md) |
| Review or merge | [maintaining.md](maintaining.md) |
| Work with an AI | [ai_tools.md](ai_tools.md) |

## The five rules

1. Everything goes through a pull request, maintainers included. No direct push to `main`.
2. Claim the work before starting, and look at the open pull requests.
3. Someone other than the author checks the exact head: red on `main`, green with the pull request.
4. CI is green before a merge.
5. A rendering change needs a 300 s in-game run without a device loss (900 s for memory and queues).

## Following Mandy

```powershell
git remote add upstream https://github.com/ProjectLeonida/mandy.git   # once
git config remote.upstream.pushurl NO_PUSH
git fetch origin; git fetch upstream
git switch -c sync/mandy origin/main
git merge --no-ff upstream/main
```

A sync is a pull request like any other, merged with a merge commit (never squashed: that would erase the authors). A
change taken alone keeps its author (`git cherry-pick -x`) and the link to its pull request.

## Sending back to Mandy

A fix useful to everyone is also proposed to Mandy, in a pull request there, by its author.
