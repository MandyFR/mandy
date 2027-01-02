# The shipped pipeline list and the first start

The game creates on the order of 90,000 pipelines (shader programs with their graphics states). Made while playing,
each one is a stutter the first time a place is seen. Mandy ships the **recipes** of the pipelines our own tours
of the map met, `pipeline-recipes.bin`, so that a new player's first start makes all of them before the title,
from the player's own copy of the game, on the player's card and driver. A release ships the file pressed with Brotli
(`launcher/scripts/pack.mjs`); both engines and `pipeline-recipes check` read it either way, and it counts as the same list.

## What the first start does

`leonida.exe first-start "<game exe>"` (`apps/leonida/src/first_start.rs`), which `leonida.exe run` also starts by
itself before the title whenever it is due, whatever started `leonida.exe`:

1. translates every shader of the game's own `shaders.rpf` into the cache;
2. puts the shipped recipes into the player's **book** (`known-pipelines.bin`, with the shaders in
   `known-shaders.bin`, in the cache's `pipelines` folder): each recipe names its shaders by the hash of their
   containers, which are looked up in the player's `shaders.rpf`. A recipe whose shader is not found there is counted,
   left out and noted in `recipes-missing.txt`;
3. makes every pipeline of the book in processes of their own (`leonida.exe warm`) and keeps each as a compiled
   file, in a folder for this card and driver (`pipelines\blobs-<vendor>-<device>-<driver>-<hash>\`,
   `crates/leonida-gpu/src/pipeline/blobs.rs`);
4. notes the list as done in `recipes-done.txt`, then the title starts.

It is required: nothing skips it, but a player who stopped it three times in a row (below). It can take about 30 minutes on a mid-range card. Measured on this version with an empty cache: about 22 minutes on an RTX 3090 with an
i9-13900K, about 92 minutes on an RTX 4060 with a 6-core Ryzen 5 3600; the processor sets most of the time.

## When it runs again

Once per shipped list, translation and driver. `recipes-done.txt` notes the list's hash, the book's fingerprint of the
translation and the driver, the source that names compiled pipelines and the replacement shaders in use; a change of
any of them makes the first start due again:

- **a new graphics driver**: it has a blobs folder of its own, empty, so the whole list is compiled again (the
  earlier driver's folder of the same card is removed by itself);
- **a new translation** or replacement shaders: the list is gone over again, and only a pipeline whose compiled file
  is not there is compiled;
- **pipelines the game met while playing** that no precompile has made yet: the game writes them in the book (or,
  for the pipelines it makes that the title never created, in `learned-pipelines.bin`), and the next start makes
  them first (`pipelines: the game met pipelines while playing that are not made yet: <n>`);
- **compiled files that are gone** (their folder was deleted, or this is another card with the same driver): the list is
  compiled again. The note then no longer says that it is made, so that one cut off goes on at the next start. Versions
  up to 2.2.7 could leave such a list unfinished for good. So it is looked once for each list and card (`looked`): where
  less than half of the files are there, or a start behind the note did not end well, the list is gone over again.

A first start the player closed, or one cut short (a crash, the PC turned off), is taken up again at the next start.
After three of those in a row one start goes into the game without it, and the one behind that goes on: it is no
failure, and nobody is kept from the game. (Not where the pipelines alone were asked for, as *Compile now* does.)
One that failed twice for the same list with an error (a driver that cannot make the pipelines) is not tried a third
time: the game starts, says so, and compiles what is missing while playing. One that made a tenth or more of what it had
to is no such failure, and the next start goes on from there: the graphics card can be lost while the pipelines are made
(Windows restarts its driver, or another program brings it down). What was in hand then is made at the
end, one at a time, and is never counted as a pipeline this PC has none of. A PC that is short of memory twenty times
ends the making for that start. That is no failure of the list either, and the next start goes on; it helps to close
other programs before it. But three such starts in a row, each of which made less than a hundredth of what was left, are enough: the game then begins
without the list and makes what it needs while playing, until half as much memory again is free as those starts had at
the most, or a week has passed since the last of them (`no-gain <id> <MiB> <day>` in `recipes-done.txt`). It is the same
behind a list that is made, for what the game met since and for a pipeline that crashed once (`warm-bad.txt`): want of memory never gives those up.
Two failures of another kind there leave what is left alone until the game meets another pipeline, and the one that crashed for a week at the most. Where all is made and only the last step finds no memory, that
step is given up for this translation after the second time, as when it fails: each process keeps what it made itself.
When the driver finishes no pipeline at all for 20 minutes (one alone is taken
for hung after three), the making ends too, and that is a failure unless a tenth was made. (The last step, which goes
over the kept files, has limits of its own: 33 minutes at the worst where the driver hangs.) A drive without the room
(about 5 GB at a
first start) is no such failure: nothing is begun, or the making stops before the drive is full, the game says on its
screen how much is missing, and the first start with the room goes on. Nor is a pipeline the graphics driver refuses
as it is described (`the host refuses it`): it is said, and the list counts as made without it. A pipeline whose
process ends badly is listed in `warm-bad.txt` and is not in the game until a precompile has made it (one it finds no
memory for was not made); it is tried again once, and after a second bad end it is left out
until the driver or the translation changes. If one of its programs has a hand-written replacement
(`shaders/replace`), the game's own program, translated, is made in its place instead
(`LEONIDA_SHADER_REPLACE_FALLBACK`).

Which of the 95,000 pipelines the game draws with is learned in play (`early-pipelines.txt`) and has them ready at the
next start. Until a PC has such a list, one made of other PCs' lists stands in (`apps/leonida/drawn-pipelines.txt`,
`LEONIDA_DRAWN_FIRST`): the first world of a new player no longer makes each at its first draw.

The launcher shows the progress under PLAY (`MANDY_LAUNCHER=1` makes `leonida.exe` write `@progress` lines for it)
and in PC Setup's *Shaders* card, where *Compile now* runs the same step alone. The variables of the book and of the
precompile (`LEONIDA_PIPELINE_BOOK`, `LEONIDA_PIPELINE_LEARN`, `LEONIDA_PIPELINE_RECIPES`,
`LEONIDA_PIPELINE_CACHE_DIR`, ...) and every detail of `first-start` and `warm` are in
[environment-variables.md](environment-variables.md).

## What the file holds

Design and format: `crates/leonida-gpu/src/pipeline/known/recipes.rs`. The file starts with `LNPRCP01`, then one
record per pipeline key, sorted by key:

| Field | Size |
|---|---|
| length of what follows | u32 |
| origin: 0 created by the title, 1 learned in the game | u8 |
| tags (0 for none) | u16 |
| key | 16 bytes |
| number of shaders | u8 |
| per shader: stage number (bit 7: a masked twin) | u8 |
| per shader: hash of the title's container | 32 bytes |
| per masked shader: the row of its form | u32 |
| whether a graphics state follows | u8 |
| graphics state: depth bounds, depth bias clamp and slope, blend, sample mask, rasterizer, depth-stencil, strip cut, topology, target and depth formats, sample count and quality, input layout (semantic names, indices, formats, slots, offsets, classes, step rates) | as the book writes it |

**Only descriptions travel.** The exporter checks every record field by field (`check_record`): a record with a byte
more, a value the book would not write back the same, or a semantic name that is not a plain identifier is refused,
and the whole file is refused if it holds the start of a DXBC, XBCH, FSSM or SPIR-V file anywhere. It never reads
`known-shaders.bin`, translations, compiled pipelines or the driver's cache. **Never share** those files, or anything
else from the cache folder: they come from the game. Check a file before sending it with
`python -I tools/no-game-data/check_no_game_data.py <file>`.

## Making the file

From the pipeline cache folders of the PCs and runs to merge (one folder each; the records of the books and learned
lists are merged, one per key):

```powershell
leonida pipeline-recipes export -o pipeline-recipes.bin <cache>\pipelines <other PC's cache>\pipelines
leonida pipeline-recipes check pipeline-recipes.bin "<game folder or shaders.rpf>"   # how many a copy can describe
```

A recipe whose shader container the title builds or changes at run time is not in the archive: `check` counts those
before a release.

## Pipeline tags

`LEONIDA_PIPELINE_TAGS=1` (off by default) orders the precompile from the keys' tags (`pipeline-tags.txt` beside
the book, `pipeline-list.txt` beside the executable or `LEONIDA_PIPELINE_LIST`): the slow and most drawn first,
nothing left out (`crates/leonida-gpu/src/pipeline/tags.rs`). In this version the game writes no tags yet, so the
order does not change.
