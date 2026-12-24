# Releases — which one do I download?

Mandy releases are on two pages, with the same files: [git.getmandy.ch](https://git.getmandy.ch/Mandy/Mandy/releases) and
[GitHub](https://github.com/MandyFR/mandy/releases). Each release holds:

- **`mandy-win64.zip`**: the Mandy launcher (`mandy-launcher.exe`), the game's runtime (`leonida.exe`), the shipped
  pipeline list (`pipeline-recipes.bin`), Microsoft's Visual C++
  runtime DLLs and the licence. Extract it into a folder of its own and run `mandy-launcher.exe`
  ([README](../README.md#installing-with-the-mandy-launcher)).
- **`SHA256SUMS.txt`**: the SHA-256 of the zip, which the launcher checks before it installs an update.
- The forge's own **source code** archives.

Once installed, the launcher offers each newer release itself: there is nothing else to download. Without the
launcher, see [Without the launcher](../README.md#without-the-launcher).

Builds of other projects are published by those projects, not here.
