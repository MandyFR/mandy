# The game's side of the system on a PC

The renderer (`docs/PC_RENDER.md`) replaced what the game asks of the graphics card. This is about everything else it asked of the console:
how it is started, memory, files, saves, the player, work in the background, sound, input. It is a PC program: Windows starts the
game's own exe, what Windows has is asked of Windows, and what only a console has is code of ours (`crates/leonida-native-pc/src/system/`,
`crates/leonida-native-input`, `crates/leonida-native-sound`). Nothing of the layer that ran the game before is compiled any more.

Nothing here translates calls. A console function that has a meaning on a PC is replaced by a PC function that does it; one that has none
goes away where the game calls it.

## The program

`leonida-native pc-program <the game's exe> <out> [<the version's name>]` (`system/program.rs`) writes a copy of the exe with two sections added at its end.
No byte of the game's code moves.

- `.pcdata`: what our library needs of the original (its hash, its headers' values), what this version is called, a new import table, exports. The name
  is there so that no two versions have the same file: what is new in one is in our library, and launchers tell programs apart by their files.
- `.pctext`: one jump, to our beginning.

The new import table begins with our library (`leonida_native.dll`, function `leonida_native_start`) and goes on with every function of the original's
that this Windows has: 437 of 587, asked of Windows when the program is made. Their addresses go straight into the game's own slots, before
any code of the game's runs. That matters: Windows calls the program's thread callbacks for every new thread, ours included, and they call
plain functions of the C library.

Three things that are easy to get wrong:

- Windows passes over a library whose first address slot is empty. Our own row's slot therefore holds the name's address in the file.
- The name of a library has to lie in a section of the file like any other text; ours are written into `.pcdata`.
- Libraries whose names Windows knows but that mean something else on the console (`ws2_32`, `winhttp`, `gameinput`) are never asked of Windows:
  the game stays off the network.

Windows starts it; our library sets everything up on the program's first thread and jumps to the game's own beginning. The process *is* the
game's program, so its thread-local storage, its exception tables and its handle are the real ones: 53,246 rewritten reads of the thread's
storage, which mapping the exe like a library needed, are gone.

The program needs beside it: `leonida_native.dll` (`apps/game`) and `render.pack` with its list `render.pipelines` (PC_RENDER.md). The game's folder is
the program's own or `LEONIDA_NATIVE_GAME_DIR`.

## The start

`src/start.rs`, from Windows' first call to the engine's own beginning, about two seconds, all of it on the program's first thread:

Before it, `leonida.exe` writes the monitor's size into the settings of a player who never chose one, if it is smaller than the game's own 3840x2160 (once, as before a classic start).

1. A game that begins anew waits for the one before it to be gone.
2. The program says which original it was made from. Another build ends here.
3. Folders: the game's, the player's (`<data>/7952987A/`: `saves`, `storage`, `temp`, `settings.ini`, `crashes.log`), and what can be made again
   (`<cache>/`: `pipelines`, `dstorage`, `images`). In `crashes.log` a crash is written down in two steps: what and where it is first, then the
   stack and what the registers point at, so a second fault meanwhile loses only the rest. A process has one filter for crashes nobody handled, and
   a library that sets its own takes our place: it is taken back whenever the status lines are written, and the log names the library. The program's own log has one line of it, `the game ends here: …`, with the reason where the engine stops itself for one that is
   known (`system/ending.rs`); after an end at the start, `leonida.exe` says the same. What can be made again leaves the last 4 GiB of its disk alone: they are the saves'.
   (The process that only compiles pipelines goes no further than this: PC_RENDER.md, "Pipelines before play".)
4. Nobody else plays with the same saves (`system/alone.rs`): two would write over each other's. A file in the player's folder is held open that nobody can
   open meanwhile. If another game has it, that one's window comes to the front and this one ends; if it is just about to end, it is waited for.
5. The player's mods (`leonida-native-usual`, `mods.rs`), from the same folders as with the usual engine: they change the program as it is, before us.
6. The settings, for the next steps ask for them.
7. The engine's recording threads: that step aims the engine's instructions at larger arrays, so it comes before everything that copies instructions.
8. The card and its device; the size the game draws in; the sound; the changes in the engine; the settings' hook; the renderer.
9. The system: its services, memory, files, and the last free places of what the program asks others for. One that nobody fills ends the start by name.
10. Input; it leaves the game alone while our menu is open, and never else: whoever watches a test can take over at any time.

Whatever goes wrong is said in the log, and in a window if there is nobody to read one. What tests ask for (`LEONIDA_NATIVE_SCENE`, `LEONIDA_NATIVE_CENSUS`) comes in
between and does nothing otherwise.

## Settings

`src/settings/`. One file, `settings.ini` beside the saves, with the keys and meanings it has always had, so other programs that share the saves
read it too: a key we do not know is said in the log and left as it is, and a change replaces one line. an earlier port's file is read as it stands: options have its
names (former ones are read and written again under those), and what only an earlier port has something for stays without a warning. `resolution` counts from the next start on. An editor may write it in any of the usual ways.
Whoever has it open just then is waited for, up to three seconds; if it cannot be read at the start, the panel says so.

Most options are fields of the engine's own settings, for which the console's version has no menu. They go into every block of settings the engine is
about to make current, the first one included. Some are ours: `frame_rate`, the engine's own too, also sets how long a frame takes from then on (`render/frames.rs`), `display_mode` the
window, `texture_detail`, `sharper_textures`, `first_person` (F7), the people and cars in the streets, `reflex`, `hdr` (from the next start), frame generation, and the seven effects of the screen that the engine has no setting
for. The log names those that are set and that this program has nothing for yet.

**While the game runs** the player changes them in the menu (F1 or F10, `src/panels/`). Ours change by themselves. For the engine's own, the function its
keeper of settings is asked by once a frame, whether there is anything to do (+0x4F6C90), gets a step before it: a copy of what is current with the
new values in it goes to the keeper's own function for that, the way the console's menus would do it, and it makes them current when it is time. It is
given one change at a time: while a former one still waits, the next one does too.

**Sharper textures** (`sharper_textures`, `engine/finer.rs`, off unless the player turns it on). The engine loads the levels of a texture by how large the
thing is in the picture as it draws it, which under an upscaler is smaller than the screen, while its samplers read finer levels then: those are not
there. It has a scale for that and takes 1 for it at every quality of its streaming. On, that 1 is how much wider the screen is than what is drawn, at most 2
(one level). And from 28 m/s on the engine holds back every texture that would get finer; on, that comparison reads a speed nobody reaches. Both are one
instruction each that reads a number of ours. It has not been measured in the game yet: what it costs in memory and reads is to be seen there.

**The effects** (`engine/effects.rs`) are left out at their source, so that no work is done for them and no program of the game's is another one:

| | |
|---|---|
| dark edges | after the engine has worked out the colours and strengths of the darkening towards the top and the bottom of the picture (+0x25F2A60), they are white and nought |
| vignette | the same for the darkening of the corners (+0x67E110), except the one while aiming, which has an option of its own |
| edges and overlay by a part (`darkening_strength`) | the colours go so far towards white, and the strengths of the edges and of the overlay are multiplied; it has the say over their own two options |
| overlay | how much there is of the texture the composite lays over the picture (+0x1FB4190) is nought, and its program skips it |
| lens flare | every frame, where the engine goes through what changes its picture (+0x494DCB), it is handed its own set of numbers without flares |
| heat haze | the engine asks itself whether a frame has any (+0xAA1290): it has none, and the engine skips that part |
| depth of field | the object that has it knows a way to be off; it is that at the beginning of every frame |

## What is changed in the engine

`src/engine/`, apart from the functions that reached for the console. Each change compares the bytes it replaces.

| | |
|---|---|
| `threads` | eight recording threads instead of five |
| `jobs` | workers look a moment longer for the next job before they sleep (below) |
| `job_share` | every job counts for a whole worker when the engine wakes them (`LEONIDA_NATIVE_JOB_SHARE=0`: as the engine has it) |
| `round` | what the render thread did in a round that took long, and for which recording job it slept longest, for a long frame's line (`LEONIDA_NATIVE_LONG_ROUNDS=0`: not) |
| `waits` | where the main thread waits long, for a long frame's line (`LEONIDA_NATIVE_WAIT_PLACES=0`: not); a main thread that looks before it sleeps (`LEONIDA_NATIVE_WAIT_LOOK`); only when asked for, where every frame waits (`LEONIDA_NATIVE_WAITS=1`) |
| `ray_gather` | with ray tracing, the walk over all there is for what rays may hit is ours, with the engine's results byte for byte. Where the processor has room (12 logical processors, six fast cores) a thread of ours makes blocks of it ahead, which the engine's job takes over in their order (`LEONIDA_NATIVE_RAY_GATHER=alone`: without that thread; `=0`: the engine's own walk) |
| `detail_turns` | counts how often textures change their detail while they are over their budget, and how often that was for nothing (`LEONIDA_NATIVE_DETAIL_TURNS=0`: not counted; see "The budgets are kept to") |
| `early_lists` | where the next job of a frame is not done yet, eight lists that are go to the card without waiting for 32 (`LEONIDA_NATIVE_EARLY_LISTS=0`: 32, as the engine has it) |
| `shorter` | loops of the engine's jobs in fewer steps, in the bytes they stand in, with the same results: the best of many weights (`LEONIDA_NATIVE_JOB_WEIGHTS`), short lists and the boxes of children (`LEONIDA_NATIVE_JOB_LISTS`), what is seen and what is loaded (`LEONIDA_NATIVE_JOB_SEEN`); each with `=0` as the engine has it, and so without AVX2 |
| `ray_rows` | what a structure of instances is built from is written a row at once, not word by word (`LEONIDA_NATIVE_RAY_ROWS=0`: the engine's own loop) |
| `instance_blocks` | a thread takes sixteen places at once in the frame's table of instances, not one by one from a count all threads share (`LEONIDA_NATIVE_INSTANCE_BLOCKS=0`: one by one) |
| `held_pages` | at the end of a list the pages it has are looked for sixteen at a time in the 2,248 places of its context (`LEONIDA_NATIVE_HELD_PAGES=0`, or no AVX2: one by one) |
| `ranges`, `tables` | two races between recording threads that a PC's speed brings out |
| `textures` | streaming of textures names files and levels instead of memory |
| `small` | the upscaler there is only on the console; a limit on how far the camera turns in a frame; how far reflected light reaches at the finest quality; the limit on how far apart the light's probes are, which the engine overwrote (after "ultra" every other quality was dark, dotted and slow); probes twice as far apart at "ultra" in pictures so large that a ray's 16 bits cannot name them all (above 2560x1440 the lower part had no light but that of lamps); the dark edges when aiming |
| `requests` | a crash (`+0x1EC8C3D`, reading at 0x28): a request of an object that is emptied while the engine works on it is left alone |
| `shared_shader` | a crash (`+0x5387667`): a shader that a frame on its way still draws with stays when a setting has the engine make its pictures anew |
| `budget` | room for the back buffers of this output |
| `rain_range` | the ground's fog jumped in the rain |
| `steady_places` | a place some 300 m away that a script names every 0.4 s, for one frame each time, stays named in between: the cars there went to their finest level and back in that beat, which a screen that follows the frames shows as a flicker (`LEONIDA_NATIVE_STEADY_PLACES=0`: as the engine has it) |
| `first_person`, `view_angle`, `crowds`, `effects` | what the player's settings ask for |
| `weather`, `rain` | only when asked for |

## The census

`LEONIDA_NATIVE_CENSUS=<file>` (`system/census.rs`) counts every call through every import slot and every request for a service, with who asked, a line
each ten seconds. Of a tour through the city (seven minutes):

| | |
|---|---|
| Places called at all | 659 |
| Services called | 65 of 161, and 40 of those only by the online service's library |
| Decoder and reverb commands | 8,600 and 467 a second |
| Pages mapped | 53,276, all at the start |
| Files opened / read | 81 / 107,368 at the start, 4 reads a second later |
| Clock asked | 593,000 times a second |

## The services

The game reaches the console's services through 161 small functions of its own. Each asked a helper for an object by two identifiers and
called one of its methods. Eighty-odd are replaced at their first instruction by ours (`system/services.rs` has the table: where, how each
begins, what stands in its place). So no object of the console's exists any more, and no library is looked for.
Where another program's hook (a mod's, an overlay's) is at one of them already, ours goes over it, and the log says so. Only the photo service
is left to whoever was there first. The same goes for the functions for files, streams and memory.

The helper itself is replaced by one that finds nothing. A function that is not in the table then answers "not implemented" (or no, or nothing),
which the game handles everywhere, and the log says once who asked:

    the game asks for a service there is none of: +55dce7c, asked at +5a75f9e

**The online service's library is part of the exe** (+0x55EA000 to +0x5640000, with its own HTTP client). It is begun by one call (+0x55EA1B0), whose
answer the game does not look at. That call does nothing here. Everything else in the library checks whether it was begun and says that it was not;
the game takes that as "no service". With it go the calls that made up more than half of the services' traffic.

### Tasks

`system/tasks.rs`. The game has queues of callbacks with two ports, one for work and one for telling that it is done. A port's callbacks run when
asked for, on the Windows pool, on the pool one after another, or at once.

For work it does not wait for the game hands in a block of 0x38 bytes: queue, context, callback, and room for us, where the answer and the size
of the outcome stand. **The game frees the block in the callback, or as soon as it reads an answer other than "pending".** Hence:

- what is needed of the block later is copied when the work begins;
- the answer is written last, and whoever waits is woken by the address alone (`WaitOnAddress`);
- work that is called off before it began never looks at the block again.

A callback handed in is always run, also by a queue that has ended: a block is only freed by its own.

### The player

`system/user.rs`. One, signed in from the start, grown up, allowed everything a player may do; no token, because there is no service that
would want one. **Their number must stay 0009000000000001: the saves are filed under it.**

### Saves

`system/saves.rs`. The files are those the saves always had, so either way of starting reads the other's:

    <data>/7952987A/saves/0009000000000001/<configuration>/<slot>~<hash of its name>/v<n>/
        manifest   the slot's name, the name to show, the parts' names, each behind its length
        blobs      how many parts
        hash       FNV-1a of `manifest`: one that was written over keeps its length
        0, 1, …    the parts, by name

- A change is written into `v<n+1>.new`, flushed, and renamed: a version is there whole or not at all. No two versions share a file.
- `scripts/saves_between_engines.py` has each engine write, and the other find it byte by byte, in turns.
- Reading takes the newest version that is whole and removes nothing. If there are versions and none is whole, that is an error, not an empty slot. The
  next save into it puts them out of the way (`v<n>.broken`; nobody deletes them, and no version of the game looks at them) and begins anew.
- Once the new version is in its place and has been looked at, the last one is called `v<n>.old-<which took its place>` until the next save, as the usual
  engine has it (`xgamesave.rs`), and the one before that goes. Anything else (a damaged one, another PC's in a folder that is synchronised) is moved as it is
  to `saves-set-aside` beside `saves`. The saves of the evenings before are in `saves-before-native`.
- A save goes on from the version the game wrote or read last in this run, not from the highest number. Where the two are not the same, where its own is
  gone or has another date, or where it read one that came behind its back, nothing is removed: all that was there goes to `saves-set-aside`.
- **What somebody else has open** just then is waited for, up to five seconds for one thing the game asks (`leonida-native-core/src/patience.rs`). A new version does not wait
  for that: a virus scanner or a backup looks into every file that is a moment old, and Windows renames no folder as long as anybody has a file of it open, so
  the files get a second name in the version's folder instead, the manifest last.
- A version of a later release, which this one cannot read, is nobody's to write over: the game is told that it cannot save there.
- The game gives its list of saves up at the first without a `Save Game Header`: such a one is left out of it, and said in the log. No answer is told on the thread that asked.
- **A slot Windows keeps from being read**, all of it or a part, is an error at first and not an empty slot, or the next automatic save would go over it.
  But the game asks for the list of slots before all it does with saves, and reads a part of each; so only the first time: from then on the slot is left
  out until all of it can be read, the others can be played, and nothing is written to one whose names cannot be read.
- A file that leads elsewhere is no save's. One that OneDrive looks after is marked as well, but it is itself.
- Everybody who touches the saves waits for those who asked before, updates under way included.
- 256 MiB in all, 16 MiB in one update.
- When the game ends, updates handed in have eight seconds to get to disk. (It takes some hundredths of a second.)

### The game and its machine

`system/title.rs`. The game's number; the names of the machine (the game picks its settings by them); the screen's high range; the folder for other
files, a real path; no network; the game as a package that is there whole; no add-ons, but for the Ultimate Edition's upgrade and
the Vintage Vice City Pack where the player says they own them (`ultimate_edition`, off by default). The game asks for these two once, while it
starts; the log says what it was told.

## Memory

`system/memory.rs`, `system/pieces.rs`, `system/streamed.rs`, `system/imports.rs`. The console gives a program pages of four kinds and lets it say which of them show the
same memory. Here all of it is ordinary memory from Windows, and the renderer lays the card's view over it where a draw needs one
(PC_RENDER.md, "Space").

| What | On the console | Here |
|---|---|---|
| The engine's own heaps | one range each | the same, each one piece for the card |
| The heap both processors use | one range, mapped piece by piece | a range of our own, given a piece of 16 MiB wherever the engine's allocator hands something out for the first time |
| The engine's pools of objects | the smaller console: 220 MiB of pages shared by all, put behind whatever part is in use | each has memory of its own, with either console's settings (as on the larger one), and the heaps they are in are as large as there |
| Render targets | aliased pages | the engine's pool with a table of our own, 4 GiB of pages that are only numbers (the engine stops where a frame needs more: 2406 MiB at 3840x2160 with every option at its most); the pictures themselves are the renderer's |
| The frames' data | written combined | the first 120 MiB on the card, the rest ordinary memory with a copy (PC_RENDER.md) |
| Streamed resources | a pool of 64 KiB pages, mapped twice | `streamed.rs` |
| `XMemAlloc` and its like | the console's library | the engine's own heap; what it wants below that, whole pages of 64 KiB, are pieces |

**Memory the card is shown where it lies.** The card writes results the processor reads, and reads what the processor writes with no window around it, in
the middle of the engine's heaps. The renderer opens that memory for it (`Space::show`). Windows can open memory by its address: then it reads the first
byte of every page and writes it back. That is not one step, and what another thread wrote to that byte in between is lost: with twelve threads counting
in the first words of 4096 pages, about 140 of the counts for each time. The engine's heap for small blocks has its books there, one word at every 16 KiB with
the first free block and how many there are. When it lost a step of them, two threads got the same block, and the game crashed some milliseconds later, wherever that
hurt first; that was one start in ten, or in three on a bad day. The other way is by the handle of a section, whose bytes nobody touches; but Windows
(11, build 26300) keeps such a section for good, whatever is closed, even when the process is gone. Every start of the game cost the PC 2 GB until its own next
start: after some 40 of them nothing was left to promise to anybody. (`nothing_stays_behind_when_the_program_ends` sees to that: it starts itself and looks.)

So a piece is opened by its address *when it is new* (`system/pieces.rs`): nobody has it yet, there is nothing in it to lose. It is let go again at once
(`Evict`), and comes into the card's reach as a whole when somebody first wants to see it there (`MakeResident`, which touches nothing). Bytes of two
pieces cannot be opened as one. So no block of the shared heap may cross from one into the next: the engine's allocator can see to that, it does it for
pages of the card's elsewhere.
Memory that came from somewhere else is still opened by its address, no more of it than somebody asks for; the log counts those, and there are none.

**Streamed resources.** The engine asks for a resource's chunks all at once and gives them back when it likes, in pieces if it likes: a chunk
of 64 KiB may come back as 13 parts of 4 KiB and later 3 more. So the pool counts parts, not chunks. What is under 61,442 bytes shares a page with others
of its side (processor or card), everything else gets pages of its own in blocks of a power of two. 256 MiB of what came back stays filled with
what was in it, for it is often asked for again.

- The renderer hears of memory that goes back **before** anybody else can get it (`render::memory_goes`).
- A place a read is still going to rests until the read has landed (`reads::into`).
- When nothing is left the engine asks again next frame. After 16 refusals in a row we wait up to a millisecond for something to come back.

How much the engine aims for (its *budget*) is the console's. A card with less than 10 GiB, or a figure of the player's, lowers it by the same ratio
for every category. The ten categories together are 1446 MiB on the smaller console (of a pool of 3977), 1029 of them for textures. Of those the engine
keeps 200 back. With a third of an 8 GiB card that was 490 MiB instead of 829, and roads and signs were blurry there with a gigabyte of the card free.
(The engine also has code that makes all textures smaller while they are over the rest, down to half in both directions, title+0x5497190. It does nothing
here: a byte switches it on, title+0x7129388, which is nought and which nobody sets. In ten runs, twenty hours, their size was always the whole.)

So a third of the card is only where it begins (`system/aim.rs`). Once a second, while the card has 128 MiB left before it is near its limit (a tenth of
it, 512 MiB at the least; textures that only stay for later count as room, and so do long free stretches in the heaps textures lie in) and the PC has 2 GiB of memory left, a category that is at its budget gets a
sixteenth of the way to the console's. That begins when the world has been drawn for twelve seconds: while the game loads the card looks empty, and budgets
raised then are full just as the world wants its own part and Windows takes some of the card back (reported for 8 GB cards, not measured here;
`LEONIDA_NATIVE_STREAM_RAISE_EARLY=1` raises them from the start).

A third of the card is also too much to begin with where other programs hold much of it. Windows says at the start that nearly all of the card is the
game's, and takes off what the others have only when it fills up (on one of 8 GB: 7188 MiB said, 5728 or 4704 left; reported, not measured here). So what they
hold past 1280 MiB, by the counter `GPU Adapter Memory\Dedicated Usage`, comes off the beginning, down to half the pool. When the world has been drawn
for twelve seconds Windows' figures are the real ones: the budgets go up to where they would have begun, a step a second, on a full card too, and
follow the room from there as ever. The log says how much others hold, not who they are. `LEONIDA_NATIVE_OTHERS_MB=<n>` takes them to hold so much
(to try it; `0`: a third of the card, whatever they hold). When the card is over that line all of them give back twice as much, down to where they began. A figure of the
player's stays as it is. The log's line about streamed memory says what the textures have of their budget and how large the engine makes them.

**The budgets are kept to (`aim.rs`, `Press`).** By themselves they change little. The engine has a pass that goes through what it shows, by how much it
matters, and lets the last of a kind that is over its budget get by with less (title+0x1B2CD0). It runs only while a byte is set, title+0x98CC2A6, and the
engine sets that when its pool refuses something: with 6236 MiB it never does. (An RTX 4070 with 8 GB at 2560x1440 had up to 977 MiB of textures with a
budget of 788, and 380 MB more in use than Windows gave.) So once a second, when the world stands, the byte is set where the textures are over their
budget, as it is by then, **and** the card is more than 512 MiB over its line, and not within a minute of the last time. (It was set at the line itself at first. In five minutes of driving through
the city that was 16 to 26 times; textures changed size 80,000 times and not 35,000, and twice as many frames were long.) It is cleared when the card has 128 MiB to spare, or the textures are 64 MiB under. In between
the engine aims for 32 MiB under, so that it does not swing.

The pass also asks how much there may be, twice (title+0x3E448A0, title+0x3E446F4): for what is too much, and for how much room to make beyond that. The
pool's size would tell it that nothing is. It hears what is in use, and the room the textures have left (or what is too much); what other kinds have past their
budgets comes off it, for they go by the same pass. When the byte is cleared the detail comes back as the budgets allow, or by half of what the card has to
spare. Nothing is refused for any of this: a map or a phone comes out of the same pool, and is not among what the pass goes through. The log's line says how
often the engine was pressed, for how long and for how much.

**How often textures change their detail for nothing is counted** (`engine/detail_turns.rs`), where the pass weighs each texture (title+0x3E43210): how many came
to another level than they had in the pass before, how many of them went back to one they had left less than ten seconds ago, and for how many of those the engine
had no other use in between. The log says it every half minute, while it happens: "textures short of room changed their detail … times". It is what the engine
decides, not what is read: a change that is taken back at once may never have been asked for from the disk. Nothing else is touched.

**What makes pictures between the game's comes off the budgets** (`besides`, `Aim::beside`). It is made after the budgets, and nobody says how much of the card it
takes, but what is neither a texture nor a buffer of the engine's can be told: on the RTX 4070 above 1450 MiB, 1800 with MVFG and 2220 with DLSS's generated
frames. What is more than 1408 MiB goes off the least the budgets go down to when the card is full, in steps of 64, by a quarter at the most: with half of them
roads were blurry. When it is gone they come back. `LEONIDA_NATIVE_STREAM_BESIDES=0`: the least is what it was at the start.

A card of 10 GiB and more has none of it. `LEONIDA_NATIVE_STREAM_PRESS=0`: the budgets are only
said.

## Memory stays

`system/stays.rs`. A page that comes from Windows is put in place and cleared when somebody touches it first, and one that goes back is taken from every core that
knows it. Two stores gave memory back that they wanted again soon:

- The pool of what is streamed kept 256 MiB of what came back. On a PC with more than 20 GiB it keeps 1,536 (`LEONIDA_NATIVE_POOL_KEPT=<MiB>`, 4,096 at the most),
  and 256 again while little memory is free (an eighth of it, between 2 and 6 GiB). The log's line of the pool has how much was new from Windows and how much went back to it.
- Our own allocator gives back what was free for 200 ms, but has no thread for it: a thread does it for all of them after some ten thousand blocks it asked for
  itself. In a test with 256 MiB to give back that one call is the long one (`nobody_who_asks_for_memory_gives_back_what_others_had` prints both). Now a thread of
  ours does it, every 30 seconds, every 5 on a PC with 20 GiB or less, every second while little is free (`LEONIDA_NATIVE_OWN_MEMORY_BACK=0`: as it was).

`memory: <n> pages were put in place since the last line` says with the other lines how much there is of it. What both gain in play is not measured yet.

## Memory goes back

`system/trim.rs`, from an earlier port's RAM trim. When the PC has less than a tenth of its memory free (3 to 8 GB), what the graphics driver has mapped of its
files with programs leaves the game's working set, 4 MiB at a time. `LEONIDA_NATIVE_RAM_TRIM`: `driver-cache` (this), `soft` (other files that are only read as
well, and also when the game has two fifths of the PC's memory, 6 to 20 GB), `whole` (everything at once, at most every 30 s), `off`. Nothing goes while a
pipeline is wanted or the driver's threads work, nor for 60 s after that (10 s for other files when memory is short). The log says "memory went back".

`LEONIDA_NATIVE_AUDIO_HEAP_LOCK=1` holds the block with the sounds' waves in memory (`leonida-native-sound/src/memory.rs`).

## Files

`system/files.rs`, `reads.rs`, `streams.rs`, `store.rs`. The console had a chip that read, unpacked and put in place, and a service to give it orders.
The engine has one object for that (its "device" for the game's files) and calls it through its functions only. Those functions are ours, so the service is
never asked for.

- **Paths** all go through one function of the engine's. The game knows two drives: `g:` is its folder, `t:` the folder for what it needs for a while.
  The player's own drives may have the same letters, and Mandy's data may be on one: `storage` (the game's photos and settings) is where the game was
  told, on any drive. The phone's camera lists that folder first and says "Your game hasn't saved properly" if it cannot: it is made when it went, and
  the log says why when that does not help ("the game's own folder ... could not be listed").
- **Files** stay open once opened. Any number of threads read one at once, each at its own place and with a handle of its own that is not opened for
  overlapped reads: the reading thread itself waits for the drive. Windows leaves an overlapped read of bytes it has not got in memory to a few threads
  of its own, and those get no turn while the game keeps the processor busy: a read took 1.1 ms then instead of 0.2 (i5-12400F, NVMe). Every read has
  ended when Windows answers, so a mod can change what was read (`mods/file_reads.rs`); with one there the unpacked textures below are neither kept
  nor used.
- **A packed file** (`RDS5`) is a table and blocks. A word of the table says where a block lies, how it is packed, and which bytes of the
  whole it has: not at all, as zlib, or as a texture packed the console's own way, by format. A packed block can only be had whole, and
  the engine never asks for less.
- **Streams**: the engine puts reads into one, hands them in, and asks now and then whether they are done. Handing in is one list appended to another.
- **Threads**: a quarter of the processor's, 2 to 6. A read has one of three degrees of urgency; the more urgent pays less of what it costs
  (1 : 4 : 16), and whoever has paid least is next. So music does not wait for scenery, and scenery is never forgotten.
  As many helpers again, and four at least, join in while four reads or more wait for each of those threads: most of a read's time goes by waiting for the drive, and on a
  processor with few threads all of ours did that while hundreds of reads waited.
  When more reads wait than there are threads, a thread also takes those that lie right behind its own in the file, up to 256 KB, and has all of them with
  one read of the drive: the engine asks for most things in pieces of 64 KB unpacked, one behind the other, and a drive that is behind answers so many reads
  a second, large or small. Eight threads got 412 MB/s from a fast drive piece by piece and 580 with three pieces to a read, two threads 178 and 300. If
  that read fails or a piece is damaged, each is read by itself. (Not where a mod changes what is read, and not the textures kept unpacked.)
  All of them stand beside the game's threads (above normal) while they read, or a full processor would not let them go on when the drive has answered,
  and behind them while they unpack, the helpers behind everybody unless the read is urgent. Helpers take urgent reads too: the engine marks nearly all of its reads so.
- **What fails** because the file cannot be read just then (a drive wakes up, a cable was touched, Windows has no memory for the read) is tried again
  for two seconds, and for ten if the drive has gone. A handle to a drive that went stays dead though the drive is back, so the file is opened anew
  meanwhile, if it is still the same one. Bytes that make no sense are read once more, and
  then from the drive itself, past Windows' copy in memory, which may be what went bad. Then it is said with file and place, and its bytes are
  nought. Whoever waits goes on. If they make no sense or the file ends before them, and it is one of the game's archives, the player is told once which
  file is damaged (40 seconds over the picture): the engine may wait for what was in it for good, and only show black.
- **A read into a texture** goes to the renderer's memory for it (`render::landing`), which hears when it is there (`render::landed`).

### Textures unpacked before play

`leonida-native textures <the game's exe> <GB at the most> [<part of a file's name>]` fills the store below before anybody plays (`system/prepare.rs`). The textures
lie in 57 files of their own beside the archives (`data/ttdb` and the packs', `.ttpf`, 57.9 GiB), each with a table of its blocks at the beginning, and
the engine reads such a block whole or not at all: so a block of the table is a read of play's. Of 17,753 textures that a game had kept, 17,752 are found there, with the
same place and lengths. The 108,605 packed the console's own way are 15.6 GiB unpacked, and only those are done, as only those are kept; the 918,223 others are zlib's and
would be 125.5 GiB more. No archive is opened. Two threads are left to others; whoever ends it goes on there the next time. With `MANDY_LAUNCHER=1` it says how far it is.

### Textures kept unpacked

Unpacking a texture takes longer than reading it. `<cache>/dstorage/data.bin` and `index.bin` keep them as they are once unpacked, by file (name, size,
time), place and format; both files begin with a sum over the unpacking code, and another sum empties them. The layout is that of the versions
before, so their folders are still good. Data goes first and the entry behind it, each with a sum: a run that ends in the middle costs at most what it
was writing. At most 20 GB (`LEONIDA_NATIVE_DSTORAGE_CACHE_GB`; 0 = none).

## The window

`system/window.rs`. The engine makes one window and asks for its messages once a frame, on the same thread. The window is made here: over the whole
screen it is on, or an ordinary one with an edge; Alt+Enter changes that, and it follows to another screen, or to another size of its own, also if that
changed while it was minimised. A wish to close it ends the game. Keys and the mouse go to the input side first.

It begins on the screen `LEONIDA_NATIVE_DISPLAY` names as Windows does (`\\.\DISPLAY2`), else on the main one. `leonida.exe` sets it from the display chosen in
the launcher (`LEONIDA_DISPLAY`); without a choice, the display the usual engine was last on is not looked up.

The player's input method (Chinese, Japanese, Korean) is off in it while the game has the keys: with it every letter comes as "in the making" and not as its
key. It is on while a box of the menu takes text (F1's search, a row that needs words), and what it has finished goes there.

Another thread of the engine's ends the game when the first one has not come by for half a minute. Windows holds that thread for as long as a menu of the
window is open or somebody holds its title or an edge. So none of the ways to such a menu opens one, and while the window is moved a timer says for the
thread that it goes on.

Its title bar is as dark as Windows' own, or as `dark_title` says; the screen stays on while the game runs unless `keep_awake` is off (`system/comfort.rs`). With `quiet_behind` on, the game is silent while another window is in front, by Windows' volume mixer (`leonida-native-sound`, `quiet.rs`).
Its icon is made from the pictures in the game's folder (`system/icon.rs`).

Before the game's window there may be a small one, while graphics programs are compiled (PC_RENDER.md, "Pipelines before play"). It stays until the game's
is in front.

## The player's things

`src/player/`, for the menu's rows. **Profiles**: `profiles.txt` in the player's folder lists them; the first has its saves where they always were, each
other one in `profiles/<id>`. `LEONIDA_NATIVE_PROFILE` names the one that plays; with more than one, `leonida.exe` asks before it starts this program and sets it (`profile_pick.rs`). Settings are everybody's. **Saves to share**: a zip in `Saves` beside the game's
program, or one put there; it waits in `import-pending` and is put in place at the next start, before the game asks for saves. What it replaces is zipped
first, nothing that is there is written over, and if a step fails everything is as it was. (Windows gives no folder another name while anybody has a
file in it open, as a virus scanner has new ones for a moment: each step waits up to three seconds for that.) A notice over the picture says how it
went. The game's own settings are in no such zip. **Logs**: the
logs, `settings.ini`, `crashes.log` and `bindings.ini` in a new zip in Mandy's `logs`, without the player's name in paths.

What would replace or delete something says so and does nothing until it is called again with a yes.

## The end

`system/ending.rs`. However the game ends, three things happen in this order: the engine is told that it is held back and then that it is put aside (it has a
routine for each, and the second waits until the first is through; together they get a second), saves on their way go to disk (eight seconds at the most), gamepads stop shaking. Then the process goes at once, with all threads as they
are. Where the window is closed or the game begins anew, a save the engine has begun and not handed in yet is let end before all that (`leaving.rs`: it is asked at its
updates whether it makes one, for ten seconds at the most, all in all; one that does not answer within a second is not waited for. One that has said that it
saves has four, or until the save is on the disk; the log says whether it is). Not where Windows shuts down or the player logs off. Nothing is taken down, for everything runs until the last moment. A game that begins anew starts the same program with the new arguments.
The player can have it begin again as it is, or with another profile (`system::again`).

If the card stops answering, what is known of it is written down and the game ends (`render/crash.rs`). The game's own reporter of crashes would send
them away; it is kept and never called.

A crash is written down first; then the same is done as far as it goes, by a thread of its own that is waited for four seconds: whoever crashed may hold
what the others need. When the game has made no progress for half a minute, a thread of the engine's ends it by a crash on purpose (it writes to address
nought at `+0x23CF683`, or without that routine at `+0x2215C35` or `+0x2215DA9`). Of such a crash the log says how far the card has come with what each
queue was given and for what it waits: which word, what value, what is there, and who has it to write (`Submission::how_far`); in which of our lists it stands
and at which program (`stood.rs`); how full its memory is; and where every thread is, a line to each stack (`leonida_native_loader::dump_stacks`).

## Threads

`system/threads.rs`. The engine lays its threads out for fourteen processors of the console. Here Windows says where they run; only their importance is
passed on, a little lower where there are few processors, and never below "below normal": what asks for "idle", as the thread that loads the streamed
world does, would wait for seconds behind other programs and the driver's compiler (`LEONIDA_NATIVE_TITLE_PRIORITIES=0`: as it asks). What the engine's arithmetic counts on is kept on every thread: numbers next to nothing are
nothing. The process asks for waits as short as a millisecond, for its own pixels, and for full speed behind other windows. With `record_side` the
engine's threads that record and send the drawing are as important as those of its jobs.

`system/cores.rs`. A processor may be made of pieces with a cache each (a Ryzen 9's two chiplets), and Windows spreads the threads over all of them. The
menu's row `cores` (`LEONIDA_NATIVE_CORES=ccd`; `free`, the default: Windows decides) keeps the process to one piece, that with the largest cache, the first where they are
alike: a wish with `SetProcessDefaultCpuSets`, not a mask, taken back at once when the row is off. The threads that make pipelines and read files are
excepted. It is offered where two pieces have six cores or more. Nothing of the kind happens by itself: on processors of the same kind some players
had fewer long frames with it, others more.

How many threads record a frame goes by the processor: half of its logical processors, six at least and eight at most. `LEONIDA_NATIVE_SUBRENDER_WORKERS=6` to `8` says
another number, `5` leaves the title its own five and its compute queue. With `auto` it is two fewer than the cores (Intel's small ones are not counted): the title's
five on up to seven cores, six on eight, eight from ten on. An added thread costs the render thread time also while it records nothing, and on a laptop with six fast cores
eight of them do not all find one. Six and seven only where the compute queue stays on with them (`LEONIDA_NATIVE_ASYNC_KEPT`, by itself on NVIDIA's cards): without it the
card waits for what fewer threads record, so there `auto` changes nothing from eight cores on. Not measured yet, so it has to be asked for.

Where a processor has fast and slow cores, `LEONIDA_NATIVE_THREAD_PLACES=1` has the threads that draw and record prefer the fast ones, and the two no frame waits for, which
decode films and find ways for people, the slow ones (at least four of them): wishes again, by what the engine makes a thread for. Left where Windows puts them are the
engine's workers, which do both kinds of work, the sound, the thread that loads the world, which would bring things later, and our own threads that make pipelines
ahead: one of those on a slow core may hold the lock of Windows' file of pipelines while a frame waits for it (`driver_aside.rs`). In samples of a drive through a city the
two threads behind a frame were 0.3 % of what the game computes, the one that loads the world 0.4 %. Not measured in play yet, and off.

## The network

`system/network.rs`. None for the game. What the game would send are reports about crashes and about how it is played. Sockets, connections and requests answer with an
error; names are answered only as far as this computer knows them by itself.

## Playing together

`crates/leonida-native-online`. The session is the usual engine's, not one like it: its `build.rs` takes `crates/leonida-hle/src/online*`, `settings/online.rs` and
`apps/leonida/src/game_actions*` as they stand, over the same engine (`crates/leonida-coop`). So a player with this engine and one with the usual one are in the
same game, by the same invitation. What these files ask of the engine around them is in the crate's `src/`, and what the crate asks of this program is `Host`,
given once at the start (`panels/session.rs`): whether F1 is open, the pad as the game has it, a copy of the saves with none being written
(`saves::copy_to`), and that the streets are the host's (`engine/crowds.rs`: how many people and cars the player wants counts for their own alone).

- **Alone nothing is there**: no thread, no socket, no byte of the game changed. The first Host or Join looks for the place in the game's update, gives the session
  engine the game's address, copies the saves to `<data>/7952987A/online` and connects.
- **Its turn** is where the game runs its cheats, on the game's own thread. With the trainer on (`trainer = on` at the start) that place is the trainer's, whose
  actions are the same files, and it passes the turn on; without it the game's call is changed when the first session begins (`install_live`).
  It is the last call in the function that reads the cheats' buttons; the call of that function, and how it begins, stay the game's, for a mod with a trainer
  of its own looks for them. Whichever is there first, both have their turn once in an update.
- **None of its 1 509 addresses is in a function this engine has taken the place of.** Three are at one this engine can hook: `0x2370F50` (the weather's fix, off;
  only the call to it is looked at, to know the build), `0x67E110` (the darker corners: ours calls the game's own), `0x18EDFA0` (a test's camera).
- **Over the picture**: small pictures painted once, which the present places anew every time (`docs/PC_RENDER.md`, "Panels").
- **Keys**: `online_chat` and `online_accept` of `controls.ini`. While a line is typed the game gets no key, pad or mouse (`panels::takes_all`).
- **The end** tells the others first (at most 0.7 s, `ending::last_things`), after a crash too.
- `LEONIDA_ONLINE=0` takes it away; the other variables are the usual engine's (`docs/online.md` of the repository).
- `cargo test -p leonida-native-online`: two programs without the game meet, talk and part on this PC.

## Layouts of textures

`system/layouts.rs`. The textures in the game's files, and those its processor writes, lie in the order they were made in. The engine asks a library
for that order: which one, how large, where each level begins. That is arithmetic about the game's data (`leonida_native_formats::texture`), answered in the form
the engine reads. The card's own textures have nothing to do with it.

It goes both ways: the game lays rows into a texture (`laid_out`), and takes a level out of one (`taken_out`). It does that when the card has worked out
where the water of a river goes, for whatever swims in it: 64 by 64 texels at a time. (Until 12-23 it was told that there was no such function, and what
swims in a river heard of no current.) The four questions it was never seen to ask have no answer yet; the log says which one if it does.

## Films

`system/movies.rs`. A library that comes with the game plays them. It is the processor's code alone. It is mapped beside the program and gets what it
asks for from Windows, its memory from the engine's heap, and its threads from us.

`skip_intro` has the first film of a run, the one before the menu, end as it begins, and with `all` the menu's moving pictures too (`system/skip.rs`). No other: the
televisions of a saved game open theirs before the world is drawn, and stayed green where those were left out. `skip_start` presses A until the world is there.

## Input

`crates/leonida-native-input`. Ten functions of the engine's, one level above the console's library, are ours: they give it one pad, which all pads, keys and
the mouse are together, and the keyboard, all read once as a frame begins. Pads come through XInput, Sony's directly (triggers, light bar, touch pad,
feel). A report to one of those that did not go out is sent again: it may be the one that stops the motors. Keys and mouse follow `bindings.ini`; where
the game can take them as they are (the camera, menus, the map, driving), it gets them so.

What the player wrote into `bindings.ini` is theirs. A line that is not understood is left out by itself, and the panel (F1) says which. A file that
cannot be read is played without, never written to, and counts as soon as it can be. Another text takes its place only as a whole and once it is on
disk. "All as it was in the beginning" keeps what was there as `bindings.ini.old`.

### External controls

A mod that brings its own keyboard and mouse is found by itself: JF PC Native Controls by its file, before Mandy's own controls are put in place (not with
its `PhoneOnly = 1`, which leaves keyboard and mouse to Mandy), another one only if it has the camera's turning and the input's update in the game's code
before this engine is put in. Mods are loaded after that. `LEONIDA_NATIVE_CONTROLS=external`, set before the start, is for one that is not: a mod that
comes later, or a program beside the game. It wins over `LEONIDA_NATIVE_MNK` and over the choice in F1, which still shows the kept one. Mandy's own
controls, the keys as a pad, raw mouse input, the mouse's camera and the key pictures stay off then, and Frame Warp has no turning of the camera to go by.
The engine's keyboard, F1 and the other panels, and controllers stay as they are; if F1 keeps controllers off, choose Auto there first.

It loads nothing. If nobody has the keyboard and the mouse then, take the variable away and start again. The log says `input: external keyboard and
mouse`.

## Sound

`crates/leonida-native-sound`. The engine mixes on the processor and plays through Windows by itself. Three things it had left to hardware are ours, on three
threads at the mixer's importance: its waves (XMA2), its streams (Opus), its reverb. The mixer never waits for a decoder; when a voice is about to fall
silent it decodes a frame itself. Every ten seconds the log says how many voices began, and how often something was late.

The engine plays on the output Windows names, if that has spatial sound (`endpoint.rs`). If it has none, or another program has it for itself, the others
are tried, each also in plain stereo. The engine looks again only when Windows reports another output, so somebody here tells it to, every two seconds
while there is no sound at all, and when the right output can be had again.
How many loudspeakers there are the engine asks Windows itself, and picks its layout by that. The log says both ("Windows mixes for … channels").
On headphones it takes two channels or eight, so an output that says it is headphones and is set to 5.1 (some sound cards) counts as loudspeakers.

On a 5.1 output whose surround speakers are rear ones, Windows drops the side channels the engine asks for: they are asked for as rear ones there (`LEONIDA_AUDIO_51_REAR`, on unless `0`; the usual engine's `rear_speakers.rs`, built into `leonida-native-sound`).

## What nobody has

`system/absent.rs`. A few functions the program names and never needs, or only for tools and reports: the console's library for requests over the
network, AMD's for its upscaler on the console, the console's memory by its pages. Each has a stand-in that answers with an error, and the log says
once which was called:

    the game calls <name>, which there is none of

## Memory written after it was given back

`LEONIDA_NATIVE_HEAP_CHECK=1` (`system/heap_check.rs`) sets a trap for a mistake that shows only much later, elsewhere: blocks the game gives back to its main
heap are filled with a pattern and kept for a while. One that is not as it was filled when its time is over was written to by somebody who had no
business there any more; the log says what was written, when, and who had given the block back. It costs some speed.

`LEONIDA_NATIVE_HEAP_CHECK=2` (`system/heap_watch.rs`) is the other trap, one that changes nothing of what the game does: it writes down who took each small
block of the heaps and who gave it back, and looks at a block whenever it changes hands. A free block's first word says where the next free one is; a
single write into a block that was given back therefore breaks the list, and what crashes is whoever comes two blocks later. The watch tells a block
that was written to after it had been given back, one that is given back twice and one that is handed out twice, each with everybody who had to do with
it (`+…` in the game, `ours+…` in our library) and with the block before it. (It found what "Memory the card is shown where it lies" tells: a block that two
threads had though nobody had given it back.) It is for the mistakes that need the memory to be used again at once, which the first trap prevents.
When the program crashes, the report shows the words the registers point at (addresses in the program by their place, which names an object's class),
and with this trap whose the memory is.

## What the launcher reads

When a session has ended, the player's launcher goes through its log and shows which version ran, as which console, how fast it was, where it was held up
and whether the card was lost. It looks for the words of the programs it was made for, so some lines are there for it (`src/session.rs`): the console,
the folder of the saves, the sum of the program's file, the settings and the driver's room for programs at the start, each without a time in front; and
every five seconds how long frames took, how many draws they had and how much of the card's memory is in use, under the name `leonida_native_gpu::host`. Their words
have to stay as they are. Everything else in the log says it in its own.

## Checks

| | |
|---|---|
| Unit tests | All: `cargo test --release --locked -p leonida-native-pc --lib -- --test-threads=1` (some measure time or the processor's work, and fail now and then beside others or on a busy PC). Parts: `cargo test -p leonida-native-pc --lib system::`, `settings::`, `engine::`, `start::`; `cargo test -p leonida-native-input -p leonida-native-sound` |
| Input's places against the exe | `LEONIDA_NATIVE_TEST_PROGRAM=<exe>`, `cargo test -p leonida-native-input program_tests -- --ignored` |
| The table against the exe | `LEONIDA_NATIVE_TEST_PROGRAM=<exe>`, `--ignored the_table_is_the_programs` |
| The trainer's places against the exe | the same, `--ignored every_place_is_the_programs` |
| The program made from the exe | the same, `--ignored the_games_exe_becomes` |
| The saves' files | `LEONIDA_NATIVE_TEST_SAVES=<a copy of a configuration's folder>`, `--ignored the_saves_there_are` |
| The imports against the exe | `LEONIDA_NATIVE_TEST_PROGRAM=<exe>`, `--ignored the_program_asks_for` |
| Descriptors against the engine's own function | the same, `--ignored the_engine_reads_a_word` |
| Every file of the game's | `LEONIDA_NATIVE_TEST_GAME=<its folder>`, `--ignored the_games_own_files` |
| Textures kept by earlier versions | also `LEONIDA_NATIVE_TEST_UNPACKED=<cache>/dstorage`, `--ignored earlier_versions_kept` |
| What is in the program | `cargo tree -p leonida-native`: no `leonida-native-gpu`, `leonida-native-hle`, `leonida-native-shader` |
| In the game | `build_own.sh <branch> <tag>`, `render_run.ps1 -Own -More 'LEONIDA_NATIVE_HEAP_CHECK=1'`, on a copy of the saves |

## A build that knows how it is played

The compiler can lay out and inline a program by what really runs often (profile-guided optimization). That takes two builds of `leonida_native.dll`:

1. One that counts: `LEONIDA_NATIVE_PROFILE_TRAIN=1`, `-Cprofile-generate` in `RUSTFLAGS` and `--target x86_64-pc-windows-msvc` (so that build scripts do not
   count). It is slower. Whoever plays it gets `profile/play-<process>.profraw` in an earlier port's folder, written once a minute and at the end
   (`system/training.rs`).
2. `llvm-profdata merge` makes one `.profdata` of those files (`rustup component add llvm-tools`), and `-Cprofile-use=<file>` builds with it.

`scripts\build_native.ps1` does both: `-Train`, then `-Profile <file>`.

What was counted fits the source it was counted with. A function that changed since is built as without it; after larger changes somebody plays again.
