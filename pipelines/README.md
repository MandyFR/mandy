# `shipped-pipelines.bin`

The title's pipelines our own runs saw, so that a fresh install makes every one of them before the title runs instead
of while it loads. `leonida shipped-pipelines import` (and the first start) adds the records a player's
`created-pipelines.bin` lacks, with the shader containers they need, taken by hash from the player's own copy of the
game (`shaders.rpf`, then its executables).

## What it holds

The format of `created-pipelines.bin` (`crates/leonida-gpu/src/pipeline/created.rs`): the tag `VICPSOS1`, then
93,505 records, each behind its length. Per record: its shaders, each as a stage number and the first 8 bytes of the
BLAKE3 of its container (19,109 distinct containers named), then the D3D12 state subobjects the title passed (blend,
sample mask, rasterizer, depth-stencil, input layout with its standard semantic names, strip cut, topology, render
target and depth formats, sample count). 57,137,619 bytes, about 3 MB compressed.

It holds no shader bytes, no shader names, no path and nothing else from the game: a container is only named by its
hash. `leonida shipped-pipelines convert` refuses to write a list that holds the first bytes of any shader format.

## Why it is in the repository

A package carries it beside `leonida.exe` (`bin\shipped-pipelines.bin`, in the FULL and the UPDATE zips:
`docs/releases.md`); a build from a checkout finds it here. Without it, a fresh install compiles the title's ~93,500
pipelines while the title loads. The earlier line shipped the same list (`pipeline-recipes.bin`).

## How it is made again

From the earlier line's `pipeline-recipes.bin` (LNPRCP01):

```
leonida shipped-pipelines convert <pipeline-recipes.bin> pipelines/shipped-pipelines.bin
```

Every record's key is worked out again with this base's key code and must equal the recipe's key, or the record is
left out; it prints the counts (94,156 recipes: 433 masked twins dropped, 218 `depth-bounds-always` states left out,
93,505 written, 0 keys different). The ignored test
`the_earlier_recipes_convert_to_the_list_in_the_source_tree` (`LEONIDA_OLD_RECIPES=<that file>`) checks that the
conversion gives this file byte for byte.
