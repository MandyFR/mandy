# Where the native engine's source comes from

This folder is a changed copy of free software. It is under the **GNU General Public License, version 3 or later** ([LICENSE](LICENSE)), as what it was
made from is. This file is the only one here that names other projects: elsewhere they are "an earlier port". Our changes are the commits after the
first one of this folder.

## The base

- **Darner**, `git.gtahub.st/TrustNo1/Darner`, commit `b71ed8599c0f9f07d39a3141ee0c099b9b441eae` (25 December 2026), by trustno1-coder and Darner's contributors:
  `native/`, `crates/darner-pack`, `crates/darner-archive`, `crates/darner-shader`, `shaders/replace` and `apps/darner/build_support/dxc_path.rs`.
- **Hustler** by CoinTosser, `git.gtahub.st/skodar/CoinTosser`: what Darner's `native/` was made from (the program made from the player's own copy of the game,
  the renderer that records Direct3D 12 itself, the system beneath it), and the planner of root signatures and the clean-up of programs in the converter.
- **larp** by CNF and **LarpCity** (`github.com/larpcity/larp`): the loader, the formats, the converter and the tables below those.
- **VODKA** by skuza and contributors (`github.com/skuza-oss/vodka`): many passes of the converter and programs in `shaders/replace`.
- **The bridges' concrete without rings under headlights** (`render/samplers.rs`, `by_hash/code.rs` of the converter): Vodka's `1951ae2` and `31f7b40` (GPL-3.0-or-later) trace them to the normal maps of one material, read with the title's level for its upscaler. Its shader is not taken; the twin of the sampler is the classic engine's.
- **DLSS 5 on an RTX 20, 30 or 40** (`crates/leonida-gpu/src/dlssnr/{direct,caller,digest}.rs`, which this engine has in it): Vodka by skuza (`github.com/skuza-oss/vodka`,
  `926b76cb0`, GPL-3.0-or-later). That it must not share the card with DLSS frame generation above 2x, and has to wait 24 frames (`dlssnr/apart.rs`): Anachronic by LITH
  (GPL-3.0-or-later); no code taken.

## Taken over since

- **Tequila** (GPL-3.0-or-later): the new streamed texture creation budget in `files_card.rs`, by **Marc Mas**
  (`9fa07076`), with later adjustments by **recompdev** (`6c821b9a`).
- **The engine's shared tables of views filled as a whole** (`render/ready_tables.rs`, with its tests): recompdev's **Tequila** (`2e7bb2b6`, GPL-3.0-or-later), after
  `fill/descriptors` of **EngineHook** (`dfd0ad8`, GPL-3.0-or-later; `descriptors/walk.rs`, `fill_shared` and `FillBatch::submit_shared`).
- **A slot that was found to keep the texture it shows is not looked at again until something of it changes** (`render/views.rs`, `SEEN_KEPT`): recompdev's
  **Tequila** (`149c990d`, GPL-3.0-or-later). Its counts for each thread and its shorter ways for constants and tables are not taken.
- **Vodka** by skuza (`github.com/skuza-oss/vodka`, GPL-3.0-or-later): its `ff08ad6` and `e9debac` (vodka#4069, reported in vodka#4921) are the source of the
  raw mouse input looked at once a second and taken back from an overlay (`leonida-native-input` `mouselook.rs`, `keep_raw_mouse`), by way of the classic engine's.
- **Darner**, what its `native/`, `crates/darner-pack`, `crates/darner-shader` and `shaders/replace` had new up to commit
  `0efee44de` (26 December 2026), without TrueKeys, its F1 menu and its own frame generation by XeSS. What those files say of their origins:

  `crates/leonida-native-game/src/hooks.rs`
  - 2593: Ported from LarpCity 2767 by Stygia, reqlay and ExzoTikStyle
  - 2594: (GPL-3.0-or-later), by way of VODKA.

  `crates/leonida-native-grips/src/config.rs`
  - 23: As SMT set it by the feel of a DualSense beside it. The gain is 8 dB.

  `crates/leonida-native-grips/src/lib.rs`
  - 4: From SMT's patch for Darner (GPL-3.0-or-later). What the reports hold is known from iczero/steam-controller-stuff (MIT) and SDL's driver (zlib).

  `crates/leonida-native-grips/src/protocol.rs`
  - 1: The reports of a Steam Controller of 2026 ("Triton") for sound in its actuators, as iczero/steam-controller-stuff (MIT) and SDL's driver (zlib)

  `crates/leonida-native-input/src/library.rs`
  - 8: (From Darner's `gameinput.rs`, GPL-3.0-or-later.)

  `crates/leonida-native-input/src/sdl/gyro.rs`
  - 1: A Steam Controller of 2026 turned in the hands while the left trigger is held: the camera turns as far. (From SMT's patch for Darner,

  `crates/leonida-native-pc/src/engine/first_person.rs`
  - 10: Ported from LarpCity 2767 by Stygia, reqlay and ExzoTikStyle (GPL-3.0-or-later), by way of VODKA.

  `crates/leonida-native-pc/src/engine/map_cursor.rs`
  - 9: This follows LazyRedCat's patch for Darner, which is adapted from the map fix of outcome's VI-Ultrawide (MIT).

  `crates/leonida-native-pc/src/engine/wide_interface.rs`
  - 11: Both were found by the makers of VI-Ultrawide, and brought to this program by LooN.

  `crates/leonida-native-pc/src/render/nvidia_files.rs`
  - 10: Ray Reconstruction's. (A fetch from before Darner fetched it lacks it, and still counts.)

  `crates/leonida-native-pc/src/render/refresh.rs`
  - 8: each stays for one more; now and then one fewer is tried, and kept if no more than a sixth is late. From Darner's `refreshpace.rs`

  `crates/leonida-native-pc/src/render/rr/made.rs`
  - 4: doesn't come by there: whoever had just turned them on had to close the game and start it anew. So `darner.exe` leaves word how it is asked.

  `crates/leonida-native-pc/src/system/cores.rs`
  - 8: Never by itself: players of the same processor measured both, fewer long frames and more of them. The rule of which piece is Darner's

  `pack/crates/leonida-native-shader/src/emit/by_hash/code.rs`
  - 1715: From kelvaroq (fablinoo and contributors) by way of Vodka (challi1337), GPL-3.0-or-later.

What Darner's own notice says of these (`leonida-native-*` stands for its `darner-*`):

- **The title's own 1P/3P prompt for the first-person view** (`leonida-native-pc` `engine/first_person.rs` of the native version, `leonida_native_game::hooks::FirstPerson`): Vodka's native first-person prompt pull request by OZeT, after LarpCity pull request 2767 by Stygia, reqlay and ExzoTikStyle (GPL-3.0-or-later): the `view_state::Update` hook, the prompt's unlock and registration, and the suppressed camera blink.
- **The light with raw reflections** (`leonida_native_shader` `emit/lower/raw_light.rs`, and the count of the frames the programs get for it): its random places in order, and the mean of four cones and four probes where the engine takes one. By ntsthay, first made for larp-more-better (GPL-3.0-or-later).
- **The indirect light of leaves at night** (`shaders/replace/light_nearby.hlsli`): the three steps are those larp-more-better takes there, as LooN described them on our issue 1216; the code is our own, none of theirs was read.
- **Steam Controller of 2026** (native `leonida-native-grips`, and `sdl/gyro.rs` of `leonida-native-input`): the haptics of the grips, the
  touchpads' trigger vibration and the gyro aiming are SMT's patch for Darner (GPL-3.0-or-later), adapted. What the
  reports hold is known from iczero/steam-controller-stuff (MIT) and SDL's driver for the controller (zlib); no code
  of either was copied.
- **The interface of wide pictures** (native `leonida-native-pc`: `engine/wide_interface.rs`): that the title's interface goes by 16:9 at two
  places, and which, was found by outcome's VI-Ultrawide. No code was copied. The interface's picture, its size and its
  rows in F1 are LooN's patch for Darner.
- **The HUD, menus, films and mini-games of wide pictures** (`crates/leonida-wide`, and of both engines' shader converters `emit/by_hash/moved.rs` and the
  last rule of `emit/by_hash/code.rs`): UnknownSafe's pull request 170 of larp-more-better on GTA Hub (GPL-3.0-or-later). Written for this tree: the title's
  code known by its length and hash, one crate for both engines, and of a shader's stretch the new words alone. It takes the place of VI-Ultrawide's fix for
  the prompts.
- **The filters for fog and for water's reflections** (native `leonida-native-pc`: `render/smooth.rs`, `shaders/fog_even.hlsl`, `shaders/water_gather.hlsl`):
  from **PengVIn** 0.3.3, commit `868b0c8` (`external/fog`, `external/water`; radicle.network, `rad:z2K8fticzSEZb5PF9YDFk2GHY3V3b`, GPL-3.0),
  the port for Linux. The filters, their numbers and the places in the title's programs are PengVIn's; Darner wrote them for Direct3D 12, behind
  the title's own steps instead of in the place of one.
- **Lone dots in the fog of RX 9000 cards** (native `leonida-native-pc`: `render/smooth/fog.rs`, `shaders/fog_even.hlsl`): Darner (`9a2cf434`, GPL-3.0-or-later).
- **The same dots taken out of the fog where it is traced** (native `leonida-native-pc`: `render/smooth/dots.rs`, `shaders/fog_dots.hlsl`): Suspect (`25ca103d`,
  `native/features.patch`, patch 150, DKSuspect, GPL-3.0). The place, the rule and its number are Suspect's, after Darner's find (trustno1-coder) and the two
  runs of the filter by sher1y. Written here: that it stays in the engine's list, that no light is taken from a point that has none, and the tests.
- **The rain's program of the fog with exact floats on RX 9000 cards** (`leonida-native-pack`, `src/lib.rs`, `RAIN`): found by ka1qux, clancy-larp (`de2f622`,
  GPL-3.0-or-later), by way of Suspect. That the last program of the same pass must not have them: vodka-rdna (`c9d5ed1`), by the same way. No code taken.
- **The map's cursor on wide pictures** (native `leonida-native-pc`: `engine/map_cursor.rs`): follows LazyRedCat's patch for Darner, which is
  adapted from the map fix of outcome's VI-Ultrawide (MIT License, Copyright (c) 2026 PicaroDL):
  Permission is hereby granted, free of charge, to any person obtaining a copy of this software and associated documentation files
  (the "Software"), to deal in the Software without restriction, including without limitation the rights to use, copy, modify, merge,
  publish, distribute, sublicense, and/or sell copies of the Software, and to permit persons to whom the Software is furnished to do so,
  subject to the following conditions: The above copyright notice and this permission notice shall be included in all copies or substantial
  portions of the Software. THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO
  THE WARRANTIES OF MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE AUTHORS OR COPYRIGHT HOLDERS
  BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM, OUT OF OR IN
  CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE SOFTWARE.
- **Sunlight in pictures more than 4096 pixels wide** (`leonida_native_shader` `emit/by_hash/code.rs`, "Lighting tiles", and the same word in
  sixteen programs of `shaders/replace`): the places in the title's programs and the wider word are kelvaroq's, by fablinoo and
  contributors (GPL-3.0-or-later), by way of Vodka (`github.com/skuza-oss/vodka` pull request 3916 by challi1337, GPL-3.0-or-later).
- **The tile balance of the ray traced shadows held to its twelve slices** (`leonida_native_shader` `emit/by_hash/code.rs`, "What the tiles of the sun's ray
  traced shadows cost"): larp-more-better by cuddlyblanket (`v0.8.1`, `82a3657`, `crates/larp-shader/src/emit/tile_balance.rs`, GPL-3.0-or-later), by way of
  the classic engine, which has the same two words. Written here: the test.
- **Room for every recording job, a thread that waits for its turn at a queue** (`leonida-native-pc` `engine/phase_room.rs`, `engine/queue_put.rs`,
  and `engine/mapped.rs` for their tests): Clancy 2.1 (GPL-3.0-or-later), by way of Hustler AMD (`6c78810`, GPL-3.0-or-later).
- **When a recording job may go ahead of its turn, and recording threads that are woken late** (`leonida-native-pc` `engine/order.rs`, "What keeps a
  job from going ahead"; `apps/leonida/src/subrender/wakes.rs`, which it has in as it stands): as in the classic engine, after Vodka by skuza (`github.com/skuza-oss/vodka`,
  v0.7.6 and v0.9.0) and larp-more-better by cuddlyblanket (`v0.8.1`), GPL-3.0-or-later; `docs/credits.md` has the rest.
- **One thread at a time for an animated object** (`leonida-native-pc` `engine/bones.rs`): Hustler AMD (its development branch, 27 December 2026, GPL-3.0-or-later).
- **No memory at all is no answer** (`leonida-native-pc` `render/card.rs`, `given`): the idea is Sinkleberg's (`github.com/Sinkleberg/vodka-continued`, `2616370c`, GPL-3.0-or-later).
- **The memory of a card inside a processor** (`leonida-native-pc` `render/card.rs`, `memory_for`): Hustler AMD (`5378dc8`, GPL-3.0-or-later).
- **A target masked whole that is written with what it holds** (`leonida-native-pc` `render/pipelines.rs`, `HELD`): as in the classic renderer, after Zum0DePapaya's
  larp#3990 (GPL-3.0-or-later).
- **64-bit numbers compared by their dwords on AMD's cards** (`leonida_native_shader` `emit/lower.rs`, `Lower::compare64`): as in the classic renderer; whose it is
  says `docs/credits.md`.
- **A descriptor joined behind a branch is each lane's own on AMD's cards** (`leonida_native_shader` `emit/mod.rs`, `joins_apart`): as in the classic renderer, after
  VGLALALA's vodka-rdna (`e48536b`, GPL-3.0-or-later), by way of Palmline (`47b8ec9`).
- **Two equal places in the heap that stay two on AMD's cards** (`leonida_native_shader` `emit/bitcode/opt.rs`, `heap_places`): as in the classic renderer, after
  LarpCity's `1759379` and `c17045a` (SnakeD, gamingwithhomie, GPL-3.0-or-later).
- **Which Radeons inside a processor go with the RX 7000 cards** (`leonida-native-pc` `render/card.rs`, `goes_with_rx_7000`): Hustler AMD (`60e20d0`, `2705618`,
  GPL-3.0-or-later).
- **Pixels left out by their depth on RX 7000 cards** (`leonida_native_shader` `emit/bitcode/opt/more.rs`, `kills_by_depth`, and `emit/mod.rs`, `with_kills_by_depth`;
  `leonida_native_pack` `STOPPED` and `by_depth`; `leonida-native-pc` `render/by_depth.rs`, with their tests): clancy-larp v3.1.13 (`1104c54f`, `a4a17c21`, ka1qux),
  from VIctory Bogdy V3.4 and V3.4.1 (`545b6df`, `b7ba3a7`), after quiet_orbit and DominickDuh, all GPL-3.0-or-later.
- **Additions a wave makes together on Intel's cards** (`leonida_native_shader` `emit/lower/joined_adds.rs`) and **waves of 64 lanes on RX 9000 cards** (`emit/mod.rs`,
  `WHOLE_WAVE_PROGRAMS`): as in the classic renderer; whose they are say this file, below, and `docs/credits.md`.
- **A second program whose places differ between the lanes on RX 6000 cards** (`leonida_native_shader` `emit/shader.rs`, `LIGHT_AROUND`): vcrpj3v2, by way of
  RYUKI (GPL-3.0) and Hustler AMD (GPL-3.0-or-later).
- **A search without end in the last job of a view** (`leonida-native-pc` `engine/unheld.rs`): after Fidelity's `heap_events.rs`, by way of Hustler AMD
  (GPL-3.0-or-later).
- **The engine's own pictures made while the game loads** (`leonida-native-pc` `render/targets_ahead.rs`): Hustler AMD (GPL-3.0-or-later).
- **The card's memory reserved with Windows** (`leonida-native-pc` `render/reserve.rs`): as `../crates/leonida-gpu/src/cardmem/reserve.rs`, after
  devGiancarloP (clancy-larp `34b4b6b`, GPL-3.0-or-later).
- **Textures come back only after the card was full, and five minutes apart** (`leonida-native-pc` `render/files_card.rs`, `MayBack`): Darner, by way of VIctory Bogdy
  V3.5 (`36d27f9`, GPL-3.0-or-later).
- **A texture that moves before it is filled** (`leonida-native-pc` `render/files_card.rs`): pyrodonkey's Hustler-AMD, by way of Hustler AMD (`2bc16e9`,
  GPL-3.0-or-later).
- **No barrier on a queue that only copies, on AMD's cards** (`leonida-native-pc` `render/card.rs`, `copy_barriers`, `render/files_card.rs` and `render/carry.rs`): as in the classic
  renderer, after mynzjerko (`cf59e51`, GPL-3.0-or-later); found also by larp-more-better and by dilih's fork after LarpCeption. Where a list ends is written here.
- **AMD FSR Ray Regeneration on Radeon RX 9000 cards** (`leonida-native-pc` `render/fsr_regeneration.rs`, `shaders/regeneration_*.hlsl`): Coroq (`ebbf1040`, GPL-3.0-or-later).
- **What a lost card did not compile is left to another process** (`leonida-native-pc` `render/prepare.rs`): the idea is Coroq's (v1.6.0, `e4a1d5b`, GPL-3.0-or-later).
- **A compiler that does not come back is told by the processor's time** (`leonida-native-pc` `render/stuck.rs`): after Coroq's `pipeline/offline/stuck.rs` (v1.6.0, `e4a1d5b`, GPL-3.0-or-later). That one which works is never left out for good, and gets its time by what this PC took so far, is ours.
- **The shadows of power cables from lamps drawn so too** (`render/programs.rs`, `InTurn::Some`; in the classic renderer `crates/leonida-gpu/src/meshfence.rs`, `KNOWN`,
  with the plants): larp (`github.com/larpcity/larp`, `85004632c`, gamingwithhomie), after BoogieWoogie23, Sauce and RYUKI; which draws wait is Hustler AMD's count. All
  GPL-3.0-or-later.
- **Plants thrown up in a field drawn one after the other on an RX 7000** (`leonida-native-pc` `render/programs.rs`): Coroq (`020ea0c9`, GPL-3.0-or-later).
- **Dull surfaces without their grain in raw reflections** (`leonida-native-pc` `render/rr/energy.rs`, `shaders/rr_energy.hlsl` with `GRAIN`, and `crates/leonida-gpu/src/rr/raw`): Coroq (`energy.hlsl` with `AVERAGE`, `wider.hlsl`, GPL-3.0-or-later), copyright (C) 2026 the Coroq contributors. The distance to the eye is found another way here.
- **A mesh pipeline and what the layer itself records count in a long list's length on Intel cards** (`leonida-native-pc` `render/recorder.rs`, `crates/leonida-gpu/src/barriers/recorder.rs`): the idea is Coroq's (GPL-3.0-or-later); the weights were measured here.
- **Constants with an end on AMD's cards** (`leonida-native-pc` `render/pipelines.rs`, `bindings.rs`, `rootsig.rs`, `recorder.rs`): the 19 programs were found by pyrodonkey
  (Hustler-AMD `7a36721`), the view in the root address's place is Hustler AMD's (`a34a4c4`, GPL-3.0-or-later).
- **Programs for Intel's compiler** (`leonida_native_shader` `emit/mod.rs`, `emit/lower.rs`, `emit/lower/perm.rs`: no killed lane asks its quad, bytes apart, a fence before
  each access to a group's memory): the usual engine's own forms, after MaxiMaster3557's `cnf-larp-arc-b580` (`0fbca5ac`, `4222c580`, GPL-3.0-or-later).
- **Counts through typed views on Intel cards** (`leonida_native_shader` `emit/typed_counts.rs`, `shaders/replace/heap_atomics.hlsli`): the usual engine's own rule, whose first form, for the
  exposure's histograms alone, was made after MaxiMaster3557's `cnf-larp-arc-b580` (`0fbca5ac`, GPL-3.0-or-later).
- **Helpers asked for once on an RX 7000** (`leonida_native_shader` `emit/mod.rs`, `HELPERS`): hombx's, by way of VODKA (`1ccd338a`, GPL-3.0-or-later).
- **More than sixteen lights in a tile of the shadows** (`leonida_native_shader` `emit/by_hash.rs`, `UNCOUNTED`): r3d, Fidelity pull request 10, by way of
  RYUKI 3.0.0 and Hustler AMD (`6c78810`, GPL-3.0-or-later).
- **Both words of a ballot on cards with waves of 64** (`leonida_native_shader` `emit/bitcode/opt/both_words.rs`): pyrodonkey's Hustler-AMD (`3f038a6`,
  GPL-3.0-or-later).
- **A test made twice in the skinning of people** (`leonida_native_shader` `emit/bitcode/opt.rs`, `fold_repeated_test`): the usual engine's own, for what
  LeagueRaINi (larp-amd 1026) and VGLALALA (vodka 1162) found.
