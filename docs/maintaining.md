# Merging a pull request

[Français](fr/MAINTENEUR.md)

Merge when **every line holds on the exact head you are about to merge**. If one line is unclear, leave the pull request
open and say which one.

## The checklist

1. **Claim**: made by the pull request's author, for the same work.
2. **State**: no draft, no conflict, no requested change, no unanswered question, every `Depends on:` merged.
3. **Scope**: `d3d12/` and what it needs, one topic, not already in `main` nor in another pull request. Read the whole diff.
4. **Red and green by someone else**, on the current head merged into `main`. A verdict on an older head does not count.
   Docs, a sync with Mandy or a setting have no red: the verdict says what was read and which tests pass.
5. **Neighbours**: the tests of what it touches, compared with plain `main`. No new failure.
6. **CI** green on the head, and the last finished CI run of `main` green.
7. **In-game run**, if the change can change what the game does.
8. **A second maintainer**, if it is in the list below.
9. **Not your own.** Exceptions: a fix for a regression a merge just caused, or something important that another
   maintainer agreed to in writing.
   The checks still apply.

The gate reads GitHub and says what is missing of lines 1, 2, 4, 6, 7 and 9, and the
old runtime's paths of line 3. It does not read the questions in the comments,
shows `Depends on:` without following it, and looks only at the `CI` workflow of `main`. It merges nothing:

```powershell
python -I scripts/pr_gate.py 12
```

Then merge the head you tested, with a merge commit (12 and the SHA are examples):

```powershell
gh pr merge 12 -R MandyFR/mandy --merge --match-head-commit FULL_SHA
```

One pull request at a time. Wait for `main`'s CI before the next one that touches the same files.

## What the gate reads

- **The verdict is a GitHub review.** *Approve* says: line 4, on this exact head.
  Write the tests and the system in the review. *Request changes* blocks. After a new push, approve again.
- **The run is a comment** with `RUN`, the head (9 characters or more) and the result on one line. The gate only shows it:
  you read whether it is good.

```text
RUN 0123456789: 320 s in the world, 0 loss. Card, driver, system.
```

After the merge, leave a trace: head, `main`, who checked, run, CI, AI used.

## The in-game run

For `d3d12/`: 300 s or more in the world, no device loss, no crash, on the current head (900 s for memory or queues). [game_gate.md](game_gate.md) does it with one command.

- Docs, tests and tools need none. The gate only looks at paths: anything else is up to you.
- If the picture can change, look at the screen and compare with `main` on the same scene. Never post a screenshot.
- The first, cold start does not count.
- One run of several pull requests passes all of them; if it fails, split them.
- A frame rate claim comes from one binary with one switch turned ([measuring_fps.md](measuring_fps.md)).

## A second maintainer

An approval by a maintainer other than the author ([CODEOWNERS](../.github/CODEOWNERS) asks for it):

`.github/`, CI, `AGENTS.md`, `CLAUDE.md`, `.claude/`, `CONTRIBUTING.md`, this page and its French version,
`scripts/pr_gate.py`, security (sandbox, network, authentication, installer), and anything that weakens a test or a check.

Never, whoever agrees: game data, keys, decryption, protection workarounds, online services.

## When it is red

- **On the pull request**: do not merge. If it comes from an old base, the author merges `main`.
- **On `main`**: stop merging, give the test, the commit and what the log says. Only the pull request that repairs it goes
  in, checked by someone else.
- **A merge broke something**: check that it is this one, then set its switch back or revert that merge alone, through a
  pull request.

## Closing a pull request

Only with proof and a link: a duplicate, already in `main`, replaced, or no answer after the delay announced. A conflict
alone is no reason. Never close with a question of the author's unanswered.
