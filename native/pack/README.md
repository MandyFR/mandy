# Making `render.pack` on the player's PC

`render.pack` holds the finished PC programs, which are content of the game, so nobody is given it: each PC makes its own from the game files its owner
has. `render.pipelines` holds the engine's pipelines: the programs' hashes and the states they draw with. `leonida.exe` carries one. This is about the pack; what was measured is marked so, on the ready pair of 2026-12-23.

## `render.pack`

Little endian. `LNPACK02`, number of programs (u32), nought (u32). For each program 56 bytes, by rising (hash, stage, form):

| at | what |
|---|---|
| 0 | hash, u64 |
| 8 | stage, u8: 0 pixel with the quad mask, 1 vertex, 2 pixel, 3 compute, 4 mesh |
| 9 | form, u8 |
| 10 | nought, u16 |
| 12 | length of the code, u32 |
| 16 | place in the file, u64: binding data, then the code directly behind it |
| 24 | 24 bytes that mark what it was made from; the reader does not look at them |
| 48 | length of the binding data, u32 |
| 52 | nought, u32 |

* **Hash**: the first 8 bytes, read big endian, of the BLAKE3 of the whole console container as the engine passes it (`created::hash`). an earlier port's
  `created-shaders.bin` and the names in `shaders/replace` use the same one. So a container out of `shaders.rpf` must be the same bytes, header
  and all, as the one the engine hands over.
* **Form**: 0 the program as it is, 2 one half of a joined pair (below): its code alone, without binding data; what it binds stands with form 0. 3 a plain form of a program that some drivers refuse as it is (below), also its code alone. 1, 16, 32, 48, 64 and 128 are in the ready file too (144 programs); the
  reader skips them, so they need not be made.
* **Code**: a DXIL container, shader model 6.6, with its digest set.

Measured, form 0: 1,172 vertex, 6,701 mesh, 8,546 pixel, 8,548 with the quad mask, 2,682 compute. Form 2: 66 mesh, 69 pixel, 69 with the quad mask.

## `render.pipelines`

`LNPSOS01`, then records behind their length: the format of an earlier port's `created-pipelines.bin` (`created.rs` has it in full). Measured: 99,168
pipelines, which name 19,104 programs; 3 of those are not in the ready pack.

## The binding data

`VSH5`, written out in `bindings.rs`. It is a later form of the entry of an earlier port's own shader cache (`VSH2`, `leonida-native-gpu/src/shader_cache.rs`):
the same lists in the same order and the same numbers for the sources. The tool that made the pack descends from an earlier port's converter. What it has more:
constants (`b128..`, `rooted` with an earlier port), raw buffers (`t128..`), views and samplers in descriptor tables of space 2, the number of views that share
a table, two words behind, and a keyed digest of 32 bytes. The reader does not check the digest: we write noughts.

## The contract of a program

| register | what | an earlier port's converter |
|---|---|---|
| `b0, space0` | up to 64 words | the same |
| `s<n>, space0` | static samplers | the same |
| `b`, `t`, `u<root parameter>, space1` | the engine's root views | the same |
| `b128.., space1` | constants at an entry of a table | the same, by `with_rooted`; its `WHOLE_LIST` entry has no counterpart here |
| `t128.., space1` | raw buffers at an entry of a table | the same, by `with_tables` |
| `t`, `u`, `s, space2` | views and samplers in tables | the same, by `with_tables` |
| `t248..251, space1` | structures for rays | the same |
| `u248..251`, `u254, space1` | places in the pool, and the pool | the same |
| `t252`, `t253`, `t255, space1` | the tables' words, shifts, strides | the same |
| view heap | slots 0 .. 606,781 the engine's, 606,782 nothing, 606,783 the arena, raw | the same, with both limits set to fit |

A table's word is a slot, or with bit 31 a short address divided by 16: the same in both. With the flag at 1
the word also holds the view's shift, in bits 28 and 29, and nobody reads `t253` for it: an earlier port's programs ask for that where they read such words. Our
programs written by hand have flag 0.

## What stands in the root signature

After the planner of an earlier port by an earlier port (`leonida-native-shader`, `emit/abi.rs`; what may be bound so is in `emit/lower/tables.rs`):

* **Who may**: a view, raw buffer, sampler or constant at a fixed place of a table, or of the sampler heap, that the program uses in one way only.
* **Who first**: the most uses for each root word. A use counts eight times as much for each loop around it, and by its kind and stage.
* **How much**: 64 root words for a compute program, 36 for a pixel program, 28 for a vertex or mesh program.
* **As what**: a raw buffer read only at offsets the code fixes is bound by its address (`t128..`); one read elsewhere is in a table, whose view bounds
  it. Views for which no table of their own is left share one. Samplers come last.
* **The rest** is looked up in the heap, as before.

An earlier port's own renderer does not ask for any of this.

What `bindings.rs` of `crates/leonida-native-pack` bridges:

1. **Words with the same number and another meaning.** `0x10b` is the raw views' shifts here and the reflections' frame with an earlier port. How far a root view
   begins early (`0x103`) is nought here: the renderer binds the very address. `0x105..0x108` (which structure) becomes the structure's row. an earlier port's own
   effects (`0x10b..0x10f`: reflections, glass, screen effects) are nought, which is the game's own way.
2. **`EVERY_ENTRY`**: an earlier port's hand-written programs take all entries of a table as slots. The reader wants them named: they are those the game's
   program says it uses.
