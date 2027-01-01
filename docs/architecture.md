# Architecture

```
 user's files (outside the repository)    Mandy
 ─────────────────────────────────────    ─────────────────────────────────────────
 game archives (shaders.rpf, ...) ──────► leonida-pipeline + leonida-game
                                          (leonida-formats, leonida-shader)
                                                     │
                                                     ▼
                                          LEONIDA_CACHE_DIR: translated shaders,
                                          compiled pipelines
                                                     │
 game executable ─► leonida-loader ─────► title code (native x86-64)
                    prepare, map, bind       │ imports
                                             ▼
                                          leonida-hle ── host Windows (shared APIs)
                                             │ D3D12.X
                                             ▼
                                          leonida-gpu ─► host Direct3D 12
                                             │ shaders at pipeline creation
                                             ▼
                                          leonida-shader ◄─► cache
```

Shaders are translated when the title creates a pipeline, from the bytes it passes, wherever it loaded them from
(executable, archive, memory). Translating them ahead of time from the game's `shaders.rpf` (the first start,
`leonida first-start`) and compiling the shipped pipeline list before the title
([pipeline-recipes.md](pipeline-recipes.md)) only warm the same caches.

## Crates

| Crate | Role |
|-------|------|
| `leonida-core` | where the user's files live (`config`), the runtime half of the asset policy (`policy`), logging, settings switches |
| `leonida-pe` | read-only PE32+ and import-library analysis |
| `leonida-loader` | prepare, map, bind and start the title image; static TLS, the crash reporter, the emulation of console processor instructions a PC may lack (`console_insn.rs`), hooks |
| `leonida-hle` | the console's system APIs (`modules`), the host pass-through policy, the F1 settings menu and its files (`settings`) |
| `leonida-gpu` | D3D12.X objects, command lists and GPU memory on host Direct3D 12; pipelines and their cache (`pipeline`), upscalers and frame generation, overlays |
| `leonida-shader` | Xbox Series shader containers to host DXIL |
| `leonida-formats` | the GPU's texture layouts (tiling, detiling), BCPack, audio codecs |
| `leonida-pipeline` | offline conversion of the user's game data into host formats, into the cache |
| `leonida-game` | the title-specific formats, build identities and hooks (per-build offsets or byte-pattern signatures) |
| `leonida-menu` | the F3 panel and the F4 trainer menu |
| `leonida-lua` | Lua mods ([lua-modding.md](lua-modding.md)) |
| `leonida-ultrawide` | what is changed in the title for a screen wider than 16:9 |
| `leonida-wide` | what the title lays out, draws and shows for 16:9, put where it belongs on such a screen; both engines use it |
| `leonida-tracy` | instrumentation for the Tracy profiler (feature `tracy`) |
| `leonida-sooner` | functions of the title's that take much of its processor time, with the same outcome sooner; the native engine uses it too |
| `leonida-time-left` | how long a preparation before the game still takes, by what earlier ones took on this PC; the native engine uses it too |
| `apps/leonida` | `leonida.exe`, the command-line front end: `run`, `first-start`, `warm`, `translate`, `census`, `config`, `recommend`, `zip-logs`, `nv-profile` and the others ([environment-variables.md](environment-variables.md)) |

The launcher (`launcher/`) is a separate program: a Tauri 2 app with a Svelte front end (`launcher/src`) and a Rust
back end (`launcher/src-tauri`, its own Cargo project). It starts `leonida.exe` and reads its output; it does not
link the crates above.

## Import resolution

For every `dll!function` the title imports, in order:

1. our implementation in `leonida-hle::modules` (always wins);
2. the host's own function, if `HostPolicy` allows that DLL (Windows API sets the console shares with the PC);
3. an export of a DLL the title ships beside its executable, mapped like the executable;
4. a generated stub that names the import when called (`leonida run --unimplemented trap` breaks into the debugger
   and aborts; `zero` logs once and returns 0).

