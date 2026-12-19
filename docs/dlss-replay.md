# DLSS outside the game: `leonida dlss-replay`

A capture of the upscaler's inputs (`LEONIDA_UPSCALER_INPUT_DUMP`, see
[environment-variables.md](environment-variables.md)) given again to DLSS
Super Resolution, frame after frame, without the game: change an input off
line, replay it, and look at the picture DLSS really gives for it (count the
stars in it), everything else equal.

```powershell
$env:LEONIDA_DLSS_PATH = "C:\path\to\bin\dlss"   # the folder of nvngx_dlss.dll, as for the game
leonida.exe dlss-replay <capture> <out> [--color-from <dir>] [--preset K] [--quality dlaa] [--feature-render 2560x1440]
```

- `<capture>`: a folder `upscaler-dumps\<time>-<n>\` the game wrote
  (`frame-NNN.json` and the files they name). `<out>`: made if missing.
- `--color-from <dir>`: each frame's colour is read from `<dir>` under the
  same file name (`frame-NNN-colour.pfm`) in place of the capture's. The
  main use: modify the colour, replay, compare with an unmodified replay.
- `--preset`, `--quality`, `--feature-render`: else what the capture's
  `"dlss"` object says the game used, else `LEONIDA_DLSS_PRESET` (K), the
  quality the sizes give and the largest render size of the capture (a
  capture made before the `"dlss"` object was written; the command says so).

NGX is found as the game finds it (`crates/leonida-gpu/src/dlss.rs`): the
driver's core from the registry, the model DLL from `LEONIDA_DLSS_PATH`, else
`dlss\` beside the exe. The device is made on the first NVIDIA adapter. The
feature is made and evaluated by the game's own code (`dlss::Replayed`,
`dlss::set_evaluation`): the same creation flags (from `context_flags`),
render size, quality, preset, jitter and vector scale sent, reset sent,
pre-exposure, frame time, exposure texture and bias mask where the game gave
them. The frames go in their order on one feature (its history carries); a
feature is made again, with a reset, where the game's would be (output size,
render size, auto exposure). No game is started.

Each input is uploaded in the format the game had where the PFM values can be
written back to it (half floats, `R11G11B10_FLOAT`, 32-bit floats, the
normalised formats): an unchanged capture is the same bits the game's DLSS
read. A depth plane goes as `R32_FLOAT`. A `.raw` input is uploaded as its
bytes in its format. The output is made in the game's format
(`"dlss"."output_format"`, else `R16G16B16A16_FLOAT`).

## What it writes

- `frame-NNN-output.pfm` (RGB floats, rows bottom first, as the capture's) or
  `.raw` for a format not read.
- `frame-NNN-output.json`: the frame's source, the colour file used, sizes,
  quality, preset, creation flags, jitter, vector scale, reset, pre-exposure,
  frame time, NGX's result and the output's BLAKE3.
- `replay.json`: every frame's output and BLAKE3, and `outputs_blake3` over
  all: two runs gave the same pictures where it is the same.

## Determinism

Measured on an RTX 4070 Laptop (driver 621.40, preset K) with a synthetic
capture made for it (8 frames, 640x360 to 1280x720, no game data): two runs
of the same inputs gave the same `outputs_blake3`, every output the same bits;
the same capture with its bright dots clamped (`--color-from`) gave other
outputs. Compare a modified run with an unmodified run of the same build,
driver and model DLL.

## Limits

- Super Resolution only: a frame the game gave Ray Reconstruction is replayed
  with Super Resolution (said).
- The capture keeps no alpha: alpha is 1.
- With `LEONIDA_UPSCALER_FIREFLY_CLAMP`, the game's DLSS read the clamped
  colour; the capture holds the title's, before (said).
- The game's sharpening, DLSS Neural Rendering and frame generation after
  DLSS are not run: the output is DLSS's own.
- Captures are the game's pictures: they stay on your machine, never in the
  repository.