3. **Counters at `u252`**: only for an earlier port's log. The lines that count are left out when our HLSL is compiled for the pack.
4. **Memory by address (`t254`, `u253`)**: not served here. Only the translations of ray programs ask for it, and for all 52 of those there is one of
   ours, which binds what its code declares and nothing else.
   For a card that traces no rays (`nvidia-32-without-rays`) each of ours that traces, 64 of them, is compiled once more with `no_rays.hlsli` in front:
   every ray misses, no structure is bound, and the rest of what the program does stays. For AMD's cards, and since version 6 for Intel's under Windows
   (`intel-32`), each is compiled with `sound_rays.hlsli` in front: a ray that comes from or goes to infinity, or goes nowhere, meets nothing and never
   reaches the card, for Radeon cards were lost at times where the title traces such rays (`LEONIDA_NATIVE_SHADER_RAY_SOUND=0`: as it is for the others).
   Intel's builds have fast floats, so there the file looks at the ends of a ray too. The packs of all other kinds have the 64 as they were, byte for byte.
   For AMD's cards all of ours are compiled without the `fast` flag as well (`-Gis`), as in the usual engine
   (`LEONIDA_NATIVE_SHADER_EXACT_REPLACEMENTS=0`: as they are for the others).
   On AMD's cards, but not on a Mac's, the program of the sun's shadows from its maps is the translation too (`LEONIDA_NATIVE_SHADER_SUN_TRANSLATED=0`: ours).
   In `amd-64-later` one program of the fog is the translation in place of ours (`LEONIDA_NATIVE_SHADER_FOG_TRANSLATED=0`: ours).
   For NVIDIA's cards alone the march through the fog is ours for seventeen of its 32 kinds of tile (`LEONIDA_NATIVE_SHADER_FOG_BURSTS=0`: the translations).
   Of the 28 that count in the game's buffers of a format 21 did so by raw atomics; for Intel's cards under Windows each is compiled with `TYPED_COUNTS`
   too, which counts through the typed view (`heap_atomics.hlsli`): with every ray, with sound rays alone and without rays
   (`LEONIDA_NATIVE_SHADER_TYPED_COUNTS=0`: as they are for the others, and the translations too).
5. **Which signature elements share a row**: the validator wants those of one register in the order of the elements, and one interpolation mode for all.
   95 and 6 programs of an earlier port's converter had it otherwise.

## Joined pairs

A mesh program of the PC hands on 32 rows and 32 KB at most. Fifty of the game's hand on more. Their form 0 hands on the position alone. For the pixel
programs behind them both halves are made with what the pixel program reads: a value nobody reads is left out, any other goes as far as its last
component that is read (`leonida-native-shader`, `emit/handed.rs`).

* **Which belong together** needs no list of pipelines: the pixel program declares the very values its mesh program hands on. Measured: that finds
  all 85 pairs the 99,168 pipelines have, with 69 pixel programs and 116 forms where the pipelines need 66. So a first start makes the whole pack.
* **Their keys**: the ready pack's stand in a list (`joined.rs`). What they are a digest of could not be made out, so a pack made here numbers its
  forms: key `n` of a mesh program is its hash xor the first eight bytes, little endian, of the BLAKE3 of `n` as a word, from 0 on without a gap.
  The renderer looks for both.

## Packed pairs

`make-pack --packed <the game's folder> <render.packed.pack>` makes a file of the same kind with form 4 alone, for NVIDIA's cards: the mesh programs that hand on
16-bit values two to a dword of the console's, and the pixel programs that take the very values one of those hands on, each with and without the quad mask
(`leonida-native-shader`, `emit/packed.rs`). A parameter that holds whole rows of 16-bit values and nothing else is one element of whole numbers there, a component
a dword, called by a digest of what is in it. Each program stands with its binding data, which the renderer compares with the usual form's.
Ours have none, and none is made of a mesh program that hands on too much in this form too.

## Several lanes in a thread

`make-pack --woven <the game's folder> <render.woven.pack>` makes a file of the same kind with form 5 alone, for NVIDIA's cards: the mesh programs of the list
`LANES` (`leonida-native-pack`, `lib.rs`) with two or four of the console's lanes in each thread (`leonida-native-shader`, `emit/bitcode/weave.rs`). Each stands with its
binding data, which the renderer compares with the usual form's. It takes a few seconds.

## Programs written by hand

Measured: 68 programs of the ready pack were compiled from HLSL (they alone have no `STAT` part): 65 compute, 3 pixel. For all 65 compute programs
the source is ours, in `shaders/replace`. The 3 pixel programs (`64ea0f3428db6a24`, `43e24028d4a1faef`, `43fc2af1f70920f1`) have no source here: ours have to
come from the converter. `shaders/replace` has 28 more, which the ready pack has converted. All 93 are programs of the ready pack.
Our HLSL has no content of the game in it, so its compiled form may be handed out with the port; the player's PC needs no HLSL compiler.

## How it is made

`crates/leonida-native-pack`, called by the first start (NOTICE.md) or by itself:
`make-pack <the game's folder> <render.pack> [--check] [--against <a pack>] [--before <a pack> --since <its number>]`. With `--raw` it makes `render.raw.pack` alone: the raw forms of five programs
of the reflections and twenty-one of the light for Ray Reconstruction (PC_RENDER.md), in a file of the same kind and under the same hashes.

