# Finding things in the repository with an AI

[Français](fr/INDEX_IA.md)

The repository has about 3,800 files and a million lines. Two commands answer "where is it" and "who is on it" without
reading the files. Both only read.

## Where is it: `scripts/ai_index.py`

```powershell
python -I scripts/ai_index.py find "pipeline not made yet" --path d3d12/
```

```powershell
python -I scripts/ai_index.py symbol LEONIDA_BATCH_HEAP_READS
```

| Command | Answers |
| --- | --- |
| `find "words"` | ranked passages |
| `symbol NAME` | where a function, a type, a constant, a heading or a `LEONIDA_` switch is defined |
| `refs TEXT` | every tracked line that holds the exact text |
| `outline PATH` | what a file defines |

Every answer is `path:line`. The first use reads everything (about 40 s, 130 MB on one Windows PC); later ones only what
changed. The index stays in the git directory and is never committed. It is a hint: C++ and Rust are
read line by line, so some definitions are missed. Read the lines before you rely on them.

In Claude Code the same four questions are the `mandy-index` MCP server of [`.mcp.json`](../.mcp.json): Claude Code asks
before it starts it. It needs `python` in the `PATH`.

## Who is on it: `scripts/claims.py`

```powershell
python -I scripts/claims.py
```

```powershell
python -I scripts/claims.py --paths d3d12/crates/leonida-gpu/src/draw.rs
```

It reads the coordination issue and the open pull requests: claims, claims without a pull request for three days, pull
requests without a claim, findings. With `--paths` or `--words` it says who is already there, before you start. Put the
paths in your claim so that others see you:

```text
claiming: GPU-12 shorter batches [paths: d3d12/crates/leonida-gpu/src/draw.rs]
```