`LoadLibrary*` of a console-only DLL we implement (e.g. `xgameruntime.dll`) returns a pseudo handle;
`GetProcAddress` on it finds our functions. `LoadLibrary*` of a title DLL returns its mapped image, mapping it first
if nothing imports it. `QueryApiImpl` hands out our runtime objects by provider and interface id
(`leonida-hle::modules::xgameruntime`); online areas answer as an offline retail console. Game saves are files under
`LEONIDA_DATA_DIR`.

Title storage is a drive on the console, and titles build paths on that. `leonida-hle::modules::files` binds every
path-taking title import and rewrites paths on a virtual drive to the host folder behind it; persistent local storage
is one such drive over a folder under `LEONIDA_DATA_DIR`. Other paths reach the host unchanged.

An exe's code reaches its static TLS as slot 0; mapped as a DLL it gets another slot, so the loader redirects those
loads (`leonida-loader::tls`). `leonida run --execute` installs a crash reporter that names faults by module and
offset and unwinds the faulting thread's stack (`leonida-loader::crash`).

`leonida census` shows this classification without running anything.

## Shaders

An Xbox Series shader is a DXBC container whose `DXIL` part may carry the console's additions around the LLVM
bitcode, among them the compressed GFX10 machine code; because the bitcode may use console-only intrinsics, the GFX10
code is what gets translated (`crates/leonida-shader/src/lib.rs`).

`leonida_shader::ir::build` turns a native program into SSA, one instruction per machine instruction.
`leonida_shader::structure` then removes EXEC: lane masks become per-lane booleans, wave-wide mask tests become
per-lane branches, and vector instructions keep a guard only where a lane can reach them with its EXEC bit clear.
`leonida_shader::resource` traces each descriptor and scalar memory address to the root parameter it comes from
(table, heap, root descriptor or constant); a descriptor a waterfall loop reads from the first lane
(`v_readfirstlane_b32`) is traced to the per-lane value that gives each lane its own, and accessed with a non-uniform
heap index. `leonida translate` runs every shader it finds through these and lists what they cannot handle yet.

Before a release, with the game's folder (a few minutes; it needs no card):

```powershell
$env:LEONIDA_SHADER_REPLACE = '0'; $env:LEONIDA_HOST_NVIDIA = '1'; $env:LEONIDA_HOST_MAX_WAVE = '32'
leonida.exe translate <game folder> --validate --strict
```

`--strict` ends in an error, with a `BROKEN` line each, if a program neither translates nor has a replacement in use,
or if a ray program of the sites table (`crates/leonida-shader/src/emit/sites`) kept the
console's structure walks; the passes of such a program would be skipped, or slow, in the game. What the validator refuses
is counted by reason above it, and does not make the command fail.

Hand-written replacements for some shaders live in [`shaders/replace`](../shaders/replace). A release holds them
compiled in `shader-replace` beside `leonida.exe`, which the game reads unless `LEONIDA_SHADER_REPLACE=0` (or names
another folder; a source build takes `target\shader-replace`). In a release they are one file pressed with Brotli,
`shader-replace\packed\all.bin` (`launcher/scripts/pack.mjs`), which the first start unpacks into `cache\shader-replace`
(`crates/leonida-packed`); loose files beside it are an older release's and are not read. Which sources make up the translation's cache key is listed in
`leonida_shader::sources()` (`crates/leonida-shader/src/lib.rs`): a change there invalidates the players' translated
shaders ([releases.md](releases.md) has the `NONE` / `PARTIAL` / `FULL` labels).

## Graphics

D3D12.X records commands from code inlined into the title, which writes packets into the command list while its put
pointer is below a limit and calls the list's method otherwise. `leonida-gpu` keeps the limits at zero, so every
command arrives as a call, to be run on host Direct3D 12. The title's GPU addresses are CPU addresses (console memory
is unified). The modules are named after the objects: `device`, `dxgi`, `resource`, `fence`, `queue`, `list`,
`descriptor`, `root`, `query`, `signature`, `pipeline`, `frame` (`crates/leonida-gpu/src/lib.rs`).

Compiled pipelines are kept on disk one file each, in a folder per card and driver
(`crates/leonida-gpu/src/pipeline/blobs.rs`), and handed back to the driver when the same pipeline is made again.