- **AMD's pipelines before the game has a device** (`leonida-native-pc` `render/prepare.rs`, `driver.rs`, `finished.rs`): the order and the look at the
  driver's archives are cryptical1864's (Hustler pull request 7, GPL-3.0-or-later), by way of VODKA (`c0f4775a`); that it is needed was measured
  in Hustler AMD (`615e0c4`).
- **Less of the processor's and the card's in the renderer** (`leonida-native-pc` `render/layouts.rs`, `kept.rs`, `files.rs`, `space.rs`, `files_card.rs`,
  `pool.rs`, `views.rs`, `system/streamed.rs`): VODKA (`8bf02156`, `1d8d4f60`, `6c4dd2e2`, `f0967e1c`, `11fa7dd0`, `5a4a8ae0`, `55d7f3f5`,
  `5cb024cd`, GPL-3.0-or-later).
- **Darner**, what its `native/`, `crates/darner-pack`, `crates/darner-shader` and `shaders/replace` had new after `0efee44de` up to commit `e9f69454` (27 December
  2026), without TrueKeys, its F1 menu, trainer and benchmark, DLSS 5, frame generation by XeSS and its question for more room in NVIDIA's driver (`leonida-native-*`
  stands for its `darner-*`):
  - `leonida-native-pc` `engine/object_room.rs` (`b20897c7`, `387409fd`, `bc59b57d`), `render/rays.rs`, `structures.rs`, `space.rs` (`0ad8d89e`),
    `render/crawl.rs`, `clock.rs` (`909d2741`, `b7473f47`, `df7fb1ae`), `render/strayed.rs`, `files_card.rs` (`dadeba34`, `8217d0a5`), `render/reflex.rs` (`0bc319a4`,
    `aa06a8be`), `render/fsr_generated.rs` (`305be3cc`), `shaders/cas.hlsl`, `rcas.hlsl` (`aecfbaaf`), `render/screen.rs`, `views.rs`, `cvv.rs` (`edfb76ca`), `render/rr.rs`
    (`34c7029e`), `render/engine.rs` (`d352e16c`), `render/crash.rs` (`7b2cd2b9`), `engine/effects.rs` (`99c9bde4`), `system/title.rs`, `files.rs` (`eaf5d1d9`);
    `leonida-native-loader` `script_null.rs` (`07804768`); `leonida-native-sound` `endpoint.rs` (`30b99b83`, `f5b49f80`); `leonida-native-input` (`b52b2326`, `5210b810`, `ab50244d`,
    `39fccedb`, `a4058ffa`, `0b5bad80`); the packs (`210767a8`, `8c3771ef`): trustno1-coder.
  - **The frames' data always gets its part of the card's memory** (`render/space.rs`, `alike.rs`; `e81d2440`, `f1f8e6d4`, `3a2ebe5c`) and **leftover pictures leave a full card
    first** (`render/textures.rs`, `stale.rs`; `daa6ec58`, `9a0c55f3`): the causes were found, and the first patch made, by Baphomet's agent.
  - **No outline of a car on the ground it leaves** (`34fb51b8a0312e82.compute.hlsl`, `light_nearby.hlsli`; `a495e066`, `ee8dfeb7`): the cause was found by pixzl and, on their
    own, by VictorGabb.
  - **Textures that wait in the PC's memory** and **the recorder's faster tables** (`render/host_cache.rs`, `files.rs`, `files_card.rs`, `plan.rs`, `recorder.rs`; `e645c345`,
    `7fa130f9`): HungrySharkNet.
  - **Counters that lie apart, and the lasting data compared** (`render/cached.rs`, `turns.rs`, `space.rs`; `c2eeaa63`, `ee2db096`): dude-VIctory-lmao.
  - **What the game adds to its textures' level for an upscaler** (`render/samplers.rs`; `578f8db6`, by Zenka): that word 12 of the console's sampler holds it, and its range, are
    from LarpCity's commit `b43e9f4e` by mythical and from ilovetoscam's pull request 1099 for Vodka (both GPL-3.0-or-later).
  - **Fast Simulation** (`engine/fast_sim`; `2a95201f`, by tikD1337) by the **PengVIn** contributors, commit `868b0c824a88fde6517187d9b02a0397a2e3ffbc` (0.3.3 hotfix,
    GPL-3.0-or-later): `apps/pengvin/src/title/native_jobs/{entity_rates,simulation}` and the layout of the materials' spans from `body/marks.rs`, adapted to the Windows loader; with the
    fix for people in groups from `ebcfd966d99fe83bb1b181a848c66d8d65de8f64` and that hotfix's for the start of sounds.
- **Darner**, up to `v2026.12.27.01` (`7eff0099`): far teleports by the title's own way (`apps/leonida/src/game_actions/flight.rs`; `9d74c2bd`), a save imported into
  folders somebody keeps open (`launcher/src-tauri/src/moves.rs`; `dbece85e`), what XeSS frame generation is told of a frame's time (`crates/leonida-gpu/src/xefg.rs`;
  `c9494332`) and DLSS 5 that keeps lights (`crates/leonida-gpu/src/dlssnr.rs`; `7eedb024`): trustno1-coder. The rule for the lights and its numbers are Coroq's
  (`nr/shader.hlsl`, GPL-3.0-or-later). The idle camera kept away by small steps (`leonida-native-pc` `scene/`; `7d9a1480`) was measured by Baphomet's agent.
- **Darner**, from `v2026.12.28.01`, by trustno1-coder and Darner's contributors (GPL-3.0-or-later):
  - hair in the sun's shadow (`leonida-native-pc` `engine/hair_shadow.rs`; `986d7e62`): from LarpSandwich Native (MochaMishu), which has it from LMB 0.8.1 (larp-more-better; GPL-3.0-or-later);
  - the exact place of a ray's numbers in pictures of more than 5.6 million points (`emit/thirds.rs`, `shaders/replace/thirds.hlsli` and the twelve programs that include it; `1dd25551`);
  - reflections in narrow panes of glass (`emit/by_hash/code.rs`, `34992f2b65a789a5`; as left by `44476212`): brought to Darner by YourDevil54 from vodka-continued 1.1.2 by ClemEsBot1, after an
    earlier Vodka (GPL-3.0-or-later).
- **The lamps' shadows as the lighting reads them** (`shaders/replace/shadow_atlas_byte.hlsli` and the seven programs that include it): the usual engine's own
  (`b1a5a0389`), adapted there from a GPL-3.0-or-later port.
- **What the driver compiles behind the game, kept aside** (`leonida-native-pc` `render/driver_aside.rs`): after `crates/leonida-gpu/src/driverthreads.rs` of this repository, whose
  origin is a GPL-3.0-or-later port (`docs/credits.md`).
- **Memory in reach, work that waits for its rays, and the record of a lost card** (`leonida-native-pc` `system/pieces.rs`, `render/rays.rs`, `structures.rs`, `crash.rs`,
  `space.rs`): LFreitag, by way of Hustler AMD (`425d431`, `8ea6a7d`, GPL-3.0-or-later).
- **The interface kept apart at 3840x2160** (`leonida-native-pc` `engine/budget.rs`, `render/hdr.rs`, `shaders/screen.hlsl`): that the engine can be told so with room for both, and
  how it adds its interface to a picture for a screen in HDR, with the place of its white: recompdev's Tequila (`460fd4e9`, `6b501496`, `2b44d19a`, GPL-3.0-or-later).
- **16 samples for the anisotropic samplers inside the game's programs** (`leonida-native-pc` `render/sampler_places.rs`, `samplers.rs`, `rootsig.rs`, `prepare.rs`;
  for the usual engine `../crates/leonida-gpu/src/pipeline/samplers.rs`, `given` and `TITLE`): recompdev's
  Tequila (`cabaf60`, GPL-3.0-or-later), which names VODKA v0.9.2 as its source and larp-more-better for the approach. Ours: compute programs left as they are, the second program for
  Wine, the player's option told to the process that compiles, and the tests that what one run keeps reads right in the next.
- **The same for the foam and ripples of the water** (`leonida-native-pc` `render/sampler_places.rs`, `PLAIN_TOO`; `pack.rs`; for the usual engine
  `../crates/leonida-gpu/src/pipeline/samplers.rs`, `PLAIN_TOO`): the idea is that of the **PengVIn** contributors, commit
  `d99fc84` (`crates/pengvin-gpu/src/d3d12x/water_detail.rs`, GPL-3.0-or-later). None of their code: theirs patches a program that this build of the game does not have.

## Under other licences

- `third-party/libdeflate-1.27`: MIT, Eric Biggers and others (its `COPYING`).
- `third-party/opus-1.5.2`: BSD-3-Clause, Xiph.Org and others (its `COPYING`, `AUTHORS`).
- `crates/leonida-native-pc/shaders/nis`: NVIDIA Image Scaling, MIT, Copyright (c) 2022 NVIDIA CORPORATION & AFFILIATES (its `LICENSE.txt`).
- `crates/leonida-native-pc/shaders/cas.hlsl`, `rcas.hlsl`: written out from AMD FidelityFX CAS and FSR 1, MIT, Copyright (c) Advanced Micro Devices, Inc.
- `crates/leonida-native-pc/src/engine/rain.rs`: Larp-Universal-Rain-Fix by KetcappDev, MIT.
- `crates/leonida-native-pc/src/engine/view_angle.rs`: written with the fov-wheel mod by ChuangHoward902 (MIT) as a reference; no code of it.
- `crates/leonida-native-formats` uses `fast-bcpack` by Sergey Aksenov, MIT or Apache-2.0.

## What each file said of its origin

The lines of the first commit that named somebody, with their numbers there. The words in the files themselves name nobody any more.

`/Cargo.toml`

- 3: The game on a PC: `apps/game` is the library its program begins in, `crates/darner-*` its parts.
- 7: TrueKeys (truekeys/README.md): the keyboard and mouse.
- 50: TrueKeys, by FiveNine (GPL-3.0-only).
- 54: Darner's own, from the workspace this one lies in: the multiplayer (Menyoo DX12's engine, MIT).
- 77: The `larp` binary's global allocator (MIT; Microsoft's mimalloc, built
- 108: feature (`cargo build --profile diag -p larp --features diagnostics`),
- 114: (`cargo build --profile tracy -p larp --features tracy`), in its own

`crates/leonida-native-archive/src/lib.rs`

- 42: What Darner knows a program by: the first 8 bytes, big endian, of its container's BLAKE3.
- 131: The hash Darner knows the program of `container` by.

`crates/leonida-native-core/src/config.rs`

- 53: `%LOCALAPPDATA%/darner/<name>` (elsewhere the XDG or home cache).

`crates/leonida-native-core/src/lib.rs`

- 4: [`i18n`]: Darner's texts in the player's language (`locales/` of the repository).

`crates/leonida-native-core/src/logging.rs`

- 64: debug lines of the layer's own crates (every target starting `darner`).
- 86: The log's place beside the program, for when the one asked for cannot be had. (Without a log nobody learns why the game did not start: Darner, which
- 87: starts it, gives its other output to nobody. One name, so that no more than one lies there. Darner looks for it: `native.rs`, `LOG_BESIDE`.)

`crates/leonida-native-core/src/policy.rs`

- 3: Everything larp produces from the user's files (converted assets,

`crates/leonida-native-formats/src/bcpack.rs`

- 1: BCPack texture decoding via Sergey Aksenov's fast-bcpack (vodka#470).

`crates/leonida-native-formats/src/bcpack/bcpack.rs`

- 38: The tables larp ships with (see [`Tables::parse`]).
- 145: The tables larp ships with.
- 405: state. See @wish131400's single-block streams (larpcity/larp#1855) and
- 406: @SergeAx's fast-bcpack decoder (skuza-oss/vodka#470).

`crates/leonida-native-formats/src/bcpack/parity.rs`

- 202: Fixtures via Sergey Aksenov (@SergeAx), skuza-oss/vodka#470, f408b7d.
- 218: Synthetic streams from Darner's BCPack regressions (GPL-3.0-or-later,
- 219: https://git.gtahub.st/TrustNo1/Darner, `docs/bcpack.md`), each with the

`crates/leonida-native-formats/src/bcpack/tests.rs`