Programs that are in none of the game's files, because a mod brings them, come one start later: the renderer writes down each it was asked for and does
not have (`render/met.rs`, `programs-wanted.bin` in the cache), and what is drawn or computed with it is left out in that session. The next start takes
them over into `render.more.bin` beside the packs and converts them within seconds into `render.more.pack`, which the renderer opens behind the other
(`Pack::with_more`): where both have a program, the game's own counts. One that cannot be converted is named in that start's log and stays out.

1. Every container out of the game's files (`leonida-native-archive`).
2. Each through `leonida-native-shader` with the renderer's heap (`set_view_heap_limit(999_999)`, `set_view_title_limit(606_782)`), constants at root views, no
   lists behind root views; a pixel program once more with the quad mask. Where `shaders/replace` has the program, our compiled code with the bindings of
   the translation.
3. Written as `VSH5`; then the joined pairs.
4. A program that fails is left out, and counted by its reason in what is printed at the end; the rest goes on. Only a fault of the disk ends it.

What is made stays in the step's folder with a row for each program and a digest, so a stopped start goes on behind the last whole program.

**A pack goes on from the one before it.** Who had a pack keeps every program that `CHANGED` (`crates/leonida-native-pack/src/lib.rs`) does not name for a
number since, so a program that comes out otherwise and is not named there stays the old one, for good. A test of that crate (`tests/released.rs`) holds
the converter's source, without comments and tests, against that of the last release, which it has from git (the newest `v` tag; on the release's own
commit the one before): it fails, with their numbers, for programs that a table of the converter names by number and holds otherwise, or of which ours was
taken away, and that are not named. It translates nothing, for it has no program of the game. Which programs a change of the converter's code alters it
cannot tell: whoever changes it holds two packs against each other for each kind of card, and says so in `kept/looked_at.txt`, as the test tells. For which
kinds of card something is switched on or off, or some made-up programs come out otherwise, the test says. A changed text of ours (`shaders/replace`) needs
another number of the packs and no name. Nothing has to be done at a release. Where git does not have the last release (a copy without git, a clone without
tags) it says that it could not look, and does not fail.

Which programs, and on which kinds of card, the packs' number makes anew so far for who has the last release's:
`cargo test -p leonida-native-pack --test released what_the_number -- --ignored`, in `native`.

The converter makes different programs for NVIDIA, AMD and others and for the most lanes of a wave, so a pack is for one kind of card
(`nvidia-32`, `amd-64-rdna2`, `amd-64-rdna3`, `amd-64-later`, `intel-32`, `other-32`), and is made again when another is put in. A card without barycentrics has
`-without-barycentrics` behind that, one that traces no rays `-without-rays`.

## AMD's cards (`amd-64-rdna2`, `amd-64-later`)

With the packs named `amd-64` RX 6000 cards were lost within the first minutes, at addresses that belong to the heaps for views and hold nothing. AMD's compiler may
work out the address of a view from the number of a lane that does not run, and does so before the number is bounded. Since there are two words
for AMD's cards (`emit::set_radeon`, all of it an earlier port's, see `NOTICE.md`), which has every pack for one made again:

* a pixel program reads a place that is the same for all its lanes of the first one, and bounds it after that (`views_of_the_first_lane`). It is the
  last thing done to a program, because the clean-up before it takes such reads away as needless;
* since version 6 a place that the program itself keeps within 16 bits is cut to them again between that read and that bound: on an RX 9070 XT it is said to
  come back with bits above them, the bound then opened the heap's last view, and painted weapons were grey. Three programs;
* no lane asks its quad whether it goes on past a kill: on RX 6000 cards killed lanes leave there, on later ones all go on, and what the killed ones
  write is thrown away;
* what the threads of a group hand each other through a view behind a barrier is coherent for the whole card;
* `3e28ebd6128bd351` says of its places that they differ between lanes, on RX 6000 cards; and since version 3.1 of the packs,
  which AMD's cards alone have, `3e7c51f5a390d0f0` too, the light around, in which an RX 6800 XT was lost (`LEONIDA_NATIVE_SHADER_LIGHT_APART=0`: as before).
  Every clean-up leaves that word where it stands, also at places the code shows to be one: one of them (`fold_uniform_wave_reads`) took it from four of the first one's nine;
* since version 3.1 64-bit whole numbers are compared by their dwords, on all of them: AMD's compiler gets the order wrong where both sides have a dword
  alike (`LEONIDA_NATIVE_SHADER_DWORD_COMPARES=0`: as before);
* since version 5 a compute program that goes on with a descriptor of either side of a branch lets each lane go its own way there, and the handle says that
  it differs between them. Before, the whole wave took the branch: AMD's compiler crashed on that form, and RX 7000 and RX 9000 cards were lost
  on the way into the world (`LEONIDA_NATIVE_SHADER_SPLIT_JOINS=0`: as before). 691 of the 2,682 compute programs are others for it, and nothing else.

