# Shader check

Asks each graphics card's driver to make a pipeline of every replacement shader Mandy ships (`shader-replace`), and says
which it refuses. No game is needed, nothing is drawn, no setting is changed. It says nothing of how the effects look.

## For a tester

1. Put `shader-check.exe` in Mandy's folder, beside the `shader-replace` folder.
2. Double-click it, and wait: a few minutes for each card.
3. Send `shader-check.txt`, written beside it.

The file holds the card's name, its driver's version, what the card can do, and the shaders' file names with the driver's
answers. No path, no user name.

## What it says

- **accepted**: the driver made the pipeline and its code.
- **REFUSED**: it did not. The error is given. `THE DRIVER CRASHED` and `no answer in two minutes` count here: each card is
  checked in a process of its own, which starts again at the next shader.
- **not presented**: Mandy would not use the shader on this card (waves too narrow, another maker's card), or the card has
  no ray tracing tier 1.1 or no barycentrics.

The folder's own shaders and the raw ones are presented to every card. The large heap's (`heap-2097152`) are presented too on a
card that holds 2,097,152 views and is not AMD's: Mandy takes them there in place of the folder's own, but only once each
shader has one (`missing_wide_variants` in its log is 0). The root signature is made from
what each shader declares: it is not the game's, so a refusal in the game that comes from the game's own is not seen here.

An NVIDIA card is also asked for the older forms (`older`, and `older/heap-2097152` where it takes the large heap's):
Mandy runs them on RTX 20 and RTX 30 in place of the newer ones.

## Building

`cargo build --release` in this folder, with `dxc` on the path or named in `DXC`. `cargo test` runs its tests.
