# Design notes

## Translator contract: host-specific forms

The translator lowers each console program for the host GPU it runs on. Most of what it
does is the same on every host; the rules below are forms that depend on the host's
vendor, and each says how it was confirmed. A form for one vendor must leave the DXIL of
every other host byte for byte as it was: that is what its test checks first.

The host's vendor and generation reach the translator from the host device
(`crates/leonida-gpu/src/host.rs`, before any program is translated) and, offline, from
`LEONIDA_HOST_AMD` / `LEONIDA_HOST_RDNA2` (`leonida translate`). They are part of the
translation cache's key (`crates/leonida-gpu/src/shader_cache.rs`), with the outcome of
every AMD form.

### AMD hosts (`crates/leonida-shader/src/emit/amd.rs`)

Each form is on by default on an AMD card (`VendorId == 0x1002`) and off on every other;
its switch says `0` or `1` on any card. None has run on an AMD card in this project yet:
each was found needed by other ports of the title on Radeon cards, and is confirmed here
only by tests that build the DXIL on both hosts or check the form's condition.

| Rule | Switch | What changes on an AMD host | Why | Confirmed by |
|---|---|---|---|---|
| Coherent views | `LEONIDA_COHERENT_VIEWS` | In a compute program with a group barrier, a view read and a view write or atomic, every heap UAV is annotated globally coherent (resource property bit 14). | The console runs a thread group on one compute unit; an RDNA host may run it on a work-group processor of two compute units with a vector cache each, so a write before the barrier may not be seen after it by a wave on the other unit. | `coherent_views_on_an_amd_host_only_for_programs_that_meet` (lower.rs): same DXIL on both hosts without the barrier, different with it. |
| First-lane view index | `LEONIDA_HEAP_FIRST_LANE` | In a pixel program, a view index alike in every lane (handle not marked non-uniform) but not a constant is read with `WaveReadLaneFirst` before its clamp and handle. | AMD's Windows compiler (RDNA 2 to 4) was seen to make an address outside the view heap of such an index and remove the device. Every lane holds the same value (scalar registers on the console), so the read changes no result. | `only_a_pixel_programs_uniform_variable_index_is_read_from_the_first_lane` (shader.rs). |
| Structure builder fences | `LEONIDA_BVH_FENCES` | A device memory fence (`dx.op.barrier` mode 2, UAV global fence, no group wait) before each buffer or global atomic of a compute program reading a spilled user-data table (the console's ray tracing structure builder). | Another thread group was seen to read a node before its writes landed. | `only_the_structure_builders_atomics_get_a_fence_and_only_with_the_form` (lower.rs). |
| 32-lane retry | `LEONIDA_WAVE32_RETRY` | A compute program refused for the host's 64-lane waves is translated again, IR included, with the 32-lane forms (those NVIDIA runs), declaring `WaveSize(32)` where its lanes matter. Compute only: the wave size of other stages is the driver's. | RDNA runs waves of 32 and 64; the 32-lane forms are the tested ones. A program that translates the first time is unchanged. | `a_refused_program_is_tried_for_32_lanes_only_on_a_64_lane_host_with_the_form` (mod.rs). |
| No live quads | `LEONIDA_NO_LIVE_QUADS` | A pixel program's killed lanes do not go on with their quad by asking it (`isHelperLane`, quad reads at the kill): they leave at the kill, or every lane goes on (next rule). | With the asking form AMD's Windows driver removed the device seconds into the world. | Translation tests of both kill forms exist already (`structure::without_live_quads`); the switch only picks between them. |
| Kills go on | `LEONIDA_KILLS_GO_ON` (off by default on RX 6000 cards too) | Under the rule above, a program whose kills sit where a quad's lanes are together has every lane go on past them, the killed ones until the export, which discards them; one that does not translate so leaves at the kill. | Leaving at the kill, the lanes beside a killed one lose their quad partners: undefined derivatives past it (thin stepped outlines above tree tops). Not run on RDNA 2 by the ports that had it. | `Lower::quad_live` answers true everywhere under it, as it does already at kills inside per-lane branches. |

Already the rule on every host and kept: a buffer's size query takes a non-uniform handle
of its own (an `amdxc64` crash otherwise; `Lower::size_view_handle`). Integer bit fields,
24-bit multiply-adds and high products have always been lowered as plain shifts, masks and
multiplies here (other ports had `dx.op` forms of them that crashed `amdxc64`).

Known open question for AMD hosts: a pixel program has no `WaveSize`; the translator
lowers its cross-lane code for 64 lanes on a 64-lane host, while the driver picks the
pixel stage's wave size. To be checked on a Radeon card first.