In `amd-64-later` the program of the fog that is the translation there alone (step 4 above) is made without the fast floats (`FOG` in `leonida-native-pack`),
byte for byte as with `LEONIDA_NATIVE_FAST_FP=0`: no `fast` flag, and the console's rules for a maximum, a median, a sine, a product with nought and a number
of 16 bits (`LEONIDA_NATIVE_SHADER_FOG_EXACT=0`: as every other translation). The usual engine gives that flag to NVIDIA's cards alone.
Since version 6 the same goes for `90f66a7ce8cd6085`, the fog's tiles of class 7, which rain alone is said to ask for (`RAIN`). `c7feccae4e01e454`, the last of
the same 32 programs, stays as it is: with exact floats RX 9000 cards are said to have stopped in it. Neither was seen here.
There 22 compute programs, whose lanes never meet, ask for waves of 64 lanes since version 6 (`WHOLE_WAVE_PROGRAMS` of `emit/mod.rs`;
`LEONIDA_NATIVE_SHADER_WHOLE_WAVES=0`: as before), as in the classic renderer.

On NVIDIA's cards 25 programs behind the traced reflections keep the console's rule that 0 times anything is 0 whole since version 7
(`emit::whole_products`; `LEONIDA_NATIVE_SHADER_ENDLESS_LIGHT=0`: as every other program). They weigh a ray's light by `1 / (1 + s * its brightness)`. For
endless light that is 0, and on the console the ray is left out. The clean-up of these cards' programs takes what a picture holds for finite and kept the
rule at the light alone, so such a ray gave no number, which these programs then blend over neighbours and frames. They are 14 % longer in all. Six of
them ran in four places on an RTX 3090; by what they cost there that is 0.049 ms of a frame in the rain, a sum over the lengths. What the driver loses
beside it is not measured: nothing that such a product is made of has the `fast` flag any more, and 5,214 of the 5,774 operations that had it are without
it now. Where the weight meets the light directly the programs of other cards have the whole rule; all of theirs are as they were.

