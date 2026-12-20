# Passes over a translated shader

What `crates/leonida-shader` does to a program between its lowering (`emit/lower.rs`) and its DXIL container. Every
switch below is an environment variable read once, and part of the key of every kept translation
(`leonida_shader::SWITCHES`): changing one has the shaders translated and prepared again.

## Exact passes

They give the same values and the same effects for every input. `emit/bitcode/opt.rs` runs them
(`Module::run_passes`); `emit/bitcode/verify.rs` checks the module after each one in the tests, and at run time with
`LEONIDA_VERIFY=1`.

| Pass | `LEONIDA_SHADER_OPT` bit | Where |
| --- | --- | --- |
| Instructions nothing reads | 1 | `drop_dead` |
| Constants, identities, trees of selections, empty blocks, joins of one type | 2 | `merge`, `factor_select_i1`, `simplify_select_trees`, `narrow_guarded_selects`, `simplify_cfg`, `fold_simple_diamonds`, `retype_float_phis`, `retype_float_joins` |
| One instruction for one value | 4 | `merge` |
| What a branch taken says of its condition | 8 | `merge` (facts) |
| One read of a place within a block | 16 | `merge`, `reuse::raw_loads` |
| A first-lane read without the round that asks which half has a lane | 32 | `lower.rs` |
| One read of a place no program can change | 64 | `merge` |
| Heap handles above their uses | 128 | `hoist_heap_handles` |
| Values alike in every turn out of their loop | 256 | `licm`, bounded by registers (`LEONIDA_PRESSURE_HOIST`, `LEONIDA_PRESSURE_V2`) |
| Selections whose one side is never read | 512 | `opt/guarded_facts.rs` |
| Group barriers with nothing between them | 1024 | `dedup_barriers` |
| Adjacent raw reads as one | 65536 | `coalesce_raw_loads` |
| One read of a place over the blocks below it | 131072 | `merge` (`DOM_LOADS`) |

Others have a switch of their own (on unless said):

| Switch | What it does |
| --- | --- |
| `LEONIDA_SHADER_D2` | Barriers proved needless, bounds of group memory, waves cut in two, descriptors out of loops (`emit/bitcode/d2.rs`) |
| `LEONIDA_SHADER_SINK_LCA` | Values made where their uses meet, not above |
| `LEONIDA_BOUNDED_LOOPS` | The iteration guard of a loop proved to end is left out |
| `LEONIDA_MESH_EXACT` | Mesh programs give the host their own counts instead of the maxima (`emit/meshexact.rs`) |
| `LEONIDA_MESH_FOLD`, `_V2`, `_DYN` | On a host of 32-lane waves, a mesh program of 64 to 128 threads whose lanes never meet runs as one wave that loops |
| `LEONIDA_JOINED_SCANS` | Wave sums and prefixes after a loop each lane leaves on its own go through group memory, and the loop keeps one exit |

`emit/tune.rs` lists the programs where one of these choices made a program slower on a card that measured it.

## Passes that are not exact

Each can change a picture, and says what it supposes.

| Switch | Supposes | At worst |
| --- | --- | --- |
| `LEONIDA_HOST_FLOAT` (NVIDIA) | The order of -0 and +0 in a maximum or minimum does not matter, nor does a NaN bound of a clamp | The sign of a zero |
| `LEONIDA_FLM3` | Inputs, constants, textures and buffers hold no infinity and no NaN, and a zero product may be -0. The console's legacy product gives 0 for `0 x infinity`; the zero test that says so is left out where the program itself makes no infinity | `0 x infinity` is a NaN: black or white points that temporal filters spread |
| `LEONIDA_NATIVE_F16`, `_EXT` | The card's 16-bit operations keep denormals and round to nearest even, as D3D asks of them; a reciprocal or a root has the card's last bit; the payload of a NaN does not matter | The last bit of a 16-bit value |

`by_hash::SOUND_LEGACY_MULS` lists the programs `LEONIDA_FLM3` does not suppose anything for: they read zero factors from
memory beside HDR values that can be infinite. There a zero test goes only where bounds prove it needless, and a zero
product keeps its sign. A program found to show such points goes into that list.

`LEONIDA_INEXACT_HASHES` ([environment-variables.md](environment-variables.md)) keeps these forms, the plain products of
`LEONIDA_LEGACY_MUL` and `LEONIDA_JOINED_SCANS` to the programs it names, every other one exact: halving the list (or a
range of hashes) from run to run finds the one program behind an artefact.