- 6: (larpcity/larp#1855), via @SergeAx in skuza-oss/vodka#470, GPL-3.0-or-later.
- 7: https://github.com/SergeAx/vodka/blob/f099b08011fc508d6c58969e36fb8616b28046ce/crates/darner-formats/src/bcpack.rs#L50-L62

`crates/leonida-native-formats/src/texture.rs`

- 503: Each thick slab repeats the whole chain (oVolkra, VODKA #991,
- 504: larpcity/larp#4123). Thin layouts have one depth slice per slab.
- 976: Multi-threaded row-band detile for large (>= 16 MiB) mips (`larpcity/larp#3635`).
- 2067: larpcity/larp#3845. Per 16-slice slab, addrlib places one 64 KiB
- 2129: Altroo's compiled addrlib case on larpcity/larp#4123. Coordinates

`crates/leonida-native-formats/src/xma.rs`

- 78: instead of rescanning from `first_frame_bit` on every frame (LarpCity `#3828`).

`crates/leonida-native-game/src/hooks.rs`

- 20: (`darner_gpu` `pieces`, `apps/darner` `pieces.rs`): the title functions
- 397: `apps/darner` `copyback.rs` replaces whole (each with its first
- 1180: sound's prepare result (`apps/darner` `hooks.rs` `speech`).
- 1195: The title's fence wait and its default comparison helper (`larpcity/larp#4477`).
- 1209: back to a working spatial endpoint (ported from larpcity/larp v1.3.0, #3179).
- 1454: Replaced whole (`apps/darner` `hooks.rs`
- 1469: From SAS CNF LARP LAUNCHER 1.4.2 (SASKOMANDO, GPL-3.0, 3c3ed03; via larpcity/larp #3362):
- 1488: The aim and speed vignette's two blocks (`apps/darner` `hooks.rs` `aim_vignette`).
- 1985: World scale identified by ToLIManl/VIctory-Hydra, Stage 14 (VODKA 95f17e2f).
- 2259: Ported from larpcity/larp v1.3.0 (#3179), same build.
- 2269: SlyWater (vodka #930), from larpcity/larp #211. After taking the lock
- 2536: Dynamic weather progression and seasonal schedule fixes (`apps/darner`
- 2537: `weather.rs`). Ported from sov87/larp-weather-fix & LarpCity PR #3715
- 2557: Title functions called by `apps/darner/src/weather.rs`, by offset in the image.
- 2579: Title globals read or updated by `apps/darner/src/weather.rs`, by offset in the image.
- 2614: The darker vignette when aiming or moving fast (the `aim_vignette` option, `apps/darner`
- 2621: From Darner's vi_patch (crates/darner-loader/src/vi_patch.rs, GPL-3.0, TrustNo1,
- 2622: git.gtahub.st/trustno1/Darner, release v2026.12.04.01), one of ZiZc3's VI-Patch effects
- 2623: for the PS5 build (github.com/ZiZc3/VI-Patch), by way of VIda, per Darner's notes.

`crates/leonida-native-game/src/mips.rs`

- 2: functions `apps/darner` `mips.rs` replaces whole (each with its first

`crates/leonida-native-game/src/prompts/font.rs`

- 1: Ported from Darner (tyr0nsur/Darner, crates/darner-game/src/prompts/font.rs, GPL-3.0-or-later).

`crates/leonida-native-game/src/settings.rs`

- 31: a part of the output size (`apps/darner` `fsr_render_size`).
- 128: What the PC program does for the player around the title: rows of Darner's F1 menu, under Darner's keys.
- 280: The darker vignette when aiming or moving fast (`apps/darner` `hooks::aim_vignette`).
- 661: and 3440x1440), `apps/darner` starts `darner-ultrawide`'s any-resolution
- 713: (Hustler, 12-12: up to 240 in the menu too, for frame generation's headroom; the launch's

`crates/leonida-native-game/src/subrender.rs`

- 3: in `apps/darner` `subrender.rs`.

`crates/leonida-native-input/src/actions.rs`

- 3: line of `bindings.ini` sees the key. (Darner's `gameinput/mouse/actions.rs` and its pilot's and drag keys, GPL-3.0-or-later.) The keys are lines
- 4: of Darner's `controls.ini`.
- 75: Takes the keys from Darner's `controls.ini`, whose lines `get` reads.

`crates/leonida-native-input/src/chord_gate.rs`

- 4: game never sees it, and otherwise it gets the press late (a tap too, held long enough to count). From Darner's `chord_gate.rs`.

`crates/leonida-native-input/src/controls_ini.rs`

- 1: The keys a player set in Darner (`controls.ini`), taken over the first time there is no `bindings.ini` here: each of its lines that says something
- 3: (vibration, how hard keys press the triggers, a pad's own buttons) is kept in Darner's file ([`keep`]).
- 11: The first of these that is there: the file named, the one beside Darner (whose folder has the game's program in one of its own), the one with
- 30: What Darner's file says, by the names of its lines in small letters; nothing without the file.
- 35: One line of Darner's file, by its name in small letters.
- 40: Puts these lines into Darner's file, where they are now or at its end; every other line stays as it is.
- 72: `usual` (a whole `bindings.ini`) with what Darner's file says instead, and how many of its lines changed.
- 78: (Darner counts in times of what is usual here.)
- 105: Everything a file like Darner's `controls.ini` says (its own, or one a player was given), into the `bindings.ini` in use. Keys it does not name are
- 111: The first `bindings.ini` of a player: `usual`, with the keys they have in Darner.
- 121: The keys for a screenshot: Darner's, F12 without a line. (Read once, and after [`screenshot_keys_changed`].)
- 127: The line for them in Darner's file is another.

`crates/leonida-native-input/src/engine.rs`

- 257: (What this program presses for the player goes to the engine whatever TrueKeys makes of the pads.)

`crates/leonida-native-input/src/engine_haptics.rs`

- 2: Ported from Chris346logo/dualsense-ps5-parity 1.3 (GPL-3.0-or-later).

`crates/leonida-native-input/src/flight.rs`

- 2: the left stick, the triggers and the keys that steer. From Darner's `gameinput.rs` (`trainer_keys`) and `gameinput/bindings.rs`.

`crates/leonida-native-input/src/frame.rs`

- 310: (TrueKeys has the keys from the engine's table.)

`crates/leonida-native-input/src/generic.rs`

- 4: rumble. Only where SDL does not read the pads ([`crate::sdl`]). (Darner's `gameinput/generic.rs`, GPL-3.0-or-later, whose axes and order

`crates/leonida-native-input/src/haptics.rs`

- 3: played on the controller's actuators. Ported from lobomfz/VIctory-xmem#273
- 4: (`crates/victory-loader/src/haptics.rs`, f9b5585), Windows only.
- 33: Chris346logo/dualsense-ps5-parity 1.3 (GPL-3.0-or-later).

`crates/leonida-native-input/src/haptics/bluetooth.rs`

- 17: vingt-2/dualsense-companion (MIT), which measured them on Windows; the
- 18: haptics report was first worked out by egormanga/SAxense.

`crates/leonida-native-input/src/haptics/rumble.rs`

- 3: ("haptics select" in its reports; vingt-2/dualsense-companion). With them

`crates/leonida-native-input/src/hotkeys.rs`

- 1: Combinations of a pad's buttons that ask something of the program around the game (Darner's `hotkeys.rs`).

`crates/leonida-native-input/src/impulse/mod.rs`

- 1: The motors an Xbox One or Series pad has in its triggers, which XInput cannot turn: feedback made from the player's vehicle. (Darner's
- 2: `impulse.rs`, GPL-3.0-or-later; the model is ImpulseTriggersVI's by okone1995, GPL-3.0-or-later.) The game itself asks for nothing here: this

`crates/leonida-native-input/src/impulse/wheels.rs`

- 8: Ported through Darner: the layout, its bounds, the rules for a
- 10: by okone1995 (GPL-3.0-or-later), there adapted from DriveLab (MIT).

`crates/leonida-native-input/src/keys.rs`

- 98: On foot every press counts, through the long frames of a busy scene. (A load's are longer.) How many wait and how long is as in larpcity/larp's

`crates/leonida-native-input/src/layouts.rs`

- 1: Whole layouts of the keys: the usual one, and the two others Darner has. (Its names, keys and rules are `gameinput/mouse.rs`', GPL-3.0-or-later.)
- 3: Darner has a row for each thing a player does, `bindings.ini` a line for each button of a pad; [`MADE_OF`] says which rows make up a line. In a
- 4: layout of Darner's a key presses the button it is set to, whatever layout the game has for pads (`AutoPadLayout = 0`).
- 13: What a new `bindings.ini` has; Darner's file calls it `darner`.
- 21: Rows of Darner's, with their keys.
- 24: Darner's own layout. (Which rows a player changed is seen by it.)
- 47: What Darner's rows have without a line.
- 57: Darner's names for one row: the first that is in the file counts.
- 60: A line of `bindings.ini`, and the rows of Darner's that make it up.
- 102: Keys that press the pad's cross in Darner's layouts without a row that says so.
- 105: Darner's file, as `controls_ini` reads one.
- 128: (The mouse's two buttons are these two's in every layout of Darner's.)
- 149: A steers a plane here, which Darner has as a yaw key too: the other key of such a row is the one for it.
- 168: The lines that Darner's file makes different from the usual `bindings.ini` (or the same: who writes them looks). Which layout the file is for is
- 169: told as Darner tells it: by its `profile`; without one, no keys at all are the Classic layout.
- 198: As Darner's files name it.

`crates/leonida-native-input/src/lib.rs`

- 202: (TrueKeys draws the keys and a pad's buttons itself, and has its own camera.)
- 241: The mouse's buttons and wheel are the player's hand as a key is. (TrueKeys takes them from Windows itself, so nothing else here sees them.)
- 331: (Darner's own controls, unless the test is about TrueKeys.)

`crates/leonida-native-input/src/linearlook.rs`

- 2: `0x140000000`). From Darner's `mousehook/linearlook.rs`, GPL-3.0-or-later.

`crates/leonida-native-input/src/menumouse.rs`

- 1: The mouse on the title's menus and map, ported from Darner's
- 102: The map is open: as Darner's own hook on it sees it, or TrueKeys', whichever is in.
- 266: @hodenbaer in #1201). Use the message order for map gestures.

`crates/leonida-native-input/src/mnk.rs`

- 3: Darner's `mnk.rs` (v2026.12.04.01): keys and mouse buttons press the
- 382: How far the left stick goes while Walk is held, without a line `WalkScale`: as in Darner.
- 1223: `%LOCALAPPDATA%\larp`), or picks where to auto-create one when none exists.
- 1254: None exist yet: prefer package root if `hustler.exe` lives in `bin\` beside
- 1255: `options.ini` or `series-x.cmd`, else beside `hustler.exe`, else `%LOCALAPPDATA%\larp`.
- 2045: As in larpcity/larp #1579, a complete sweep takes 800 ms.
- 2523: Half a push where nothing is said, as in Darner: a full one moves the map past what is looked for.
- 2544: the shutter. (From Darner's `gameinput/mouse.rs`.)
- 2557: The wheel in the radio's menu goes to the station before or after, as it does in Darner.
- 3098: (Counted as Darner does: 1 is what is usual.)
- 5204: Dropping bindings.ini beside bin\larp.exe (old v2026.12.05 habit) is found automatically.

`crates/leonida-native-input/src/mouselook.rs`

- 1: Native 1:1 mouse aiming for retail b99f876b, ported from Darner's
- 16: globals, as Darner reads them). The weapon wheel gives the mouse back to
- 19: On the title's menus and map the cursor shows and points (Darner's map
- 53: Radians per mouse count at a zoom scale of 1 (Darner's default).
- 146: The title's image wherever its look is watched, whoever turns the camera: the mouse here ([`BASE`] as well), a pad alone, or TrueKeys.
- 234: the player looks, with a pad too. (TrueKeys has a hook of its own, which
- 280: Somebody else's hook (TrueKeys') tells of the look in the title at `base` ([`looked`]).
- 1045: The phone in the player's hand. The world goes on behind it, and its screens read the pad. (From Darner's `mousehook.rs`.)
- 1086: The screen of the title's that is there in place of the world, if any; its map also when TrueKeys has it.
- 1134: ---- The map and the menus (Darner's map and fwui hooks) ----
- 1172: Map drag: Darner's default 2.5, at which the map follows the cursor 1:1.
- 1977: Without a mouse of ours too ([`super::BASE`] stays nought): a pad alone, or TrueKeys.

`crates/leonida-native-input/src/native_actions.rs`

- 4: aiming (`mouselook`), Darner map/menu mouse, `VehicleAutoCenter`, and full
- 1008: usual layout until the next look, keys did something else for a moment. (By tckqt, after troyhayes: VODKA #5050 and #39, GPL-3.0-or-later.)

`crates/leonida-native-input/src/options.rs`

- 1: What the player chose for a PlayStation controller, in the menu or by a variable, that the game's own menus do not have. From Vodka's

`crates/leonida-native-input/src/pad_bindings.rs`

- 1: A pad's buttons bound anew, and macros: the `[controller]` section of `settings.ini`, as Darner keeps it (its `bindings.rs`).

`crates/leonida-native-input/src/playstation.rs`

- 576: back): its police lights. From lobomfz/VIctory-xmem#273 (`pad_effects.rs`).
- 851: already), 2 L2, 3 R2, 4 the light bar (lobomfz/VIctory-xmem#273).
- 992: response (`super::sticks`) is unchanged. Adapted from recompdev/tequila
- 2580: false, // Darner: no F1 settings overlay

`crates/leonida-native-input/src/pointer.rs`

- 3: nothing in the game, and the pointer is hidden whatever it does, but for a panel of ours. The rules are Darner's
- 28: Neither Darner's own controls nor TrueKeys have the mouse: the player chose a pad, or turned mouse and keyboard off. (Until the next start.)
- 107: Where the variable of the row "Controls" turns the mouse off, and where TrueKeys has it.

`crates/leonida-native-input/src/program_tests.rs`

- 146: Collects what is said as a warning or worse, and what TrueKeys says.
- 278: TrueKeys finds every place it changes as the game has it, after the rest of this crate has changed its own, and none is another's of ours.
- 293: (Its headers too: TrueKeys looks up in them how large the game is and where its functions end.)

`crates/leonida-native-input/src/ps5_rumble.rs`

- 2: Chris346logo/dualsense-ps5-parity 1.3 (GPL-3.0-or-later).

`crates/leonida-native-input/src/ps5_trigger.rs`

- 10: Ported from Chris346logo/dualsense-ps5-parity 1.3 (GPL-3.0-or-later).

`crates/leonida-native-input/src/sdl.rs`

- 3: [`crate::xinput`], [`crate::generic`] and [`crate::stadia`]. (Darner's `gameinput/sdl.rs`, GPL-3.0-or-later.)
- 127: light bar and motor reports; Darner's reader keeps their adaptive triggers,
- 131: Whether Darner reads the DualSense and DualShock 4 itself (`DARNER_DUALSENSE`
- 632: DualSense and DualShock 4: Darner's reader, unless DARNER_DUALSENSE=0.

`crates/leonida-native-input/src/speaker.rs`

- 2: from Chris346logo/dualsense-ps5-parity 1.3 (`dualsense/speaker.rs`,

`crates/leonida-native-input/src/stadia.rs`

- 3: the buttons numbered as Android's. They do not rumble here. Only where SDL does not read the pads ([`crate::sdl`]). (Darner's

`crates/leonida-native-input/src/strength.rs`

- 1: How hard the keys and mouse buttons bound to the triggers press them, in percent: Darner's setting, in its words. (Its `gameinput/strength.rs`,
- 2: GPL-3.0-or-later.) A pad's own triggers are left as they are. Read from Darner's `controls.ini` at the start; who changes one writes it down.

`crates/leonida-native-input/src/vehicle.rs`

- 872: The local player has nothing in the hands. (From Darner's `vehicle.rs`.)

`crates/leonida-native-input/src/vibration.rs`

- 1: How strongly the pads vibrate, and what makes them vibrate at all: Darner's nine settings, in its words. (Its `gameinput/vibration.rs`,
- 6: at full without a setting. Read from Darner's `controls.ini` at the start; who changes one writes it down.

`crates/leonida-native-input/src/ways.rs`

- 1: What Darner's rows about the mouse and the keys say, as switches the other parts here ask. (Its `gameinput/mouse.rs`, `gameinput/mouse/darner.rs`,
- 19: The rows that Darner keeps in `controls.ini`.
- 89: Those of Darner's `controls.ini`, `get` reading a line of it.

`crates/leonida-native-loader/src/callhook.rs`

- 1: Ported from Darner (darner-loader `callhook.rs`, v2026.12.04.01).

`crates/leonida-native-loader/src/console_insn.rs`

- 436: How many reads of an `Answers` slot before re-checking Windows (larpcity #4362).
- 993: (`larpcity/larp#4648`).

`crates/leonida-native-loader/src/frame_contexts.rs`

- 8: From VODKA 0.9.1 (`crates/larp-loader/src/frame_batch_take.rs`, GPL-3.0-or-later): the recovery by switchboy (#1428), brought there by
- 9: BigBungus1234 (#3402).

`crates/leonida-native-loader/src/frame_pools.rs`

- 6: seconds without a word so is this. (Darner's `pool_not_set_up_yet`, GPL-3.0-or-later.)

`crates/leonida-native-loader/src/script_guard.rs`

- 15: From VODKA 0.9.1 (`crates/larp-loader/src/script_guard.rs`, GPL-3.0-or-later). The answer for the search is
- 16: from the LinkoArts fork of larp, the layout of the interpreter's frame from clancy-larp by ka1qux (commits

`crates/leonida-native-loader/src/script_null.rs`

- 13: The place, the stack's layout and the way back in are those of Vodka 0.8.1's guard for one such
- 14: call (`parachute_guard.rs`, GPL-3.0-or-later); the reading of the next steps is Darner's

`crates/leonida-native-pack/build.rs`

- 1: Compiles our own HLSL (`shaders/replace` of Darner) for the programs we wrote ourselves, so that a player's PC needs no compiler.
- 9: [allow(dead_code, reason = "Darner's own build uses all of it")]
- 27: Of the program that says which pixels get a ray of the reflections, for its raw form (from VODKA, whose raw reflections are by Beer; GPL-3.0-or-later):
- 78: (What Darner's ray programs count for its log: nobody binds a place for that here.)

`crates/leonida-native-pack/src/bindings.rs`

- 94: How far a root view begins early: nought, the renderer binds the very address. Darner's reflections, glass and screen effects:
- 111: (Darner names them for its own binding; the renderer has what each structure wants from its row.)

`crates/leonida-native-pack/src/lib.rs`

- 3: The game's programs go through Darner's converter (`darner-shader`); for those it has a better one for, our own is taken ([`ours`]). A
- 114: (0x8007000E after a fifth of a second; Windows' word for it is memory, of which there is enough). The same drivers take them from Darner's classic
- 238: their own for each pixel and frame, and none is left out (`emit::with_raw_rays`; from VODKA, by Beer, GPL-3.0-or-later).

`crates/leonida-native-pack/src/main.rs`

- 14: The containers of Darner's file: `VICPSHD1`, then each behind its length.

`crates/leonida-native-pack/src/ours.rs`

- 1: The programs we wrote ourselves (`shaders/replace` of Darner), compiled when this was built. One binds what the translation of the game's
- 3: from the game's own layout and an `.interface` file. (Darner's `shader_replace.rs` has the same rules, its README the files.)

`crates/leonida-native-pc/build.rs`

- 1: The texts of the F1 menu: Darner's own in every language it has (`locales/*.json`), as a table in the program.
- 213: `forward/nvngx.rs` as a library in `OUT_DIR`, which `render/neural_direct.rs` has in it. (As in Darner's build.)

`crates/leonida-native-pc/shaders/cas.hlsl`

- 1: From Darner (src/render/sharpen.rs):

`crates/leonida-native-pc/shaders/estimate.hlsl`

- 1: Light in the place of what rays would find (src/render/estimate.rs), while nothing is built for them. From Darner's ambient.rs, mirror.rs and

`crates/leonida-native-pc/shaders/guides.hlsl`

- 1: What DLSS wants to know of a picture to take the noise out of its rays, made of the engine's own targets (src/render/rr.rs): from Darner.

`crates/leonida-native-pc/shaders/nis.hlsl`

- 1: From Darner (src/sharpen.rs):

`crates/leonida-native-pc/shaders/programs/0aa7934094794dbf.compute.hlsl`

- 5: By iws322112 (LarpCity #183) and lanjak (LarpCity #5459), brought on by lucasreis1 (vodka-rdna #51) and
- 6: m0rsec (VODKA #1192), GPL-3.0-or-later. What they found: under vkd3d-proton's descriptor heaps RADV can read
- 16: Darner's: the bindings of the native renderer's packs, and arithmetic and ends of loops as the translation has

`crates/leonida-native-pc/shaders/rcas.hlsl`

- 1: From Darner (src/render/sharpen.rs):

`crates/leonida-native-pc/shaders/rr_energy.hlsl`

- 1: The light of traced reflections as bright as the engine makes it, for each point's own ray of this picture (src/render/rr/energy.rs): from Darner.

`crates/leonida-native-pc/shaders/rr_glass.hlsl`

- 1: What DLSS wants to know where glass stands before what the engine's surfaces say, for its Ray Reconstruction (src/render/rr/glass.rs): from Darner.

`crates/leonida-native-pc/shaders/rr_light.hlsl`

- 2: From larp-more-better v0.8.1 and VODKA, whose raw reflections are by Beer (GPL-3.0-or-later).

`crates/leonida-native-pc/shaders/rr_motion.hlsl`

- 1: How what is mirrored moves in the picture, for DLSS Ray Reconstruction (src/render/rr/motion.rs): from Darner.

`crates/leonida-native-pc/shaders/rr_objects.hlsl`

- 1: Where each thing of the traced scene is and was at the picture before, for rr_motion.hlsl (src/render/rr/objects.rs): from Darner.

`crates/leonida-native-pc/shaders/rr_own.hlsl`

- 1: What glass and water mirror, each point by its own ray of this picture (src/render/rr/own.rs): from Darner.
- 37: One point far brighter than those around it would be smeared over the picture: it gets as bright as they are, or 48 (Darner's limit).

`crates/leonida-native-pc/shaders/rr_water.hlsl`

- 1: What DLSS wants to know where water stands before what the engine's surfaces say, for its Ray Reconstruction (src/render/rr/water.rs): from Darner.

`crates/leonida-native-pc/shaders/screen.hlsl`

- 24: How much lighter its dark parts get, on an ordinary screen (from Darner's planes.rs, GPL-3.0-or-later).

`crates/leonida-native-pc/shaders/warp_edges.hlsl`

- 3: From Darner's dlss/framewarp/margin.rs (GPL-3.0-or-later).

`crates/leonida-native-pc/shaders/warp_field.hlsl`

- 4: From Darner's dlss/framewarp/field.rs (GPL-3.0-or-later).

`crates/leonida-native-pc/src/engine/budget.rs`

- 53: Outputs of another shape: as large as in Darner, where they run.

`crates/leonida-native-pc/src/engine/cutscene_bars.rs`

- 2: From Darner's `mousehook.rs`.

`crates/leonida-native-pc/src/engine/effects.rs`

- 97: The engine changes a frame's picture by named sets of numbers. One of them, for its camera for photos, has no flares in the lens. (Found by ZiZc3:
- 98: VI-Patch, by way of Darner's `title_patch.rs`, GPL-3.0-or-later.)

`crates/leonida-native-pc/src/engine/instance_list.rs`

- 17: From VODKA by skuza (`git.gtahub.st/skuza/vodka`, GPL-3.0-or-later): pull

`crates/leonida-native-pc/src/engine/rain.rs`

- 4: rain fix (GPL-3.0-or-later), based on KetcappDev's Larp Universal Rain Fix
- 5: (MIT, <https://github.com/KetcappDev/Larp-Universal-Rain-Fix>).

`crates/leonida-native-pc/src/engine/ranges.rs`

- 4: (Found by others and fixed in the open: larpcity/larp #709 by deebsy, after lobomfz/VIctory-xmem #466 by vMohammad24, GPL-3.0-or-later.)

`crates/leonida-native-pc/src/engine/record_guard.rs`

- 19: From Darner (`apps/darner/src/record_guard.rs`, GPL-3.0-or-later): every

`crates/leonida-native-pc/src/engine/record_room.rs`

- 23: From Darner (`apps/darner/src/record_room.rs`, GPL-3.0-or-later).

`crates/leonida-native-pc/src/engine/reflection_tiles.rs`

- 9: Ported from VODKA 0.9.0 (`apps/larp/src/hooks.rs`, `reflection_tiles`), found and made there by man4red; GPL-3.0-or-later.

`crates/leonida-native-pc/src/engine/shapes.rs`

- 5: ([`crate::settings`]). From Darner's `hooks.rs` (`ultrawide_output`, GPL-3.0-or-later).

`crates/leonida-native-pc/src/engine/small.rs`

- 32: (Found by aqu1nex, Nerr and sov87: VODKA, larp-rt-ultra; GPL-3.0.)
- 152: turn. (Found by SASKOMANDO: SAS CNF LARP LAUNCHER 1.4.2, GPL-3.0.)
- 158: The dark edges when the player aims or moves fast: both jumps around them are always taken. (Found by TrustNo1 and ZiZc3: Darner, GPL-3.0.)

`crates/leonida-native-pc/src/engine/view_angle.rs`

- 3: References (MIT, no code imported): the fov-wheel mod by ChuangHoward902,
- 7: See also larpcity/larp#490 for the horizontal 16:9 convention.

`crates/leonida-native-pc/src/engine/weather.rs`

- 4: Ported from the community fix by sov87
- 5: (<https://github.com/sov87/larp-weather-fix>, commit 4a675df,
- 6: GPL-3.0-or-later), whose own patch targets `larp-dilih` `rel/1.2.2`; the
- 1111: LarpCity PR #3715).

`crates/leonida-native-pc/src/engine/weathers.rs`

- 4: more but goes through all types there are by the game's clock, and so neither seasons nor the story have a say in it. From Darner's `weather.rs`

`crates/leonida-native-pc/src/panels/f1/base/rig.rs`

- 1: Settings picked from the PC (Darner's auto-detect, from its `rig.rs`): what the card, memory
- 4: choice with its reason. The decisions are Darner's, made in Darner's own rows
- 44: Left out of Darner's: the Resizable BAR check through the Vulkan loader (it changes no pick,
- 47: Darner's F1 presets ("PRESETS" row, its `host/menu.rs`), which the tiers start from.
- 77: its name (Darner's `streamline::rtx_generation`).
- 769: The picks of `rec` on this build's rows, `(row, value)`, in [`ROWS`]' order. Darner's rows
- 776: - output size: Series S 1920x1080 (Darner's Series S picture), Series X 2560x1440, 1920x1080 on a monitor of fewer lines, or
- 777: 3840x2160 where Darner picks its 4K picture;
- 778: - upscaler mode: Darner's DLSS mode (DLAA is native; DLSS off, the cards without DLSS, plays
- 782: - texture detail: Darner's LOW (quarter size) is two levels down, HIGH, MEDIUM and HALF are
- 821: Only rows the player has not saved. The picture rows (the ones a Darner preset sets: the
- 829: Whether `key` is one of the rows a Darner preset sets.

`crates/leonida-native-pc/src/panels/limits.rs`

- 1: What limits the frames (F2), and what the player can do about it. From Darner's overlay (`overlay/display.rs`, `advice`).

`crates/leonida-native-pc/src/panels/mod.rs`

- 3: A thread of its own has them. The settings are Darner's menu ([`f1`]). The thread hears the keys from the window, reads the pads, does what the
- 310: What the menu is asked by the keys that are held, as Darner has them.
- 508: (The plain panel stands in where Darner's cannot be painted.)

`crates/leonida-native-pc/src/panels/overlay/draw.rs`

- 1: What the panels are drawn with: boxes, and Windows' own letters with a shadow under them, at the sizes and in the colours of Darner's panels

`crates/leonida-native-pc/src/panels/overlay/line.rs`

- 1: The frame rate in a small box, while no panel says it (F4, the menu's "FPS at the top"): Darner's (its `overlay/display.rs`).

`crates/leonida-native-pc/src/panels/overlay/look.rs`

- 1: How the panels look, as the player wants it: the options of Darner's menu (`panel_*`, `stats_*`), each with the environment variable that says it
- 144: The menu changes one of the options, by Darner's name for it (`panel_corner`, `panel_opacity`, `panel_color`, `panel_small_detail`, `stats_*`): the
- 146: [allow(dead_code, reason = "for Darner's menu, which has these options")]

`crates/leonida-native-pc/src/panels/overlay/mod.rs`

- 1: How the game runs, in a corner of the picture, as Darner shows it: F3 has all of it or nothing, F9 goes through its sizes (one line, all of it,
- 2: nothing). The look is that of Darner's `overlay/` (GPL-3.0-or-later).
- 6: In the place of Darner's bar of a frame's phases is what [`render::slow`] notes: how long whatever of ours can hold a frame up took, for each
- 37: [allow(unused_imports, reason = "for Darner's menu, which has these options")]

`crates/leonida-native-pc/src/panels/overlay/small.rs`

- 1: The small panel, as Darner's (its `overlay/painted/`): one line over a light shade, how many frames a second, how long one takes and the slowest

`crates/leonida-native-pc/src/panels/overlay/specs.rs`

- 1: What this PC is made of, as Darner's panel says it (its `host/specs.rs`): the processor, how fast it goes and its threads, the memory, the card.

`crates/leonida-native-pc/src/panels/overlay/stats.rs`

- 1: The whole panel, as Darner's F3 draws it (its `overlay/dstats.rs`): a slim dark box with a bar from pink to cyan along its top, names on the left

`crates/leonida-native-pc/src/panels/overlay/temps.rs`

- 1: How warm the card is, for a line of the whole panel (`DARNER_PANEL_GPU_TEMP`, not there by itself). Darner's (its `host/temps.rs`).

`crates/leonida-native-pc/src/player/mod.rs`

- 135: The logs and settings in a new zip in Darner's folder `logs`, with the player's name left out of paths.

`crates/leonida-native-pc/src/player/profiles.rs`

- 11: ([`super::switch_profile`]). From Darner's `profiles.rs` (GPL-3.0-or-later).

`crates/leonida-native-pc/src/render/broken.rs`

- 19: The list, in the folder of what is kept. (`apps/darner`'s `native/prepare.rs` reads it, too.)

`crates/leonida-native-pc/src/render/canvas.rs`

- 4: From Darner's `planes.rs`, `supersample.rs` and `mousehook.rs` (GPL-3.0-or-later).

`crates/leonida-native-pc/src/render/card.rs`

- 238: own while another has. (From Darner's `adapter.rs`, GPL-3.0-or-later.)

`crates/leonida-native-pc/src/render/cvv.rs`

- 6: the processor writes goes to the card by copies (`carry.rs`). With Resizable BAR off a card shows up to 256 MiB, which is not enough. From Darner's `nvapi.rs` (GPL-3.0-or-later).
- 74: otherwise, which changes nothing. As Darner's own renderer does (`apps/darner`'s `agility.rs`, after SergeAx's PR #859).

`crates/leonida-native-pc/src/render/dlss.rs`

- 6: driver and is called through its exports (`nvsdk_ngx.h`); nothing of it is in this program. From Darner's `dlss.rs` (GPL-3.0-or-later).

`crates/leonida-native-pc/src/render/dlssg.rs`

- 1: NVIDIA's DLSS frame generation, through the same part of the driver as DLSS ([`super::dlss`]). From Darner's `dlssfg.rs` (GPL-3.0-or-later).

`crates/leonida-native-pc/src/render/driver_profile.rs`

- 17: The profile a program without one gets: the one `darner nv-profile` makes too (`apps/darner/src/nvprofile.rs`), whose `--remove` takes it away.

`crates/leonida-native-pc/src/render/estimate.rs`

- 8: All of this, and where the programs have what is needed, is from Darner's `ambient.rs`, `mirror.rs` and `light_records.rs` (GPL-3.0-or-later;

`crates/leonida-native-pc/src/render/fsr.rs`

- 6: back behind it. From Darner's `ffx.rs` and `fsr.rs` (GPL-3.0-or-later).
- 33: AMD's folder with the player's upscaler (`home`\fsr4-int8) in the place of AMD's: a copy, `home`\amd-fidelityfx-int8, as in Darner.

`crates/leonida-native-pc/src/render/fsr_files.rs`

- 4: where it puts this program; and the folder `darner get-fsr` fills, once every file of that is there. The first with what it takes is it.
- 11: What `darner get-fsr` fetches: only with all of them did it come to its end.
- 25: The Darner folder: `darner.exe` sets `DARNER_HOME` where the player has moved it.

`crates/leonida-native-pc/src/render/fsr_generated.rs`

- 9: Direct3D's debug layer complains: so all of them are given to it, and taken back, by the older kind here ([`old`]). From Darner's `fsrfg.rs`

`crates/leonida-native-pc/src/render/generate.rs`

- 6: gathered waits until the list it belongs to goes to the card ([`ran`]), which the thread that shows frames does. From Darner's `dlssfg.rs`

`crates/leonida-native-pc/src/render/hdr.rs`

- 6: the present's shader. From Darner's `hdr.rs` (GPL-3.0-or-later).

`crates/leonida-native-pc/src/render/idle.rs`

- 3: here. From Darner's `pauseidle.rs` (GPL-3.0-or-later).

`crates/leonida-native-pc/src/render/light.rs`

- 5: a change counts from the next frame on. Which programs these are, and that a picture goes on without them, is from Darner's `lighting_passes.rs` and

`crates/leonida-native-pc/src/render/nvidia_files.rs`

- 4: the folder `darner get-dlss` fills, once every file of that is there (Darner's `fetched.rs`, GPL-3.0-or-later). NGX gets the folders in the order they are to count.
- 6: The library for neural rendering goes about in two kinds with one name: NVIDIA's own, and the one of Darner's releases, which nobody signed and
- 11: Ray Reconstruction's. (A fetch from before Darner fetched it lacks it, and still counts.)
- 13: What `darner get-dlss` fetches: only with all of them did it come to its end.
- 130: (Also where the player names another folder, and Darner's own folder is moved.)

`crates/leonida-native-pc/src/render/pack.rs`

- 50: The end of the name of the file beside a pack that came to harm (`apps/darner`'s `making.rs` looks for it).

`crates/leonida-native-pc/src/render/pictures.rs`

- 32: Wants the picture the window shows next, as Darner's screenshots are. The game's camera for photos asks for what is there now: right behind that it

`crates/leonida-native-pc/src/render/pipelines.rs`

- Keeping compute pipelines when RAM is short (`turn`): after another port (commit `3d4e9305`, by recompdev).
- 925: card for good; on RX 7000 cards it runs. Car windows may look darker without. (From VODKA, GPL-3.0-or-later: VGLALALA.)
- Programs left out by name (`leave_out.rs`): that this engine should have the classic one's switch is after Clancy (`42beccd`, ka1qux, GPL-3.0-or-later).
- The pass before a car lamp's lens left out on AMD's cards (`LAMP_LENS`, and `AMD_LENS_PREPASS` in `../crates/leonida-gpu/src/pipeline/make.rs`): from Clancy (`751ec939`, ka1qux, GPL-3.0-or-later).

`crates/leonida-native-pc/src/render/prepare.rs`

- 157: `apps/darner`'s note that everything is made (its `native/prepare.rs` has the same name).
- 219: (`apps/darner` has the same number.)

`crates/leonida-native-pc/src/render/rays.rs`

- 492: round. (From VODKA, GPL-3.0-or-later: VGLALALA and iceboerg00.)
- 498: beside them either. (VODKA's, too.)

`crates/leonida-native-pc/src/render/read_back.rs`

- 184: apart they are. (Found by Aintor, RDNA #118, at these three calls: VODKA `apps/larp/src/copyback.rs`, GPL-3.0-or-later.)

`crates/leonida-native-pc/src/render/recorder.rs`

- 472: flash at night). Found by BUZZARDGTA, the wait by Obuk0: VODKA 0.9.0 (`larp-gpu`, #4360), GPL-3.0-or-later.

`crates/leonida-native-pc/src/render/reflex.rs`

- 13: NVIDIA's nothing happens but one line in the log. From Darner's `reflex.rs` (GPL-3.0-or-later).

`crates/leonida-native-pc/src/render/refresh.rs`

- 7: late, each stays for one more; now and then one fewer is tried, and kept if no more than a sixth is late. From Darner's `refreshpace.rs`

`crates/leonida-native-pc/src/render/renewed.rs`

- 11: and these, from `shaders/replace` (all from VODKA 0.9.0 and 0.9.1, GPL-3.0-or-later; `NOTICE.md` names who found what):

`crates/leonida-native-pc/src/render/rr.rs`

- 11: is said once, and DLSS makes the picture without it. From Darner's `dlss/rr.rs`, `rr/hit.rs`, `rr/convert.rs` (GPL-3.0-or-later).

`crates/leonida-native-pc/src/render/rr/energy.rs`

- 8: A point without a ray of this picture keeps what the engine wrote. From Darner's `dlss/rr/energy.rs` (GPL-3.0-or-later).

`crates/leonida-native-pc/src/render/rr/glass.rs`

- 6: guides, with how far its ray went, and writes down the depth the ray began at. From Darner's `dlss/rr/glass.rs` (GPL-3.0-or-later).

`crates/leonida-native-pc/src/render/rr/light.rs`

- 2: should not trust (`shaders/rr_light.hlsl`). From larp-more-better v0.8.1 and VODKA, whose raw reflections are by Beer (GPL-3.0-or-later).

`crates/leonida-native-pc/src/render/rr/motion.rs`

- 6: the other. From Darner's `dlss/rr/specular_motion.rs` (GPL-3.0-or-later).

`crates/leonida-native-pc/src/render/rr/objects.rs`

- 6: structure within 4 metres. Where instances lie is counted from the eye, so one at rest moves by the eye's step. From Darner's

`crates/leonida-native-pc/src/render/rr/own.rs`

- 8: a neighbour's already. From Darner's `emit/lower/reflection_color.rs`, which changes the resolves themselves (GPL-3.0-or-later).

`crates/leonida-native-pc/src/render/rr/water.rs`

- 5: Where that is not behind the picture's, `shaders/rr_water.hlsl` puts the water's own into the guides, with how far its ray went. From Darner's

`crates/leonida-native-pc/src/render/samplers.rs`

- 92: those are for calculations. From Darner's `mip_bias.rs`, GPL-3.0-or-later.)

`crates/leonida-native-pc/src/render/sharpen.rs`

- 3: sharpening any more. It writes into a texture of ours then, and the program from that into the engine's. From Darner (GPL-3.0-or-later).

`crates/leonida-native-pc/src/render/streamline.rs`

- Off first and its memory some presents later (`rested`): after hustler-pc's `render/streamline.rs` (Anachronic 1.0.4, `bc57069`, GPL-3.0-or-later).
- 8: From Darner's `darner-gpu/src/slfg.rs` (GPL-3.0-or-later). What Streamline's functions and structures are like is that crate's `slfg/abi.rs` itself,
- 33: (The project's name for NGX, the same as Darner's: an engine of nobody's.)

`crates/leonida-native-pc/src/render/upscaler.rs`

- 8: ([`super::dlss`]). All from Darner's `dlss.rs` (GPL-3.0-or-later).

`crates/leonida-native-pc/src/render/warp.rs`

- 11: they are made, about the eye alone, and DLSS is told of the turn by a field of where everything went. From Darner's `dlss/framewarp.rs`

`crates/leonida-native-pc/src/render/warp/foretell.rs`

- 1: From Darner's `dlss/framewarp/predict.rs` (GPL-3.0-or-later).

`crates/leonida-native-pc/src/rows.rs`

- 1: The rows "Memory" and "Advanced" of Darner's menu, by their keys there: what the native program does with each (`docs/F1_MENU.md`).
- 3: The menu asks [`about`] whether a row can be changed, and calls [`set`] with Darner's key and value. Only rows that change something here take one: the
- 13: A change counts at once. These are its values, Darner's; the first is the native program's own.
- 94: What the row with Darner's `key` does here.

`crates/leonida-native-pc/src/scale.rs`

- 90: (In a picture of a size that is not the title's own, Darner has it draw every pixel.)

`crates/leonida-native-pc/src/scene/bench.rs`

- 3: From Darner's `optimise.rs` and `bench_run.rs`: the goals, their limits, the values tried and how one is picked are its. It flies a camera along a
- 24: Places on Darner's route through the city: x, y, which way (degrees; 0 is north). The height is found by falling.

`crates/leonida-native-pc/src/scene/world.rs`

- 38: Reads of texture memory not yet shown, counted since the start. Hustler

`crates/leonida-native-pc/src/screenshot.rs`

- 1: The key for a screenshot, and the game's own camera for photos: the window's picture as a PNG file, where Darner puts its own. (Folder, names and key are Darner's: `darner-hle`
- 4: `DARNER_SCREENSHOT_DIR`: `darner` (its folder `screenshots`), `pictures`, `captures`, or a folder; without it the setting `screenshot_folder` says it.
- 106: The game takes a photo: the picture goes where the key's go. (`XAppCaptureTakeScreenshot`, as Darner's `modules/display.rs` answers it.)

`crates/leonida-native-pc/src/settings/controller.rs`

- 1: A pad's buttons bound anew and the macros, as `settings.ini` keeps them: its section `[controller]`, which Darner has too. What they do is

`crates/leonida-native-pc/src/settings/mod.rs`

- 107: (Darner's variables take any number of these.)
- 430: Which folder pictures of the screen go to, as the file names it: `darner`, `pictures` or `captures`. (`DARNER_SCREENSHOT_DIR` comes before it, and may
- 1059: What Darner writes: its names of today and of before, its own values, its other sections.

`crates/leonida-native-pc/src/settings/shape.rs`

- 2: From Darner's `picture.rs` and `supersample.rs` (GPL-3.0-or-later).
- 7: The engine's largest picture on either console. With supersampling it makes this one or none: at sizes between a window's and this one Darner's
- 23: (At 1440 lines, as Darner has them.)

`crates/leonida-native-pc/src/system/comfort.rs`

- 2: title bar is dark. Both change while the game runs, from any thread. From Darner's `awake.rs` and `theme.rs` (GPL-3.0-or-later).

`crates/leonida-native-pc/src/system/ending.rs`

- 280: (Darner has another name for it, and would hand ours on to a process that has no such handle.)

`crates/leonida-native-pc/src/system/icon.rs`

- 3: window stays as Windows makes it, and the log says so. From Darner's `icon.rs` (GPL-3.0-or-later). (`darner.exe`, which starts the game, has Darner's.)

`crates/leonida-native-pc/src/system/skip.rs`

- 9: From Darner's `bink.rs` by C-GDev (GPL-3.0-or-later).

`crates/leonida-native-pc/src/system/threads.rs`

- 121: Before the engine makes its threads. From Darner's `recordside.rs` (GPL-3.0-or-later).
- 157: The rule is Darner's (`darner-hle` `placement.rs`, `title_priority`), as is `DARNER_TITLE_PRIORITIES=0`, which passes the wish on.

`crates/leonida-native-pc/src/system/trim.rs`

- 1: Memory the process does not touch goes back to Windows when the PC runs short of it (`docs/PC_SYSTEM.md`, "Memory goes back"). From Darner's `ramtrim.rs`.
- 6: The driver holds a lock while it reads its files of programs, and pages that have to come back meanwhile have stopped a start in Darner. So nothing is
- 41: By its name in Darner's menu.

`crates/leonida-native-shader/kept/programs.txt`

- 2: Written by `darner shader-prints --against <prints before the change> --kept <this folder>`.

`crates/leonida-native-shader/src/emit/abi.rs`

- 4: From CoinTosser's `larp-shader` (`emit/abi.rs`, GPL-3.0-or-later), whose switches are left out here: one way, its usual one.

`crates/leonida-native-shader/src/emit/bitcode/fastfp.rs`

- 233: large or too small for a float. (After Vodka 0.8.1's `relax_class_products` and one-sided

`crates/leonida-native-shader/src/emit/bitcode/opt.rs`

- 753: whether any was. Edges and so the joins' predecessors stay as they are. (vodka #3969.)

`crates/leonida-native-shader/src/emit/bitcode/opt/guards.rs`

- 76: After Vodka's `remove_guarded_selects`; its `narrow_guarded_selects`, which rewrites the

`crates/leonida-native-shader/src/emit/bitcode/opt/lean.rs`

- 2: of Hustler by CoinTosser runs over a program, ported so that ours are as short as those of its ready pack (GPL-3.0-or-later; most of it
- 3: Vodka's by skuza, with parts of larp's; `NOTICE.md`). Darner's own renderer does not run it: its programs are as they were.
- 7074: LarpCity `#1723`).
- 8204: unconditional chains (`a: Br(b)` into `a`) (`larpcity/larp#3758`).
- 9216: `getDimensions` index (`amdxc64` crash, LarpCity #1723).

`crates/leonida-native-shader/src/emit/bitcode/opt/lean/forms.rs`

- 2: whether their sum wrapped. The ready pack of Hustler has both so.

`crates/leonida-native-shader/src/emit/bitcode/opt/lean/guarded.rs`

- 4: Adapted from @frizzynero (nerofrizzy/Whiskey v0.1.1).

`crates/leonida-native-shader/src/emit/bitcode/opt/lean/mesh.rs`

- 2: Hustler has nearly all of its mesh programs so. Ported from its converter (`fold_mesh_wave32`; GPL-3.0-or-later, `NOTICE.md`).

`crates/leonida-native-shader/src/emit/bitcode/opt/more.rs`

- 155: Vodka's `share_view_shift_bounds`, which asks the program for proof of a small `shift`.)

`crates/leonida-native-shader/src/emit/by_hash.rs`

- 504: tiles went dark with their constants bound so in Vodka on NVIDIA (PandaChanMan's report there).

`crates/leonida-native-shader/src/emit/by_hash/bounded_scalar_reads.rs`

- 12: alpha saturates over the whole face (larp #3261, through Vodka).

`crates/leonida-native-shader/src/emit/by_hash/code.rs`

- 771: of these nine. From Vodka (skuza), with its replacements.
- 851: From Vodka: the programs from here on.
- 852: The water reflections' second temporal resolve (9a33a94e28209a2f). Nerr/larp-nerr
- 853: f73e22b, via aqu1nex (VODKA #533). Full resolution dispatches
- 881: PoolBoyVI, VODKA #1285. The nine history candidates are in-bounds
- 933: LarpCity #5225. Backported by MarkPorohnja in VODKA #902.
- 1647: geektechniquestudios (larpcity/larp #2998), via rinsrevenge (VODKA #404).
- 1649: larp #2998): rectangular patches of the previous frame's sky while panning past a bright

`crates/leonida-native-shader/src/emit/by_hash/idle_lds_reads.rs`

- 61: From Vodka (larp #3531 and #4059): group-memory reads from lanes outside EXEC.

`crates/leonida-native-shader/src/emit/by_hash/rounded_point_samples.rs`

- 2: Adapted from larp-more-better (GPL-3.0-or-later), PR #4426, via recompdev/tequila 49973e7.

`crates/leonida-native-shader/src/emit/by_hash/whole.rs`

- 278: after it, from Vodka (megafist-dragon's report there; the paired route is nerofrizzy's).
- 285: The sun's tiled shadows, two builds, as Vodka has them (nerofrizzy/Whiskey v0.1.1): the

`crates/leonida-native-shader/src/emit/lower.rs`

- 424: so an ambiguous program translates as it always did. (From larp #3260, through Vodka.)
- 2666: pipeline, the only kind seen to read them wrong, wants the first. (Asked for by the maker of the pack. The translations that Darner's
- 2701: at the kill, and the export discards the killed ones. The others keep their quad partners. (From VODKA, SousaTrashBin's.)
- 5964: Native clamp for med3(x, lo_const, hi_const) (ported from longroad 630bdb4 / Darner).
- 7602: [from darner/main 9d5ce7a8] `v_readfirstlane_b32`'s result `first` of `own` in a pixel
- 7868: Port of Darner `first_thread_init` (`water_shading:CS_TransmissionVolumetrics_Tiled`,
- 10381: AMD `amdxc64` (RX 9060 XT / 9070 / 9070 XT) crash fix (port of an earlier fork's PR 62 (DexNom) / Darner amd.rs):
- 10765: ones it reads at most places, as many as the root signature has room for. (Vodka's rule,
- 10766: by nerofrizzy, and its shares of the root signature.)

`crates/leonida-native-shader/src/emit/lower/raw_rays.rs`

- 12: Ported from larp-more-better v0.8.1 and VODKA, whose raw reflections are by Beer (GPL-3.0-or-later).

`crates/leonida-native-shader/src/emit/lower/tables.rs`

- 4: The rules for what may be bound so are those of CoinTosser's `larp-shader` (`emit/lower.rs`, GPL-3.0-or-later).

`crates/leonida-native-shader/src/emit/meshexact.rs`

- 2: instead of the declared maxima. Ported from Vodka 0.8.1 by skuza
- 3: (`git.gtahub.st/skuza/vodka`, GPL-3.0-or-later: `emit/meshexact.rs`, `emit/meshcounts.rs`),
- 4: which has it from GIMZZY v3.0.0; the proof that a whole group holds the same counts

`crates/leonida-native-shader/src/emit/mod.rs`

- 271: `0`, as Darner ships it (its launcher sets `1`). Off, the host tests
- 329: early, short addresses in a table's word among them (the native renderer's end at 2 GiB). The programs of Darner's own renderer stay as
- 350: pictures of the world. All of it is from VODKA (GPL-3.0-or-later), which has it from the makers of its AMD builds:
- 353: (`bitcode::opt::more`, `views_of_the_first_lane`): the driver can else open a place far outside the heap (iceboerg00);
- 359: The programs of Darner's own renderer stay as they are, and so do the translations players keep.
- 988: Lost AMD's later cards with its killed lanes going on, in VODKA.
- 1079: (the sun's tile classifiers keep their lists: bound so, their tiles went dark in Vodka)

`crates/leonida-native-shader/src/emit/postfx.rs`

- 7: programs that shimmer the picture take their own no-haze path). Darner's,

`crates/leonida-native-shader/src/ir.rs`

- 1496: Port of Darner water mosaic fix (`water_shading:CS_TransmissionVolumetrics_Tiled`):
- 1870: sparse register-set walk in Darner: most blocks use only a

`crates/leonida-native-shader/src/lib.rs`

- 62: rebuild that changed no file here keeps them (the fork darner-amd,

`crates/leonida-native-shader/src/revision.rs`

- 4: changes, so an update of Darner that does not change a program's translation keeps it, and
- 13: (`tests/kept.rs`) fails when the source is another, until `darner shader-prints` has

`crates/leonida-native-shader/tests/fog_tile_bounds.rs`

- 1: Issue #271 (larp #2998): The atmospheric fog's tile classifier (022eb4531da1421b), the

`crates/leonida-native-shader/tests/shadow_atlas.rs`

- 10: crate's own. Ported from Vodka (skuza).

`crates/leonida-native-tracy/src/lib.rs`

- 3: With the `tracy` feature (`larp`'s `tracy`, which turns this crate's

`docs/MAKING_THE_PACK.md`

- 22: Hash**: the first 8 bytes, read big endian, of the BLAKE3 of the whole console container as the engine passes it (`created::hash`). Darner's
- 33: `VICPSOS1`, then records behind their length: the format of Darner's `created-pipelines.bin` (`created.rs` has it in full). Measured: 99,168
- 38: `VSH5`, written out in `bindings.rs`. It is a later form of the entry of Darner's own shader cache (`VSH2`, `darner-gpu/src/shader_cache.rs`):
- 39: the same lists in the same order and the same numbers for the sources. The tool that made the pack descends from Darner's converter. What it has more:
- 40: constants (`b128..`, `rooted` with Darner), raw buffers (`t128..`), views and samplers in descriptor tables of space 2, the number of views that share
- 45: | register | what | Darner's converter |
- 59: the word also holds the view's shift, in bits 28 and 29, and nobody reads `t253` for it: Darner's programs ask for that where they read such words. Our
- 64: After the planner of Hustler by CoinTosser (`darner-shader`, `emit/abi.rs`; what may be bound so is in `emit/lower/tables.rs`):
- 73: Darner's own renderer does not ask for any of this.
- 77: 1. **Words with the same number and another meaning.** `0x10b` is the raw views' shifts here and the reflections' frame with Darner. How far a root view
- 78: begins early (`0x103`) is nought here: the renderer binds the very address. `0x105..0x108` (which structure) becomes the structure's row. Darner's own
- 80: 2. **`EVERY_ENTRY`**: Darner's hand-written programs take all entries of a table as slots. The reader wants them named: they are those the game's
- 82: 3. **Counters at `u252`**: only for Darner's log. The lines that count are left out when our HLSL is compiled for the pack.
- 88: 95 and 6 programs of Darner's converter had it otherwise.
- 111: `crates/darner-pack`, called by the first start (`apps/darner/src/native/programs.rs`) or by itself:
- 130: for AMD's cards (`emit::set_radeon`, all of it Vodka's, see `NOTICE.md`), which has every pack for one made again:
- 172: far as can be told. RTX 50 cards with the same drivers take them, and so do newer drivers. The same drivers take the programs from Darner's classic way, whose converter does not

`docs/PC_RENDER.md`

- 512: `render.pipelines` is made on the player's PC at a start (`darner pipeline-list <out>` by hand): from the list `darner.exe` carries and those the runs
- 514: with, no program. `darner pipeline-list <out> --carry --from <list>` makes it: each pipeline once, sorted, all padding nought. It has 99,168, and all of
- 626: `estimate.rs`, `shaders/estimate.hlsl` (from Darner's `ambient.rs`, `mirror.rs` and `light_records.rs`). With `ray_tracing` off the engine's rays find
- 740: `streamline`: tried on any NVIDIA card. `darner`: ours, and nothing of Streamline is loaded.
- 764: where `DARNER_DLSS_PATH` says, in `dlss` beside the program, beside the program, and in the folder `darner get-dlss` fills; a signed one goes first.
- 768: The file of the same name that Darner's releases come with is refused by NGX, so it is called past NGX (`render/neural_direct.rs`), as Darner does. It is
- 780: The figures look as Darner's do (`panels/overlay/`). They come from the frames' times, from `render/figures.rs` (what the renderer counts, the card's
- 782: together, so it is no part of the frame's time as Darner's bar of phases is. Not shown, since nothing here knows it: the milliseconds the card was busy,
- 786: (`COST=1`: what the panel costs) are Darner's options; `overlay::set` changes them while the game runs, by the names in Darner's menu.
- 899: | `streamline.rs` | the same pictures by NVIDIA's Streamline; its functions' shapes are Darner's own file (`crates/darner-gpu/src/slfg/abi.rs`) |
- 920: | `fsr4_int8` | `DARNER_FSR4_INT8` | from the next start: FSR with the player's `amd_fidelityfx_upscaler_dx12.dll` in `fsr4-int8` in the Darner folder (`DARNER_HOME`, else `%LOCALAPPDATA%\darner`), in a copy of AMD's folder, whichever of those below that is |
- 927: `darner.exe` (one folder above `native`), and what `darner get-fsr` fetches, `amd-fidelityfx` in the Darner folder, once all three of its files are there. The log names
- 932: Ray Reconstruction wants `nvngx_dlssd.dll` beside `nvngx_dlss.dll`. Older fetches of `darner get-dlss` lack it; the driver may have models of its own instead. If the
- 969: Raw reflections** (`rr_raw`, "Beer RR", off by default; from larp-more-better and VODKA). Five programs run in another form while the engine's filters are off
- 1014: Whether the player looks through the camera is known from the game's own look function, whoever turns it: `mouselook.rs` watches it, or TrueKeys tells. While
- 1034: What Darner tells Ray Reconstruction besides: smudges of glass, colours before what is seen through.

`docs/PC_SYSTEM.md`

- 68: read it too: a key we do not know is said in the log and left as it is, and a change replaces one line. Darner's file is read as it stands: options have its
- 69: names (former ones are read and written again under those), and what only Darner has something for stays without a warning. `resolution` counts from the next start on. An editor may write it in any of the usual ways.
- 118: `src/trainer/` is Darner's: what F1's Trainer tab does (`rows.rs` is what the menu shows and calls), by the engine's own script functions, called after its script update (`src/scripthook.rs`). Each function is checked by the hash its handler names before the start; one that does not match is never called, and without the player's all are off. `trainer.ini` beside `settings.ini` keeps the switches, the keys and "Don't tempt me". Time, weather, wind, rain, waves and the sea's level are among its rows. Bound keys and noclip's steering are taken out of the frame's input before the game sees it (`darner-input`'s `flight.rs`).
- 252: `system/trim.rs`, from Darner's RAM trim. When the PC has less than a tenth of its memory free (3 to 8 GB), what the graphics driver has mapped of its
- 324: logs, `settings.ini`, `crashes.log` and `bindings.ini` in a new zip in Darner's `logs`, without the player's name in paths.
- 358: `online/mod.rs`, `online/menu.rs`, `scripthook.rs`. The one thing of ours that goes out: Darner's multiplayer (`crates/darner-coop`, `darner-mp`,
- 359: `darner-mp-relay` of the repository this workspace lies in: Menyoo DX12 v4.3.2's engine by joeplenty, MIT). Its sockets are its own, not the game's.
- 366: - Its files are in `online\` beside `settings.ini` (`menyooConfig.ini`), the same as Darner's.
- 367: - `online::menu` has the rows of F1's Online tab with Darner's names: `rows`, `label`, `value`, `switch`, `about`, `run`, `field`, `commit`, `page`,
- 368: `parent`; each takes `online::settings()`. The words are Darner's own (`darner_core::i18n`, twelve languages).
- 369: - In the log: "script update: hooked" at the start, "online: Menyoo DX12's multiplayer attached" with the first session.
- 463: count). It is slower. Whoever plays it gets `profile/play-<process>.profraw` in Darner's folder, written once a minute and at the end

`docs/scenes/test-spot.txt`

- 29: set DARNER_SCENE=WORK\ref\hustler\docs\scenes\test-spot.txt

`shaders/replace/002e93a6cc2aa355.compute.hlsl`

- 28: replacements of the atlas and its two translated writers take the same layout (by_hash/code.rs). From Vodka.

`shaders/replace/02737aba304c298a.compute.hlsl`

- 357: The triangle getters are defined on a committed hit only (vodka #2060, #3699).

`shaders/replace/07c93bfb77fecebb.compute.hlsl`

- 26: replacements of the atlas and its two translated writers take the same layout (by_hash/code.rs). From Vodka.
- 114: now: they are written once, by the lane that decides for the tile. From VODKA, #1601, after hodenbaer #2460.)

`shaders/replace/0908c3a85098c08c.compute.hlsl`

- 21: From Vodka (skuza, GPL-3.0-or-later), checked against the translation here. Changed: the neighbours'

`shaders/replace/0e64f14fae060d04.compute.hlsl`

- 28: replacements of the atlas and its two translated writers take the same layout (by_hash/code.rs). From Vodka.

`shaders/replace/191ecaed66eea3b1.compute.hlsl`

- 24: jstBRA (larpcity/larp #5603, 9e7b1c3c48) and ly05010419 (VODKA #939). The tile list is R32_UINT, so

`shaders/replace/2dc364df5d3278b8.compute.hlsl`

- 23: From Vodka (skuza, GPL-3.0-or-later), its bindings by nerofrizzy (Whiskey). There the views are bound in

`shaders/replace/306e8053bb5c7b83.compute.hlsl`

- 861: The triangle getters are defined on a committed hit only (vodka #2060, #3699).
- 1605: The triangle getters are defined on a committed hit only (vodka #2060, #3699).
- 1865: The triangle getters are defined on a committed hit only (vodka #2060, #3699).

`shaders/replace/34fb51b8a0312e82.compute.hlsl`

- 22: From Vodka (skuza, GPL-3.0-or-later), its bindings by nerofrizzy (Whiskey). There the views are bound in
- 25: The reflection history's sign test is Darner's (`emit/lower/reflection_color.rs`).

`shaders/replace/3592426e3e9142d8.compute.hlsl`

- 1126: The triangle getters are defined on a committed hit only (vodka #2060, #3699).
- 2188: The triangle getters are defined on a committed hit only (vodka #2060, #3699).
- 3307: The triangle getters are defined on a committed hit only (vodka #2060, #3699).
- 3630: The triangle getters are defined on a committed hit only (vodka #2060, #3699).
- 4925: The triangle getters are defined on a committed hit only (vodka #2060, #3699).
- 5925: The triangle getters are defined on a committed hit only (vodka #2060, #3699).
- 6226: The triangle getters are defined on a committed hit only (vodka #2060, #3699).

`shaders/replace/36f04a4ed0ad1d9b.compute.hlsl`

- 783: The triangle getters are defined on a committed hit only (vodka #2060, #3699).
- 1711: The triangle getters are defined on a committed hit only (vodka #2060, #3699).
- 2012: The triangle getters are defined on a committed hit only (vodka #2060, #3699).

`shaders/replace/3adb6fc86da11a5b.compute.hlsl`

- 876: The triangle getters are defined on a committed hit only (vodka #2060, #3699).

`shaders/replace/3d121c93c7f9a057.compute.hlsl`

- 763: The triangle getters are defined on a committed hit only (vodka #2060, #3699).

`shaders/replace/48e74d16cbfa45e3.pixel.hlsl`

- From recompdev/tequila v1.0.0 (`05539adb`, `af14da5a`, GPL-3.0-or-later), its `shaders/native/48e74d16cbfa45e3.pixel.hlsl`. Ours: the registers and places of this
  pack, the word added to the row of each constant, and that it is compiled exact.

`shaders/replace/7c649c422f6208e4.pixel.hlsl`

- 27: table B; 10 (ud[2].z): `USER_POSTFX_STRIPS`, Darner's F1 > Screen effects left out: bit 0 screen gradient,

`shaders/replace/940c2635dc1312f4.compute.hlsl`

- 28: From Vodka (skuza, GPL-3.0-or-later), its bindings by nerofrizzy (Whiskey). There the views are bound in

`shaders/replace/96ccb14ef981fd85.compute.hlsl`

- 28: replacements of the atlas and its two translated writers take the same layout (by_hash/code.rs). From Vodka.

`shaders/replace/9ac4b1d124bf5473.compute.hlsl`

- 1103: The triangle getters are defined on a committed hit only (vodka #2060, #3699).

`shaders/replace/README.md`

- 33: translation has something else at one of them. Darner's own renderer compiles the source without it.
- 62: with that folder named: `DARNER_SHADER_REPLACE=<folder> darner translate <hash>.<stage>.cdxil
- 321: and `.interface` files there (`apps/darner/build.rs`, which says when a file is compiled and with which

`shaders/replace/a1b20bc47e3c9597.compute.hlsl`

- 658: The triangle getters are defined on a committed hit only (vodka #2060, #3699).
- 823: The triangle getters are defined on a committed hit only (vodka #2060, #3699).
- 1253: The triangle getters are defined on a committed hit only (vodka #2060, #3699).
- 1415: The triangle getters are defined on a committed hit only (vodka #2060, #3699).

`shaders/replace/a74a0746279f960d.compute.hlsl`

- 929: The triangle getters are defined on a committed hit only (vodka #2060, #3699).
- 1862: The triangle getters are defined on a committed hit only (vodka #2060, #3699).

`shaders/replace/aeb93e0888250bd3.compute.hlsl`

- 953: The triangle getters are defined on a committed hit only (vodka #2060, #3699).
- 1916: The triangle getters are defined on a committed hit only (vodka #2060, #3699).

`shaders/replace/b1eb5db361c10621.compute.hlsl`

- 101: replacements of the atlas and its two translated writers take the same layout (by_hash/code.rs). From Vodka.
- 1606: (From VODKA, Zedjones #4057; GPL-3.0-or-later.)

`shaders/replace/b58eb3ca6ee46427.compute.hlsl`

- 1078: The triangle getters are defined on a committed hit only (vodka #2060, #3699).
- 2111: The triangle getters are defined on a committed hit only (vodka #2060, #3699).
- 3189: The triangle getters are defined on a committed hit only (vodka #2060, #3699).
- 3512: The triangle getters are defined on a committed hit only (vodka #2060, #3699).
- 4741: The triangle getters are defined on a committed hit only (vodka #2060, #3699).
- 5680: The triangle getters are defined on a committed hit only (vodka #2060, #3699).
- 5984: The triangle getters are defined on a committed hit only (vodka #2060, #3699).

`shaders/replace/be59cd593738e557.compute.hlsl`

- 931: The triangle getters are defined on a committed hit only (vodka #2060, #3699).
- 1278: The triangle getters are defined on a committed hit only (vodka #2060, #3699).
- 1431: The triangle getters are defined on a committed hit only (vodka #2060, #3699).

`shaders/replace/c07823591d4c66c0.compute.hlsl`

- 103: replacements of the atlas and its two translated writers take the same layout (by_hash/code.rs). From Vodka.
- 1610: (From VODKA, Zedjones #4057; GPL-3.0-or-later.)

`shaders/replace/dbdbf36298727135.compute.hlsl`

- 52: replacements of the atlas and its two translated writers take the same layout (by_hash/code.rs). From Vodka.

`shaders/replace/f0c91b4d2578f5bf.compute.hlsl`

- 30: From Vodka (skuza, GPL-3.0-or-later), its bindings by nerofrizzy (Whiskey). There the views are bound in
- 531: The game's own: x^2 (2 - x^2) (`v_fma_f32 v24, -v39, v39, 2.0`). Found by fromthemoonx (VODKA #4684; GPL-3.0-or-later).

`shaders/replace/f22a76fcb967ee59.compute.hlsl`

- 987: The triangle getters are defined on a committed hit only (vodka #2060, #3699).
- 1761: The triangle getters are defined on a committed hit only (vodka #2060, #3699).
- 2044: The triangle getters are defined on a committed hit only (vodka #2060, #3699).

`shaders/replace/fog_tiles.hlsli`, `shaders/replace/fog_tiles_burst.hlsli` and the seventeen programs that include them

- From recompdev/tequila v1.0.0 (`4132e909`, and `f5398173` for the look-up of the clouds' shadow; GPL-3.0-or-later), its `shaders/replace/gather_classified.hlsli` and
  `gather_classified_burst.hlsli`. Ours: the precise length of a step, the registers of this pack by names a program defines, and the lamps' rows as constants.

`shaders/replace/no_rays.hlsli`

- 4: before the replacement's own source (`apps/darner/build.rs`).

`shaders/replace/sound_rays.hlsli` (and, for the usual engine, `../shaders/replace/sound_rays.hlsli` and `emit_ray_sound` in
`../crates/leonida-shader/src/emit/rayquery.rs`)

- After WingVIn 0.1.17 (`246e034a`, `patches/windows/mesa.patch`, `ray_is_sound`, GPL-3.0-or-later): which rays the card is not given. There it is done in the driver.
- The ends of a ray, and the largest of the numbers in place of each by itself (`SOUND_ENDS`): after larp (`github.com/larpcity/larp`, `d6aba2a66` and `e3f65345c`,
  gamingwithhomie, GPL-3.0-or-later), which has it from KittenSX's guard in his version of RADV (Mesa, MIT).

`../crates/leonida-shader/src/emit/lower.rs` (`Lower::med3`, `LEONIDA_MEDIAN_BITS`)

- After larp (`github.com/larpcity/larp`, `4e9b07ab4`, gamingwithhomie, GPL-3.0-or-later), which has it from Battlemage Unified (`c80bb985`, Fuad).

`../crates/leonida-shader/src/emit/lower/joined_adds.rs` (`LEONIDA_JOINED_ADDITIONS`)

- That the threads which add to one counter in that program do it once, with their sum, and what it spared an Arc B580: after larp (`github.com/larpcity/larp`,
  `e1b3c8395`, gamingwithhomie, GPL-3.0-or-later); found by ArcVI, a program of iSan4eZ in Battlemage Unified. The loop is our own.

`crates/leonida-native-shader/src/emit/by_hash.rs` (`CABLES`)

- After WingVIn 0.1.17 (`246e034a`, `crates/pengvin-gpu/src/d3d12x/cables.rs`, GPL-3.0-or-later): the noise that takes a thin
  cable's pixels away. (There the width it is given goes too; here that stays.) The places in this build of the title and the rounded cables are ours.

`crates/leonida-native-shader/src/emit/by_hash/code.rs` ("The light scattered under skin") and, for the usual engine,
`../crates/leonida-shader/src/emit/by_hash/code.rs` (the same)

- After PengVIn 0.3.3 (`ea4357c`, `crates/pengvin-gpu/src/d3d12x/skin_tiles.rs`, GPL-3.0-or-later): skin's tile found by the picture's size. The compute
  programs, the words for this build and the tests are ours.

`shaders/replace/trace_shadow_rays.hlsli`

- 31: (8x8 blocks of dark or lit pixels). From VODKA (#1601, after hodenbaer #2460; GPL-3.0-or-later).

`shaders/replace/water_transmission.hlsli`

- 1: Water W1 (GCSC666): skips non-finite sums, guards slice writes; in the full grid alone, limits the extrema vote to marching lanes.

`crates/leonida-native-pc/src/engine/image.rs`, `patch_pair.rs`, `audio_cmd_ring.rs` and its tests, `buffer_deadline.rs`, `bvh_pool.rs`, `phone_exposure.rs`

- By way of recompdev/tequila 0.7.2 (`bbf5e560`, GPL-3.0-or-later): LMB v0.9.0 (GPL-3.0-or-later). `image.rs` is Tequila's, after larp-more-better v0.6.3.

`crates/leonida-native-pc/src/render/views.rs` (`vacate`, `look_through`), `rays.rs` (`room_for`)

- From recompdev/tequila 0.7.2 (`ad8ec87a`, `bbc5af52`, GPL-3.0-or-later).

`crates/leonida-native-input/src/engine/speed_limiter.rs`

- From Darner (`73bad6ee`, `4431f06d`, `2474dec8`, GPL-3.0-or-later), after StuartVoid's dualsense-ps5-compatibility v1.3.0 and Chris346logo's
  dualsense-ps5-parity 1.3 (GPL-3.0-or-later), as Darner's file says.

`crates/leonida-native-pc/src/render/preload.rs`, `prepare.rs`, `created.rs`, `usual.rs`, `met.rs`, `pipelines.rs` (what is made ahead, and by how many
threads), `files.rs`, `files_card.rs` (what goes ahead, buffers given back, work outside the locks),
`layouts.rs` (`settle`, `parts`), `views.rs` (`became_ours`), `rays.rs` (`Drops`), `resources.rs` (`free_place`), `hooks.rs` (`Report`), `system/reads.rs`
(`background`), `engine/ray_scene.rs`, `engine/jobs.rs` (the count of who looks on)

- From recompdev/tequila 0.8.0 (`2f7e0130`, GPL-3.0-or-later), whose changelog names for these: Ememas07 (the pipelines met in play, the reading threads, the
  buffers given back) and albiiced (the wrong picture in a texture). `engine/ray_scene.rs` is COROQ's by
  way of it (1.5.1, `43b9a8e`, `d509653`, GPL-3.0-or-later).

`crates/leonida-native-pc/src/settings/shape.rs` (3:2)

- From Darner (`e9f69454`, GPL-3.0-or-later).
`crates/leonida-native-pc/src/render/itself.rs`, `driver_profile.rs` (`on_disk`, `closed`, `plain`)

- From TrustNo1/Darner v2026.12.27.01 (`b60b90be`, `a1c03f62`, `20999b80`, `a8860e49`, `234959e4`, GPL-3.0-or-later).

`crates/leonida-native-pc/shaders/shorter/`, `src/render/shorter.rs`, `src/render/shorter/list.rs`

- The shorter programs are from recompdev/tequila 0.8.0 (`2f7e0130`, GPL-3.0-or-later).
- `fd46520032208bed`, `65de113e23fa4fdd`, `804b342cb4b9d1e9`, `tiled_sun_shadow.hlsli`, `2809db6c31de483d`, `9d1d228b02e56a96` and `ray_bin_offsets.hlsli` are from later
  versions of it (`b2c61554`, `c94d54f4`, `a2451538`, `89c98171`), by way of the usual engine's `../shaders/replace`.
- `4fb416369fc50b6e` and `meshlets.hlsli` are from COROQ (`a4ce2e71`, `7e7c01b1`, GPL-3.0-or-later), copyright (C) 2026 the Coroq contributors.
- `adc5c689b0552cc2`, `89a622617919c92a`, `9b330a4c15bc3e97`, `ff2afa5e9a460ff0`, `foliage_props.hlsli`, `foliage_shadows.hlsli`, `foliage_mesh.hlsli` and `foliage_wind.hlsli` are from a later version of the first (`44d64963`, as of `156812b6`;
  GPL-3.0-or-later), after the ideas of EngineHook's `ray_jobs`, `late_lines` and `early_reads` (GPL-3.0-or-later). Ours say one count for a whole group, and make
  numbers of bytes as our pack does. So is the step behind the compiler (`build.rs`, `@fused`), its `restore_mad`, written anew.
  The reads in stages and the four vertices of a thread in `da22b2adfd4f76d3` are after its `rigid_fours.hlsli` (`1ad86a98`).
- So are `0a2ea81ca59d6510`, `29f7805ffefc2e63` and `boned.hlsli` (`341218a1`); the registers of their packed form are put in place by our own step (`build.rs`, `@at`).
- So is `940c2635dc1312f4` (`a4ce2e71`, its `diffuse_gather.hlsli`); that nought times what is endless or no number stays nought, as on the console, was put back here.
- From later versions of recompdev/tequila (GPL-3.0-or-later): `10efcf59eb60cca7`, `764ca63daec9c616`, `87bf9e3f2bf2f052` and `shadow_cull.hlsli` (`ac303652`);
  `3811b0734e389cd6`, `3d002bca51069e01`, `f753697c1c03772b` and `bright_blur.hlsli` (`04ff0b4f`); `7ddd1b511732d145`, `11eeb27c2d15980d`, `d3e5b737ea7cc150` and
  `cluster_lights.hlsli` (`0ffc7737`); `51e19585b4753814`, `291822a279c07067` (`c2c7fc66`); `34d88edf583f3778` (`fa45b384`); `8cb27ccf2d50c606` (`d01013de`);
  `be6ce5d849d51127` (`39028e69`), whose order of sums and products was put back to the title's here, and `922e1d0ee1e19a85` after it; `people_layers.hlsli` and its five programs
  (`9e318b27`, its `ped_layers.hlsli`), whose reads behind a branch were given their slopes here; `vehicle_paint.hlsli` and its two programs
  (`2f2b1ff5`), with the same done to them; `c94c4c7b5775cc2b` (`77484eba`), put back to the title's order of sums here, and lit as the title's where nothing goes through; `tiled_lighting.hlsli`,
  `1cd9bc634417a981` and `a9a0b814cd938ec0` (`8307ddfb`), and `48e74d16cbfa45e3` and `1702071f810bed34` after them, whose panes of light with a front and an upward side that are not square to each other were made the title's;
  the later forms of `84cab312955c0693` and `93cbd0fbe56c13e3` (`98e82491`);
  `17e736204a05a105` (`9b730e56`, `36f9d011`), in which lanes without work of their own take on others', after EngineHook's
  `ray_jobs.rs` and, before it, PengVIn, and a zero the compiler cannot see is from EngineHook's `early_reads.rs` (GPL-3.0-or-later).
  What they bind was fitted to the packs here, and each was compared with the pack's own again.
- From a later version of recompdev/tequila (`64ab2bee`, GPL-3.0-or-later): `9bfc2a16c35cb95b`, `8f690b0f5dbbce02`, `41746154e1045330`, `3a087a87f2a2ad3c`, `89036e16fa081505`,
  `ba8d52f4ea1a1bac`, `cf43bdbfc75c9296`, `rigid_things.hlsli` and `rigid_fours.hlsli`, which are after EngineHook's `early_reads` and `ray_jobs` (GPL-3.0-or-later). Ours
  make numbers of bytes and of 16 bits as the pack does, and say one count for a whole group.
- So are (`9c9d6fdf`) `rigid.hlsli`, `rigid_depth_one.hlsli`, `rigid_depth_many.hlsli` and the fifteen programs that include one of the two.
- So are `55157e536826fe12`, `93b71ecaee341239` and `910b4be059bfb28f` (`44d64963`), for which `foliage_shadows.hlsli` takes a lamp too; `fd08d25a8c755b78` (`341218a1`); `3e6992c064c72c10`
  and, for NVIDIA's cards, `792314eae4f7da77` (`5690cba8`), written again with four vertices to a thread in `rigid_layers.hlsli`; `903776ba469c8bac` (`ba524e3b`), written again over
  `foliage_mesh.hlsli`; `ca2eb17ebc82d5bf` (`258b9962`), laid out anew. Each says one count for a whole group here, and makes numbers of bytes as the pack does.

Parts of `crates/leonida-native-pc/src`, each with the commit it is after

- From vodka-continued 1.1.3 (`b2676aa`, GPL-3.0-or-later): the line `shown` of a scene's measure (`scene/mod.rs`, `1dcbc82`);
  reading the finished programs ahead (`render/driver.rs`, `render/prepare.rs`, `afd96fe`);
  searching only earlier changes of textures (`render/layouts.rs`, `41e4719`);
  tile mappings by range (`render/mapper.rs`, `0f0c510`, `007e9e1`);
  views of nothing by their kind (`render/views.rs`, `8ff2471`);
  the panels' empty texts (`panels/paint.rs`, `02cf4ed`).
- From vodka-continued (GPL-3.0-or-later), later than that: which program's dispatches are held, and to what (`render/runaway.rs`, `2ceec4f`, samblian);
  that a reflection without end is bright, not black (`shaders/rr_energy.hlsl`, `5f4b424`, after Bionov's for larp-more-better);
  that a table too long for its room is refused (`render/recorder.rs`, `563f991`, Ibn_razzi after hungryshark);
  that a DLSS model not chosen goes by the usual engine's rule, not M at every quality (`render/dlss.rs`, `given`, `866b032c`, Ibn_razzi): the idea and
  their measure of it, 37 against 34 frames a second at 4K Quality on an RTX 4070 SUPER. The rule is the one this project had (`docs/credits.md`).

`crates/leonida-native-pc/src/system/aim.rs` (`Press`), `streamed.rs` (`ASKS`)

- From Hustler AMD (`52d2976`, grumpyOrange, GPL-3.0-or-later): the engine's own switch for showing less, and where it asks for its budget.

`crates/leonida-native-pc/src/render/files.rs` (`Store`: `rank`, `larger`)

- From Hustler AMD (`e9bcf71`, grumpyOrange, GPL-3.0-or-later): textures nobody shows are ranked by how often they were wanted, and a smaller size is copied out of a
  larger one. That their size counts, and that a snapshot in ordinary memory does as well, is ours.

`crates/leonida-native-pc/src/render/smooth/panes.rs`, `shaders/glass_panes.hlsl`, `../crates/leonida-gpu/src/glasspanes.rs`

- From Hustler AMD (`0ca8b35`, grumpyOrange, GPL-3.0-or-later): both panes of double glass get the direction of one. That it is looked for first, and that the rest
  runs only where there is some, is ours.

`crates/leonida-native-pc/src/render/space.rs` (`only_copied`), `files_card.rs` (`back_step`)

- From recompdev/tequila (`490f6709`, GPL-3.0-or-later).

`crates/leonida-native-pc/src/system/aim.rs` (`stands`, `taken`, `beginning`), `src/render/strayed.rs` (`others_hold`)

- From Yotikz (Kosko4578, `206b4a4`, `d879c11`, GPL-3.0-or-later).

`../crates/leonida-sooner/src/stages.rs`, `marks.rs`, `seen/emit.rs`, `seen/grids.rs`

- Adapted from WingVIn and the PengVIn contributors (WingVIn `246e034a`, `crates/pengvin-title-jobs/src/native_jobs`: `waiters.rs`, `body/marks.rs`, `visible`,
  GPL-3.0-or-later). The comparison with the engine's own code and the measure in the game are ours.

`../crates/leonida-sooner/src/hidden.rs`, `waits.rs`

- That these two of the engine's functions are worth another in their place, triangles by eight and jobs by 32 bytes, is after larp-more-better v0.8.1
  (`82a3657`, GPL-3.0-or-later) and COROQ (`a148326d`, GPL-3.0-or-later); the code is not theirs.
`crates/leonida-native-pc/src/render/reflex.rs` (`Way::Listener`, `follows_limit`), and `latency.rs` and `pcl.rs` of `leonida-core`, which both engines share

- After larp-more-better (its `crates/larp-gpu/src/reflex.rs` of 26 December 2026, GPL-3.0-or-later), and the format in NVIDIA's `pclstats.h`.

`crates/leonida-native-pc/shaders/guides.hlsl` (`kind`)

- From recompdev/tequila (`d3048c85`, `native/crates/tequila-pc/shaders/guides.hlsl`, after NEAT `0b50429`, GPL-3.0-or-later): where the engine keeps something else
  than a colour for what a surface mirrors head on, by what it is made of. COROQ reads it the same way.

`crates/leonida-native-pc/src/render/files_card.rs` (`room_in_heaps`)

- From Yotikz (Kosko4578, `760fa01`, GPL-3.0-or-later): what is free in our own heaps is no reason to stream less.

`crates/leonida-native-pc/src/engine/bvh_pool.rs` (`corners`, `size_small`)

- From recompdev/tequila (`f98d88b1`, after Ememas07's `ff6eb5b0`, GPL-3.0-or-later).

`crates/leonida-native-pc/src/engine/bvh_pool.rs` (`bytes`)

- From recompdev/tequila (`e861afa0`, GPL-3.0-or-later), which has it from Darner (`5c4ab2d7`, pull request 1392 by Avngr001, GPL-3.0-or-later). Here only with memory to spare.

`crates/leonida-native-pc/src/render/pool.rs` (`take`), `decode.rs` (`FAMILY`)

- From recompdev/tequila (`d2ef39c6`, `b3739cd6`, GPL-3.0-or-later).

`crates/leonida-native-pc/src/render/files_spares.rs`

- From Yotikz (Kosko4578, `0eab4e1`, `spares.rs`, GPL-3.0-or-later).
- **What a card short of memory keeps in reserve, and what goes beside it** (`leonida-native-pc` `render/space.rs`, `card.rs`): Tequila (`05539adb`, `b78fddeb`, up to
  `7a1051a2`, GPL-3.0-or-later): buffers beside a card of 8 GB, a smaller reserve there, a margin before the card counts as well off again, and the first heaps ahead.

`crates/leonida-native-pc/src/render/screen_generated.rs`, `screen.rs` (`Front::of`), `generate.rs` (`Copies::like`, `Copies::copy_to`)

- From recompdev/tequila (`f804bb17`, `ca3dfe5e`, GPL-3.0-or-later): generated pictures on a queue that computes, beside the next frame, and
  presented without the window's lock.

`crates/leonida-native-pc/src/render/layouts.rs` (`Whole`, `Tracker::writes_all`), `recorder.rs` (`writes_depth_anew`)

- From recompdev/tequila (`2181b3ed`, GPL-3.0-or-later): a depth texture is not copied for a program that writes all of it. Which programs do, and the
  look at the size one of them goes by, are ours.

`crates/leonida-native-pc/src/render/rings.rs`, `transfer.rs` (`bytes_back`)

- From recompdev/tequila (`252087f5`, GPL-3.0-or-later): the bounds of the particles' emitters in the card's memory, and their way back. The switch,
  and that a function which is not as expected leaves things as they were, are ours.
- From recompdev/tequila (`985fd302`, GPL-3.0-or-later): the list of what the reflections' rays hit in the card's memory too.

`crates/leonida-native-pc/src/render/cached.rs` (`Piece`), `files_card.rs` (`Sizes`), `transfer.rs` (`Uploads::take`, `put_rows`)

- From Cointoss (`c82124a`, GPL-3.0-or-later): of a block only what somebody was at is copied again; the driver's word on a texture's size is kept; rows in
  one go, and large uploads made under no lock. The switches are ours, and that a thread says once and not twice that it
  is done.

`crates/leonida-native-pc/src/render/refresh.rs` (`Auto`)

- From recompdev/tequila (`dfc57b13`, dd-drs, GPL-3.0-or-later): frames are held to the screen's refreshes only where that costs few of them. That more than
  the screen shows are always held, that none is held longer than 60 ms, that a hold which failed forgets why the last one ended and one that ended well is
  remembered for one look, how long a refresh is and when that is measured anew, and where the card's work is known from (`work.rs`), are ours.

`crates/leonida-native-pc/src/render/left.rs`

- After recompdev/tequila (`03df4b50` and `4d088f61` by otormund, `6c821b9a`, GPL-3.0-or-later): what an upscaler leaves goes when the lists that used it are
  through, and not by the clock. One keeper for all six kinds, asked at the engine's own end and beginning of an upscaler too, is ours.

`crates/leonida-native-pc/src/engine/jobs.rs` (`by_itself`)

- From Cointoss (`5419661`, GPL-3.0-or-later): workers sleep at once on processors with twelve threads or fewer.

`../crates/leonida-game/src/tune.rs`, `../launcher/src-tauri/src/pcsetup.rs` (`check_microcode`)

- After Suspect 3.0.1 (DKSus17, `eb76851`, GPL-3.0): settings measured in the game and the player's own as the way back; which Intel processors need
  their microcode corrected.



`../crates/leonida-gpu/src/ownedslab.rs` (`Heaps`, `Charge`)

- From LarpCity Neo (`82a95e5` by Assaf112, `9877502` by gamingwithhomie, GPL-3.0-or-later): a heap for small copies made with no lock held, by one
  thread for all that need it. The heap made ahead is ours.

`../crates/leonida-gpu/src/shadow.rs` (`Merging`), `regions.rs` (`hold_takes`)

- From LarpCity Neo (`12ddf58` by gamingwithhomie and what it builds on, GPL-3.0-or-later).

`../crates/leonida-gpu/src/pipeline/make.rs` (`Queue::drawn`)

- After LarpCity Neo (`76b2070` by Assaf112, `fcdb69d` by gamingwithhomie, GPL-3.0-or-later): three pipelines drawn with before for one of the others;
  the two lanes are ours.

`crates/leonida-native-shader/src/emit/bitcode/weave.rs`

- From Yotikz (Kosko4578, `1f1711e2c`, `emit/bitcode/weave.rs`, GPL-3.0-or-later): several of a mesh group's lanes in one thread. Which programs it is
  for, the file beside the pack and the tests are ours.

`../apps/leonida/src/light_cache.rs`, `../apps/leonida/src/world_clear.rs`

- After WingVIn (`89fc708`, `light_cache.rs` and `world_clear_sync.rs`, GPL-3.0-or-later).

`../crates/leonida-loader/src/title_faults.rs` (`slot`, `names`)

- After KittenSX 0.0.12 (`500e8fb`, `known_faults.rs`, GPL-3.0-or-later).

`crates/leonida-native-loader/src/crash.rs` (`SLOW_FRAMES`), `crates/leonida-native-pc/src/render/card.rs` (`no_stock`)
and, for the usual engine, `../crates/leonida-gpu/src/driverthreads.rs` (`one_by_one`), `../shaders/replace/gather_classified.hlsli` (the shadow of the
clouds), `../shaders/replace/117143a278e9a631.compute.hlsl` (the sign)

- After Tequila 0.8.2 (`dc9231d5`, GPL-3.0-or-later).

`../apps/leonida/src/trees.rs`

- After WingVIn 0.1.22 (`fbc70cfd`, GPL-3.0-or-later): `render/page_file.rs` after `crates/pengvin-linux/src/page_file_windows.rs`; the limit of the card's
  memory that stays low after it fell (`Steady`, `render/limit.rs`) after `crates/pengvin-vk/src/um/allowance.rs`.
- After KittenSX 0.0.12 by way of WingVIn (`246e034a`, `tree_handoff.rs`: the four factors), GPL-3.0-or-later.

`../crates/leonida-hle/src/modules/dstorage/paint.rs`

- After WingVIn (`246e034a`, `dstorage/paint.rs`, GPL-3.0-or-later).

`crates/leonida-native-sound/src/quiet.rs`

- After Darner (`f71cb430`, GPL-3.0-or-later).

`crates/leonida-native-pc/src/engine/small.rs` (`sun_layers`)

- After Darner (`d3d39780`, GPL-3.0-or-later).

`crates/leonida-native-usual/src/mods.rs` (`Header`) and, for both engines, `../apps/leonida/src/host_name.rs` (`apply_path`), `mod_files.rs`
(`start_the_menu_host`)

- After Tequila 0.8.2 (`dc9231d5`, its `mods.rs`, GPL-3.0-or-later): that mods look for the program by its size, its beginning and its path. The code is ours.

`crates/leonida-native-pc/src/render/clock.rs` (`Answers`), `views.rs` (`unwritten`) and
`crates/leonida-native-pc/shaders/stretch.hlsl` (`clean`), `screen.hlsl` (`lifted` in HDR)

- After Tequila 0.8.2 (`6d9d9136`, `0bb9b166`, `7d757965`, `b2ede9d7`, GPL-3.0-or-later); the second is after VK 0.9.2 #1272 (GPL-3.0-or-later) there.

`crates/leonida-native-pc/src/render/crawl.rs` (`WELL`, `Run`)

- From Darner (`0904cb4e`, trustno1-coder, GPL-3.0-or-later): a card that goes well first and crawls later is full, and no copies for NVIDIA's cards under
  Wine. That only looks at the world count, how many are enough, and that older notes do not count any more, is ours.

`crates/leonida-native-pc/src/engine/order.rs` (`raise`)

- From Darner (`878edf25`, GPL-3.0-or-later; found, made and measured by Baphomet's agent): whoever records a short job goes first too. The switch is ours.

`crates/leonida-native-pc/src/render/files_card.rs` (`new_heap`, `comes`, `Making`)

- From Darner (`529881de`, GPL-3.0-or-later; found, made and measured by Baphomet's agent): heaps for textures get their memory in the background. That the
  files' thread waits for it and not the card's queue, the counts and the switch are ours.

`crates/leonida-native-pc/src/render/limit.rs` (`Fullness`), `render/files_card.rs` (`place`, `choose`)

- That textures leave a card by themselves once it has been over its limit for a while, sooner and more at a time far over it, that they leave the card
  and not only their heap, and come back with little room to spare: clancy-larp by ka1qux (`4732d06a`, `8706ae06`, `14f879f6`, GPL-3.0-or-later).

`crates/leonida-native-pc/src/render/files_card.rs` (`Heap::goes`, `Moves`)

- From Darner (`738fa445`, trustno1-coder, GPL-3.0-or-later): one empty heap stays for five seconds on a full card, and what moves together does not go into
  it. That what goes beside the card does not either, and the switch, are ours.

`crates/leonida-native-pc/src/render/layouts.rs` (`Layout::Open`, `Tracker::open`, `lay_open`), `textures.rs` (`Tex::near`), `start.rs` (`rest_near`),
`barriers_cost.rs` (the graphics queue's own home)

- From Darner (`ef80b712` by Avngr001, `e2862ff6` by trustno1-coder, GPL-3.0-or-later): targets and depth rest in the graphics queue's own layout, by
  itself with AMD's cards alone. The tests' follower of barriers is ours.

`crates/leonida-native-pc/src/render/finished.rs` (`Mark`, `Watch`), `prepare.rs` (`compiled_for`) and `pipelines.rs` (`worked`)

- After Tequila (`3de2fbab`, recompdev, GPL-3.0-or-later): finished pipelines the driver's cache lost are counted in play and made again once, at the next
  start. That the file's length says it too, that the game's side takes the names back, and AMD's archives are ours.

`crates/leonida-native-pc/src/render/transfer.rs` (`list_near`), `space.rs` (`left_of_buffer`) and their test

- From a request to Suspect (Exxxy, `6a4897ac7`, GPL-3.0): lists that a vertex program reads itself come to the card before the draw.

`../crates/leonida-sooner/src/loads.rs`

- After PengVIn (`2a07e65b`, `pengvin-game/src/loading.rs`) by way of KittenSX 0.0.13 (`552a0a7`), GPL-3.0-or-later: the first of its four parts, at the one
  call of the loading screen's own update.

`../crates/leonida-sooner/src/trees.rs`

- After larp-more-better (request 1128 by brunofgmag) by way of Tequila (`75599a758`), GPL-3.0-or-later, whose hook is VODKA's (`8cfadee4`, 0xcreate0).

`crates/leonida-native-pc/src/settings/mod.rs` (`flares`) and `../crates/leonida-hle/src/settings.rs` (`flares`)

- After Tequila (`34b3c5cc`, GPL-3.0-or-later), adapted there from larp-more-better and neon-flamingo.

`crates/leonida-native-pc/src/render/rays.rs` (`of_nothing`)

- That what stands in for a structure must be of its kind is after Suspect 3.1.1 (`5796cca1`, GPL-3.0-or-later).

`crates/leonida-native-pc/src/system/trim.rs` (`files`), `crates/leonida-native-pc/src/engine/effects.rs` (`focus`)

- After requests to Tequila (`bb0c3b428`: the driver's files lie anywhere; `bf3231b27`, from Darner's `6c8a855a`: a blur somebody else turned off stays off),
  GPL-3.0-or-later.

`crates/leonida-native-pc/src/render/reflex.rs` and `../crates/leonida-gpu/src/reflex.rs` (`WITHIN`)

- After larp-more-better (`e5404eb4`, request 882 by Erfan-XRay, GPL-3.0-or-later).

`pack/crates/leonida-native-shader/src/emit/by_hash/code.rs` and `../crates/leonida-shader/src/emit/by_hash/code.rs` (the culling of far trees)

- After larp-more-better (`53f70cb`, request 571 by manupa14, GPL-3.0-or-later).

`crates/leonida-native-pc/src/engine/small.rs` and `../apps/leonida/src/hooks.rs` (`coarser`)

- That fewer levels mean the engine's choice for twice the distance is after Ravana (`1c8f71ee`, GPL-3.0-or-later).

`crates/leonida-native-pc/src/engine/small.rs` (`cells`), `src/render/estimate.rs` (what reflections gather), `src/render/structures.rs` (the order of what is unpacked) and `../apps/leonida/src/cutscene_question.rs`

- After Darner (`171b59a8`, `ee044498`, `19d01ee0`, `602a3fa7`, GPL-3.0-or-later); the cells' width was found by larp-more-better and Tequila.

`crates/leonida-native-pc/src/render/recorder.rs` (`rows_end`) and `../apps/leonida/src/tree_reflections.rs`

- After Tequila (requests 375 and 382, GPL-3.0-or-later).

`../apps/leonida/src/many_doors.rs`, `no_model.rs`, `sound_effects.rs` and `lists_of_returns.rs`

- After Coroq (v1.6.0, GPL-3.0-or-later).

`../apps/leonida/src/vehicle_search.rs`, `crates/leonida-native-input/src/create_tap.rs` and `src/sdl.rs` (`steams`)

- After Tequila (its request 288, GPL-3.0-or-later): `d85c28a1` by BadmanMassive, `8c3b142d` by dliedke, `98b63de7` by schema-naps.

`../apps/leonida/src/early_heap.rs` and `../crates/leonida-loader/src/title_faults.rs` (`nameless`)

- After Darner (`frame_pools.rs`) by way of LarpSandwich Native (MochaMishu, `engine/early.rs`) and Tequila (`6c821b9a`), GPL-3.0-or-later.

`../apps/leonida/src/old_page.rs` and `../crates/leonida-loader/src/title_faults.rs` (`part`)

- After PengVIn (`789ee140`, `2aba0df3`, GPL-3.0-or-later), by way of Suspect Native 3.1.1 (DKSus17) and Tequila (`b8632e4d`).

`crates/leonida-native-formats/src/xma.rs` (the quantisation step in `subframe`)

- From vodka-continued (`0288403d`, Sinkleberg, GPL-3.0-or-later): a last piece of the step's extension that ends with the frame is read, and none is
  counted twice. Written as the usual engine has it (`../crates/leonida-formats/src/xma.rs`), with its tests.

`crates/leonida-native-formats/src/texture.rs` (the mip tail in `walk`, `copy_runs`)

- As the usual engine has it (`../crates/leonida-formats/src/texture.rs`).

`crates/leonida-native-formats/src/xma.rs` (`pcm`, `pcm_sse2`)

- After VODKA by skuza (`fcffdc1`, skuzadev, GPL-3.0-or-later): the output goes to 16 bits eight samples at a time. As the usual engine has it
  (`../crates/leonida-formats/src/xma.rs`), with its tests.

`crates/leonida-native-pc/src/render/rays_far.rs` (after `../crates/leonida-gpu/src/rt/nothing.rs` and `gathers.rs`)

- The empty structure's one instance: after `trinityforever15/larp-amd-rdna2` (`8d0b95e2`, TrinityForever15, GPL-3.0) by way of `DismalWraps/Palmline`
  (`3877a16`, GPL-3.0-or-later).
- The barriers around the two gathers: after `fablinoo/kelvaroq` (GPL-3.0-or-later) by way of `DismalWraps/Palmline` (`5518716`), with `ka1qux/clancy-larp`
  (`de8f57a`) and `iamsandakelum/ravana` (`b16b825`, Sandakelum Senevirathna, GPL-3.0-or-later).
- The structures' memory that stays: after the usual engine's `../crates/leonida-gpu/src/sparse.rs` (`LEONIDA_RT_STAYS_MAPPED`). That it goes back on a card
  short of memory (`field.rs`): after clancy-larp v3.1.10 (`70536370`, ka1qux, GPL-3.0-or-later).

`crates/leonida-native-pc/src/engine/small.rs` (`nearest`) and, for the other engine, `../crates/leonida-game/src/hooks.rs` (`stream_band_near`)

- From hustler-amd (`e7889f9`, its `engine/small.rs`, GPL-3.0-or-later): the way out that gives the nearest textures the finest level at once goes on to where
  the level is asked for.

`crates/leonida-native-pc/src/engine/textures.rs` (`release_with`)

- After smasimar (`37b2b2ae`) by way of vodka-continued (`2eb0fbc9`, Ibn_razzi, GPL-3.0-or-later): the release of a script's picture goes on behind the
  title's breakpoint.

`crates/leonida-native-pc/src/engine/path_tracing/`, `src/render/path_tracing/` and `shaders/path_tracing/`

- After Tequila 1.0.0 (its `native/crates/tequila-pc`: `engine/pt`, `engine/pt_plants.rs`, `render/pt`, `shaders/pt`), adapted there from larp-more-better v0.9.0,
  GPL-3.0-or-later. Taken over: contact, the reflections' distances, the sun's shadow with leaves and clouds, the light that bounces, and all plants with the wind.

`apps/leonida/src/in_place.rs` (both engines)

- After [EngineHook](https://git.gtahub.st/system/EngineHook-archive) 3.2.0 (GPL-3.0-or-later), by the EngineHook authors: the plain fill of the lists of batches, the
  sound's two flags, a block for each open file, and the threads of the queue that makes pipelines (their `batch_list_fill`, `sound_flags`, `file_handles`, `job_workers`).
- After PengVIn (its `job_workers.rs`, GPL-3.0-or-later), by way of [larpcity/larp](https://git.larpcity.xyz/larpcity/larp) 1.4.1: the worker that says it sleeps first.

`crates/leonida-native-shader/src/emit/by_hash.rs` (`UNTRACED_RAYS`; also in `crates/leonida-shader`, for the usual engine)

- After [EngineHook](https://git.gtahub.st/system/EngineHook-archive) 3.2.0 (GPL-3.0-or-later), by the EngineHook authors: which eleven programs, and at which question each
  forgets the mark (their `untraced_rays`).

`crates/leonida-native-pc/src/engine/no_effects.rs`

- After [EngineHook](https://git.gtahub.st/system/EngineHook-archive) 3.2.0 (GPL-3.0-or-later), by the EngineHook authors: the places, and when the effects' target is
  nought already (their `wide_clear`).

`crates/leonida-loader/src/title_faults.rs` (both engines)

- After [larpcity/larp](https://git.larpcity.xyz/larpcity/larp) 1.4.1 (GPL-3.0-or-later): the places `collector` and `helper`; the second is WingVIn's first.

`crates/leonida-native-pc/src/render/fsr_car.rs` (FSR's car and its shadow)

- Uses the seven passes of Stable's `crates/leonida-gpu/src/fgcar.hlsl`, first added in `eb2d1eee50`. Stable credits an earlier GPL-3.0-or-later
  port for the stencil values, the chase camera's anchor and the shadow treatment.

`../apps/leonida/src/title_fixes/script_repairs.rs` and its folder (the repairs of the title's scripts, for both engines)

- From [EngineHook](https://git.gtahub.st/system/EngineHook-archive) 3.2.0 (GPL-3.0-or-later), by the EngineHook authors: the places and the repairs.
- From EngineHook 3.5.1 (`d6218c2`, GPL-3.0-or-later), by the EngineHook authors: 28 more places where a script counts updates, and their nine numbers.

`crates/leonida-native-pc/src/render/busy.rs` (the busiest threads in the log)

- From Tequila `af6310c0` (Marc Mas, github.com/recompdev/tequila, GPL-3.0-or-later), its `render/busy.rs`: here every 30 seconds.

`crates/leonida-native-pc/src/render/views.rs` (`stale_of`)

- From recompdev/tequila (`11402730`, GPL-3.0-or-later): a frame's share of the slots is looked through by shards, each
  locked once.

`crates/leonida-native-sound/src/crew.rs`, `opus.rs`, `xma/voice.rs` (`haste`)

- After clancy-larp v3.1.11 (`4dd41feb`, ka1qux, GPL-3.0-or-later): a voice with less than a frame in hand, and a packet the engine asks for in vain, wake another thread.

`crates/leonida-native-input/src/keys.rs` (`GAME_KEYS`)

- After clancy-larp v3.1.11 (`4dd41feb`, ka1qux, GPL-3.0-or-later): the keys Windows names after a pad's buttons are not the keyboard's.

`crates/leonida-native-pc/src/render/crawl.rs` (`is_memory`)

- After clancy-larp v3.1.11 (`4dd41feb`, ka1qux, GPL-3.0-or-later): memory that Windows has moved out of the card is why a frame is slow, as a card that is over full is.

`../crates/leonida-loader/src/title_faults.rs` (`kind`, the size)

- After clancy-larp v3.1.11 (`4dd41feb`, ka1qux, GPL-3.0-or-later), its `engine/entry_type.rs`: the size of what none of the title's three tables knows is 0.

`../crates/leonida-loader/src/title_faults.rs` (`none_is_an_answer`)

- That the pack itself must not be told "none" is after clancy-larp v3.1.11 (`4dd41feb`, ka1qux, GPL-3.0-or-later), its `engine/entry_type.rs`; how that caller is known is ours.

`crates/leonida-native-input/src/mnk.rs` (`sideways`), `actions.rs` (`rolls`)

- After Darner (`acb8673ed`, `25766ae59`, GPL-3.0-or-later): a key that turns an aircraft does not roll it too where another key does.

`crates/leonida-native-pc/src/render/recorder.rs` (`known_run`) and `plan.rs` (`Reads`)

- After Hustler by CoinToss (`6f95d482`, K1NG_HAERIN, GPL-3.0-or-later): what came of a run of views is known by the tables it reads, not by all four. That
  runs are told apart by what they say, that ready tables and places that borrow slots are left out, and the switch, are ours.

`crates/leonida-native-pc/src/render/recorder.rs` (`own`, `slot_of_constants`) and `records.rs` (`without_origin`)

- After Hustler by CoinToss (`24f0cb42`, K1NG_HAERIN, GPL-3.0-or-later): a view a draw brings itself is made once a frame, known by its record without its origin, and
  forgotten when memory moves; most of the test. That it holds for buffers in the heap programs see alone, that it goes with any memory that goes, and the switch, are ours.

`../crates/leonida-gpu/src/rt.rs` (`Slots::remove_stale`; `Ranges`; `Refusal::NoResult`; the counts in `describe`), `xess.rs` (`bounded_jitter`, `covers`),
`host.rs` (`signal_again`), `resource.rs` (`placed_words`) and `../crates/leonida-hle/src/modules/gameinput/sdl.rs` (a pad in the place of another)

- After LarpCity 1.4.2 (`github.com/larpcity/larp`, gamingwithhomie, GPL-3.0-or-later): `3b41c0b8a`; `43dd24433`; `bd426b2a1`; `bc4207e6a` and `31bee7984`; `869d69955`
  and `7b625db26`, which this engine shares; `9bf0561e5`, which names vcsink and Jhonny-2005 of Vodka Continued for the case; `a372c052a`; `593cc7d72`.

`crates/leonida-native-pc/src/d3d.rs` (`signal`), `render/rays.rs` (`of_geometry`)

- After LarpCity 1.4.2 (`github.com/larpcity/larp`, gamingwithhomie, GPL-3.0-or-later): a failed signal is tried once more while the card is there; a structure the
  driver gives no size is not built. That such a one is the engine's own "none" is ours.

`crates/leonida-native-pc/src/render/prepare.rs` (`crashed`)

- After Xiaohu Native 4.1.2 (GPL-3.0-or-later), by way of Suspect 3.2.1 (`1076cd5`, DKSus17, GPL-3.0), its patch 156: two more codes with which the driver's compiler ends.

`crates/leonida-native-pc/src/render/streamline.rs` (`constants`)

- After vodka-continued 1.1.6-beta.1 (`6a9e9d26`, Eduard Suroviy, GPL-3.0-or-later): a frame after a cut is told of no way from the camera before it.

`crates/leonida-native-loader/src/detour.rs` (`hooked_at`), `crates/leonida-native-input/src/engine.rs` (`install`)

- After Darner (`25cf2a44`, GPL-3.0-or-later), by way of Suspect 3.2.1 (`1076cd5`, DKSus17, GPL-3.0): a mod's hook on the game's controllers gives way to ours.

`crates/leonida-native-input/src/menumouse.rs` (`on_menu_pad_press`)

- After vodka-continued 1.1.6-beta.1 (`4594a387`, Sinkleberg, GPL-3.0-or-later): a pad pressed on a menu ends the mouse's clicks and wheel there.

`crates/leonida-native-pc/src/render/compiled.rs` (`open_to_read`)

- After Suspect 3.2.1 (`1076cd5`, DKSus17, GPL-3.0), its patch 152: kept pipelines are read when another program is at the files.

`crates/leonida-native-pc/src/render/rays.rs` (`traceable`)

- After vodka-continued 1.1.6-beta.1 (`07e64c6a`, Eduard Suroviy, GPL-3.0-or-later): only a built structure of instances is bound for rays to be traced through.

`crates/leonida-native-pc/src/render/space.rs`, `views.rs` (the maps by address and by slot)

- After vodka-continued 1.1.6-beta.1 (`ac84e0fe`, lixonik, GPL-3.0-or-later): these maps take the short sum we had for others, and the highest record's number is read before it is written.

`crates/leonida-native-pc/src/render/layouts.rs` (`Each`)

- After an idea of vodka-continued 1.1.6-beta.1 (`42230667`, lixonik, GPL-3.0-or-later): the layouts of a texture with few parts take no memory of the heap's. Written anew.

`crates/leonida-native-pc/src/engine/jobs.rs` (`WOKEN`)

- After vodka-continued 1.1.6-beta.1 (`791cfcd9`, lixonik, GPL-3.0-or-later): a line of its own for each worker's event.

`crates/leonida-native-pc/src/render/pipelines.rs` (`Making`, the list of what is there)

- After vodka-continued 1.1.6-beta.1 (`d0fbd882`, hombx, GPL-3.0-or-later): a finished state is in the list before those who wait for it are woken.

`crates/leonida-native-pc/src/system/streamed.rs` (`Kept`, the order in which pages go)

- After Darner (`9d348036`, GPL-3.0-or-later), by way of Suspect 3.2.1 (`1076cd5`, DKSus17, GPL-3.0): what came back last goes last, and what is in use again does not
  pile up in the queue. The number for each page and the runs over several words are ours.

`crates/leonida-native-pc/src/render/rays.rs` (`OfFile`, `is_of`, `file_back`), `hooks_rays.rs`

- After vodka-continued 1.1.6-beta.1 (`02f5dba5`, `60cd241d`, Eduard Suroviy, GPL-3.0-or-later): the memory of a file's structure knows whose it is.

`crates/leonida-native-pc/src/render/submit.rs` (`Going::names`)

- After vodka-continued 1.1.6-beta.1 (`52de571f`, Eduard Suroviy, GPL-3.0-or-later): the inputs of generated frames are given out once their list is with the card.

`crates/leonida-native-pc/src/render/views/heaps.rs`, `views.rs`, `recorder.rs` (`newest`)

- After vodka-continued (`a982fa3a`, `12aaa7d6`, `4edb3d12`, `e642d19f`, `d30978e4`, `b2ce0df3`, `017a88e8`, Alexey Ivanov; `8b18e3c0`, Eduard Suroviy; GPL-3.0-or-later): a view is not
  written over while a list that may read it is on its way. Written anew: three heaps made at the start, marks for what they lack, and copies each recorder has for itself are ours.

`crates/leonida-native-pc/src/render/submit.rs` (`is_there`)

- After vodka-continued 1.1.6-beta.1 (`42230667`, lixonik, GPL-3.0-or-later): a wait that is over does not end a call. That a word which once fell is waited for is ours.

`crates/leonida-native-pc/src/render/submit.rs` (`looks`, `deaf`)

- After vodka-continued 1.1.6-beta.1 (`42230667`, `c22bc6ba`, lixonik, GPL-3.0-or-later): the card's own words wake the thread that follows the queues. Written anew.

`crates/leonida-native-pc/src/render/recorder.rs` (`fixed_state`, `put_waiting`), `transfer.rs` (`clear`)

- After vodka-continued 1.1.6-beta.1 (`cc9e13ae`, `42230667`, lixonik, GPL-3.0-or-later): what a draw, a clear and a barrier need not do.

`crates/leonida-native-pc/src/render/transfer.rs` (`Uploads::take`)

- After vodka-continued 1.1.6-beta.1 (`42230667`, lixonik, GPL-3.0-or-later): new room for uploads is made under no lock.

`crates/leonida-native-pc/src/render/carry.rs` (`Books::take`, `make_room`, `land`)

- After Suspect 3.3.0 (`12b1eae`, DKSus17, GPL-3.0-or-later), its patch 213: lists of copies share the memory their bytes wait in, and none is made or let go behind a lock others need.

`crates/leonida-native-pc/src/render/driver.rs` (`thread`, `stack_of`)

- After Suspect 3.3.0 (`12b1eae`, DKSus17, GPL-3.0-or-later), its patch 221: threads that pipelines are made on have a stack of 64 MiB.

`crates/leonida-native-pc/src/render/limit.rs` (`fits`, `fits_asleep`, `sixteenth`)

- After Suspect 3.3.0 (`12b1eae`, DKSus17, GPL-3.0-or-later), its patch 204: old pictures leave a full card on a PC with 16 GB too, and take no room from others there.

`crates/leonida-native-pc/src/render/recorder.rs` (`nothing`, `only_addresses`)

- After Suspect 3.2.1 (`1076cd5`, DKSus17, GPL-3.0), which has it from Xiaohu Native 4.1.2 (larpxiaohu, GPL-3.0-or-later): what nobody bound is addresses without memory. Here on Intel's cards alone.

`../apps/leonida/src/water_clock.rs`

- After Xiaohu 4.2.0 (`2cd9da2`, larpxiaohu, GPL-3.0-or-later), its `engine/water_clock.rs`: the three calls, and that the water's step is the time a frame took. Written anew for both engines.

`../crates/leonida-loader/src/title_faults.rs` (`gone`, `junction`), `../apps/leonida/src/wheel_contacts.rs`, `../apps/leonida/src/game_actions/world.rs` (`clears`) (both engines)

- After recompdev/tequila (GPL-3.0-or-later): `2bbae26c` (Elinchi), `eee046ad` and `173a6399` (napfkuchen1), and `scene/hold.rs` of v1.1.0. The first two are answers to the fault here and
  change nothing of the game's code; the places, and where the game goes on, are theirs.

`../apps/leonida/src/drawn_beside.rs` (both engines)

- From recompdev/tequila (`340a3b4c`, r3d, GPL-3.0-or-later), its `engine/drawn_steps.rs`: the place, and which kind of thing it is about.

`../apps/leonida/src/street_lamps.rs` (both engines)

- After recompdev/tequila (`607b68eb`, freshdyn0, GPL-3.0-or-later), its `street_lamps.rs`, which has it from LarpSandwich Native (`engine/lamps.rs`, GPL-3.0-or-later) and that from
  crsN's Nightlight Fix (GPL-3.0-or-later): where the title keeps its distant lights, by what a street lamp is known, and how others keep their places in the list. Written anew for both engines.

`../crates/leonida-gpu/src/drivers_own.rs` (both engines)

- From clancy-larp v3.1.15 (`923634fc`, ka1qux, GPL-3.0-or-later), its `render/drivers_own.rs`: what AMD's driver makes for itself has the highest rank on the card.

`crates/leonida-native-pc/src/render/recorder.rs` (`waits_for_blocks`), `src/render/transfer.rs` (`texels`)

- From clancy-larp v3.1.15 (`923634fc`, ka1qux, GPL-3.0-or-later): what paints and packs blocks waits, and a copy out of a texture shaders write.

`crates/leonida-native-pc/src/settings/mod.rs` (`OFF_HERE`)

- After h-amd (`25231ec`, GPL-3.0-or-later): the title's field for asynchronous compute goes to it as off where its queue is.

`crates/leonida-native-pc/src/render/textures.rs` (`still`)

- After Darner (`fdfb78aa`, trustno1-coder, GPL-3.0-or-later), by way of recompdev/tequila (`92369937`): Ray Reconstruction takes no texture the engine let go.

`crates/leonida-native-pc/src/render/transfer.rs` (`what_fits`)

- From clancy-larp (`b4b6486a`, ka1qux, GPL-3.0-or-later): a copy is cut to the level it goes into, and its tests. Found by edsuuu (VI-BR-PORT `7377418`).

`crates/leonida-native-pc/src/render/pipelines.rs` (`kept_with`)

- From clancy-larp v3.1.16 (`3bac0c75`, ka1qux, GPL-3.0-or-later): a PC with 16 GB keeps as many pipelines as one with 32.

`crates/leonida-native-pc/src/render/rr/filters.rs` (`trust`)

- From the usual engine (`../apps/leonida/src/raw_reflections.rs`): what the screen shows stays in the reflections with Ray Reconstruction, and is trusted at once.

`pack/crates/leonida-native-shader/src/emit/leave.rs`, `lower.rs` (loops at their limit leave by their own end), `src/emit/by_hash/probes.rs` and `tests/light_probes.rs`
(eight cells asked in a loop)

- From Clancy 3.1.15 (`923634fc`, ka1qux, GPL-3.0-or-later), which has them from Darner (`1ac29631`, pull request 1354, and `336f2a70`, pull request 1346 by Avngr001,
  GPL-3.0-or-later); the idea of the first and the shape of such loops from larp (`6becc5fc2`, cool_fox). Here on AMD's cards alone, each with a switch.

`pack/crates/leonida-native-shader/src/emit/bitcode/opt/quad_gradients.rs` and its tests

- After this repository's own `crates/leonida-shader/src/emit/bitcode/opt/quad_gradients.rs`: a texture read behind a branch that only some pixels of a quad take is
  one at the level the whole quad asks for. Which values all lanes have alike is told by this converter's own rules.

`crates/leonida-native-pc/src/render/detile_fast.rs`, `files_tiles.rs` (`Read::lay`) (`LEONIDA_NATIVE_DETILE_FAST=0`: not)

- From recompdev/tequila (`314ca8e0`, recompdev, GPL-3.0-or-later), its `render/detile_eh.rs`, which adapts EngineHook (`dfd0ad8`, GPL-3.0-or-later): fixed-size runs and row
  bands written past the processor's caches straight into the upload memory. EngineHook credits VIctory and Leila (Darner) for the texture walk and records the
  contributions of larp, ReVIctory and VK. The switch and the comparison over these layouts, are ours.

`crates/leonida-native-pc/src/render/pipelines.rs` (`AGAIN`, `may_pass`, `put_off`)

- From clancy-larp v3.1.17 (`d89b16bb`, ka1qux, GPL-3.0-or-later): a pipeline the driver refuses for a moment is asked for again. That no draw waits meanwhile, and that what the
  driver was at for long is not asked for again, is ours.

`crates/leonida-native-pc/src/render/space/portions.rs`, `src/render/space.rs`, `src/render/views.rs` (`lasts`), `src/render/files_card.rs` (`flying`), `src/system/pieces.rs`
(`later`, `lend`, `not_lent`) and their tests; `../launcher/src-tauri/src/linux.rs` (`MESA_WAITS`)

- After Suspect 3.3.1 (DKSus17, GPL-3.0-or-later), its patches 162 to 165, 167 and 181: one of AMD's cards under Linux has only those portions of the title's memory open
  that somebody uses, and memory it has open does not go back. Found, written and measured by Michael, one of Suspect's testers, on an RX 9070. That a closed portion is opened
  by whoever asks whether it is there, that nobody keeps an address in one, and that the launcher sets Mesa's word are ours. Not tried on such a card here.

`crates/leonida-native-pc/src/render/again.rs` and the lines that ask it in `src/render/recorder.rs`, `src/render/layouts.rs` and `src/render/textures.rs`

- The idea alone, that the end of the picture makes its tables only when they change, is from the notes on `lean_post` in CNF 2.0's `settings.md`. Its source is not
  published; which volumes these are, how they are told and the code are ours.

`crates/leonida-native-pc/src/render/rays.rs` (`Stands`) and `src/render/structures.rs` (`prepare`)

- After Darner (`ae9de618`, GPL-3.0-or-later): a structure that is brought up to date finds its triangles unpacked and the driver's sizes as they were. There they lie
  in a buffer of their own and go by what the record says; that they lie behind the structure's corners and go with it, and go along with its smaller copy, is ours.
  That the driver is asked once for each number of instances is as in Tequila (`render/rays/prebuild.rs`, GPL-3.0-or-later).

`crates/leonida-native-pc/src/render/pipelines.rs` (`with_spare`)

- After Darner (`9e91b443`, GPL-3.0-or-later), which keeps 8,192 pipelines on a PC with 16 GB if 12 of them are free as it starts, and measured what it saves of waits. That it
  goes by what is free from one second to the next is as in Suspect 3.3.0 (DKSus17, GPL-3.0-or-later). The code is ours.

`crates/leonida-native-pc/src/engine/ray_gather/`, `engine/ray_rows.rs`, `render/recorder.rs` (`tables_ahead`), `render/written.rs` (`LIGHTS`),
`../crates/leonida-sooner/src/filter.rs` and `../apps/leonida/src/in_place.rs` (`PLAIN_LAMPS`) (the last two: both engines)

- From recompdev/tequila (GPL-3.0-or-later): `7f03634a` (`engine/rt_gather`), `13c014dc` (`render/rays/bvh_mem_eh.rs`, its `write_rows`), `7e6f26e9` (`render/recorder.rs`),
  `10a343f5` (`engine/tick_4dcd.rs`, its filter) and `23f19537` (`engine/masked_stores.rs`, its second loop). The walk, the rows and how long the list of lights is come from
  EngineHook 3.2.0 (`95b4ef9`, `dfd0ad8`, GPL-3.0-or-later). Where the second thread is used, and the list of lights among the buffers written in part, are ours.

`crates/leonida-native-pc/src/engine/shorter/` and `engine/early_lists.rs`

- From recompdev/tequila (GPL-3.0-or-later): `0e589b03` (`engine/tick_4da0.rs`), `273698aa` (`engine/tick_world.rs`), `aa3649cf` (`engine/tick_2628.rs`) and its
  `engine/hand_over.rs` (`6c821b9a`), which comes from MochaMishu's LarpSandwich Native (GPL-3.0-or-later). The code put into the engine's is theirs; what it is compared with before, the switches and the
  tests on the player's own program are after ours.

`crates/leonida-native-pc/src/engine/instance_blocks.rs` and `engine/held_pages.rs`

- After Xiaohu 4.2.1 (`ff46437`, GPL-3.0-or-later), its `engine/instance_batch.rs` and the sweep of its `engine/cpu_hotspots.rs`: that a thread takes places by the block, when it
  may not, and that empty places are passed over many at a time. Written anew, with tests on the player's own program.

`crates/leonida-native-pc/src/system/stays.rs`

- After recompdev/tequila (`11402730`, GPL-3.0-or-later), its `large_pages.rs`: that our own allocator gives memory back later on a PC with more than 20 GiB. The thread that does it, and
  the pool, are ours.

`crates/leonida-native-pc/src/render/before_input.rs`, its tests in `render/pace.rs`, and `limited_elsewhere` and `held_already` in `render/reflex.rs`

- From recompdev/tequila (`59c9a124`, by thefrizzynero, GPL-3.0-or-later): how ticks are moved by what pictures wait for their turn, and the simulated engine of the tests. It
  names EngineHook (`SavageCore/EngineHook`, `d20f72b`) for holding a limit at a frame's start, and EngineHook-Revamped (`Volteone/EngineHook-Revamped`, `8246067`) for not
  waiting where the card or the processor is the limit (both GPL-3.0-or-later). That it rests while the driver keeps the limit, and the clock it listens to, are ours.

`crates/leonida-native-pc/src/render/tick.rs` (`has_room_to_note`), `engine/threads.rs` (`by_cores`), `system/cores.rs` (`frames`, `prefers`), `system/threads.rs` (`is_for`) and
`engine/order.rs` (`past`)

- Eight fast cores of a thread each have room for the lighting's notes, and nobody stands in a job that waits while another can begin: the rules are Coroq's (`d4864e95`; its
  `subrender/phases/schedule.rs`, `COROQ_PHASE_FILL`, GPL-3.0-or-later). Two recording threads fewer than cores, and threads on the cores their work is for: the ideas are
  CNF's, from what 2.0 says of its settings. No code of either is in there.

`crates/leonida-native-pc/src/engine/object_room.rs` (`TASKS_POOL`), `../apps/leonida/src/crowd_room.rs` (models of 192 bytes) (both engines)

- From clancy-larp v3.1.17 (`d89b16bb`, ka1qux, GPL-3.0-or-later), its `engine/object_room.rs`: the pool and the count in the log. The larger number it gives the pool
  is not taken over; the look into the table beside it is ours.

`crates/leonida-native-pc/src/scale.rs` (`off`, `is_lit_whole`)

- After recompdev's Tequila 1.2 (`059a684e`, thefrizzynero, GPL-3.0-or-later), which names EngineHook: a player who turns the upscaler off gets every pixel drawn, and a
  picture over 4,096 pixels keeps the engine's size. Ours goes by the place where the engine asks for its size, which was there already.

`crates/leonida-native-pc/src/render/gdeflate_*.rs`, `render/gdeflate_store/`, and their part in `files.rs`, `files_card.rs` and `limit.rs`

- From recompdev's Tequila 1.2 (`9df44be1`, `9d977d1f`, `2bb22426`, thefrizzynero, GPL-3.0-or-later): textures packed for the card once and unpacked by the card itself
  through DirectStorage, with the store on the disk, what fills it and the way back to the game's files. It names EngineHook's `enginehook-cache` and
  EngineHook-Revamped's store with a cap,
  and for the loader EngineHook's queue of requests (SavageCore, `crates/enginehook-d3d12/src/storage/`) and EngineHook-Revamped's way back to the files (Volteone,
  `crates/enginehook-adapter/src/dstorage/tern.rs`), all GPL-3.0-or-later. Ours: the key by the game's archives and the mods' files, one switch for all of it, and how it goes through this
  program's own copies of textures.

`crates/leonida-native-pc`: memory of a card that is full, and frames that stand still (`render/hair_pieces.rs`; `render/target_spares.rs`; `render/ahead.rs` `fades`; `render/dlss.rs` `asks_context`;
`render/files_card.rs` `NewTextures::relieve`; `render/finished.rs` `missed`; `render/space.rs` `copy_from_card`; `render/textures.rs` `twins_memory`; `render/list_bias.rs`; `render/ray_notes.rs`; `render/card.rs` `goes_first`)

- After Tequila (github.com/recompdev/tequila, GPL-3.0-or-later). By aa-stdioh: the hair's memory in pieces, with the engine's places for it (request 157), and no memory for the notes of the console's builder of ray structures (`c7548a7a`). By recompdev: textures that lie ready (`a9528118`), the forms things fade with at the
  start (`6c6d5a74`), one pipeline for all depth biases of a shadow (`278f5bc4`, after EngineHook's `pipeline/make/depth_bias` and `console/list/depth_bias`), questions that do not wait for the picture that is recorded (`732d7337`), and the end to what a frame's budget holds back (`a1ff7433`), whose
  larger share for a while is albiiced's (request 124). By albiiced: reads of the card's memory that stream (requests 124 and 169), and depth's second textures without noughts (request 167). By freshdyn0: lost pipelines by
  their names (request 159). The tests and what fits them to this engine are ours.
- After [larpcity/larp](https://git.larpcity.xyz/larpcity/larp) (`f8f5a1e11`, by gamingwithhomie, GPL-3.0-or-later): that the files' textures leave a full card before the
  upscaler's own memory, which is the idea and the measurement of the Beer fork's author, and from which size of card on.
- After Coroq (`presentation/upscale/ngx_memory.rs`, GPL-3.0-or-later), copyright (C) 2026 the Coroq contributors: that NVIDIA's library lets another make the memory DLSS works in, by which names, and that it
  is worth the rank of what is drawn into (`render/dlss_memory.rs`). Written here, with our own books and tests.
- After Darner (`52dcea8b2`, `439db16b4`, `1fd99e040`, `f93d0f240`, by trustno1-coder, GPL-3.0-or-later): room for what Windows moved out (`render/strayed.rs` `Room`, with its steps and times),
  what its players' logs say of moving textures back (`render/files_card.rs` `fetch_back`), and the trial of what counts most (`render/stale.rs` `Keeps`). Switches that take turns are ours.

`crates/leonida-native-pc/src/render/folded.rs`, `pack/crates/leonida-native-shader/src/emit/folded_groups.rs`

- From [EngineHook](https://git.gtahub.st/SavageCore/EngineHook) 3.5.1 (GPL-3.0-or-later), by the EngineHook authors, two facts: the engine asks for 1 x 140,559 x 1 groups at the end of
  the airport's heist, and an RTX 5070 runs none of a direct dispatch from 65,536 in y on. No code taken. Theirs exchanges x and y; which program it is, the fold into z and the number put
  together again are ours.

`crates/leonida-native-pc/src/engine/card_records.rs`

- That these pools are worth a look comes from reading Ememas07's Tequila 1.2.0-rc2 (`d0396d1e`, GPL-3.0), its `engine/record32.rs`, which gives one of the 24 more places and
  names larp-more-better v0.6.3. No code is taken over, nor the larger pool: the count, and of all 24, is ours.

`crates/leonida-native-pc/src/engine/fade_in.rs`, `engine/shared_pages.rs`

- After recompdev/tequila (`6c821b9a`, recompdev, GPL-3.0-or-later), which has both from LarpSandwich Native by MochaMishu (GPL-3.0-or-later): what is streamed in close by
  fades in, and which of the engine's pictures lie in the same memory is looked up in a table of bits. The places, the numbers and the way into the comparison are theirs.

`crates/leonida-native-pc/src/system/streams.rs`

- After vodka-continued (`8ae467a1`, Sinkleberg, GPL-3.0-or-later): a stream that has reads not handed in yet is not through, whoever asks. The test follows theirs.

`crates/leonida-native-pc/src/render/space.rs`, `with_what_it_touches`

- After hustler-amd (`eb4c78d`, grumpyOrange, GPL-3.0-or-later): what lies over the end of 64 KiB stays in one block with all it was shown with. The cause and the test are theirs.

`../apps/leonida/src/gone_job.rs` and `../crates/leonida-loader/src/title_faults.rs` (`ground`, `ReadsEntry`) (both engines)

- After Ememas07's Tequila (GPL-3.0-or-later), read at `bf0796d2`. Its `engine/stale_job.rs` (`c18b7bd1`, by thefrizzynero, after Xiaohu 4.0.3 and 4.1.0, GPL-3.0-or-later): that the
  object of a job is looked at before its lock is taken, and where the worker goes on without it. Ours: an object of any program's goes on as ever, not one of the title's alone; the
  tests, which run the title's own piece of the worker from the player's copy both ways. Its `title_faults.rs` (`da659f33`, by Marc Mas, with KevinParnell), which has the places from here: that the list
  of what a character touches can also go while it is walked. Ours: the test, which runs the title's own search while the list goes.

`../crates/leonida-loader/src/title_faults.rs` (`still`) (both engines)

- From recompdev's Tequila (`39c5a145`, napfkuchen1, GPL-3.0-or-later), its `engine/wheelguard.rs`: that the last look for the ground under a wheel is the one nobody tests, and that
  the wheel then goes on as on ground that does not move. Theirs changes the title's code at that one caller; that the title's own question answers it for all who ask, and for a
  thread that has the lock already, is ours.

`crates/leonida-native-pc/src/render/ab.rs`, `ab_tests.rs`

- From recompdev's Tequila (`719cd815`, GPL-3.0-or-later), its `render/ab.rs`, which adapts EngineHook's `crates/enginehook-telemetry/src/ab.rs` (`dfd0ad8`, GPL-3.0-or-later): the
  blocks, their order, the interval and the macro. The measurements on recorded flights in the document are theirs. That it rests while a menu is there, which switches take
  turns, and the test in which each answers by chance are ours.

- From recompdev's Tequila (`eb283cfa`, GPL-3.0-or-later), its `engine/job_room.rs`, which adapts Darner (`284e2daf`, trustno1-coder, GPL-3.0-or-later): the engine's pool of jobs
  was seen full at 448 places while much was loaded, and both it and the pool of what is waited for can have four times as many. Ours: the two are lines of the list of pools in
  `crowd_room.rs` (both engines), with their part of the heap and of the log's line.
- From [EngineHook](https://git.gtahub.st/SavageCore/EngineHook) 3.5.1 (`d6218c2`, GPL-3.0-or-later), by the EngineHook authors, its `fix_part_list`, `fix_reset_order` and `fix_node_lock`: what
  goes wrong in the three places, and the bytes that put it right. Ours, `half_done.rs` and `node_step.rs` (both engines): that all places of one are changed or none, and the tests, two of
  which run the title's own function from the player's copy both ways.

- From recompdev's Tequila (`86bb1923`, BadmanMassive, GPL-3.0-or-later), after dekrom and lysergia25 of larpcity/larp: on NVIDIA's cards under Wine the ray structures of what moves keep
  their full size, in what the engine is told and in the copy. The count of crashes in `rays.rs` is dekrom's (RTX 4070, 620.85.02). Ours: the full size is written by the list
  itself.
- From recompdev's Tequila (`13c014dc`, GPL-3.0-or-later), its `render/rays/bvh_mem_eh.rs`, which adapts EngineHook (`dfd0ad8`, `create/bvh-memory`, GPL-3.0-or-later): memory for the
  engine's own ray structures is taken among all others in place of a piece of the engine's stretch (`instead_of_piece` in `rays.rs`). Not its loop over the instances.

- From recompdev's Tequila (`8b53a4ae`, MagdalenaBaie, GPL-3.0-or-later): that Windows gives a card of 8 GB less as soon as another window is in front (7.1 to 7.25 GiB and then some 6.3),
  with memory free and nothing moved out, and that the limit from before can count on meanwhile. Ours (`Front` in `limit.rs`): it is the limit that was seen in front, not a
  number of MiB, and what was moved out once counts until the game is in front again.

`pack/crates/leonida-native-shader/src/emit/bitcode/opt/sides.rs` (what two sides of a branch do alike is done once)

- After [EngineHook](https://git.gtahub.st/system/EngineHook-archive) 3.2 (`9c2af4a`, `dfd0ad8`, GPL-3.0-or-later), by the EngineHook authors: the idea and its limits, from
  `improve/arms.rs` and `improve/twins.rs` of its decompiler. That one works on a tree of statements and ours on blocks and joins: no code is taken.

`../crates/leonida-gpu/src/pipeline/unanswered.rs`, `../apps/leonida/src/warm.rs` and `first_start.rs`

- After Coroq (v1.6.0, `e4a1d5b`, its `PrepRestarts.cs` and `pipeline/offline.rs`, GPL-3.0-or-later): a preparation goes on as long as it gets further, and
  leaves what a lost card did not make to another process. Written here in these files' words, with the tests.