Which kind a card is goes by its number (`leonida_native_pack::is_rdna2`, and `Radeon::of` in the renderer's `card.rs`). NVIDIA's programs are the same as before, byte for byte.

**RX 7000 cards (`amd-64-rdna3`)** have the programs of the later ones, but for six pixel programs that ask once, as they begin, whether a lane is a helper, and
not in each round of the loops that take their lanes apart (`emit/mod.rs`, `HELPERS`): AMD's driver hung in them. And one program of the fog is ours
there, where the later ones have the translation (`ours.rs`, `TRANSLATED_LATER`). Under Wine they are `amd-64-later`.
Since version 6 seven pixel programs, scenery that fades from one level of detail to the next, stand in it in a second form too (`BY_DEPTH`), and since 8.7 two more: it gives the pixels
it leaves out a depth of 0 and does not `discard` them, over which such cards were reported to stop for good. The renderer takes that form behind a mesh program
where the pipeline allows it (`render/by_depth.rs` of `leonida-native-pc`). No other pack has it.

## Intel's cards (`intel-32`)

With Intel's own driver, so not under Wine, where they are `other-32` as before. Three things its compiler wants otherwise (`emit::set_intel`), each of which the
classic renderer does too:

* no lane asks its quad whether it goes on past a kill: the compiler read a null pointer over that form. The killed ones leave there; all go on in the programs
  that read their quad behind a kill, which glass does to add up its light;
* bytes that a `v_perm_b32` puts together from several distances are taken one by one: of a byte swap in shifts and masks it made a wrong one;
* a fence of the group's memory goes before each access to it where a console wave is one of the host's: it moved reads ahead of writes.

Since version 6 the lanes of a wave that add to one counter do it once between them, in the program that sorts the rays of the indirect light by their ways
(`emit/lower/joined_adds.rs`; `LEONIDA_NATIVE_SHADER_JOINED_ADDITIONS=0`: as before).

**What is made again by these two.** Compared program by program with the packs of the version before (all of them seen by the Windows SDK's validator): of 38,088
programs 19,878 are others on Intel's cards (4,818 pixel programs, each with its quad mask, 8,627 mesh, 994 vertex, 349 compute, 272 halves of pairs), and of the list's
99,323 pipelines 42,641 are the driver's to make again. On RX 7000 cards 5 pixel programs with their quad masks (of the six named, `c10e7d95d8266d2a` comes out as it
was) and 28 pipelines. There the whole pack is made once more, for its kind has another name. `nvidia-32`, `amd-64-rdna2`, `amd-64-later` and `other-32` are the
same byte for byte, and their players make nothing again. `PACK_IS` stayed as it was.

## A Mac's cards (`amd-32-later-mac`)

There the port runs under Wine, and D3DMetal makes Metal's programs of ours. The card says it is AMD's, with waves of 32. Its packs have a word of their own
(`Card::mac`, `emit::set_host_mac`), for five things are done to them alone; every other card's programs are what they were, byte for byte:

* **every value of an export is made before its first store.** Metal's converter makes one write of an element's channels, where the first of them is
  stored. What is worked out between two of those stores is used there before it is made, and with enough values at once Apple's compiler dies of it;
  D3DMetal then says the pipeline is made, and draws nothing with it. Measured on 248 mesh pipelines (one in 40): 104 such deaths before, none after;
* **the `HASH` part is the program's MD5.** D3DMetal finds what it compiled before by that part and the program's length. With nought there, two programs
  of one length are one to it, and the second is drawn with the first's code: some 4,000 of a pack's 20,800 programs could be taken for another;
* **a writable image is asked for the size of its level 0** (`only_level`). It has no other, and HLSL's compiler leaves the level out; D3DMetal says nought by nought
  to that. 28 compute programs are other for it, and with them the edges of tiles went out of the sun's shadows;
* **a mesh program's values stand in the order that takes the least room** (`handed::for_metal`), where it would hand on too much otherwise. Metal takes 32 KiB as
  D3D12 does, but lays each value at a multiple of its own size, in the order they are declared in: one of four components behind one of three leaves a gap. A pixel
  program behind a mesh program finds its values by their names, so none of those is other for it. 449 of the 8,765 mesh programs and 75 of the 137 joined forms are too
  much for Metal as they stand; in that order all but 72 fit, no joined form among them;
* **clip distances that never clip are not handed on** (`clip::reach`) by a mesh program that is too much in every order. Many hand on four of which one counts, the others
  constants of nought or more in every lane; Metal lays out 16 bytes for having any, and four for each. 5 more programs fit without them. D3D12 wants what a pixel program names to be
  handed on whole, so there a pixel program does not name the distances it does not read (`clip::leave_unread`): 3,612 name none any more, and not one of the game's reads any.

The 67 that are left are not made there: D3DMetal says they are, and a list that draws with such a one may never come to an end (`leonida-native-pc`, `render/values.rs`). What they
would draw is missing. All of this was found by WinMac first (`docs/macos.md`).

## Cards without barycentrics (`intel-32-without-barycentrics`)

Intel's Arc A series has no `SV_Barycentrics`, and nothing that reads a parameter at the three corners of a triangle. Direct3D refuses every program that asks for
either, and what it draws is missing. It goes by what the card says, not by its maker: a B580 has them. The game never needs them. A pixel program of the console's
starts with its weights in registers, and where a program asks for them here it is the translation's doing. Of the 12,067 pixel programs 340 do on an Intel card.
337 of those are made once more for a card without (`emit::without_barycentrics`); all that ask for none are the same for both:

* 207 weigh a parameter by hand from its corners. The title uses the registers of its weights again, so another number meets the weight where branches join or
  where some lanes write, and the weight was taken for a reckoned one. It is the card's own, and the rasterizer interpolates that parameter as every other. That no
  read gets the other number was shown for each;
* 130 carry what is left of a weight in a register that a path does not write, and nothing ever looks at it. It is zero there.

They are listed (`emit/by_hash/no_weights.rs`). A program that asks and is not in that list is not made, for nobody knows what it would draw: three of today's, which
let light through see-through surfaces and may show such a leftover, and whatever another version of the game brings. What is left out stands with its reason in the
list of missing programs. 35 of the 337 also ask for 64-bit atomics on images, which an Arc A750 has not either: it goes on refusing those. The other 302 no longer ask
for anything such a card is known to lack. Nobody has seen what the 337 draw this way, on any card.

`LEONIDA_NATIVE_BARYCENTRICS=0` gives any card these programs, to compare the picture. The programs of cards with barycentrics are the same as without all this. A card
without them goes on from the usual pack of its maker (`intel-32`) if it has one: what the card would refuse is made anew (`Card::refuses`), and all else is taken. Should
its driver begin to say yes, all of its pack is made again.

## Constants at rows the driver does not know (NVIDIA, version 4)

NVIDIA's driver returns stale values for some constants that a pixel program of a mesh-shader pipeline reads from a root constant buffer at a row the
code names (`leonida-native-shader`, `emit/shader.rs`, `USER_ZERO`): clothes in the colours of others, or changing them several times a second. The words
of `b0` have been read at the row plus a nought the renderer hands in since long; from version 4 on `b128..` are too, in the pixel programs that may
stand behind a mesh program. Those are found as the joined pairs are: by the values they take.

Measured on the list of 104,000 pipelines: the rule finds the pixel program of every one of its 35,580 mesh pipelines that has one. With the change in every
program that draws, 77,753 pipelines would have been the driver's to make again; so it is 19,520.

**The mesh programs too (version 6).** The mesh program of such a pipeline reads its tables' constants in the same way, and nobody has shown that the
driver gets those right. 984 of the 8,765 have any; they read them at the row plus the nought too, which their user data has already, so what they bind
stays the same. Their code grows by 24 bytes on average. Every other program comes out byte for byte as it was, and of the list's 99,323 pipelines 5,656
are the driver's to make again. That a mesh program had a stale value is a guess: clothes stretched into large black shapes would look like that.
`LEONIDA_NATIVE_SHADER_MESH_ROWS=0` leaves the rows as the code names them.

What is left as it was: pipelines of vertex programs, 53,789 of which have constants in a root constant buffer in their vertex program (873 programs) and
another 2,108 in their pixel program alone. No wrong value was seen there. Compute programs neither. No program of the game reads a root constant view of
the engine's own (`b<n>, space1` below 128).

**A wait in a loop (version 4 too).** A group of 64 is one wave on the console and two of 32 here; the halves tell each other what they need through
group memory, with a wait of the whole group. Such a wait must not stand in a loop that lanes leave one after the other: those that left wait at the
next one behind the loop, and each half reads what the other put down for something else. `1f1fbd86759b3da2`, which looks for the tiles projected
decals lie in, had it in the loops that take one vertex buffer a round: where two meshes met in a tile, the tile lost its decals (squares of 8 x 8
pixels without blood or stains). `own_turns` in the converter finds these loops, and each half asks its own lanes; no other program of the game has
one. Nothing of it applies to Classic, which runs that program by hand.

**Reads outside a group's memory (version 4 too).** The console leaves a part of a program out when no lane has work there. Here the lanes without
work walk through it with the others, for they have to come to the waits behind it, and at a read of group memory their address is whatever their
register last held. What they read is thrown away, but where they read it is outside the group's memory, and what a card does then is not laid down
anywhere. The converter's own list (`by_hash/idle_lds_reads.rs`) sends such lanes to the first word instead; `IDLE_READS` in `leonida-native-pack` has the 26
programs that were missing there. One of them, the hair's shadows with "Ray-traced local shadows" raised, is where a card stopped for good. That this
read was the cause has not been shown.

**One answer for both halves (version 5).** The console loads a number once for its wave of 64. Here each half loads it for itself, and if somebody
writes that memory in between, the two halves have two numbers. Where a branch asks for the number and the halves wait for each other behind it, one of
them then waits for good, and the card with it. The shadow mask builders are such programs: they walk the list of lights, which the game's processor
writes, into one of two places by turns. `emit::with_agreed_branches` has the lower half's answer count for both at these branches, for one exchange
more at each (7 to 10 a program); `AGREED` in `leonida-native-pack` names the five builders. Cards with one wave of 64 do not cut a group in two and have
nothing of this. In the records of lost NVIDIA cards one of the five is by far the most frequent, but that the list was written just then has not been
shown.

**The light grid at sizes that are no multiple of 32 (version 5 for NVIDIA, 4 for the others).** The renderer asks a grid of tiles of 32 by 32 pixels which
lights reach glass and other see-through things. The outline of a light was placed by the picture's true size, and a tile's edges by the count of whole
tiles, so the two were apart by up to a tile toward the right and lower edge: at 1704 by 960 (2560 by 1440 with DLSS Quality) by three quarters of one
in width. A light missing from a tile it reaches is a dark triangle there. The edges go by the true size now (`by_hash/code.rs`, "Light grid").

**What a new version costs.** `make` takes the pack of the version before (`--before`), and only what has changed is converted. Version 4 of the last
release was for NVIDIA's cards alone; the next one (5 there, 4 elsewhere) changes some sixty programs for everybody.

## The level of a texture behind a branch (NVIDIA, version 7)

A read that names no level takes it from how its coordinates change across the four pixels of a quad. The console's texture unit has the coordinates of all
four from their registers, whichever of them took the branch. An NVIDIA card has the changes only where all four are at the read; else they are nought, and
it reads the finest level: the layers of a road glitter as white grain under headlights at night, along every edge of such a branch.

So a pixel program for NVIDIA's cards reads there by gradients (`leonida-native-shader`, `emit/bitcode/opt/quad_gradients.rs`). Where the card has changes of
its own they are used, and nothing moves. Where it has none they come from the nearest block above that the whole quad runs. A read whose coordinates come
from no such change stays as it is. `LEONIDA_NATIVE_LAYER_GRADIENTS=0` leaves all of them to the card. The programs for every other card are the same byte for
byte.

Half of these reads are at a coordinate that comes from above as it is. What the block above takes of it, one pixel's less another's, is the number the card has for it where the quad is
whole: so there is no choice between the two (`LEONIDA_NATIVE_SHADER_CHANGES_ONCE`). Reads at one place in one block choose once, and a value whose changes were taken further up is not
asked for again, which spares three reads across the quad each time.

Behind a pack of number 6 or before every pixel program that asks a quad for a level is made again, for only the translation says which ones change.

On NVIDIA's cards the renderer has a shorter program of its own in the place of some of the pack's (`leonida-native-pc`, `src/render/shorter/list.rs`), and no mend
made here reaches those. Of the three this one changes, `3711fdad456538a1` had the fault in its short text as well and reads by gradients there now.
`c9443dc523f51e29` did so from the start, but by `ddx_coarse` above its branches: that is the same number, but the card's compiler may work it out where it is
used, and behind the branch it is nought again. Both read what their neighbours have now, as the pack's own do. `e819d0b31c213166` has its read behind a branch
that all four pixels of a quad take together, for they ask their neighbours first. So that the next mend is not forgotten there, those that are made in whatever
program has the fault stand in `general_mends.rs`, and a test of the renderer's asks each of the shorter programs for a word about each of them. Where a program
gives a reason in the place of its name for it, the reason is the word of whoever read the source: the test sees only that one is needed.

## The clean-up on the other cards

NVIDIA's programs get a clean-up of their own behind the usual one (`emit::set_lean`, `opt/lean.rs`). Every other card's but a Mac's get parts of it (`emit::set_lean_parts`,
`opt/lean/parts.rs`), each with a switch: `LEONIDA_NATIVE_SHADER_LEAN_` and the word below, `0` off, `1` on. AMD's had them first; no part asks for an AMD card.
A Mac's card says it is a Radeon and gets none of these parts, nor what the next section says: Apple's compiler reads its programs, and an M4 Max drew no faster with them (`is_a_radeon` in
`lib.rs`). It gets the whole clean-up of NVIDIA's instead, without the rest that comes with that there (`emit::set_tidy`): 4 to 5 % more frames a second (`docs/macos.md`), and a pack that is
15 % smaller.

