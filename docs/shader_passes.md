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
| `LEONIDA_WAVE_SCANS` (on on NVIDIA, off elsewhere) | The sums `LEONIDA_JOINED_SCANS` sends through group memory, 64 reads a lane each, are the wave's own operations behind a wait of the whole group |
| `LEONIDA_WORK_GATES` (off) | In a compute program, work that only one side of a select reads runs behind a branch: on the condition where it is alike in the wave, else where some lane of the wave takes that side (`emit/bitcode/opt/gates.rs`) |
| `LEONIDA_EVEN_WAITS` | On a host of 32-lane waves, in groups of several console waves: a wave that jumps over a block passes as many group waits as one that runs it (`emit/bitcode/even_waits.rs`) |
| `LEONIDA_STORE_WAITS` | A wait for stores that stands without its group's barrier stays a barrier of the views (`emit/store_waits.rs`) |
| `LEONIDA_HALVES_MEET` | In twenty-three programs by hash, what some lanes of a console wave write and others read keeps the console's order (`emit/by_hash.rs`, `HALVES_MEET`, `GROUP_FENCES`) |

`emit/tune.rs` lists the programs where one of these choices made a program slower on a card that measured it.

## Passes that are not exact

Each can change a picture, and says what it supposes.

| Switch | Supposes | At worst |
| --- | --- | --- |
| `LEONIDA_HOST_FLOAT` (NVIDIA) | The order of -0 and +0 in a maximum or minimum does not matter, nor does a NaN bound of a clamp | The sign of a zero |
| `LEONIDA_FAST_MATH=flm3` (the default on Intel cards and the Radeon RX 9000) | Inputs, constants, textures and buffers hold no infinity and no NaN, and a zero product may be -0. The console's legacy product gives 0 for `0 x infinity`; the zero test that says so is left out where the program itself makes no infinity | `0 x infinity` is a NaN: black or white points that temporal filters spread |
| `LEONIDA_FAST_MATH=stored` (meant for the Radeons before the RX 9000, not yet their default) | As `flm3`, but only of inputs and of what constant buffer views read: what is read from a texture, a buffer or group memory, or found by a ray, may be an infinity or a NaN, and a product it reaches keeps its zero test | As `flm3`, where a sum or a product of finite values overflows |
| `LEONIDA_FAST_MATH=full` (the default on NVIDIA cards) | What `flm3` supposes, and that an infinity or a NaN comes only from a quotient, a logarithm, a power of two or the reciprocal of a square root, seen within a few steps; that a last bit of a sum or a product does not matter outside the position, the depth and what is tested for an infinity or a NaN; and what the card makes of a rounding to 16 bits | `0 x infinity` as above, a last bit where a value is compared with another for equality, a last bit of a 16-bit value |
| `LEONIDA_NATIVE_F16`, `_EXT` | The card's 16-bit operations keep denormals and round to nearest even, as D3D asks of them; a reciprocal or a root has the card's last bit; the payload of a NaN does not matter | The last bit of a 16-bit value |
| `LEONIDA_DEPTH16_STEPS` | A texel's one component times 65535, cut to a whole number, is a step of a 16-bit depth (`emit/depth_steps.rs`) | A number less than a 64th below the next one is taken for it, in the three programs with this shape |
| `LEONIDA_LAYER_GRADIENTS` (NVIDIA) | A texture read behind a branch means the level its own coordinates ask for, not one made of what the pixel beside it last held in the same registers; a texel that moves or scales a coordinate changes little within a quad (`emit/bitcode/opt/quad_gradients.rs`) | Another level than the console's along the edge of a branch, where the console makes the coordinate behind it |

`by_hash::SOUND_LEGACY_MULS` lists the programs `flm3` and `stored` do not suppose anything for: they read zero factors from
memory beside HDR values that can be infinite. There a zero test goes only where bounds prove it needless, and a zero
product keeps its sign. A program found to show such points goes into that list. `by_hash::OWN_ROUNDING` lists the
programs `full` translates as `flm3` does because a rule of ours decides a tile or a cell by a last bit.

### What `LEONIDA_FAST_MATH=full` does

In `emit/bitcode/opt/fast_math.rs`, and in `emit/lower.rs` where it says so:

- **Legacy products**: the host's product where neither factor comes, within three steps (selections, joins, bit casts,
  negations, absolute values), from an operation that makes an infinity and that no bound proves finite. Where one factor
  does, the zero test asks the other alone. Where both do, both are asked (`Lower::legacy_mul_of_host`).
- **Class tests**: a program with a float class test (`v_cmp_class`) keeps the exact product where a test for an infinity
  or a NaN reads it, through every step before it, and takes the host's elsewhere (`relax_class_products`).
- **After the clean-up**, the zero tests that later proofs make useless go too, and a normalised null vector gets its zero
  from `1 / sqrt(max(dot, least normal))` where every reader multiplies it by the vector (`simplify_fast_products`).
- **Sums, differences and products** of 32-bit floats carry DXIL's `fast` flag: the host's compiler may fuse and reorder
  them (`mark_fast_ops`); a product that one sum alone reads in its block becomes a multiply-add
  (`contract_multiply_adds`).
- **Maxima, minima, medians, sines and cosines** and the conversion to 16 bits are the card's own instructions; a fraction
  keeps its bound below 1.
- **Constants and identities** fold as numbers do (`x + 0`, `x * 1`, `x * 0`, clamps, a quotient by a constant).

What keeps the console's arithmetic, whatever the mode (`Module::strict_floats`): everything the position, the depth, the
clip and cull distances, the target slice and the viewport are computed from (a depth pass and the pass drawn over it
compare those bit for bit); everything a test for an infinity or a NaN reads; every quotient; the operation right after one
that makes an infinity; the translation's own ray tests and hit normals (`Module::keep_exact_from`).

`crates/leonida-shader/tests/fast_math_book.rs` counts what each mode changes over a book of the title's programs.
