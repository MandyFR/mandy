# Releases — which one do I download?

Mandy releases are on this repository's [releases page](https://clearfieldswimming.com/leonida/mandy/releases). Each
release holds:

- **`mandy-win64.zip`**: the Mandy launcher (`mandy-launcher.exe`), the game's runtime (`leonida.exe`), the shipped
  pipeline list (`pipeline-recipes.bin`), the compiled replacement shaders (`shader-replace/`), Microsoft's Visual C++
  runtime DLLs and the licence. Extract it into a folder of its own and run `mandy-launcher.exe`
  ([README](../README.md#installing-with-the-mandy-launcher)).
- **`SHA256SUMS.txt`**: the SHA-256 of the zip, which the launcher checks before it installs an update.
- The forge's own **source code** archives.

Once installed, the launcher offers each newer release itself: there is nothing else to download. Without the
launcher, see [Without the launcher](../README.md#without-the-launcher).

Builds of other projects are published by those projects, not here.