| Part | What it does | Instructions, `amd-64-later` |
| --- | --- | --- |
| `BOUNDS` | reads of one raw view share the bound of their addresses, and sums that cannot wrap are not asked whether they did | -2.5 % |
| `VALUES` | whole numbers, tests, selects and blocks are folded, made once, simplified | -5.4 % |
| `GUARDS` | a select whose every reader wants one side is that side | -0.1 % |
| `READS` | reads of one place are made once, reads of neighbours together; a constant buffer's row is read once | -0.5 % (reads of constants in compute programs -15 %) |
| `WAVES` | votes, counts of lanes and first-lane reads in their shortest form | -0.6 % |
| all of them | | -7.8 %, selects -20 %, bytes -4.9 % |

Each part is exact: no float is folded, joined or reordered on the word of the `fast` flag. Off, and why:

* `REPEATED_TESTS` (-0.4 %): two branches in a row on one condition become one. That takes away the place between them where the lanes come together, and programs whose lanes
  hand each other things through the group's memory may count on it.
* The rule that 0 times anything is 0 (`LEONIDA_NATIVE_CLASS_CONE=1`, -4.1 %): what a program computes is followed through all of it, but what it reads from memory is taken
  for finite, and nothing makes it so.
* What the other cards' clean-up does besides is named with its reason at the top of `opt/lean/parts.rs`.
* Every view keeps its bound, in the lists of the tables as in the title's heap: RX 7000 cards were lost at reads past the heap's end (`emit/shader.rs`, `VIEW_LIMIT`).

What `emit::set_radeon` and `emit::set_intel` ask for stays behind every part: a handle that says its place differs between the lanes goes on saying so, a view that differs and one
that does not keep a place each, no branch is on a negated condition, a byte is taken alone, and a fence before a group's memory stays where it is. The tests of
`opt/lean/waves_tests.rs` run random programs as waves of 32 and of 64 lanes, and each lane stores what it did. Neither a Radeon nor an Arc was at hand: what it is worth in a frame is
not known.

## What is done once

What the console did twice because it had to, a program can do once (`emit/bitcode/opt/sides.rs`, and what is named below):

* **In front of a branch** (`LEONIDA_NATIVE_SHADER_ONCE_AHEAD`): a read both sides make at one place, with what its place is worked out from. No lane reads what it did not read before.
  Only for a branch the lanes may take differently: those of one side waited while the others read, and then read the same. A view comes along only where both sides open it alike.
* **Behind it** (`LEONIDA_NATIVE_SHADER_ONCE_BEHIND`): what both sides end with alike, of operands that may differ and are joined. Only where that makes fewer instructions, the joins among
  them, or spares a read at the price of a few joins.
* **In front of the rounds** of a mesh program (`LEONIDA_NATIVE_SHADER_ONCE_FOR_ROUNDS`; NVIDIA alone, for only there 128 threads are 32 that go round four times): which instance and which
  part of the mesh the group draws, how many vertices that has and where they lie. Each of these reads waits for the one before, and each round made all of them again. Nothing in such a
  program writes to memory. It goes in front only where the group's first thread comes to it for certain, so no group reads what it did not read before. A branch the whole group takes
  alike goes with both of its sides; where one of them does something of each vertex' own, the same is asked in front of the rounds too, and what the sides read for the group is read there.
  And where a group may have no vertex at all, what one with some reads stands in front behind that question.
* **The question whether a thread of a mesh program has a vertex** (`LEONIDA_NATIVE_SHADER_OUTPUTS_ONCE`): the console's programs ask it to make the vertex, go on to the triangles, and ask it
  again to hand the vertex on. In between some thirty numbers wait in registers, halves of them packed in pairs, joined with noughts for the threads that have none. What is handed on goes to
  where it is made: outputs may come in any order. That the two questions are one shows once the one between them (is the count nought, or more than a group may have?) is answered by how
  small and how large a field of seven bits and one more can be.
* **Bits of a word** (`LEONIDA_NATIVE_SHADER_FIELDS_ONCE`, `opt/lean/fields.rs`): a triangle's corners come out of memory in seven bits each, are laid out in ten for the console's export, and
  are read out of that again; halves are packed in pairs and unpacked. Each is one shift and one mask of the word that was read.
* **A row of a table** (`LEONIDA_NATIVE_SHADER_ROWS_ONCE`, `opt/lean/tables.rs`): the console loads a material's eight colours into registers and has an instruction that takes one by its
  number. Here that was eight reads, and seven questions for each part of the colour. The place of the one that is wanted is worked out as the places of the eight were.
  Not on AMD's cards, which read at one place for all lanes at little cost and at a place of each lane's own at more.
* **A killed pixel's numbers** (`LEONIDA_NATIVE_SHADER_KILLS_FORGOTTEN`, `opt/lean/killed.rs`) are not made at all: the console takes its lane out of the mask, so each register written
  behind that keeps what it held, and here each of them was a choice. A killed pixel writes no target and no depth. Only what its quad asks for, what goes to memory, what the program's way
  and the place of a read hang on stays as it was. And what kills a pixel is said once, not again in front of each target.
* **A fraction** (`LEONIDA_NATIVE_SHADER_FRACTIONS_PLAIN`, `opt/lean/fractions.rs`) is not compared with one where the number cannot be below nought: only there can a card give one, which
  the console never does. The noise the game makes of a pixel's place takes two at a time.

## What an AMD compiler has no register for

It puts that into memory of each lane's own, and a program that works out of it is many times slower once the card is full. Two things in the programs asked for much of it,
and are otherwise on AMD's cards (`emit::set_less_scratch`; no other card's programs change):

* **Loops that leave by their own end** (`emit/leave.rs`; `LEONIDA_NATIVE_SHADER_LOOPS_LEAVE=0`: as before). Each loop is held to a number of rounds. A lane that got there returned
  from the program out of the middle of the loop, and the compiler kept the values of the whole program for that way out. In a compute program it takes the loop's own way out now, and
  the loops around end with it. Below the limit nothing is different. At the limit what comes after the loop runs, with what the lane has by then.
* **Eight cells in a loop** (`by_hash/probes.rs`; `LEONIDA_NATIVE_SHADER_PROBE_LOOP=0`: as before). The program that places the light probes (`39f0e9aeb156a61c`) asks in two places
  whether one of the eight cells about a point is free, written out for every way it can go: 320 of its 326 KiB. A loop of 77 instructions stands in either place, with the same answer
  (`tests/light_probes.rs` walks through every way the eight can lie and be used).

## Programs a driver refuses (NVIDIA, version 4)

Some older drivers refuse the 32 forms of the pass that gathers the light of lamps (`REFUSED` in `leonida-native-pack`), on RTX 30 and 40 cards alone: 0x8007000E, which is Windows' word for
no memory, after a fifth of a second. In 69 starts with such a card and driver whose logs were looked at, 65 had exactly these 32 refused; in the others they were not asked for, as
far as can be told. RTX 50 cards with the same drivers take them, and so do newer drivers. The same drivers take the programs from an earlier port's classic way, whose converter does not
run the clean-up that the pack's programs get (`emit::set_lean`). Which of its steps it is was not found out: no such card was at hand.

Every other card's pack has the 32 twice as well, since its programs get parts of that clean-up. No Radeon and no Arc was seen to refuse one.

So the pack has these programs twice: as they are, and as form 3 without that clean-up (`emit::without_lean`), with the same bindings. The renderer takes the second when the driver
refuses the first (PC_RENDER.md, "When the driver's compiler crashes").

## What was measured (2026-12-23, for `nvidia-32`)

From the game's files alone: 25,985 different containers, of which 25,728 are programs the renderer can have.

* Every one of the ready pack's 27,649 usual programs is there, and as many again that no pipeline seen so far uses: 37,795 in all, with 315 halves
  of pairs. 1.28 GB. The Windows SDK's validator takes every one.
* 257 containers are not made. None of them is in the ready pack or in a pipeline of the list: most are of stages the renderer does not have or hold no
  program; some are ray programs that read the game's memory by address and of which there is no version of ours.
* The renderer's reader reads all of them, every register they declare is in their root signatures, and nothing is in those that no program declares.
  All 99,168 pipelines of the list get a signature (`LEONIDA_NATIVE_TEST_PACK`, `LEONIDA_NATIVE_TEST_LIST` and the ignored tests of `leonida-native-pc`).
* Windows' software device makes the pipelines of all 2,454 sets with a vertex program. It refuses 1,310 of 2,682 compute programs, and as many (1,311)
  of the ready pack: it has no waves of 32 and traces no rays.

## Longer than the ready ones (2026-12-23)

Counted in the disassembly of 60 programs of each kind, chosen at random, ready and ours (made by version 1 of the step): g-buffer pixel programs
3,292 and 4,919 instructions, other pixel programs 2,367 and 3,403, mesh 1,954 and 2,580, vertex 610 and 766, compute without our own HLSL 5,472 and
8,666. What a g-buffer program had more:

* the console's rule that 0 times anything is 0, as two compares, an `or` and a select: 198 products against 0.3. `LEONIDA_NATIVE_CLASS_CONE` takes it off
  where no test of a float's class reads the product. It was off by default. Version 2 has it on for NVIDIA (`emit::set_lean`);
* the bound of a raw read's address, four instructions for each of some 95 reads: from version 2 on the reads of one view share it, with two each
  (`share_address_bounds`: the same address as long as a view begins less than 2 GiB early, which the short addresses here see to);
* views looked up in the heap (37 handles against 19) with the reads of the tables' words before them. They stand in the root signature now, as above;
  the binding data names the same places as the ready pack's in 99.9 of 100 pixel programs, all vertex and mesh programs and 98.7 of 100 compute
  programs. For NVIDIA the slots looked up have no bound, which the ready pack has not either (none in 800 of its programs).

After that, 200 programs of each kind chosen at random; the pack of the step before had the clean-up stage and the views in the heap:

| | instructions: ready, before, now | heap handles: ready, before, now |
|---|---|---|
| g-buffer pixel | 3,490 / 3,836 / 3,517 | 18.9 / 37.9 / 17.3 |
| other pixel | 2,016 / 2,245 / 2,041 | 9.0 / 25.2 / 8.7 |
| vertex | 1,205 / 1,340 / 1,306 | 9.2 / 10.2 / 8.9 |
| mesh, now also in groups of 32 threads | 1,550 / 1,861 / 1,774 | 12.0 / 15.8 / 12.0 |
| compute | 7,591 / 8,650 / 8,095 | 23.6 / 69.5 / 20.2 |

Not measured: what each is worth on the card, and whether the first shows as bright or black dots (an infinity read from memory is not seen).

Not known without a run of the game: whether the picture is right, and what the views in the root signature are worth on the card.
