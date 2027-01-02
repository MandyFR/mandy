# The PC renderer

The game's own renderer decides what to draw; on the console it wrote packets for the console's graphics chip. Here the engine's functions that wrote
those packets are ours, and they make ordinary Direct3D 12 calls on Windows: `crates/leonida-native-pc/src/render`. The device the engine asks for everything,
its queues, lists and fences, the loading of the game's textures and the picture on the screen are ours as well. Nothing stands between the engine and
Direct3D, and nothing is translated while the game runs: its shaders were rebuilt once, as PC programs, and lie finished in a pack.

The rest of the system is in `docs/PC_SYSTEM.md`.

## The engine's functions

`hooks.rs` has the table, with `hooks_rays.rs` for ray tracing: 85 functions. A place is compared with what this build of the game has there before the first one is changed; one
difference and nothing is changed, and the start stops with an error.

* **Ours**: draws (five kinds), dispatches (graphics and compute contexts), clears, copies, queries, barriers, structures for rays and their memory.
  The engine's code does not run.
* **Passed on**: waits for other queues, writes behind the work, segment ends. The engine's code runs and puts them into its own list, which is an
  object of ours; our list ends before them (see "Submission"), but for two the engine itself does not wait for: a list closed for another one of the same segment, and a word that says how far the card came.
* **Listened to**: lists taken, a texture's first use in a segment, the writing of a view's record, entries of its ready tables, the arena, buffers made, unlocked and released, the end
  of a query segment, the end of the frame.

Calls are entered with every argument register and the vector registers kept. Nothing unwinds into the engine: a panic is counted, the call
returns. A hook of a context that comes from inside another of the same context is refused and counted (`busy`).

A yes or no among the engine's arguments is one byte; the rest of its register is whatever was in it (`hooks::yes`).

## The engine's state

`engine.rs` has the places in the engine's context that passes write and the flushes read: targets, viewport, scissor, topology, vertex and
index buffers, root tables and constants, the pipeline or the program, and the mask of what changed. The mask is used for the engine's tables
only; everything else is compared with what our list has.

There is one main graphics context (`+0x75DEFE8` points at it) which other code of the engine borrows, one graphics and one compute context for each
recording thread, and more for async compute: 11 in all, 9 without async compute. A recorder belongs to a context, not to a thread.

Constants with nothing bound have a record of their own at `+0x75E7540` (views at `+0x75E7570` and `+0x75E7598`): an empty slot is named by
these, never by nought.

## The card

`card.rs`. A console has one graphics chip and its game never asks what that can do. A PC has any card, or several, so this is asked first: shader model
6.6, a million views (binding tier 3), memory filled in piece by piece (tiled resources tier 2), mesh shaders and
enhanced barriers. The first card that has all of it, in Windows' order for games, is the one; if there is none, the game does not start
and the message says what each card lacks. Memory of the card's that the processor writes in place (resizable BAR) makes it faster, and is asked for too;
without it what the processor writes goes to the card by copies ("Memory", "Without Resizable BAR"). Ray tracing out of ordinary programs (DXR 1.1) is asked
for as well: without it the game runs with ray tracing off ("Light without rays"). `leonida.exe` then makes programs in which every ray hits nothing
(`nvidia-32-without-rays`), as such a card refuses one that traces, whatever else the program does. The same goes for barycentrics, a pixel's weights in its
triangle, which Intel's Arc A series has not: such a card gets programs that ask for none (`intel-32-without-barycentrics`, `pack/README.md`).

Each card that is asked has one line before it is judged, in the words of the usual engine (`abilities.rs`, one file for both): its driver's version, what it
has and what it lacks, with 64-bit atomics on typed images, what could stand in for them (rasterizer ordered views, typed loads of R32G32_UINT) and
doubles among the questions. "It lacks" is what the driver says: a no may also mean a driver from before the question. "Not answered" is a question this
Windows' Direct3D does not know. Nothing is decided by that line.

Where Windows or the driver has no such heaps, NVIDIA's driver may still make them through NVAPI (`cvv.rs`, setting `nvapi_cvv = on`, `LEONIDA_NATIVE_CVV=1`; from the
next start). It is asked only if the setting is on, and is good enough if it shows the processor more than 256 MiB, which is what a card without resizable
BAR shows. Those heaps then are what the renderer's memory for the processor is placed in. The log's `space:` line says how much of the
card's memory the driver shows, and how much of that is free: a card can show less than it has.

The device and the queue for graphics are made here, before anything asks for one, with the debug layer (`LEONIDA_NATIVE_D3D12_DEBUG=1`) or the record of
what the card is at (`LEONIDA_NATIVE_D3D12_DRED=1`) in front of it if they are wanted.

## The device

`device.rs`. The engine asks one object for everything it draws with, by the places of its methods in the console's table (160 of them). It was found
to call 45 of those; it calls them through twelve copies it keeps of the device's address (`+0x75DEFF8` to `+0x75DF048`, and `+0x8759D00`), so
the object itself is ours and not a few of its methods. Everything else in the table answers "not there" and is said once in the log, with who
called it (`objects::missing`). Methods that give back a structure get the place for it first and the device second.

What it hands out is what the engine's own code goes on with. Nothing on the card is made for it:

| asked for | is |
|---|---|
| a buffer or a texture | an object that says what it was described as and where it lies in the title's memory (`resources.rs`): in memory the engine has, at a handle of our loader's (see "The files' textures"), or in memory of its own from the title's allocator |
| how large something is | the console's answer, by its way to lay out textures (`sizes.rs`): the engine checks its files against it |
| a view's record | ours, see "Records"; a sampler's is a number in 16 bytes (`samplers.rs`), a target's says object and view (`targets.rs`) |
| a pipeline | the description in the words of the list on disk (`created.rs`) |
| a queue, a list, memory for lists, a fence | see "Submission" |
| a root signature, a heap for queries, a signature for indirect commands | an object that is only there: ours do without theirs |
| what it can do, its screens | what the engine's data and programs are made for |
| the beginning of a frame | see "Pace" |

**An object's place is never memory of something else later.** The engine's code (and ours) looks at objects it may have let go of; the places are ours
for good, the first thing in one says whether an object is there, and a place rests until 1,024 others were used. So a texture of ours goes when the
engine lets go of its object (`Hears::gone`), and no thread has to look for those that went.

### Pace

`pace.rs`. The engine tells its device how long a frame is to be and waits for events: the beginning of a frame, which it only looks at, and the
turn of the picture, for which it does wait before each present. One clock stands for both. It ticks once in the length of a frame, counted from
its start, so being late once does not add up; an event happens once a tick; and what has happened since the last wait is not waited for again. The
length is what the limit in the engine's settings says (`frame_rate`, `LEONIDA_NATIVE_FRAME_RATE`), from the moment they become current, and not what the engine
asks for: that is whole refreshes of a screen of 60, and for the limit before the last change, because it asks before it takes over new settings.

A picture that waits for its turn was made of input read before that wait. So where the limit holds the pictures, the next ticks begin later by what they
wait, before the game reads its input (`before_input.rs`), and an eighth of a frame is left for the turn itself (2 to 4 ms), for a tick or a drawing that
takes longer. The pictures come at the same times as before. Six turns are looked at before the ticks are moved, and where more than half of them waited
for nothing, the card or the processor is the limit and no tick waits. With Reflex on an NVIDIA card the driver's sleep does the same
(`LEONIDA_NATIVE_REFLEX_LIMIT`), and this rests, as it does while the wait is ours (`lead.rs`) or Intel's library has the ticks; so it is for other cards,
for Reflex off and for Streamline, which is not told of the limit. The line `pace:` in the log says how many ticks were held. Worked out with a simulated
engine; not measured in play yet.

Frames that take longer than a tick would be shown as they come, one after 15 ms and the next after 25. With `frame_pacer` (`LEONIDA_FRAME_PACER`, on unless
the player turns it off) one that is ready early is held until the usual time between frames has passed; a late one is never held. That is the usual
engine's own pacer (`classic/steady.rs`). It stands aside while pictures are generated, while `refresh.rs` counts by the screen and while the game rests
(`evens`). Reflex hears that the frame's work is handed over before the hold, and Frame Warp turns the picture behind it. A scene's `measure` says in its line
`shown` by how much one picture took longer than the one before.

`stay_under_screen` (`frames.rs`) lowers that rate where the finished frames, generated ones too, would be more than the window's screen shows: a little
under its rate (116 for 120 Hz, 138 for 144), divided by how many pictures there are to each of the engine's frames now, and never under 30. The screen's
rate is what Windows says of the one the window is on, asked again when that changes. Off unless the player turns it on.

`total_frame_rate` (`LEONIDA_NATIVE_FG_FRAME_CAP`; `LEONIDA_FG_FRAME_CAP` is handed on to it) is the player's own number for the same: the most finished
frames a second, generated ones too. The engine's rate is that number divided by the pictures there are to each of its frames, never under 30 (or the
number itself where that is less): four to each under a cap of 60 still shows 120, and F1 says so. `auto` is `stay_under_screen`. The lowest of all limits
counts. Unlimited unless the player chooses.

`refresh.rs` counts by the screen instead: `sync_interval` has every present wait for so many of its refreshes, and `pace` keeps each frame of the world
for the same number of them: it goes after the refresh it is due after, and is seen at the next. One that comes up to a refresh later is seen as soon, and
the next is counted from the same place. `auto` looks at how fast frames come while none is held (96 of them): if four of five come within a whole number of
refreshes, and holding all that come sooner makes them take less than 12 % longer, they are held for it; else they are shown as they come, and `frame_pacer`
does its part. At 144 Hz 51 frames a second become 48, and 44 stay. They are let go when more than a quarter of them is late, and (not on Intel's cards, where nobody measures it) when the card needs 15 %
less than the time it is given (`work.rs`): then 32 frames are looked at, and if they come no faster, the processor is the limit, and it is tried less and
less often, every 768 frames at the least. Without that, too, it is seen now and then what the PC can do by now. More frames than the screen shows are held
at one for each refresh, and let go only for being late: with `auto` there are never more than the screen shows. It holds no frame longer than 60 ms, so at
60 Hz a place with fewer than 20 a second is shown as it comes, and at 144 Hz one with fewer than 18. A number of refreshes has no such limit. How long a
refresh is comes from eight whole ones that are waited for; if that is not what Windows says of the screen, they are waited for once more, and the log says
so. If both came out too long, Windows' own number counts. It is measured anew when the window is on another screen, or that has another rate; if that
happened while the window was minimised, as soon as it is back. A screen that cannot be waited for (it is off, or the PC slept) is tried again every five
seconds. Where frames are generated, whoever shows them sees to the time, and `pace` does nothing.

The wait lies in the present, so the figures (F3) show it as PRESENT with a card that has little to do. Menus are not paced: frames of fewer than 200 draws,
if thirty in a row are, as the open map has about that many; `frame_pacer` does its part there. With `pace` or `sync_interval` no present tears (but where frames are generated, or while
the screen cannot be waited for), whether `auto` holds
frames at that time or not, and a screen with a variable rate (G-SYNC, FreeSync) follows the game only while that is allowed: such a screen needs neither
`pace` nor `sync_interval`. `idle.rs`: with `pause_idle`, a game that is paused and untouched for that long makes five frames a second until somebody
touches something. That is a longer wait in our own clock; the card's clocks and power are not touched.

## Memory

`space.rs`. The engine has one address for processor and card, does arithmetic on it and stores it in views. So the card has the same space:
reserved buffers of 4 GiB, one every 2 GiB; card memory stands behind the 64 KiB granules that hold buffers, from the first buffer there until
six frames after the last one went (frames that count, see below). It is card memory the processor writes in place (`GPU_UPLOAD`, resizable BAR).
On a Mac a window is one granule shorter (`wide`): D3DMetal keeps 32 bits of a buffer's length for its raw views, so over one of 4 GiB they have no bytes
at all and every raw read is nought. Measured there with D3DMetal 4.0 beta 4: 4 and 8 GiB read nought, 4 GiB less 64 KiB read right; typed views read
right over all three.

* **What the engine only writes lies in the card's memory. What it reads back lies in ordinary memory, with a copy on the card.** The processor
  needs 649 ns to read a word of the card's memory and 10 ns for one of its own; with the whole block of the frames' data (220 MiB: arena, frame
  heaps, the pool of materials' constants) on the card the game ran at 12 frames a second. So the first 120 MiB, which the engine only writes, are
  the card's, mapped, and the last 100 MiB behind them (three frame heaps, pools of transforms, the lasting data of what is placed in the world) are
  ordinary memory: one stretch for the processor, for the engine takes one address from another to get the card's.
  The card never sees the ordinary part, so Windows is asked for it at the very address where the card's ends. (Before, both were heaps and lay so by
  luck: in 16 of 94 logs none of thirteen pairs did, and all 220 MiB were ordinary memory. One PC measured 2 to 3 frames a second
  less in such starts.) Addresses for both are kept beforehand, in two pieces: the first is let go for the driver, which takes the first free ones that
  are long enough, and nobody gets the second (`Kept`). (Before, something else lay there in 3 of 8 short starts of 2.2.5 on an RTX 5090, whose driver
  is 621.47, and in none of 9 since, played in turn.) If something lies there all the same,
  such a stretch is found by making some of both kinds in turn until two of them lie in a row. Windows gives rising addresses, Linux falling ones, where it is
  the *next* memory of the card that lies before the ordinary one: all pairs are looked at. (Before, only the two of one try were. So under
  Wine all 220 MiB were ordinary memory, in every log there was, and the sizes of dispatches with them; an RTX 3080 read some of its pages as they had been
  before, and hung in the first scene, three times with a size from there.) Where none is found and the card is seen to read ordinary memory wrong (`alike.rs`),
  or is an NVIDIA card under Wine (one read none wrong in one start of six), all of it is the card's.
  Windows gives the engine the block anywhere, over the beginning of a window too. Then what lies behind that is shown in both windows, as with buffers.
  (It was refused at first, and one PC, where it lay so in ten starts of twelve, had a sky and no world.)
* **The engine says when the card is to see the copied part** (`cached.rs`). On the console it is memory the processor keeps in its caches, which the
  card does not look into, so the engine has them written back over each stretch it is done with (`+0x4E4B670`, a loop of `clwb`, called from 33
  places: the frame heaps and the lasting data once a frame in a job (`+0x2678250`) the card waits for, single draws as they are described). That is
  where the bytes go to the card's copy: 17 MiB a frame on the street, nothing watched or guessed. Reading them over the bus instead cost the card 1.5 ms
  of a frame at 2560x1440 (lists of culled things, cables).
  The engine forgets one thing: `+0x35A3B80` says a draw's block is done and then writes the draw's record of 92 bytes behind it. The function that puts
  the draw into a batch says so again; the record of a draw that goes into none stays in the caches, from where it reaches the console's memory by itself,
  for the caches are small. We say it at the call (`draw_described`). `LEONIDA_NATIVE_RENDER_CACHED_CHECK=1` finds such things: it keeps what was said, and
  at each turn of the frame heaps looks whether what was written by the turn before has been said since, by whom how much, and now and then
  at all of the memory. What is left there are the links between the free pieces of the transforms' pools, which are the processor's own.
  Of the lasting data hardly anything changes from one frame to the next (0.3% on the street). `LEONIDA_NATIVE_CACHED_LASTING_DIFF=1` keeps what the card was
  given last and sends the lines that are others now (a block of 64 KiB that somebody was done with a piece of since then goes whole); `=2` sends all and counts.
  By itself all of it goes every frame: to compare took longer than to send.
* **The frame heaps' turn does not overtake the copying** (`turns.rs`). With each frame the engine counts on (`+0x302810`), starts that job, and soon
  after turns the heaps (`+0x26784B0`: its variables name the memory of the frame after). The job reads the variables as it comes to each heap, and
  nothing keeps the turn from being first; on the console the job was over in time. Copying takes longer: 0.7 ms a frame, and 34 ms in a build with
  counters in every loop. There a job copied heaps that had just begun anew, the frame's own data never reached the card, and it drew with what two
  or three frames before had left: arms without skin for single frames, and in the strand hair's programs numbers of descriptors that are none, which
  lost the device (an MMU fault, always at the same instruction). So what is to be copied is written down at the count, a job takes the oldest frame
  that is left, the counts reach the card's queue in their order, and a turn that would use a heap again before it was copied waits for that or does
  it. `LEONIDA_NATIVE_RENDER_LATE_FRAMES=<ms>` has every job come so much later, to see that it does no harm.
* **The newest bytes win.** Of two that write a line back from a cache none can put old bytes over new ones; of two that copy, one can. The job copies the
  lasting data whole while threads go on with it, so it looks behind every 64 KiB whether somebody said meanwhile that a piece there is done, and
  copies those again.
* **Without Resizable BAR** (`carry.rs`): the memory behind the engine's buffers is the card's alone, and what the engine writes for it is copied there by a
  queue of our own. Nearly all of it goes through one function (`Space::write`), when the engine says that it is done with a buffer: some 70 writes with
  10 MiB a frame. Whoever submits lists lets their queue wait for what was written before, and a word the engine's processor says for a queue
  follows the copies too. What the processor writes all the time (the frames' data, tables of views, constants) lies in ordinary memory that the card
  reads over the bus. What it reads of a buffer it reads in the engine's own memory, where the copy came from; the log counts writes that came from
  elsewhere. `LEONIDA_NATIVE_RENDER_GPU_UPLOAD=0` without `nvapi_cvv` does the same on any card.
  The bytes wait for their copy in pieces of memory of 8 MiB, a piece or more for each list of copies, however small. Eight are kept; when all are on their way,
  the next is made while every thread that writes stands behind it. (That such pieces are in long frames, of 7 to 15 ms in one call, others report from an
  RTX 3070; we have not measured it.) The log's `space:` line says how many were made and how long the longest took. So a list
  goes on in the piece the one before it ended in, eight are made at the start, and more are made and let go of while nobody has to wait for that. On an RTX 4070
  Laptop made to go by copies, four games in the order without, with, with, without: 32.4, 32.1, 29.5 and 31.6 ms a frame, so no slower; 34 and 53 pieces
  made without it, the longest in 13.9 and 29.9 ms with every writer behind it, and nine in each game with it, the longest in 5.4 ms with nobody behind it. `LEONIDA_NATIVE_COPY_ROOM_SHARED=0`: as before.
  The part of the frames' data that the processor reads too, 100 MiB, has its like in the card's own memory (`mirror.rs`;
  `LEONIDA_NATIVE_RENDER_FRAMES_ON_CARD=0`: not). The copy beside the card stays: what the engine says it is done with goes there and is marked, in lines of
  64 bytes, and the marked bytes go along with the next lists or the count of the frame, before either. All of it goes, not only what is another now:
  the card writes into the frames' heaps too (some 1 MiB of them was never the same on the card as in the copy), and lines left out for the processor had
  written the same before kept what the card had put there. (With them left out one run in nine lost the card.) A word that a queue waits for and nobody was seen to say is passed on behind such copies too.
  So have the pages that contexts fill while they record (constants, tables; `filled.rs`; `LEONIDA_NATIVE_RENDER_PAGES_ON_CARD=0`: not), 27 MiB. Nobody says of those
  what is done, but a context takes room in its page from the end downwards, and the card reads none of it before the segment is submitted: what was
  taken since the last segment's end goes along with this one's lists. Looked at as pages came back, 13.2 million pieces of 64 bytes in two runs: 1189 were another
  on the card, each in one of the two places where the engine writes 24 bytes for itself (what to let go of once the page comes back).
  One thing is written behind the end of the segment it was taken in. A pass that draws meshlets takes three tables for them (88 KiB). When its context has had more
  than half of the pages it may have, the engine closes the list in the middle of the pass (`+0x93250`) and goes on filling the same tables behind it (`+0x399a10`);
  the card read there what an earlier frame had left, with a number that was right. So a thread's tables go along again, whole, at every segment's end while its
  pass has them, and once more at the end behind that (`LEONIDA_NATIVE_RENDER_TABLES_AGAIN=0`: not). Read in the engine's code, not seen in the game: the line
  "the engine's sizes" counts such lists, with Resizable BAR too, where they do no harm. A fourth block from the same function (`+0x5574d60`: 0x240 bytes, the
  dispatches' numbers of groups) is not concerned: it is written and given back before the close.
* **Crawling** (`crawl.rs`): on a few PCs the card reads what the processor wrote into its memory in place hundreds of times too slowly: half a frame a second,
  1.9 s of the card's time a frame, nearly all of it in programs that read buffers. By copies the same PC had 54 frames a second. Nothing the card, its
  driver or Windows says tells such a PC apart, and why it is so is not known. So where the frames looked at (`clock.rs`) take the card 180 ms or more, and it is not more than a tenth over its memory, a
  note goes into `card-by-copies.txt` beside the settings, the log says so, and the next starts go by copies. If the card crawls by copies
  too, the note says so and they are not tried again. It counts for this card, driver and Windows; `LEONIDA_NATIVE_RENDER_GPU_UPLOAD` goes before it.
  Such a PC crawls from the first picture of the world on. A card that needed less than 90 ms at three looks while somebody played (a look comes with every
  3,600th frame, so that is some minutes) and crawls then is a full one, and nothing is written down. The notes of 2.2.3 and 2.2.4,
  "copies" and "no use", which did not tell the two apart, no longer count: a player whose PC does need copies sees it crawl for one start more, until the new
  note is there, and one whose card was only full goes without copies again from the next start on. NVIDIA's cards under Wine never go by copies for a note's sake: the frames' data would be ordinary
  memory, and one PC lost the card at both starts that did so.
  On Intel's cards with Intel's driver the card's clock is left alone (`LEONIDA_NATIVE_RENDER_TIMES`), and until 2.2.8 nothing of this came about there. The same frames are
  looked at by the processor's clock now: a frame took the card as long as the graphics queue had work (from when a batch of lists was given to it, or the one before was done,
  until it was done: `lead.rs`). That is never less than the card worked, so under 90 ms it is a good look as before. It can be more, for a queue also waits. So 180 ms or more count only
  where somebody is at the world with no menu before it, threads of the engine slept for the card through half of those frames or more, and what they waited for programs and textures
  that were not there yet, all together, is a quarter at the most. A full card is told apart as on other cards. The log has a line of each look: "by the processor's clock, each of 8 frames".
  No such card is known that copies help. One A750 was played both ways with Resizable BAR: 8 to 11 frames a second in place and 7 to 10 by copies, in no more than 640x360. At some
  100 ms a frame it is below the mark here, so no note is written for it, and it has another illness.
* **Under Wine** Direct3D 12 is somebody else's, and tiles of a reserved buffer go another way through the driver than buffers of their own. Whether the
  card reads there what the processor wrote is looked at (`alike.rs`): once as the first frame is over, with memory that nobody else has, by each of a
  tile's 16 pages, through a window and as a buffer of its own ("at the start the card ..."); and later now and then in the memory in use. The log
  has both. (Two players on Linux with NVIDIA cards had broken pictures from the first scene on, and lost the card as the world began; in one the card read
  a size from the frames' data that the engine had never written.)
* **The title's own memory is shown to the card only where somebody needs it** (`Space::show`, `Wants`). Some buffers are the processor's and the
  card's at once, without a word when one of them has written; those lie in the title's own memory, which the card reaches over the bus. So do the rows
  of a texture that the processor reads in place (`InPlace`), for as long as the engine has the texture. (Where the card has memory of its own from a
  buffer that is just gone, the rows wait for a later frame's end, 60 of them at the most: `rows for the processor lie where the card has memory of its
  own` in the log is what never got there.) And so does what is named by an address of
  which nobody said what lies there, or until when: rows for one copy, results of queries and clocks. The piece of 16 MiB around it is opened as a
  whole, but only the granules asked for are shown, and it is kept who needs them and which bytes were named.
* **Streamed memory is not.** Windows opens memory for the card by its address, and then reads the first byte of every page and writes it back (`pieces.rs`):
  what another thread wrote there in between is lost, and the page never goes back to Windows. So only pieces that were opened when they were new are
  shown. In streamed memory lie the dents of cars: the engine makes a mesh's vertices anew, in memory both processors use, when something hits it. They get
  a copy when the engine has filled them, like any other vertices (`Buffers::filled`). And a view of streamed memory that no buffer was announced for yet
  shows the place on the card where that will be. (Until 12-23 each such page was opened by its address. In the log that was "did not go back".)
  What still is says so in the log ("OpenExistingHeapFromAddress1"), with who asked and what came of it; memory that does not go back to
  Windows names those of them that lie over it.
* **A buffer of the card's alone takes their place** (`Space::hold`) unless a buffer that both use, or something named beside its bytes, lies in the same
  64 KiB. What was named within its bytes was this buffer, before the engine said so, or is gone: no two things lie at one address. The engine writes a
  buffer's views before it says that it made it; a view nobody has said anything about for 0.2 ms shows the title's memory until then
  (`Views::settle`), and when a buffer takes the place the views written before are written again (`Views::moved`).
* Until 12-23 the whole piece stayed shown for good: after a few changes of the lighting's settings its work buffers lay behind the bus, or partly nowhere,
  and the picture was blurred, dark, and took up to five times as long. The log's `space:` line counts what is named and which buffers lie with
  others; `LEONIDA_NATIVE_RENDER_SPACE=1` writes down each (`vtest\named_memory.py` reads that).
* **With one of AMD's cards under Linux it is opened portion by portion** (`space/portions.rs`, `pieces::later`). There the system's driver looks through every
  page that was opened by its address each time a list goes out, and nothing of it can be put away (`Evict` is for the card's own memory under Wine). So what
  is open costs with every submission: on an RX 9070 some 9 µs for each MiB, 5 frames a second with all 3.7 GB open, and 54 to 57 with this, as measured where it comes
  from. **In this tree it was not tried on such a card.** A block of the title's memory is a reserved buffer, and portions of 512 KiB are opened and laid into it
  as somebody asks for bytes in them; its addresses on the card stay the same, and what is closed reads as noughts. A portion is closed when nobody has asked for 300 frames,
  and after twice as many each time it came back, 4,800 at the most (`Space::close_unused`; only while the card is known to be through with older lists).
  What does not ask anew each time keeps its portions open: a view in one of the engine's slots (`Space::pin`) and a buffer that both use. An address given to the
  card without a length opens the 4 MiB behind it (`Space::ahead`). For the same reason files go to the card with one list at a time there, not three.
  It is on by itself where Mesa waits for its mappings (`radv_wait_for_vm_map_updates=true`, which the launcher sets for such a card), for without that a list may read a portion before
  it is there; the log has a warning where the word is missing. `LEONIDA_NATIVE_PIECES_LATER=1` does it all the same, `0` never; `LEONIDA_NATIVE_PIECES_CLOSE=0` closes nothing. The log's
  `space:` line says how much is open, and for whom. On Windows nothing of this is ever so: a heap opened by its address does not go into a reserved buffer there, and the card is lost with the first.
* **There, memory the card has open does not go back.** What is no piece (the rows of a texture that the processor reads, in streamed memory) is opened by its
  address too. From the moment such pages are given back that driver refuses every list, whatever is in it: the picture stands still and the sound goes on. So they are lent for as long
  as they are open (`pieces::lend`), and `memory::empty` leaves them. They are opened by 64 KiB, for Linux keeps pages that came at different times as several mappings, and
  what lies in two of them cannot be opened as one. If the card is lost all the same, the log says what is open and not there (`Space::not_there`).
* **Memory goes back.** Granules are dealt out of heaps of 4 MiB, the first heaps first; one that nothing was in for 300 frames or five seconds
  goes back to the card (all but twelve), and at once when the card's memory is short. Places in the windows still show a heap's tiles after their buffers went, so before a heap goes those are pointed at
  nothing: they read as noughts, and no stray read finds memory that is somebody else's or nobody's. (On a Mac at a tile of noughts: D3DMetal leaves
  a place as it was when it is told that nothing is there. `Mapper::noughts`.) The field that structures for rays lie in
  does the same with blocks of 2 MiB (`field.rs`). (Until 12-22 nothing went back: at 2560x1440 a trip from the street to the beach left 3.5 GB of
  heaps for 1.4 GB of buffers and 1.6 GB for 0.2 GB of structures, the card's 12 GB ran over, and the game went at 3 to 5 frames a second.)
* **The reserve goes by the card.** With at most 10 GiB, or on a larger card with less than 256 MiB left, 16 MiB of free granules are kept ready, wherever they lie,
  and no empty heap stays while more than 20 are free; else it is 32 MiB, and up to 48 in empty heaps. (In a simulation of two recorded runs: some 30 MiB
  back.) Short begins with less than 768 MiB left and ends with 1 GiB. `LEONIDA_NATIVE_RENDER_RESERVE_IN_HOLES=0`: the same reserve on every card.
  **The reserve follows what single frames take.** A frame that takes more than is free makes the rest itself, one heap after the other, and everybody who wants memory waits for it. So the
  reserve is a quarter more than the most one frame took lately (the last 600 to 1200 frames), up to 96 MiB, 48 on a card with little memory, and 32 on one that is short of it. `LEONIDA_NATIVE_RENDER_RESERVE_FOLLOWS=0`: it is as large as ever.
  (Until 12-29 a larger card gave its empty heaps back as soon as it was short, which the textures of a street that is being loaded make it; the
  frames that needed heaps then made them one by one.)
* **What no hole takes goes beside a card of 8 GB that is short**, into ordinary memory the processor writes in place (`SPILL`), and likewise with Ray
  Reconstruction once 1.75 GiB of buffers are on it. Something has to go there then; else Windows chooses what, late, and brings it back later still. What
  lies on the card stays there. Only with `LEONIDA_NATIVE_RENDER_BUFFERS_BESIDE=1`: measured on an RTX 4070 of 8 GB it cost 10 ms of the card's time a frame. Not without Resizable BAR.
* **The first buffers' heaps are made ahead** while the engine starts, 832 MiB where 6 GiB are free (`LEONIDA_NATIVE_RENDER_FIRST_HEAPS=0`: none).
* **The size of a heap** is `LEONIDA_NATIVE_RENDER_HEAP_MB`: 1, 2 or 4 (4). In the simulation 2 gives back another 18 MiB and 1 another 38; but with 1 a
  player's card fell from 25 fps to 10.8.
* **The holes in the heaps are not a matter of how granules are dealt.** Any granule fits any hole, so while buffers grow the holes are used up: in a run of five minutes 27 to 43 MiB
  were left when the buffers had most (2,029 of 2,056), and 330 to 490 when many had just gone (1,580 of 2,072), ten seconds later. In a simulation with that frame's buffers and as many holes,
  the fullest heap first gave 13 MiB back of 274 on average, whole heaps for large buffers 4, heaps of 2 MiB 39, and none of them anything at the peak, which is when the card is over its budget.
  Only moving what is left gives the rest back:
* **Buffers close up on a card with little memory** (`space/close_up.rs`), by themselves with at most 10 GiB, and while the card's memory is short. What is left in the emptiest heaps moves into
  the holes of the fullest, and the empty ones go; 64 MiB of holes stay for the next buffers. An address stays what it is, for what changes is the tile behind it. Only what the processor alone writes
  moves: every view for shaders to write, copy of a list's and answer to a query is noted by its 64 KiB (`Space::card_writes`), and a heap with such a one in it stays, until its buffer went. The
  bytes are copied first, by a queue of its own; a granule that was written or let go of meanwhile stays out of it. The place changes between two lists on every queue
  (`Submission::between`): the queue that maps waits for all that the card was given before, graphics and compute, and what it is given later waits for the mapping. The old memory goes
  when that is done and six frames are over. Eight MiB a turn, four turns a second. Two players' logs had 199 and 308 MiB free in such heaps (cards of 8 and 10 GB, both over their
  budget), and the 4070 Laptop here 371 of 2076: less the 64, that is the most it can give. What it gives in the game is not measured yet, nor how many heaps something the card writes holds back: the
  end of the log's `space:` line counts both. `LEONIDA_NATIVE_RENDER_CLOSE_UP=0`: they stay; `1`: with any card, and under Wine too.
* **A frame counts only when the card is through with the older ones** (`ends.rs`). What lists used goes to others six frames after nobody wants it any
  more: granules, textures, views and their places, structures for rays, memory for the processor's copies. That is long enough while the engine waits
  for the card, which it lets fall two frames behind. But a loading screen goes by at four milliseconds a frame while another thread still fills a
  list; lists there took up to 58 ms, and six such frames are over in 25. So all these counters go on together (`Renderer::frame`), and only when the
  card is through with every list that was begun before the last three frames that counted (`Submission::through`, which pipelines go by as well). Until
  then a frame of the engine's changes nothing. After a hundred frames and ten seconds they go on all the same, and the log warns: there is a list that does not
  end. The log's line with the frames says how many did not count.
* **When there is not enough**, Windows puts some of it away into ordinary memory, and what it put away stays there for a while after there is
  room again. It begins with what counts least, and by itself Direct3D counts only textures that are drawn to for more than the rest: structures
  for rays in a heap of ours went first, and the light then read them from there, at 3 frames a second. So those come above everything, the
  engine's buffers beside the drawn textures (`card::stays`), and the textures of the files are the first to go. For that they count a step
  less than what Windows leaves as it is (`card::goes_first`; not with 6 GB, inside a processor or under Wine): what DLSS, frame generation and the driver
  make for themselves, and textures only shaders write, were level with them, and Windows took either. (Where this is from, with 12 GB asked for more than they
  have, a frame had taken 764 ms with DLSS's own memory put away, and 50 without; not measured here.) Every five seconds the
  log says what lies on the card and beside it.
* **The old pictures go before the new ones come.** After a change of some settings the engine gives up 2 GB of pictures and makes as much in one
  frame. A texture that is given up otherwise waits for six frames to pass; both sets were more than the card had, and who went through such
  settings quickly had one more with each, until there was no memory at all. The engine puts the new ones into the memory of the old ones: so when it
  makes their *objects*, neither the card nor anybody who records for it uses the old ones. That is the moment (`Textures::make_room`, from
  `Hears::made`): when 256 MiB are waiting, the renderer sees to it that no list of its own is begun that the card is not through with
  (`Submission::still`; none can be begun meanwhile), takes the old ones out of every view (the engine's tables have records of them for longer) and
  lets them go. It takes a millisecond to come to that. If it does not in 20 ms while a list waits to be sent, or 500 ms when every list is sent but the card is not through, the frames pass as before. A texture somebody still holds waits too.
  The log tells of both (`pictures anew: …`). When a list first *uses* a new one it is too late for this: others are begun by then, and may have
  copies of views of the old. Doing it there lost the card after eighteen changes.
* **One change at a time.** The next change of a setting goes to the engine when less than 512 MiB of the pictures before are left to go
  (`settings::asked`).
* **Nobody waits for memory.** Memory of the card that the processor sees takes 0.35 ms for each MiB to make and 0.25 ms to give back, whatever
  the size of the heap (a heap only the card sees: 0.2 ms). So a thread keeps 32 MiB ready and gives back what is not needed (`Space::work`).
  Putting tiles behind addresses is work of a queue, done 0.1 ms later (`mapper.rs`). The processor needs none of it: it writes through the
  heap's own address. The card's queues wait for it before the next list, on the card, if it is not done yet (`Submission::run`).
* **What is to be mapped goes to that queue in one go.** One call and its signal take 40 to 60 us, for one tile or a hundred, and until 12-23 each buffer had
  its own, under the lock all others wait at: when a street came into sight, 283 of them took 12 ms of a frame of 38. Now it is only written down, and a thread
  that does nothing else takes it to the queue a moment later, or whoever submits lists before that. Of a place that was asked for twice the last counts.
* **The strands of hair get memory where they lie** (`hair_pieces.rs`). The engine has one buffer for those of everybody in sight, 45 to 120 MiB by its
  settings, and deals it out anew in each frame: some parts from its beginning, some from its middle, and in every other frame one that ends with it. The buffer stays whole at its
  one address, and memory comes behind 2 MiB of it when a part first lies there, right behind the engine's own dealing, before anybody can record work with
  the new places. A piece that has memory keeps it as long as the buffer lives. One that never had any reads as noughts (tiled resources tier 2,
  which every card here has). Another size, other code, a part that ends outside or memory the processor shows in its place: then all of it has memory, as before. The log's
  lines `hair:` say how much has. `LEONIDA_NATIVE_HAIR_PIECES=0`: all of it from the beginning.
* A buffer the processor fills is copied there when it is made and at each unlock (`buffers.rs`). At six places the engine fills large
  buffers from the first byte on and unlocks them without a word about how far: of those only what it wrote is copied (`written.rs`). The list of
  which lights reach each cell of the view is a seventh: room for 2.1 MiB, and the grid says how many numbers were put into it.
* Memory both read and write at any time is shown to the card where it lies (a placed cross-adapter buffer over it). That takes whole granules of
  64 KiB that Windows gave in one piece. The title commits its heap for both processors page by page, so for this mode it is laid out larger and
  committed in granules, and those the card sees are not given back (`system/memory.rs`).

**Never ask Windows about memory (`VirtualQuery`) on a path that runs in every frame.** It walks to the end of the region of the same kind: 136 us for
64 MiB, 2.1 ms for the title's gigabyte. One such question for each word a queue waits for, under a lock, brought the game from 50 to 10 frames a
second. `files::word` reads one without asking.

The programs name constants by an address below 2 GiB. Constants above get a second, short address that shows the same memory. The stretch for those is
taken as the program begins (`space::keep_low`): where Windows deals addresses out from the lowest on, a PC on which its randomizing of them is switched
off, the drivers and the engine fill it while the game starts. If there is none, the log says what lies there.

The stretch is 1 GiB, and a granule keeps its second address as long as it has memory, so in a long game all of them are given out (in the logs of 36
players after 2 minutes to 98). Constants that get none are copied (`kept.rs`), once until they are written again. The copies need low addresses too:
64 MiB of the stretch are for memory of ours alone (`ASIDE`). Without that the constants were read back from the card for every draw: in one log 17 MB in
the few seconds in which a frame took 44 ms instead of 33.

(On a Mac what the card writes at one address is not seen at another: [macos.md](../../docs/macos.md), "Two addresses of one memory".)

The space spans 47 bits; only stretches that hold something are reserved. A view must begin at a multiple of its element, counted from its buffer's
beginning. That is given by where the buffers begin for all elements but one: **texels of 12 bytes** (three floats). For those there are more windows
over the same memory, which begin one and two granules earlier (a granule is 4 more than a multiple of 12), so that one of the three fits any
address (`Space::on_twelve`). They are made on demand; the log counts their granules.

### Constants

A PC card takes constant buffers on multiples of 256 bytes, the console's on 16. So: constant buffers get memory on 256 when they are made
(`hooks.rs::constants_memory`); the pool of materials' constants hands out blocks on 256 (`pool.rs`, and see Sizes); where the engine asks its allocators for room
for constants of a frame, the number in its code that said 16 says 256 (`on256.rs`, 18 places); constants inside the files' memory are copied once and kept until their 64 KiB are written again (`kept.rs`, which tells by
`Space::stamp`). Whatever is left is copied for the list that uses it and counted (`beside`). Copies of constants that the card itself writes would go
stale; no such constants are copied since they lie on 256 from the start.

### Sizes

The engine has fixed sizes for what it keeps constants in, measured with 16 bytes from one to the next. With 256 they fill up faster, and nothing
of the engine's says so. **Whatever has a fixed size and holds constants has to be watched.**

* **The pool of materials' constants** had 18 MiB, of which the old path used 3 to 13. With blocks on 256 it ran full within four minutes, in
  one burst of 18,000 blocks as the camera came close to the player. The engine's own way of taking a block then answers with the address 16
  bytes before the pool and marks everything up to its cursor as taken for good. Now it has 64 MiB: the engine reads how large the parts of
  the frames' data are to be at one place (`+0xA943918`) and how they are shared out from a list of numbers in KiB (the eighth of the first
  argument of `+0xCC8170`); both are raised before it reads them, and the block, the pool, its map and the views of all that come out right by
  themselves. When it is full all the same, everybody gets the same spare piece at its beginning: a wrong colour, not a wrong write.
* **Pages of the frames' memory** (216 of 128 KiB): a thread that finds none sleeps a millisecond at a time until the card is done with the oldest
  one. A street takes 65 a frame. The log says how long threads waited.
* **The frame heaps** (draw records, transforms, lists of instances) stop the game when they run over; they hold no constants. The log has the
  most a frame used of each.
  At the start the thread that draws may ask for room before the first thread has given them a size (nothing of the engine's keeps it from that, and
  two players' games stopped there a second after they began): it waits until they have one, 15 seconds at the most (`heap_room`).
* **Memory for lists**: one object for a page, see Submission.

## Textures

`textures.rs`. A target, a depth texture or one that shaders write is a texture of ours, made from the engine's description in the PC's own layout
**when something is first done with it**: it is bound as a target, copied into, or a barrier of the engine's says that shaders write it next. The
engine makes 1,190 of them while it starts, 4 GB at 2560x1440 (on the console, too, their memory is dealt out up front); a frame works in 380 to 540, about half
of that. Views written before show nothing; `Views` notes them by the object, and `Views::born` writes them anew when the texture is made. A use
that is missed shows as something missing in the picture, never as a card that stops. The log counts the textures nothing was done with yet and
those of them that have a view for shaders to write. One of the game's files that is copied into becomes ours at its first copy, and begins as the
file's: what is not copied over stays.

A depth texture cannot be written by shaders on a PC. One the engine writes so has a twin for each plane (`Tex::twins`) in a plain format; it is copied
there before and back behind. (Before the programs whose code writes every texel of a plane, whatever was there, that plane is not: `layouts.rs`, `whole`.) The engine's formats 118, 119 and 120 are 16-bit depth with stencil and its two halves, which D3D12 has not: the 32-bit ones stand in.
(The light classes depend on it: a program writes each block's class into a depth texture, and the lighting's draws test for "equal". Without the
twin whole blocks of 128 pixels stayed dark.)

**A twin is there only when shaders write it.** The engine says of nearly every depth texture that shaders may write it, of its maps of shadows above all, and
writes few: in three frames of a street at 2560x1440 14 to 16 of 165 to 232. Twins made with their textures took as much again as those: 395 MiB there, of which
those written needed 30 to 50. (The interface's depth is 3840x2160 with a stencil, 40 MiB and as much for its twins, and no shader writes it.) So they are made when the engine's
barrier says that shaders write the texture next (`Textures::to_be_written`). Nothing is in them before that, for the texels are copied there first; views for
shaders to write through show nothing until then, and whoever records waits until they do. With at most 10 GiB twins no shader wrote for 1,200 frames go again: nothing is in them
either, between the copy back and the next one there. The log's line of the textures says how many have twins, and how much those without save.
`LEONIDA_NATIVE_TWINS_WHEN_WRITTEN=0`: all from the beginning, for good.

### Textures ahead of need

What the entry to the world wants, some 650 at once, a thread makes while the game loads, from what the last run wanted (`targets_ahead.rs`).

In play the engine first draws into a small texture when it is needed: a shadow map of a lamp that comes near, above all. Whoever records made it then and
stood for it, a tenth of a millisecond as a rule and many when Windows was busy with the card's memory. So one or two of each kind that comes again lie ready
(`target_spares.rs`): of a lamp's square shadow maps after the first, of anything else after the second. Nobody ever did anything with them, so one that is
handed out is what would have been made. They take 24 MiB in all at the most, 6 on a card with at most 10 GiB, 2 when that one is short of memory and none
when another is full; none that would take more than a third of that. A minute after the last of a kind was wanted they go. Who takes one
waits for nobody. The log's line of the textures says how many were made and used. `LEONIDA_NATIVE_TARGET_SPARES=0`: each is made when it is needed.

### What the processor reads

The game's code reads a few textures the card draws (the exposure, what lies under the crosshair, a map's tiles). It lays exactly those out in plain rows
(word 11 of the description is `0x100`), one level and one slice; 68 at the beach. At the end of a frame in which the card wrote one, its rows
are copied to where the title expects them, over the bus into its own memory (`Tex::in_place`, `Recorder::rows_in_place`): 9 MB and 0.38 ms a frame. Items
of the engine's that read a level of any other texture are copied into a block of the title's when the engine asks (`copy_item`). The title reads
either a frame or more later, without a fence. The phone's photo is read by its item's pitch (`read_back.rs`, `photo_rows`): the engine took its rows to
lie as close as their pixels, which slants a photo whose rows do not end on 256 bytes.

### Programs newer than the player's pack

A pack is made once by each player. Where a fix in `shaders/replace` leaves a compute program's bindings as they were, its new code is also in the
program (`shaders/programs`, `render/renewed.rs`) and takes the place of the pack's; the pipelines of just those programs are made anew.

One of them, `0aa7934094794dbf` (animation graphs, worked out in rounds), does so on AMD cards under Wine and Proton alone (`renewed.rs`,
`ROUNDS_ON_RADV`; `card.rs` says which card it is). It is in no pack: a pack knows the card, but not Wine.
`renewed/rounds.rs` runs it on this PC's card and on WARP against the same sums done by the processor.

### The lamps' shadows

With "Ray-traced local shadows" above Low, seven programs share an atlas of tiles of 8 by 8 pixels: five trace, two filter. The lighting reads it as byte / 255, but
got the root of the visibility with the frames it was gathered over in the two lowest bits: dark tiles stood out in the shadows and light leaked in beside them.
It gets the visibility itself now, and the next frame's traces read it back by the inverse (`shaders/replace/shadow_atlas_byte.hlsli`). The seven change
together, or the tiles of one are wrong for the next.

They come from here (`renewed.rs`, `LAMPS`): `build.rs` compiles the pack's sources with `LEONIDA_NATIVE_PLAIN_LAMPS`. Without that word they come out byte for byte
as they were, which is how a pack has them. So no pack is made again; the next start compiles seven pipelines, once. The way back is
`LEONIDA_NATIVE_LAMP_SHADOWS=0`, from the next start. `renewed/lamps.rs` has the tests. Nobody has looked at it in the game yet.

What stays: two translated programs, for lights whose shadows come from the screen alone (`e6ac855a4cddb16d`, `eb9a057a81d18c42`), still write the root, without
the frames. The lighting has their half shadows too bright, as before, and a tile that goes from them to a trace begins too bright for some frames. And if a driver
refuses one of the seven, the pack's own of that one runs beside the six others.

### The sun's shadows stay low on an RX 6000

With "Ray-traced sun shadows" above Low the title traces the sun in its tiles with three other programs (`7ec122fc9eedf367`, `693d1d787d4a22eb`,
`ffd9788ba9fec033`). All nine logs of a Radeon RX 6000 (six models at least) that ran them with 2.2.7 end with the card lost, eight of them within a minute, and
none of 33 logs that name none of the three. That the card stood in these three is not shown: eleven programs were open in each of those logs, the three among them.

So on a card of that generation under Windows the title gets low and no more, whether the preset asks for more, `settings.ini` or F1 in the middle of the game,
and also where the title has more by itself (`settings/mod.rs`, `on_this_card`; the rule is `keeps_the_sun_low` in `leonida-native-menu`, `does.rs`). It goes by
the kind of the card, so graphics inside AMD's processors of the same kind are held too; no log of one is known. What the player chose stays his choice: his file
keeps it, F1 shows it and says beside it what runs. The log says what was wanted in one line ("stay low though"), and its list of settings has what runs. Who
counts logs by this setting: where a player changes it in the middle of the game, one line has what was chosen, and the one behind it ("the engine has
already" or "changes") that it is low. A lost card is not put down to it either, for it had not run.

After 2.2.7 the three were changed to walk with one ray query each (2.2.7 had up to 36 of them). Whether that was it nobody knows: no such card has run them
yet. `LEONIDA_NATIVE_SUN_STAYS_LOW=0` lets the choice through to find out; once it is shown to hold, all of this can go.

### Leaves in the sun's shadows

The sun's ray traced shadows (`RTShadowTrace32*`, twenty programs of `shaders/replace`) cut leaves out of their cards: `sun_uv_alpha.hlsli` tests the
leaf's texture at a hit, as the lamps' pass does. They come with the pack, not from here: the lists of lighting tiles they read have another word since
then, and a copy with the old one would undo that. `renewed/leaves.rs` runs the test itself on this PC's card.

For every leaf a ray touches the test opens three views by numbers out of the material's record: the numbers of the corners and the corners as raw buffers, and
the texture. The title takes such a leaf as solid in these programs and opens none of them. Cards of AMD's are lost in this pass, and `7ec122fc9eedf367`, one of
its programs, is the last that had begun; why is not known. `LEONIDA_NATIVE_SUN_LEAVES` is there to find out whether the test has a part in it. It is for AMD's
cards alone, and for three of the twenty programs, those of the tiles with an eighth, a quarter and a half of a ray a pixel (`7ec122fc9eedf367`,
`693d1d787d4a22eb`, `ffd9788ba9fec033`; `renewed.rs`, `SunLeaves`). The other seventeen have the same test and keep it, so a card that is lost with `0`, too, is
not lost in the test of the leaves in these three programs, and no more is said by it:

* by itself the pack's own run, as they always did: the leaf is cut out of its card;
* `checked`: the same picture, but the list of strides is asked first. It has a number for every place that shows a buffer and nothing for any other, so it tells
  a buffer from everything else, and no more than that: not a texture from constants. Where one of the three places is not of the kind it is read as, the leaf
  is solid. That a place ever is of another kind in play is not shown;
* `0`: nothing is opened, and a leaf throws the shadow of its whole card. Trees and bushes have coarser, darker shadows where rays draw them.

Any other word changes nothing, and the log says so. The forms are made with the engine, so no pack is made again. A preparation goes by the word
(`leaves_asked_for`): before play all pipelines are looked at once more, and only those of these three are compiled. Whoever lets that end has the form from the
first picture; whoever goes on at once has it later. (On other makers' cards they are looked at once more, too, and nothing is compiled.) The old ones stay on
the disk as a rule; what only the version before this one asked for may go, as with a new version ("Pipelines before play"). The log says at the start which
form the card gets, and warns where a pack's program binds other things than the form, which then does not run.

### 16-bit values two to a dword

The console's mesh programs pass 16-bit values two to a dword. In the pack each is a component of 32 bits of its own, and NVIDIA's cards keep room for every
component a mesh program declares. On NVIDIA's cards under Windows (`LEONIDA_NATIVE_HALF_PAIRS=0`: not) `leonida-native` makes a second file beside the pack,
`render.packed.pack` (`make-pack --packed`): the mesh programs with such values, and the pixel programs behind them, in a form that passes the dwords as they
are. The pixel program weighs the halves of the three corners itself. The pack is not touched, and no player has to make it again. The renderer opens this file, and the one
of the next section, only where the notes beside both say that it was made for the pack that is there (`render/beside.rs`): when a new version has made its pack
and not yet such a file, or could not, the one of the version before is left out, and the log says so.

A pipeline takes both forms or neither (`render/packed.rs`, `Recipe::packed`):

* a packed value's name is a digest of what is in it and where. Two programs that do not agree on that, or a packed one and a usual one, have no value in
  common, so `values.rs` keeps the usual pair, and D3D12 itself would make no pipeline of them;
* where a shorter program, a mod's or a folder's runs in the place of either, the pair stays usual;
* the two forms of a program bind the same, byte for byte, or the packed one is not taken: root signature and tables stay as they are;
* targets of several samples a pixel, and pipelines with a vertex program, stay as they are;
* what the driver refuses or crashes on is made of the usual pair, from then on (`broken.rs`).

The picture is not the same to the last bit: the pixel program's own weighing may round a 16-bit value the other way than the card's does. On an RTX 4070 Laptop
that was 5 of 2,048 values of a triangle seen at a steep slant, each by the smallest step there is, and none face on (`emit/packed_tests.rs`). What is read flat
is the same bit for bit.

Counted over all of the game (1.0.2.1): 13,896 forms (4,328 mesh programs, 4,784 pixel programs with and without the quad mask), all made and taken by Microsoft's
validator, 463 MB, about two minutes on ten threads. Of the 99,323 pipelines in the list 32,243 have a mesh and a pixel program; 10,067 of those, of 4,894 pairs
of programs, are packed, none for want of agreement left out, and hand on 23 % fewer components in all. 63 stay usual for a shorter program.

The pipelines of such pairs have another name, so they are compiled once more, and the usual ones stay on the disk: `=0` has them back at once.
The classic renderer has the same as `LEONIDA_HALF_PAIRS`; `docs/design.md` has what it gained there. It is on by itself in both.

### Several lanes in a thread

NVIDIA's cards run a mesh group 32 lanes at a time. In the pack a group of 128 threads is one of 32 that go round the whole program four times, one round behind
the other, each waiting for its own reads. On NVIDIA's cards under Windows (`LEONIDA_NATIVE_SHADER_LANES=0`: not) `leonida-native` makes a file beside the pack
within seconds, `render.woven.pack` (`make-pack --woven`): 29 mesh programs whose threads take two or four of those lanes side by side (`emit/bitcode/weave.rs`). Their reads go
out together, and what the lanes compute alike is computed once. (NVIDIA's own advice is a group of 32 threads that loop over the vertices, with the loop unrolled
so that the reads overlap. Direct3D ties no thread to an output: which thread writes a vertex makes no difference.) The pack is not touched.

Such a program runs in the place of the pack's own where both bind the same, byte for byte (`render/woven.rs`). It hands on the same vertices and triangles, bit for
bit, each at its place: what one is not proven so for is not in the list. What the driver refuses or crashes on is made of the pack's own, from then on. The packed
forms (`LEONIDA_NATIVE_HALF_PAIRS`) are made this way too with both switches on. A program that hands on too much for its usual form stays as it is.

Whether a program gains depends on what it does: one with much behind branches, or with loops whose length its data says, can take three times as long with four
lanes. So the list (`LANES` in `leonida-native-pack`) has those alone that were quicker with each of four kinds of made-up inputs on an RTX 4070 Laptop, in two runs, both forms
and the usual one by turns: three measurements in four below 0.99 of the usual form's time (`render/mesh_forms.rs`, run by hand). There they take 11 to 48 % less
time, 21 % in the middle; the usual form against itself was within 2 %. 161 programs were looked at, those a frame spends most on among them.

In the game, whose data is other data, four more gain by it: `adc5c689b0552cc2`, `89a622617919c92a`, `a6a6702e5c2a8ba9` and `df4b2c7798c14c90`, which draw much of a
street. By day, at 1440p with DLSS Quality and rays on an RTX 4070 Laptop, the pass they stand in (three targets and the depth) took 2.89 and 2.92 ms with two lanes, 3.08
with four, and 3.13 to 3.16 in four runs with one. The time of a program that is not the card's limit just then is not saved: with two lanes for six of the dearest of
the pass with six targets, that one took as long as before. It is on by itself. `LEONIDA_NATIVE_PACK_LANES=<hash>:<lanes>,...` has the file made with others, to
measure with.

The pipelines of these programs (some 190 of the 99,323 in the list) have another name, so they are compiled once more; the usual ones stay on the disk: `=0` has them back at once.

### Leaves at night

The program that gathers the indirect light over the frames (`34fb51b8a0312e82`) takes a point's light from the four texels of the frame before that it
came from, by depth, kind and direction. The title's own shows this frame's few rays as they are where none fits, and keeps a light for one frame only where
that of the nearest probe is unsteady: the program that gathers the probes leaves a number from 0 to 15 for it with each point. Leaves in the wind have both
all the time. At night, by the light of a few lamps, they flicker (issue 1216).

Ours (`shaders/replace/light_nearby.hlsli`; after a description of what another port does there, written anew) changes the diffuse light, most of all of leaves (the stencil's kind 3):

* leaves keep a light that fits for 8 frames whatever that number says;
* where none of the four fits, leaves take the light of the frame before from a texel or two further on, by the same tests, counting for 8 frames at most (4 where the point
  mirrors: its reflections go by the same number and have no light from nearby). For leaves a direction up to a right angle off will do;
* all else, and leaves for which that finds nothing either, take the mean of this frame's light round the point, of its kind and at its depth.

The second is not for every point. Ground that comes out from behind a wheel finds light within two texels only along the wheel's edge as
it was, so a thin ring stood there; with the light from nearby for leaves alone and the mean for all else it is gone.

`renewed/nearby.rs` runs it on this PC's card with a made-up picture, and, given a player's pack, beside the title's own program: where a light is found and it is not
on leaves, all eleven things written are the same. At 2560x1440 a run took 0.77 ms where the translated program took 0.85; with a fifth of the points without a
light 1.16, with none at all 1.21, against 0.85 for both. NVIDIA's cards had the translated program in their pack until version 5; it has a form with its views
at registers now (`.compute.tabled`). Nobody has yet looked at leaves with it in the game.

Its mean of the light round a point reads four places at a time. One after the other each is waited for, and all eight at once take so many registers that it is
slower again. Beside itself as it was, with made-up inputs and the same words written, it takes 4 to 18 % less (RTX 4070 Laptop).

### Views at registers, and loads round a branch

The sun's shadow in its cascades (`191ecaed66eea3b1`) is ours too, and looked its views up in the descriptor heap by number, constants as raw words among them. NVIDIA's
cards now have it with its views at registers and its constants as constants (`.compute.tabled`): 24 % less where a tile has all kinds of surfaces, 45 % on plain
ground, the same words written. The projected decals' tiles (`e4a9f58e3acfcf7b`) have it too: 4 to 5 % less with one or two decals on a tile, 9 % with many. Two translated programs have their loads elsewhere (`emit/by_hash.rs`, `LOADS_MOVED`): `a53a7977fe762268` asks ahead of a branch
for the first four loads behind it, 7 to 8 % less; `2dc364df5d3278b8` loads what one side of a branch alone reads on that side, 2 to 6 % less. It is a matter of the
program: the same moves gave nothing in `940c2635dc1312f4`, and cost up to 3 % in the fog's march. All off the game, with made-up inputs (RTX 4070 Laptop).

The light of the lamps on the picture (`48e74d16cbfa45e3`, one draw over all of it) is ours on NVIDIA's cards: 41 to 45 % less than the translation, with 96 lamps
made up over 256 by 256 pixels, 16 rounds. It is compiled exact, which costs nothing here. Of 4.2 million values of light 85 are not those of the exact
translation, by the last bits, and none once it is the half float the picture keeps. The translation it stands for has fast floats, and 1,461 half floats (0.035 %)
other than the exact one; so has the pack now beside the pack before. (One round of inputs gives NaN in 10,516 values where the exact translation has a number: the pack before did too, in as many.) The word that is always 0 is added to the rows of its constants, as the translation does (`USER_ZERO`);
without it 51 % less was measured. The other cards have the translation.

The march through the volumetric fog is 32 programs of one source, one for each kind of tile. Seventeen are ours on NVIDIA's cards (`fog_tiles.hlsli`): every
kind without the two height ramps but one, `7c1419b5888b6d38`, which stays the translation, and two with them (below). A kind has often a few dozen tiles on the
picture, 40 of `481d8caa494c661c` in rain at night, and the dispatch then takes about as long as its longest ray. So what a step reads goes out in a few bursts,
not one read behind the other. In the game, on one RTX 5070 Ti (3840x2160 with DLSS Quality and its model K, the Series X's settings, rays on, no generated
frames), the fifteen without the ramps together took, in two drives with the translations and two with ours: 2.28 and 2.20 ms, then 1.39 and 1.41, in a storm at
15:00; 1.26 and 1.26, then 0.80 and 0.81, in a street in rain at 13:00; 1.18 and 1.14, then 0.76 and 0.76, there at 21:30; 1.10 and 1.10, then 0.78 and 0.78,
under clouds at noon; 0.70 and 0.71, then 0.54 and 0.55, by lamps at 23:00; 0.40 and 0.40, then 0.27 and 0.27, in the city at noon. The whole frame took 20.56
and 20.29 ms in the storm, then 19.39 and 19.76; by the lamps and in the city at noon it gains no more than two drives differ. No dark tiles and no flicker were
seen in nine places. What
`85f8e9aba7fde2a6` draws was looked at in two still views (RTX 5070 Ti, one start of each form): no dark block and no flicker; that the picture is the same is
not shown. Of older cards only an RTX 4070 Laptop was looked at, no RTX 3090. Off the game (RTX 4070 Laptop),
with made-up inputs, as many tiles as the game was seen to have and rays of at most 40 units: 24 to 34 % less for the kinds with clouds, lamps or the clouds'
sheet, 13 and 17 % for plain haze; 15 to 32 % with rays of up to 500. The code keeps its fast floats, as the translation in the pack has them: exact,
`481d8caa494c661c` won 19 % and not 26, and was no nearer. Beside the exact translation, 401 million numbers: two sets of inputs for all fifteen and a third for
two of them. The second and third are for what the first did not reach: rays that end in water, rays that begin behind the nearest depth, and steps with four
and more reads of the shadow in two cascades. 51 of a point's own numbers are more than 1 part in 1,000 off, all of them below 0.005 in size but one distance,
48.16 for 48.22, which two programs have. Slices of the fog's volume differ where two points of a cell are equally far: both write them then, in the title's
program as well, whose own two runs differ there too; elsewhere by at most four steps of a half float. And where the translation stops a ray after 4,096 steps,
both leave the point empty, but ours has written the point of half the resolution on its way (5,204 points). They are compute programs without derivatives, so
quads that are cut do not touch them. A tile is one wave of 32, and both ask the same of it: which lamps any of its lanes has, and values that are the same in
all. `LEONIDA_NATIVE_SHADER_FOG_BURSTS=0` has the translations back. The other cards have the translations.

Thick mist is made of two kinds with both ramps, `ce30cb330ef34306` and `919bafe017d59512` (the second has the lamps as well); ours since pack 8. In the game,
on the same card and with the same settings, one source of the engine and a pack with each form, two games each: the two together took 0.70 and 0.70 ms with the
translations and 0.53 and 0.53 with ours in mist by day, 0.65 and 0.66, then 0.48 and 0.50, by lamps at night, 0.68 and 0.61, then 0.46 and 0.50, on a road, and
0.82 and 0.82, then 0.51 and 0.54, in the thickest. The whole march gains 17 to 25 % there: in the thickest less than the two do, for its other kinds were at
0.23 ms in both games before, and at 0.35 and 0.33 with ours. (Why was not looked into.) Light mist has next to none of it. The frame gains 0.1 ms in mist by
day and elsewhere no more than two games differ. Four still views in each of five places, averaged by place: in four the two forms are no further apart (34 to
37 dB) than two games of one form (32 to 38); in light mist, where these programs hardly run, they are at 34.4 dB and two games of one form at 35.0 and 36.1. By
eye no dark tile and no other halo of a lamp was seen in four of them. Off the game (RTX 5070 Ti), with the made-up inputs of the fifteen and values for the
ramps on top, two sets of four rounds: 14 of a point's own numbers are more than one step of a half float off, by six at most; of the slices 8, all among those
that differ between two runs of the translations, or between these and the translations without the fast floats, as well. 667 and 117 points, each time in one
round, are of rays stopped after 4,096 steps, as above. There the two take 27 to 35 % less. These two were seen on no other card.

At the lowest setting of the indirect light the program compares no directions (its tolerance is 0). The title then leaves the weight of the light of the
frame before at nought, so every frame starts from nothing: grain that crawls. Ours keeps the weight there.

### Textures nobody writes

The engine gives up few of the textures it draws into: what the map, a photograph or a lamp in some room once needed keeps its memory. In long sessions of
players their number grows (1268 MiB after five minutes, 1794 after 95 on a card with 6 GB). The log's line of the textures says how many nobody wrote for
3,600 frames and which sizes have most of it (`stale.rs`), and how much is surely over with: another one was written since in the same memory of the engine's,
or it is as large as the pictures of a frame and none of them, or it has their shape and is larger than any (what the map and the menus draw into is
3840x2160 at every output: five of them, 169 MiB, on a player's card of 8 GB at 1920x1080 that was 150 MiB over its memory). The others may be read without being written, as maps of shadows are.

Some starts keep a second set of the frame's pictures that was drawn into in one frame of loading: 250 MiB at 2560x1440, 500 at 3840x2160 (measured
in six short starts; at 3840x2160 the three starts that had it were the slow ones).

What is surely over with counts least for Windows (`SetResidencyPriority`), so it leaves a full card before the files' textures do; a picture of the frame's
size after 1,200 frames, others after 3,600. (Sizes are compared rounded up to 32: the second set is 3840x2176 beside a frame of 3840x2160.) It counts as before as soon as something is done with it. With room on the card nothing changes. By itself that gives
nothing on an RTX 4070 (below).

### Pictures that sleep

On a card with at most 10 GiB that is short of memory, what is surely over with leaves it (`asleep.rs`): its texels are copied into a texture in ordinary memory,
which every view shows from then on, and once no list has the picture any more it is taken off the card (`Evict`). Whoever writes it has the very same one back
(`MakeResident`), with all that was in it. One picture at a time, of 1 MiB and more, including depth; the log's line of the textures counts them ("old pictures ... left a full card").
`LEONIDA_NATIVE_PICTURES_SLEEP=0`: they stay.

They need room in the PC's memory, of which 2 GiB were to stay free. The textures kept there for later (`host_cache.rs`) fill it until just that much is free, so on
a PC with 16 GB there was next to never room. For old pictures a sixteenth of the memory stays free now, 1 GiB of 16 and 2 GiB from 32 on, and the textures kept for
later give way to them. What Windows can still promise keeps its 2 GiB. What old pictures have does not count against others who ask for room there. Worked out and
tested by numbers, not seen in the game on such a PC. `LEONIDA_NATIVE_PICTURES_SLEEP_CLOSER=0`: 2 GiB for them as well.

Measured on an RTX 4070 Laptop of 8 GB that had 800 MiB too much, five pictures of 3840x2160 (160 MiB) among it, by a pass that reads all the rest
(`asleep_tests.rs`, `what_a_full_card_gains`; the medians of two runs each):

| the five | ms |
|---|---|
| count as what is drawn into does | 161.2 |
| count least, from before the rest was there or from after it | 161.3 |
| sleep | 149.9, 150.8 |

One comes back in 4 ms. That is the most it can give, for a frame does not read all there is. With 150 MiB too much Windows had moved nothing out yet, and nothing was slower.

### Textures with nothing in them

Many textures are cleared when something is first done with them, or in one black frame while the game loads, and are never used again. In a street at 2560x1440 (DLSS
Quality) 718 of 1887 MiB were neither read nor written in a frame, and 583 of them not in any of three frames; of 243 MiB of those a sample of the texels was all noughts:

| | MiB |
|---|---|
| four sheets of 2048x2048 with all their levels, and a depth texture of that size: made first of all, never touched again (the depth texture, 20, has a stencil and stays) | 105 |
| the second set of the frame's pictures, 1728x960 beside pictures of 1704x960 | 68 |
| five of the frame's size that only compute programs write, by their formats for a way to filter light that is off | 41 |
| others of at least 1 MiB | 29 |

On a card with at most 10 GiB the card itself looks through one such texture at a time, every texel of every level, slice and plane (`noughts.rs`): the largest nobody
wrote for 1,200 frames, while a frame's pictures are being drawn. If there is nothing but noughts, its memory goes (`Textures::rests`). Its views show a texture of the same size and
format that has no memory behind it (a reserved resource none of whose tiles lead anywhere), which reads as noughts and gives its size as before. Whoever writes the texture has a new
one made, as when something was first done with it, and that begins with noughts too. One somebody wrote in the moment it went comes back with what is in it. The log's line of the
textures counts them. What the card found is read once it is through with that list, and not only eight frames later: on a loading screen those went by sooner,
and the word it had not written yet says "nothing". `LEONIDA_NATIVE_NOUGHTS_REST=0`: they stay. Not seen in the game yet.

Depth with a stencil stays too: the card makes no texture without memory of that (25 of the 243 MiB).
What holds something and is not used stays, whatever it is: maps of shadows and of the world are read without being written.

### Tables that stay

Before the picture is shown the engine fills ten volumes of 33 and one of 64 texels a side, in every frame: how each light is brought to what the screen can
show, and the curves of a place. In two frames written down at 2560x1440, in a street by day and in the rain at night, nine of the eleven held the very same
numbers, and six of them were read by nobody. These nine come from three programs that read nothing but some numbers: two words of their constants, 1,840
bytes of them, and 48 with a raw view of some hundreds. `again.rs` keeps what went into each volume, byte for byte, and leaves the dispatch out while the next
one is given the same and nobody else had the volume opened for writing since (the engine opens each once a frame, in front of its dispatch). Every 240 frames
all are filled again whatever is known. The two that depend on how bright the place is are not looked at. By the card's clock the nine took 0.06 to 0.07 ms of
a frame on an RTX 4070 for laptops; what a frame gains was not measured in the game. The line "recorded" says how many stood.
`LEONIDA_NATIVE_TABLES_STAY=0`: all are filled in every frame.

### What the window shows in turn

The engine has two pictures for the window and two for the interface over them (3840x2160 at an output of 2560x1440), and draws into one of each in turn: the console's
display reads one while the next frame is drawn into the other. Here a present copies them, or draws them into the window's buffer, by a list on the engine's own queue or
one that queue waits for, before what the next frame draws. In the lists of three frames nothing touched the pair of the frame before. So on a card with at most 10 GiB two objects shown one
after the other in the same place, whose textures are alike, get one texture (`Textures::share`), and the other's memory goes: 46 MiB at 2560x1440, by its sizes. The log's line of the
textures counts them. `LEONIDA_NATIVE_SHOWN_IN_ONE=0`: each has its own. If the engine did read what it showed the frame before, it would find the newest instead. Not seen in the game yet.

## The files' textures

`files.rs` (the books), `files_card.rs` (memory, textures, the queue that copies), `files_tiles.rs` (how a texture lies in its bytes).

The engine streams a texture's levels by itself: it decides which it wants, asks its storage queue for their bytes, and writes the views. The
functions in which it took, grew and gave back their memory are replaced for good (`engine/textures.rs`), so there is no console memory for
them on the PC: where the engine kept an address it has a **handle** (`handles.rs`), which they put where the engine's own
streaming put an address.

| | |
|---|---|
| whole | all levels from one on, read as one piece; a texture that gets finer gets a new handle |
| in place | grows and shrinks under the same handle, one read for the new levels, or one for each level and slice |
| loaded | came whole with its resource; the title's memory is free as soon as the handle is there |

A handle has a row of **changes**: the levels it is to have next. The way of one:

1. Its reads land in ordinary memory of ours (`Blocks`). Requests come in any order and may overlap; bytes are counted once.
2. The thread that brings a read's last byte finds the levels that lie whole in it and lays their tiles out in rows (`Read::lay`, about 2 GB/s for
   each thread), in buffers the card can read.
3. When all reads of a change are there, and it is the handle's oldest, it is completed: a texture for exactly these levels, filled with the rows
   and with the levels the older texture has. If a read failed, or levels in between never came, the older one stays. What is whole is never given
   up for something that is not.
4. The thread `pc-files` makes the texture and sends the copies to a **copy queue** of its own. When that has passed its fence, the slots that show
   the handle are written anew (`Shows::arrived`), for the lists that begin from the next frame on ("Views that stand still"). No list of the frame waits for
   it, and no slot shows a texture that is not finished.

Such a texture is written by nobody once it can be seen. It lies in the layout COMMON for good: no barriers.

**Work that is done only once** must not find a texture that is still on its way. The engine copies tiles of a map out of a texture it has just
loaded, once, and lets go of it; on the console the bytes are there by then. A tile copied from nothing stays empty (a patch of the sea was
missing at the beach, in two visits of ten). So a slot says that something is coming (`Views::is_coming`), and a draw or dispatch that is about to
read it waits (`Views::bring`), up to 50 ms, for one that is on its way; never for one that is not there at all. What it waited for is not in the heap its list
has: it is given a copy (`Recorder::newest`).
`LEONIDA_NATIVE_RENDER_LATE_FILES=<ms>` makes all of them late, to see what depends on it.

What somebody waits for goes before everything that is not on its way to the card yet (`Card::first`), with what it builds on: whatever comes before it
for the same handle, and whatever fills a texture it takes levels from. A list takes 16 MiB or 256 textures at most, and no textures move together
while somebody waits. A player's log had a frame of 51 ms with 25.7 of them in one such wait, where 432 textures came at once and others moved. In a
test like that (`how_long_one_is_waited_for_in_a_burst`) the last of 430 textures was waited for 8 ms, and 15 to 18 while others moved, 25 at the most;
now 2 and 3.5, 5 at the most. All of them together take no longer.

Those who bring it stand under the engine's threads otherwise (`render/lend.rs`): with every processor busy such a thread may not run for a while, and
whoever waits stands still for it. So he lends them a rank above the engine's as long as he waits. In players' logs of these versions 569 waits ended
at the limit of 50 ms, most of them for a map of 128x72 the title writes anew in every frame. He lends it before he looks at anything: one of those who bring
may have stopped with the jobs in hand, and whoever wanted them with the books in his own stood there without having lent anything, and everybody who wanted
the books behind him (2.7 seconds of 2 in a test). The books, the loads and the jobs he only tries to get, about once in a millisecond, as nobody says when
one is free: so his limit holds whatever another thread is at. Up to ten tries were seen to fail in a row. In a test with the game's timer two who waited had
them within 4.2 ms in 99 of 100 cases, and 9 at the latest; eight, with 400 jobs, within 9.6 ms, and 21 of 4,000 after more than 12.

**A small picture that the title keeps writing goes along in the list that reads it** (`render/small.rs`). Of 303 waits in vain that our logs name, 294 were for one picture of 128x72 with
seven levels, which the title's processor writes about twice a frame (reckoned from one of its five addresses) and has read soon after that. It went to the thread that lays out, to the one that sends, to the copying queue
and back, and whoever recorded the work that reads it stood for all of it. A wait for a texture took 1.9 ms on average in 82 runs on an RTX 3090, and 5.4 in a drive on a laptop's RTX 4070. Now the list that is about to read such a picture copies its rows
into a texture that no other list has, in front of what reads it, and nobody waits (`Recorder::takes_along`). As every list has its own, it does not matter in what order the card gets them, and none finds
an older picture than one before it did. Work that waits for nothing takes it along as well, for the same reason, and so does a draw with a view of its own, which waited up to 50 ms. What copies the whole of
such a picture at the title's request still waits for it. What a program looks up by numbers of its material comes when it comes, as before.

The rows of a write are laid out once for all lists, by whoever is first: the thread that lays out for everybody, or one that records. Nobody waits for another who is at it, and no lock is held while bytes are
copied. So two threads that want the same write at the very same moment both lay it out. On an i9-13900K, busy with other work, fetching and laying out took 15 to 25 µs, and 37 to 48 where
nothing of it was in the caches, both in the middle; the slowest twentieth of the latter took 46 to 67. The bytes are fetched when the list is recorded: the title has said by then that they are there, and does not
write over them before the card is through with that list, which on the console reads them where they are. It holds for pictures of up to 128 KiB in the title's memory, 16 of them at a time; each gets 32 textures in a heap of their own (up to 128) and 12 places for rows (up to 48) from the thread that lays out, once the title has written it 16 times and a list has
asked for one in vain. That list waits as before, and so does every other that finds none free: it may find an older picture then, when its time is over. The regular line says how many lists took one along, how many waits fell away, and how often a thread that records was
first and how long that took at the most. `LEONIDA_NATIVE_OWN_AT_ONCE=0` has all of them wait again.

**The log names every long wait** (`render/brought.rs`): "a texture was waited for 8.2 ms, in vain: 128x72, format 41, 7 levels, the title writes it itself, ...". A wait of 8 ms or more has such a
line, once the world is drawn: 40 in a run, and no more than three for textures that look alike, for nearly all long waits are for one small picture. It says which texture it was (size, format, whether it is
one of the game's files' or the title writes it itself), how often something had come for it, and which program is about to read it: that of the stage whose view it is (or that it was for a
view which one draw brings along, or a copy of it, which wait up to 50 ms whatever it is, or for a picture for the processor, which may wait longer). Then how things stood when the wait was 8 ms old,
or as soon as it was known which texture it is; all of that is of one moment, and the line says of which. For once it is there
nothing tells any more: whether it was still to be laid out or to be sent, and behind how many others; how many lists with copies were with the card, and whether the next one was held back until Windows had memory
for a heap; and whether the engine's main thread stood still for its render thread just then (or that for a list, where `LEONIDA_NATIVE_WAITS=1` has those waits counted). To learn that nobody is waited for: what another thread has is only tried, and the line says so. The title's own are found at once. Which of the game's files it is
may stay unsaid if the wait was short: a game has some 46,000 of them, and they are asked 4,000 at a time, once in a millisecond and by one who waits at a time.
That takes some tenths of a millisecond with the books in hand: a wait of 8 ms or more may end that much later, and so may what another thread wants of the books. Nothing changes for a shorter one.
The twelve lines "was waited for in vain" come before the world is there, as a rule.

Of those who wait for a texture two do not go on without the books, and wait for them without a limit: `Files::now`, which says what a handle shows, as a copy
of nothing would lose what is in the file; and `level_image`, a picture for the processor, which then waits for the card as well. The time another thread has
the books is not taken off the texture's: its time begins when they were seen, and where they cannot be looked into at its end, what was lost is given back,
once. Both lend their rank meanwhile, and so does who asks for a texture in the title's own memory (`Files::plain`, `known`). Those who are lent one are
`pc-files` and the two `pc-loads`. The threads that read (`pc-reads`) have the books and the jobs in hand too, when they lay out what they read, and are lent
none: they set their rank themselves, above the usual one, and would be left with another.

What a handle shows for the first time goes before what makes another one finer (`Card::ahead`): while more than 4 MiB wait for the card, such first views have
a list of their own in front. Nothing overtakes what it builds on. The threads that read do the same: while urgent reads come, one of them is kept free
of those that only may be wanted (`system/reads.rs`). `LEONIDA_NATIVE_FILES_AHEAD=0`: all in the order it came.

What takes long is done outside the books' lock, which every thread that writes a view needs: textures and records are let go of, buffers made, and what the
processor reads is laid out there. The buffers a rush needed go back one by one, once each has rested for 30 seconds (`LEONIDA_NATIVE_ROWS_GO=0`: only when
nobody has laid out rows for a while, which in play is never).

**New textures in play.** Once the world is drawn a frame has 4 ms for making new ones (`LEONIDA_NATIVE_FILES_NEW_MS`), so that a turn of the camera is spread over
a few frames. But a fast drive wants some 2,900 a second, and frames of 44 ms do not let go of as many. What waits keeps its rows in the 256 MiB there are
for them, and when those are full neither the threads that read the files nor those that bring what a frame waits for get on; longer frames let even
less go. So nothing waits for that longer than 100 ms, by the clock and not by frames: then frames have eight times as long (32 ms at least), until they needed no more than their
4 ms for half a second. And while somebody waits for room for rows, and for half a second after, nothing is held at all (`NewTextures::relieve`; the log's line says how often too much
waited). `LEONIDA_NATIVE_FILES_NEW_RELIEF=0`: for as many frames as it takes.

Whole textures nobody shows any more are kept by their name in the files and their first level, for as long as Windows says the card has room (1 GB is left
to everybody else, and with more than 12 GB a third of what is beyond them), and 128 MiB of them at the most (`LEONIDA_NATIVE_KEPT_TEXTURES_MB`). When the
engine wants one again nothing is read.

**Which of them go first is learnt while the game runs** (`Store`): each has a rank, and the lowest goes. The rank goes up with how often it was wanted, and down
with its size, for bringing one back costs something whatever its size is, and a large one takes the room of many. What has gone raises the bar for all
that are let go later, so those of a place that was left long ago go in the end.

**A smaller size of a picture comes out of the larger one.** The engine goes back and forth between the sizes of a picture, and the smaller one is in the
larger one. So where a larger one is on the card, the smaller one is copied out of it there, and is not kept beside it when nobody has it any
more. Where only a snapshot of a larger one is in ordinary memory (below), the smaller one is a part of that. Otherwise it is read. The log's line of the files'
textures counts both, what was wanted again while it was kept, and what was not kept for a larger one was there. Not for volumes, nor for what the
processor reads. `LEONIDA_NATIVE_KEPT_RULE=age`: the one let go first goes first, and each size is kept and brought for itself, as before.

When such a texture is evicted from the card, its detiled rows may be copied to a snapshot in GPU-visible system memory (`CUSTOM / WRITE_BACK / L0`,
one copy queue per texture) and restored by the copy queue without reading the file again, unpacking it, or laying its rows out on the processor.
A snapshot is made when a texture is evicted from the card and may remain in ordinary memory for up to 30 seconds after that eviction, even after the texture is back in VRAM, until its TTL runs out.
Restoring the texture into VRAM does not renew it; evicting the same texture again within that time keeps and renews it. Admission only snapshots
when the card is really short of memory (`room - used < 3/4` of the reserve) or the texture has a live snapshot to renew, so an 11–16 GB card that
fits its working set does not copy cold evictions caused only by the reserve. Captures in flight hold their source VRAM until the copy fence and are
bounded in bytes; failed copies never publish a texture or enter the cache. Snapshots lie in blocks of 4 MiB, the oldest one with room first; one of more than
2 MiB takes an empty block that is long enough, or gets one of its own size. A block goes back when nothing is in it any more, some 16 MiB of them every 25 ms, so
one small snapshot that is wanted again and again keeps 4 MiB (16 until 12-29: what outlived a rush held several times its own bytes). When the limit falls far
below what lies there, that goes at the same pace: until then a new snapshot is only made where an empty block has room for it, and no old one is dropped for it.
`LEONIDA_NATIVE_HOST_CACHE` is `auto`
(default, a quarter of the PC's memory at the most, from free RAM and commit headroom up to 16 GiB), `0` for none, or a size in MiB; the log has a line of it.

Memory comes in heaps of 16 MiB, dealt out in steps of 64 KiB; textures whose finest level has at most 64 KiB come from heaps of 4 MiB in steps of 4 KiB. The
first heap with room is taken, so that the last ones run empty and go. When the card is short of memory, and when many heaps have holes, the textures that are
left in the emptiest move together: each is copied into a new place, its slots change over, and the old one goes when the last list that read it
is done. (A trip into the rain went 824 MB over the card's memory before, 52 MB with it.) What moves so only goes into heaps others are in already, and
never gets a heap made for it: as soon as one texture of a heap finds no room, the heap takes others in again, the rest of its textures stay, and it is not tried
again for 20 seconds.

On a card with at most 10 GiB that is all but full (256 MiB left, or less than none) the same goes faster (`Card::full`): the heaps are looked at every 60 ms in place of 250, the large ones go first, and six of a
kind may become empty at a time where a quarter of them is free, if the others have room for what is in all six. No more go at once than before. Two players' logs had up to 372 and 457 MiB free in these heaps
while Windows moved as much out of the card; in one, 5.6 heaps a second became empty so, of the eight that could go. `LEONIDA_NATIVE_FILES_HEAPS_HURRY=0`: the pace is as it was. What it gives in the game is not measured yet.

An empty heap stays for five seconds. While the card is short of memory it goes at once, but for one of each kind (`Heap::goes`): given back, it had to be made again a
moment later, and Windows had to put something away for that. Nothing moves into that one only to leave another one empty, its room is no reason to
choose a heap, and what goes beside the card (`LEONIDA_NATIVE_RRB=1`) does not go into it. None stays while textures go there because the card is over its limit: new
ones would go into it and be moved out again, and the card would keep all of its heaps. `LEONIDA_NATIVE_HEAP_STAYS=0`: none stays at all (what moves together gets no
heap made for it then either, on any card, so that is not quite what it was: the whole change is only measured against a build without it).

A new heap on the card has no memory at first (`D3D12_HEAP_FLAG_CREATE_NOT_RESIDENT`): Windows is asked for it with `EnqueueMakeResident` and a fence
(`Card::new_heap`). On a card that is nearly full Windows puts something away first, up to 90 ms as measured elsewhere, and the files' own thread, which makes the
textures, stood in `CreateHeap` for that with the heaps locked: whoever of the engine asks how much of the card is left (its streaming does) stood behind it. Now a heap
is made with nothing locked. **What is gained is the lock, not the time**: that thread waits for the memory all the same, before it sends the first list that writes
there, and meanwhile neither gives memory back nor says what the card is through with. (The queue waits for nothing of the kind.) On an RTX 3090 with room the
making took 0.2 ms instead of 0.8 to 2.3, and the memory of 16 MiB was there after 0.9 to 2.2 ms; on a full card it is not measured. A heap does not go back before its memory
was there. Windows counts it from the call that asks for its memory on, so nothing is added to its figure: on the same card that had grown by 1 GiB 0.7 ms after a heap of that size was
asked for, whose memory came after 30 ms. Under Wine, and where Windows will not do that, a heap is made as before; so is one beside the card.

The log's line of the files' textures ends with how many heaps were made and how long that took, how many lists waited for a heap's memory and how long, and the longest of either since
the last line: to compare, add the two up. `LEONIDA_NATIVE_HEAPS_LATER=0`: every heap has its memory at once, though no longer with the lock held, so the whole
change is only measured against a build without it.

**Nobody hands a slot what it is to show.** A slot hears "look again" and looks itself, under its own lock (`Shows::arrived`, `awaited`: they get a
function to ask, not an answer). Two threads that each carry an answer of their own time to a slot may arrive in the wrong order: the older one stood
there for good, and draws waited 50 ms for something that had come.

Textures of the game's that lie in its own memory at a plain address (about ten in a frame) are read from there by the same books: when the engine makes
an object there, when it closes a lock it wrote through, when its film player has a picture ready, and now and then, for what nobody says.

### What Windows moved out comes back

(Not on a card inside a processor: it has no memory but the PC's, so all of ours is in that counter and none of it was moved. Until 2.2.3 that was not
told apart, and on a Core Ultra 5 225H and an Arc B390 the files' textures were laid into new memory over and over, until the card was gone.)

When the programs of a PC want more of the card for a moment than it has, Windows puts some of it into ordinary memory, and leaves it there when there is room
again. The card reads it there over the bus. `QueryVideoMemoryInfo` goes on counting it as the card's; the counter `GPU Process Memory\Shared Usage`, which
Task Manager shows, grows by it (`strayed.rs`).

**That counter does not grow by this alone.** The title's own memory is opened for the card when it is new and put away again until the card is shown it (`system/pieces.rs`; on
AMD's cards only what goes past 3 GiB). It never lies on the card, DXGI does not name it, and the counter may have it all the same for a while, as the logs of an RTX 3090 show: what was
taken for moved out became less by as much as was shown, to the MiB (960, 879, 863 while 1,252, 1,333, 1,349 were shown), on a card with 14 GiB and more free of what Windows gives the game. In six
runs with up to 1,152 MiB of it the card itself (`nvidia-smi`) was short of nothing (to some 100 MiB). Mostly it is gone from the counter within a minute, and it
came again in one run. Old pictures that we put away on a full card ("Pictures that sleep") are perhaps in it as well: that was not looked at. So the log no longer calls
that figure moved out: it says "N MiB more of the PC's", with what it may be. (In logs up to 2.2.7 the same figure is called "moved
out by Windows".) The textures still go by it, below.

**What lies in the PC's memory instead of on the card, by Windows' own count,** is a line of its own, "the card's memory by Windows' own count" (`moved.rs`, `D3DKMTQueryStatistics`; the usual engine has the
same as `LEONIDA_CARD_DEMOTED`): what of the game's is on the card, what Windows gives the game and what is free of that; what of the game's lies in the PC's memory instead and how much that counts for
Windows (the least, low, normal as the files' textures do, high, the most), for how long 64 MiB or more have lain there without a break, and the most there was so far, with
when that was and what was free then; what was asked for, the title's memory shown in place and put away, and the older figure beside it. It is asked every three
seconds on the thread that reads the counter, and said at first, when one of the two figures moved by 64 MiB (not twice within 15 seconds), and once a minute. The line ends with how long the
answer took. Nothing goes by it yet: it has not been seen on a card of each maker, nor on one that is really full. Where Windows does not answer, and under Wine, one line says so.
Windows moved that memory there, or it lay there from its making: a heap it finds no place for is in the count too, by its whole size (measured with the usual engine on an RTX 4070
Laptop). Microsoft names these fields and does not describe them. What is free is by what Windows gives; where the player or the start has set a limit, the game may use less than that.

What that line does not show: which textures or buffers those are, and whether the card reads them; what came and went between two questions; who else has the card's memory; what it
costs in frames, and why a card was lost. Much out and few frames in one log are two things at the same time, not yet one from the other.

In a player's session of two and a half hours (12 GB card, 1920x1080 with DLAA) nothing was outside for the
first 45 minutes. Later up to 860 MiB were, with about 2 GB free on the card, and the surfaces of the same place took 12 ms of the card instead of 3.

DXGI does not say what Windows took. So when 192 MiB or more count as outside by the counter, and 384 MiB of the budget have been free for ten seconds, all textures of the
files move into new heaps, one heap of each kind at a time (`Card::fetch_back`). What is outside after that is something else, and only more than that
starts it again. With `LEONIDA_NATIVE_FETCH_BACK_CALM=1` only once the card was full, and not within five minutes after they last all had: all of it is copied while the game goes
on. (Not measured, and off by itself: where Windows moves them out once more within that time, the game is slow until it is over.) When less than 16 MiB are left meanwhile (or, with `LEONIDA_NATIVE_RRB=1`, new heaps would lie beside the card), they stop, and begin again after ten
more seconds with room; `LEONIDA_NATIVE_FETCH_BACK=whole` goes on regardless. The log says when it begins and what is left; the line of the files' textures and those
about the card's memory say how much is outside now. Not under Wine, which has no
such counter. `LEONIDA_NATIVE_FETCH_BACK=0` leaves it outside. On Intel's cards it stays there by itself, and `1` brings it back: of 14 lost ones whose logs players sent 4 had brought textures back, 3 were in the middle of it, and none of 9 of other makes had. That new heaps bring it back is not yet measured in the game.
In 27 such returns in our own logs, on a card of 24 GB with 14 GiB and more free of what Windows gives the game, there was most likely nothing to bring back: those counted copied some 200 to 1,600 MiB of textures each.

**Room for what is outside** (`strayed.rs`, `Room`). Whatever that is, Windows brings it back by itself once less of the card is in use, and what keeps the card full is often textures nobody shows, kept in case
they are wanted again. So while 64 MiB and more are outside and three quarters of the card are in use, those leave 256 MiB more of it free every twelve seconds, 1 GiB at the most (an eighth of a card of less than 8 GiB), and
take a step back after ten minutes without any. What is shown stays as it is. The log says so each time. `LEONIDA_NATIVE_MAKE_ROOM=0`: they stay. Another port saw in a player's log that nothing came back while such
textures had up to 2.2 GB; nothing of it is measured in the game here.

`LEONIDA_NATIVE_MAKE_ROOM` and `LEONIDA_NATIVE_FETCH_BACK` can take turns in one run (`ByTurns`): words with commas between them each hold for two minutes, or for so many seconds with `every=90` behind them, and both switches
change in the same moment. So `LEONIDA_NATIVE_FETCH_BACK=1,0` with `LEONIDA_NATIVE_MAKE_ROOM=0,1` has one or the other. That port stopped moving textures back by itself: in 37 such moves the frames were no shorter after one,
and two of four lost NVIDIA cards hung in the middle. Here it still does, until that is measured.

**What counts most** (`stale.rs`, `LEONIDA_NATIVE_KEEP_ON_CARD`, off). Of what is drawn into Windows puts the small pictures away first, and programs that read one of them over the bus take several times as long. `1` puts the
pictures the card writes, of up to 16 MiB, before all the rest; `2` those of up to 64 MiB and the memory of the engine's buffers. That these were outside is a guess from two players' logs of another port, and it
is not measured.

### What lies beside the card, and on it

A line of the log, `beside the card: …`, has what Windows counts of the PC's memory as this process' for the card, what of it is ours, by kind and with how many
there are, and the rest (`ours.rs`):

* the title's memory the card is shown in place; and what of it stays in the card's reach from when it is new, once with what was shown since and once with what
  was not yet. **With AMD's cards that is up to 3 GiB, by design** (`LEONIDA_NATIVE_PIECES_STAY`): a Radeon lost the device reading such memory that had been
  put away. With the others it is none. What is put away until it is shown is in no kind, and DXGI does not count it (seen on an
  RTX 3090).
* what the processor writes in place where it does not reach the card's memory (the frames' data and tables); heaps of buffers and of the files' textures there was
  no room for on the card; old pictures that left a full card ("Pictures that sleep"); snapshots of textures that left it.
* what the processor lays out for copies to the card, and what the card writes for the processor.

Each thing is counted where it is made and goes from the sum by itself when Direct3D lets go of it. The rest is what the driver keeps for itself, and
what DLSS, FSR, XeSS, Streamline and the usual engine's frame generation make with the same device. So the line also says how many command allocators, lists,
pipelines and descriptor heaps there are, which is what a driver takes memory for. Nobody else knows the bytes of those. For descriptor heaps an estimate stands
there, so many descriptors of the size the card says one has, and where they lie is the driver's choice too: it is in no sum. Not counted at all are root
signatures, heaps of queries, what Windows keeps for each object, and addresses without memory (the windows of the title's memory, the field of the structures for
rays, textures that stand in for others): those own no bytes, but the driver keeps tables for them. Where ours is more than Windows counts, the line says by how
much and leaves the rest out: nobody knows it then. What did not take the mark it is counted by (a wrapper of somebody's around an object, say) is told of at
the end of the line, with how many: that is in the rest too.

A second line, `on the card: …`, has the same of what is made *for* the card: heaps for buffers and what of them nobody has, the frames' data, heaps for the textures
of the game's files, textures the engine makes, structures for rays, tables, what our own programs use, what DLSS works in, the window's pictures. The driver, the pipelines and other
upscalers are in its rest. (DLSS, Ray Reconstruction and DLSS frame generation ask us for their memory, `dlss_memory.rs`: so it has a name, and it counts as much as what is drawn into, where Windows
took it off a full card before the engine's pictures. `LEONIDA_NATIVE_DLSS_MEMORY=0`: the library makes its own, under the rest as before. Asked by a test on an RTX 4070 Laptop, it is 149 MiB with model K, 281 with L and 288 with M from
1704x960 to 2560x1440, and 319, 632 and 647 from 2560x1440 to 3840x2160; Windows counts as much, and all but 576 KiB goes with the feature. Not seen in the game yet.) On an RTX 3090 such memory counts from when it is made, whether anything was in it or not; other cards were not seen. When there is more
of it than Windows counts on the card at all, the line says how much is not there at the least. That it was moved out is not said: a driver may have put it beside
the card in the first place. Then it is in the rest of the first line, which says up to how much of that may be ours. What of the card's lies in the PC's memory
instead Windows goes on counting as the card's: that stands in the line of its own count. An old picture that sleeps is put away (`Evict`): it is in neither number until it wakes.

On a card that shares the PC's memory Windows counts all of ours on the card. There both sums are taken off in the second line, and the first has no rest.

What an upscaler leaves behind at another size, mode or upscaler (DLSS's features, FSR's and XeSS's contexts, the surfaces of Ray
Reconstruction and of FSR Ray Regeneration, the picture that is to be sharpened, the ways DLSS gets in rain) is some hundred MiB of the card's. It goes when the card is
through with every list begun before it was left (`render/left.rs`), which is asked ten times a second, and whenever the engine ends an
upscaler or begins the next: that is when a full card needs it. The log says of each how many ms later that was. If a list was begun and
does not end, it goes after ten seconds and a hundred frames of the engine's all the same, as in `ends.rs`, and the log warns that a list
was still open. XeSS's contexts stay five seconds besides: the library works on the card by itself as it makes one, and does not say until
when. So do the copies frame generation reads, on other queues too, and what neural rendering had. `clean.rs`, `smooth/`, `sparkles.rs` and `neural.rs`
wait for the card the same way, but look at theirs only when they record again: until then they stay. (Those, `generate.rs` and `rr/energy.rs` went by the
clock alone once, five seconds after another size of the picture: a frame that stood still for longer, its list not yet sent, read what was gone.)

Both lines stand in the log once more at each moment of a start: when the device is just made, when the first pipelines that were asked for are there, when the
world is up, and when the card is over its budget for the first time (what Windows gives the game, or the player's limit). So it also says when the rest came.

Behind the rest on the card stand how long the driver's own threads worked since the start ("D3D Background Thread N", looked at every five seconds: `driver.rs`) and
how many of the engine's pipelines something was drawn or dispatched with. For minutes after pipelines were made the driver compiles programs again there. In 56 logs of
one RTX 3090 the rest went up by 1 MiB a minute while those threads had next to nothing to do and by about 30 while they worked, from half a minute after the world was up, in
steps that grow slowly, by some 5 %. More than half of the growth comes before that, as thousands of pipelines are met, with idle threads too. 10,600 pipelines more that were
made before the world was up, and not used, came to 2 MiB. That the programs in use, and those compiled again, are what lies there is likely and not shown: nobody has looked
with that work switched off. With both numbers in the line any log can be read for it.

## A limit for the card's memory

By itself the renderer goes by what Windows gives the game of the card's memory, and keeps a part of that free (`SHORT`, `RESERVE`). `limit.rs` takes
less than that as the whole: `LEONIDA_NATIVE_CARD_BUDGET_MB`, or the menu's "Video memory limit" while the game runs. It is a limit of the whole card, as
the system's own tools show it: what other programs hold comes off it (an eighth of it at the most), looked at every three seconds and followed by steps of
128 MiB. Everything that asks how much there is goes
by it: whether a card counts as a small one (at the start only), when textures of the files are taken away, the figures, the log.

`LEONIDA_NATIVE_RRB=1` (the menu's "Reverse ReBAR") is for a card that is too small for the textures of the files: when there is no more room, further heaps for
them are made in the PC's memory, where the card reads them over the bus, instead of taking textures away. Only these textures go there: the card
only samples them, and they are far more than anything else. As soon as there is room on the card for a heap, and 512 MiB beside it, one of those outside
gives its textures back and they come again into the card. 2 GiB of the PC's memory stay free. The log's line of the files' textures ends with
"N MiB of heaps beside the card". What it costs in frames is not measured.

On a Mac the card has no memory of its own, and what its driver gives (28,753 MiB on one of 36 GB) stays the same however full the Mac is. So there the whole is, at the most, what the game
has of the card's memory and what is free of the Mac's, less an eighth of the Mac's or 2 GiB (`limit::room`). What is free is asked of Wine, which counts as `vm_stat` does: free, speculative and
inactive pages. That is too much once macOS packs memory up (WinMac found that), hence the eighth. D3DMetal gives released memory back with the next list that is sent and not before, heaps
of textures too; so heaps with nothing in them go back there as they do under Windows, and are not kept as under Wine on Linux. Measured on that Mac, one tour of fifteen stops in 760 s
each way: the heaps of the files' textures had 3,136 MiB at its end and not 5,220. 7,430 textures moved for it, 748 MiB in all, and the last five stops held 29.9 frames a second or more.

As the whole leaves others their eighth there, memory is short on a Mac only once the game is over it, and not 768 MiB before (`is_short`): it was all the time, and textures went from heap to heap
for nothing. And copies of evicted textures in ordinary memory (`LEONIDA_NATIVE_HOST_CACHE`) take what they were to spare, so `auto` is none there.

New memory costs a Mac more than its making. D3DMetal tells Metal which memory a list may touch when the list is sent, so whoever sends the next ones waits until those on their way are
through (`render/fresh.rs`). So some of it is there ahead: an empty heap of either kind for the files' textures, taken last (`Card::see_ahead`), and of the title's own textures a few of each
description that is asked for again in play (`render/targets_in_play.rs`: 24 up to 256 KiB, 8 up to 1 MiB, 6 up to 3 MiB, two up to 9 MiB, 192 MiB in all at the most; one of each before the second of any, and what was asked for last goes first), and of what shaders write
depth textures through. Which ones play asks for is nearly the same from run to run: they are written down (`targets-in-play.bin` beside the kept pipelines) and made while the game loads. Measured on
29 December 2026 on an M4 Max with 36 GB (Series X, 1728x1080 from 1152x720, FSR 2x), 100 seconds on foot in the city, two runs of each: 3.6 and 3.0 s of waits for the title's own textures became
0.7 and 1.2 with the stock, and 0.3 and 0.3 once it was there from the start, nearly half of that in the world's first picture. The frames a second did not change (33.9 and 34.0, then 32.5 and
33.7), and the number of long ones hardly: the card is at work nearly all the time.

That was by day. At night the lamps' shadows want others, and the stock was full of what earlier runs had asked for, dealt out by chance: on foot in a street 216 of 503 were not there, 24 of 24
of the lamps' largest. With the last ones asked for going first 19 to 35 are not. And how far the card is was asked only at the moment somebody wanted a texture, so that one made a hundred calls
before waited like a new one, for all that was under way. The queues say it about once a frame now (`Behind::follow`), but only while every call that is counted was handed over: else one
would count as over that has not begun. Same day, same Mac, 40 s standing in that street at night, 70 s on foot and 35 s by day: 239 waits with 2.9 s and 43 long frames before, 78 with 0.5 s and 23
after both (one run of each).

`LEONIDA_NATIVE_CARD_RELIEF=1` (off as a rule) does the same by itself for a card that is too full: more than 64 MiB over what Windows gives for three seconds, or more than 256 MiB for half a second.
Then only as many textures go as it takes to have 64 MiB free, up to three heaps at a time, and they come back as soon as another 64 MiB are. Otherwise Windows
chooses what goes, and does not bring it back. It ends when a gigabyte has been free for 20 seconds; the log says when it begins and ends. Not on a card that
shares the PC's memory, and not under Wine. On a card that was only told to be smaller (`LEONIDA_NATIVE_PRETEND_BUDGET_MB=5200` on an RTX 4070 of 8 GB)
it kept 5.4 GB there and not 6.5, and cost a fifth of the frames, for the bus is slower than room that was there all along. What it gains where a card
runs over is not measured.

**A limit that falls.** Another program that takes memory of the card's lowers what Windows gives the game, at once. The files' textures then go by the lower
limit for two minutes after it fell, so that the card is not filled up again just before the next one comes; a limit that is lower for less than half a second or
so has not fallen, nor has one the player sets. `LEONIDA_NATIVE_CARD_STEADY=0` goes by the limit of the moment (`limit.rs`).

A card of 8 GB is given some 750 MiB less as soon as another window is in front, whether anybody wants them or not. There the limit it had in front counts
on while nothing of ours lies outside the card, and for five seconds after the game is in front again; with memory moved out, or a quarter less than in
front, it is what Windows says. `LEONIDA_NATIVE_CARD_BEHIND=0`: always. (Not under Wine, where nobody says what was moved out.)

**The page file.** What the game asks Windows for is promised out of the PC's memory and the page file. On a PC with 16 GB Windows has to make that
file larger while a save loads, in small steps, and the game waits for each. So 24 GiB in all are seen to while the game starts, on a thread of its own, where
less than that is left and the page file may still grow: they are asked for in pieces nobody writes to, and given back as the game asks. 3 GiB of what Windows can promise are
never held. The log says how much was asked for and how long it took, or why nothing was. `LEONIDA_NATIVE_PAGE_FILE_AHEAD` is how many GiB, `0` none (`page_file.rs`). What it gains is not measured here: it needs such a PC.

**The driver's own memory.** A program with more values than the card has registers keeps the rest in scratch memory. AMD's driver makes that for each queue
(three pieces of 128, 128 and 26 MiB on an RX 7800 XT), and to Windows it counts least of all: off a full card it went first, and the programs that use it took
20 to 40 times as long until gigabytes were free again. So the runtime's way to Windows' call for memory (`NtGdiDdDDICreateAllocation`) leads through
`drivers_own.rs`, which both engines have: what was not asked for as a resource is the driver's own, and gets the highest rank
(`D3DKMTSetAllocationPriority`). On AMD's cards under Windows; `LEONIDA_DRIVERS_OWN=0` turns it off, `1` is for any card. The log's line of the card's memory
ends with how many such pieces there are. (origin: NOTICE.md; measured by its author, not here.)

F3 names what nobody shows any more and only stays while there is room "KEPT FOR LATER", beside the files' textures. It fills a card up to 1 GiB below what
Windows gives (one of 24 GB up to 3.3 GiB below), and goes first when anything needs the room; so it does not count where F3 decides whether to write the card's memory in red.

## Views

`views.rs`. The engine names a view by its number in one heap of its own; slot `n` of the card's heaps is view `n`, written when the engine writes
the view's record. Programs read a table of words, one for each entry: the slot, or the short address of constants. The words of all persistent
views lie in the engine's order, so its ready tables need no copy at all. A table the engine puts together for a draw is a run of words of ours.

| slots | what |
|---|---|
| 0 .. 606,781 | the engine's persistent views |
| 606,782 | nothing (null) |
| 606,783 | the arena, raw |
| 606,784 .. +3 | tables, shifts, null, strides: the table every root signature has |
| behind | a ring for the views made for one draw |

Where the engine has no object, a view shows nothing: programs read noughts, and what they write goes nowhere. It is of the kind that was asked for, a buffer
or a texture, to read or to write (`Views::nothing`): what a program finds in a view of another kind Direct3D does not say.

A raw view on the PC begins at a multiple of 16 bytes; the rest is a shift, which stands in the word of a table and in `t253`.

### Views that stand still

`views/heaps.rs`. Direct3D does not let a view be written over that a list may read which is being recorded or is on the card. The engine keeps to that for what it writes
itself, or nearly so. But textures of the files come and move whenever they do, 60 times a frame in a fast drive, and their slots are read by every list. They were written over
at once. Whether that ever lost a card is not known.

There are three heaps with the same slots, and a fourth for the processor alone (the plain one), which always has the latest views. A list gets the **present** heap as it begins, and
has it until its own queue is through with it (`Bound`, which goes with the list to the queue's landing). A view that comes is written into the plain heap and marked in the others, a
bit for each slot. At the end of each frame of the engine's, if something came, a heap that no list has is brought up to date, neighbours in one call, and becomes the present one
(`Views::turn_heaps`). Lists begin and views are written meanwhile; only the last of it, a few slots and the change itself, is done while nobody else may.

* **What the engine writes** goes into the present heap at once, for a draw of the same frame wants it, and into an older one in which a list is still recorded. It writes a place when
  nobody reads what was there. There is one exception: the record of a single view of a texture that it streams, which it writes anew in place with each level more or less. That waits
  for the next heap, if the slot shows a texture of the files. A place that was given back shows nothing at once, and one that is to show a texture still to come
  shows nothing until then if it showed anything but a texture of the files.
* **What a call names itself** (a view alone, one of a run, an entry of a table that its program takes as a slot's number) is asked whether something came for it that is not in the list's heap:
  one bit. If so, the recorder copies it into the ring of the list's heap and names that (`Recorder::newest`). A ready table then gets words of its own. What programs look up by numbers out of
  the game's data shows what it did until the next list with another heap: one to three frames.
* **The ring** is one for all heaps: a block's number is nobody else's, and its views are written into the heap of whoever took it (`Views::block`). Recorders forget copies and views of draws
  when they get another heap. Every slot of it shows nothing at the start, in each heap, for programs do read slots by wrong numbers.
  A block is somebody else's after three frames that count. If there is none, the card is asked whether it is through with the oldest frame already, and waited for, 5 ms at the
  most and once for each frame (`Blocks::free`). After that the draw or dispatch is left out: what is in the ring may be read. The log counts both ("ring: at most ...", "no room in the
  ring of views"). In play at most 245 of some 1,500 blocks were taken in a frame.
* **What was shown** is kept until no list has a heap that shows it (`Heaps::oldest`), and no less than six frames that count.
* **If lists have the other two heaps**, the present one stays, and what came waits. Frames go on, and no heap that a list has is written for what comes. A list that stays open while a loading screen
  goes by keeps one; the others take turns. If two such lists held both, textures that came would show only where a call names them itself, and those they replace would stay in memory. A list
  that does not end for ten seconds no longer keeps alive what its heap shows, as it keeps nothing else then ("When memory goes back"); its heap is still not written.

On a card with no more than 10 GiB there are two from the start, which is 30 MiB less: what comes waits a frame or two longer then, and is copied for a draw that names it
itself meanwhile. No heap a list has is written for it either way. Once something has waited for a quarter of a second, for a list that stays open has one of them, a thread nobody
waits for makes the third (`Views::one_more_heap`), and it stays. `LEONIDA_NATIVE_RENDER_VIEW_HEAPS=3` or `2`: so many from the start on any card.

Three heaps, because the card is up to two frames behind: with two nearly every second change would have to wait, and one list that stays open would stop them all. A heap has 1,000,000 descriptors, 32 MB with
the 32 bytes NVIDIA's and AMD's cards have for each: 64 MB more than with one. A heap lacks what was written in the two frames before, some 2,600 slots in play. The line "views:" of the log says how many changes there were and what they took,
how often one was put off and for how many frames in a row, how many slots got another view for a texture since the last line, and how often the engine's own writes put something else in place
of one at once. `LEONIDA_NATIVE_RENDER_VIEWS_AT_ONCE=1`: one heap, written over at once, as before. (The way of it is from an earlier port, see NOTICE.md.)

### Records

The engine keeps a record of 32 bytes for each view and has its device write it (`Writer`). Ours (`records.rs`) are a tag, the kind of view, and all
that a view needs, with nothing to look up elsewhere. Copies of a record are as good as the record. The functions in place of the title's
streaming write views of handles without a device; they come to the same `Writer` (`pc_interop::own_views`).

**A record outlives what it is of.** The engine keeps copies in its ready tables and never says that one is old. On the console such a record shows whatever
is in the memory by then, which does no harm. Ours name the object, whose address is used again, so a record says which of the objects at that address it
means (`resources::Name`: 16 bits that count them). One that is gone shows nothing. (When a setting makes the engine set up its pictures anew, some
2,300 records of that kind are read in a second. Before they had the count, one of a stencil came upon a buffer, and the card's device was gone.)

**No view reaches the card that it could not make**, for it answers with the loss of the device: a texture is asked for its dimensions, levels, slices and
formats first (`Tex::view`, `Tex::target_view`, for the files' textures `files_card.rs`), and the card for the formats it reads buffers in.

**Places of single views go back late** (`given_back.rs`). The engine takes them from a list of free places and gives one back while lists that read it are
still on their way; on the console a counter of the queue holds it. Ours keeps what was given back for as many frames as the card may be behind and
then puts it on the engine's list: 1.3 million in five and a half minutes of driving between two places, at most 38,330 held at a time.

**On a Mac a view of new memory comes with the next lists** (`fresh.rs`). Lists the card was sent before may read the slot. D3DMetal does not let them touch memory that was made after they
were sent: macOS ends them ([macos.md](../../docs/macos.md), "When the card gives up"). What comes for the next heap keeps to that by itself: whoever has that heap is sent later. What the engine writes goes
into heaps at once that lists may have which were sent before. So a persistent slot's view of such a texture is written into the plain heap alone there, and marked in all others (`To::Late`).
Whoever sends lists next waits until the card is through with every call from before that memory was made, which it mostly is by then, and copies the view into the heaps it would have gone into
(`Views::before_sending`); one that became the present heap meanwhile has it already, and a call that names the slot itself has a copy. A finer form of the texture of the files that a slot shows already waits for no one: it is copied when the card has come so far, within three frames. (Another texture, and
one the title has written anew since, are no finer forms: the next lists have them.) A draw's own view
is read by no list that was sent before. On a PC all views are there at once.

### Copies of records

**A persistent view is always in the slot with its place's number.** Many programs index the heap by such numbers out of the game's data, so nothing may
stand elsewhere, and nothing else may stand there.

The engine fills its ready tables with copies of persistent records. A place of a table need not have a view of its own then: it may **borrow** the slot of
the place it was copied from (`places.rs`). But the engine also makes views in one scratch place, copies them and uses the scratch place again. So a
borrower keeps to the slot only for as long as the view in it is made from the very words the borrower holds; it gets a view of its own before the
lender's slot is written with other words. Nobody borrows from a place that changed within the last 120 frames. (Without this rule a table named
whatever the scratch place held last: the sky's light came out orange.)

**The shared tables are filled as a whole** (`ready_tables.rs`; `LEONIDA_NATIVE_RENDER_TABLES_WHOLE=0`: entry by entry). 62 tables are shared by the passes
of a frame, and the engine fills each once a frame, some 4,500 entries. Its function (`0x4FD29E0`) goes entry by entry through one that has the device copy the
record, and that one is listened to as well: so every entry was told to `views.rs` twice, and a view of its own was made twice, while other recorders wait for
the table (`engine/tables.rs`). In its place the records are gathered in the same order, with what still has to be brought to the card, and handed over as one
copy for each stretch of entries. A table outside the heap goes to the engine's function as before.

## Barriers

`layouts.rs`. Every texture is at home at both ends of every list of ours: in the layout `COMMON`, or in the one below. In a list, three things leave it: what shaders write
(the engine says so by its barriers and by first uses), targets while they are bound, and depth. A barrier of memory waits for everything before it.
A texture's change of layout names exactly what is done in the layout it is written in (`Layout::uses`): with "anything by anybody" on both
sides such a change costs the card 2.6 us, with the use named 0.5 us, whatever else is in the call (`barriers_cost.rs` measures it). With 2,000 to
3,000 changes a frame that was 1 to 1.6 ms.

No command sees a layout between two changes that wait for it. So what changed a texture several times in front of one command becomes one step from the first
layout to the last, in as few parts as neighbouring levels and slices allow, in one call (`Tracker::settle`). A part that went to and fro still has everything
before it waited for, and depth textures that hand texels to another one stay as they were said. `LEONIDA_NATIVE_BARRIERS_SETTLE=0`: step by step, a call each.

Tried on a Mac and left as it was: at `COMMON` naming who reads and copies, not "anything". Eight passes of depth alone, one behind the other, took 1.27 ms and not 1.85. The game got
slower: 31.6 to 30.1 frames a second by day, 28.2 to 25.2 at night (two runs each). One barrier for everything and none for a texture, or "anything" on both sides, were slower as well.

**Where targets and depth rest.** AMD's cards keep them packed, and unpack the whole of one on its way to `COMMON`, which is a layout for every queue.
Measured elsewhere on an RX 6600, a target of 2560x1440 that is drawn into and goes home costs 47 us that way and depth 51 us; by way of
`DIRECT_QUEUE_COMMON`, which allows the same on the graphics queue alone, 1 to 4 us each (`barriers_cost.rs` measures it on any card). So with AMD's cards, where all the
title does runs on the graphics queue, that is home for targets and depth (`Textures::near`). It does with the added recording threads, which switch async compute off
(`engine::threads::one_queue`; the log's line "lists:" has how many ran on each queue); with the title's own five (`LEONIDA_NATIVE_SUBRENDER_WORKERS=5`) home is
`COMMON` for all. What only shaders write, the twins of depth and the files' textures rest in `COMMON` always. Lists of ours that say their own
barriers (`Recorder::aside`: the upscalers, Ray Reconstruction, the filters of fog, glass and water) get their textures in `COMMON`, the one layout the older barriers of AMD's,
Intel's and NVIDIA's libraries can begin with, and give them back in it. Frame Warp is given the title's finished picture in the window's list, which has no
tracker: `layouts::lay_open` does it there. Who generates pictures is given copies of ours, which rest in `COMMON`; they are copied on the graphics
queue. Should a list for a compute queue come all the same, the log has a warning ("a list for a compute queue, though async compute is off"). Not by itself under
Wine, where somebody else decides what a layout means. `LEONIDA_NATIVE_RENDER_NEAR=0` leaves everything in `COMMON`, `=1` does it with any maker's card, to compare the two; the log says at the start which it is. What the engine's processor reads (the phone's photos) is unpacked for the copy, one part at a time (`transfer.rs`, `rows_to`), and packed again behind it; so is what the engine copies into a texture of rows, and an old picture that leaves a full card (`asleep.rs`).

## The recorder

`recorder.rs`: one for each context of the engine. It opens a list at the first command, compares the context with what the list has, and sets
what differs. A draw waits for a pipeline that is not made yet, up to five seconds (`LEONIDA_NATIVE_RENDER_WAIT=0` leaves it out instead): the engine draws
many things once and keeps the result, and a draw that is left out is missing for good. The engine's own small object for a pipeline is made there and
then as well: for nearly all it draws the engine would put that on a list for a thread of its own, and leave the draw out meanwhile. Where the driver has been at one pipeline for more than half a
minute, no draw waits for that one any more: it may never be done with it, and every frame would wait its five seconds. What cannot be drawn is counted
by reason, and the first of each reason is logged.

The recorders of the engine's threads share no counts: each has its own and hands them in when a list ends. Adding to a shared one from eight threads
at each draw cost a third of the frame.

**What a draw asks for lies together.** A draw names a dozen views of some hundred thousand, others than the draw before: of 1000 runs of views 15 were the
ones their tables had shown last, and of 1000 constants 24. So little is won by asking whether something is the same, and much by asking less for each. (Not so with the tables a run
reads alone: see below.) What is asked of a slot of
the heap (whose slot a place names, the words of tables, the address, the shift, what it waits for) is one half of a line of the processor's cache
(`slots.rs`), not six lists; the words of a table put together for a draw are read there as ready tables have them (`Views::place_word`). What a program wants is
one piece of memory in the order it is taken (`plan::Asks`), not a list for each kind and one more for each run. And a table's records are asked for
(`slots::soon`) while the engine's objects are gone through, before anybody waits for one. The objects themselves, which say where those records are, lie
anywhere in the engine's memory: a first pass over the table's lines asks for all of them, so that they come beside each other and not one after the other
(`Recorder::table`, `LEONIDA_NATIVE_RENDER_TABLES_AHEAD=0`: without it).

**What is kept, and what ends it.** Where a buffer lies on the card is kept by each recorder (`Near`) until `Space::gone` is another number: it changes behind
every granule that loses its memory or gets other memory. A view made for one draw is written into its list's heap alone; it is written into the plain one, runs are
copied from, only when a run has it (`Recorder::slot_to_copy`), from the same decoded view, which goes with its frame. The programs of a segment stay with the
recorder until the segment ends.

Draws bring the same views again and again, each in a record of its own. Such a view is made once for a frame and a recorder (`Recorder::own`), and known by the bytes of the record without
those that say to which place it was written first. That goes for views of buffers alone, and of those that have memory behind them: what a view of a texture shows depends on more than
its record (whether something was done with it, whether it has twins, whether it is there), and what shows nothing now may show something in the next moment. What was made is forgotten when
`Space::gone` or `Views::went` is another number, in the middle of a list as well: both are looked at before each question. `Views::went` changes too when lasting views are written
again because their buffer got the card's memory (`Views::moved`), for copies of them show the title's. Constants that need a slot have one for each address and size: such a view says nothing else.

What came of a run of views is known by what the run says and by the stamps of the tables it reads (`Recorder::known_run`), not of all four of the draw: one of those is another for
nearly every draw. Such an answer has to be the one the views would give if they were gone through again. So it goes with the copies it names, at each frame and when textures went
from under the views (`Views::went`), and when the next list has another heap of views. It is given for tables put together for draws alone, and only where every lasting record in them names its own slot: entries of ready tables
name now this one, now that, and when a place becomes such an entry all answers go (`Views::turned`). Views that lie in a row already, and those shown another way, are gone through each time.

Corner cases that are the console's: rectangles are three corners (`Rectangles`), fans and quads use the engine's own index buffers, a part of
each quad of pixels is drawn by the program's own form for it (stage `Quad`).

## Pipelines before play

The engine creates every pipeline it has while it starts, some 84,000, and never says which it will draw with; it draws with a few thousand. The first
compile of a pipeline takes the driver 100 to 400 ms, and with `LEONIDA_NATIVE_RENDER_WAIT` a draw stands still that long: the first visit to a place
stuttered for half a minute. So, as other games of the PC do it, everything is compiled before play and kept:

* **`compiled.rs`: what the driver made** (its "cached blob") is kept in `pipelines/pc/` of the cache folder: `pipelines.bin` with the blobs one
  behind the other, `pipelines.list` with a line of 48 bytes for each. Both only grow, a blob first and its line behind it, so breaking off costs one
  pipeline at the most. Behind a preparation that ends whole, what no version asks for any more goes and the rest moves together (`unused.rs`); the version
  before keeps its own on a drive with 30 GB free (`LEONIDA_CACHE_CLEANUP=0`: everything stays). They begin with the card, the driver's version and the build of Direct3D (the program's own, `D3D12\D3D12Core.dll`; what
  one build kept another refuses, Windows' own too): with another one both begin anew. The name of a blob is made of the
  pipeline's description, its root signature and the digests of both programs, so a changed program makes only its own pipelines compile again.
  A blob the driver refuses is counted and made anew. From disk a pipeline takes about a millisecond, but only if its other half is there, too:
  * On a Mac D3DMetal says that all went well and gives a blob of no bytes: it finds what it compiled by itself, in a file of its own that goes by the
    program's `HASH` part and length. So there only the name is written down, with no bytes behind it (`Compiled::by_the_driver`): the next start knows
    that this one was compiled. If somebody empties D3DMetal's file, nobody here hears of it, and draws wait for the compiler again.
    D3DMetal has such a store for each process of one program that has a device at the same time, by a number (`MTLGPUFamilyApple9_0`, `…_1`), and each
    process reads its own alone. So the step before play runs before the game has a device, as with AMD's driver (`before_the_card`). Up to 2.2.7 it ran
    behind that: all of it went into store 1 and the game read store 0. In five minutes of play right behind such a step draws waited 133 times for the compiler,
    47 s in all, up to two seconds at a time. The names of what those versions compiled are not believed (`IN_THE_GAMES_STORE`), and it is compiled once more.
* **The other half is with Windows.** The blob has the first half of the compiler's work, five sixths of it. The code the card runs is the second. The driver
  gives that to Windows, which keeps it in a folder that belongs to the path of the program (`D3DSCache\<number>` in the user's `AppData\Local`), and
  no call says whether it has one. Where it is missing, a pipeline with a blob takes 14 ms in the middle and up to 660, and for each the driver's own threads
  ("D3D Background Thread") go on for 0.28 s behind the game's back. So `finished.rs` writes down the names of those that were made in a program at this
  path (`finished-<number>.bin`, beside the blobs). It begins with the time Windows' file was made: if somebody empties the folder, as Windows
  offers when it tidies up, there is another file afterwards, and nothing counts as finished.
  The file can also stay and lack some of what it is to have; why is not known. Two things say so. It is shorter than it was when nothing was missing, or
  on NVIDIA's cards has less than 4 KB for each name (111,000 took 12.8 KB each). Or draws waited for six pipelines from disk in one run whose threads
  were at work for 50 ms and more each: of the players' logs of 12-27 and 12-28 with any at all, two had one or two and nine 11 to 41, those all on AMD's
  cards with v2.2.2, which did not yet compile before the game had the card. Then the next step before play believes no name and goes through all
  pipelines: what is there loads in a millisecond or two, the rest is made from its first half (2.9 minutes if all of it is gone, below). That is done
  once for each file and driver (`repaired-<number>.bin`; on AMD's cards once for each driver).
  A run that misses six or more after that writes down which (`missed-<number>.bin`), up to 256, and the next step before play makes those alone.
  Where a run misses more than that, Windows keeps next to nothing, and nothing is made.
  `LEONIDA_NATIVE_RENDER_REPAIR=0`: not at all.
* **And Windows' file is not always at hand.** It is a database that every lookup of the driver's goes through. While the game runs the driver compiles some
  programs again by what it saw of them, and puts them in there; once a minute or so Windows works 4 MB of its journal into the file, which takes 60 to 90 ms on
  this PC's disk, and whoever looks for a program meanwhile waits that long (`D3DSCache.dll` holds a lock; seen in the stacks of the long frames of 12-23). In
  22 minutes of driving this made nearly all of the longest frames. Seven of ten programs made in that time had been drawn with before and were only not
  there. So all of those are made at the start, and stay (below). For one a draw waited 20 ms and more for, the log says how much of that its thread was at
  work: next to nothing means that it stood at that lock.

  And what no run has drawn with yet still comes from that file, in hundreds of small reads. So the start reads it from end to end once, in the
  background (`Place::read_ahead`), if it leaves 12 GB of the PC's memory free: Windows keeps it as long as nobody needs the memory. So it does behind the step
  before play, which writes far more than Windows keeps. (Not AMD's own archives.) `LEONIDA_NATIVE_RENDER_READ_FINISHED=0`: not read.

  What was tried with 568 pipelines that had been drawn with, on one thread, each time in a program at a path the driver had never seen
  (`trial.rs`, 12-23, driver 621.47):

  | | made in | the driver's own threads |
  |---|---|---|
  | with our blobs | 27.5 s | 160 s |
  | the same program started again | 0.9 s | 1.4 s |
  | with blobs taken anew when the driver was through | 26.9 s | 157 s |
  | from a library of Direct3D's (`ID3D12PipelineLibrary`) | 26.9 s | 157 s |
  | started again without the driver's own file (`NVIDIA\DXCache`) | 0.9 s | 1.4 s |
  | started again without Windows' folder | 27.3 s | 158 s |
  | started again without blobs | 118.5 s | 1.3 s |
* **`ahead.rs`: what was drawn with** is written down in `drawn.bin` when a draw first wants it, and every two minutes which of them were drawn with
  since. The next start makes them, three quarters of what may stay (below), behind what draws wait for: what was drawn with last first, because that is
  where the player goes on.
  (The lists of the last minutes begin so that a version that does not know them passes over them. When there is too much of them, a start writes the
  file anew in the order they say.)
* **`usual.rs`: what runs usually draw with.** What a run draws with for the first time comes from disk in the middle of play, and may stand at the lock
  of Windows' file: up to 976 ms for one in a run of 12-24. But other runs were there before. So a build can carry the names of what those drew with whose
  lists were there (`LEONIDA_NATIVE_USUAL`, sixteen bytes each; the test `the_names_for_a_build` makes the file, what most runs have first), and a
  start makes these, too, behind what this PC drew with and within the same room, as far as they are on disk. Of the last 700 that run met, the
  lists of eight others had 656. To find 5,047 names in the lists takes 0.2 s.
* **And what these fade with.** What is drawn whole fades in or out some time, and that is a pipeline of its own (the quad mask), which the first draw that fades stood
  still for where no list had it. Behind the two above the start makes up to 512 of them, of the kinds that fade (the world's, and those something of these lists
  faded in), which count against the same room as `preload.rs`. Not where only 4,096 may stay. `LEONIDA_NATIVE_FADES_FIRST=0`: when one is drawn with.
* **`list_bias.rs`: a shadow's shape is one pipeline, whatever its depth bias.** The engine has one for each depth bias, clamp and slope it draws a shape with,
  twenty for each shape: a quarter of all that draw. Where the card and Windows take the three values from the list (`DynamicDepthBiasSupported`,
  `RSSetDepthBias`) a shape is compiled, kept and held once, without a bias and under a name of its own, and the recorder sets the values behind it. The depth
  is the same to the bit (`list_bias_tests.rs`, on the card and on Windows' software device). Where this is from (RTX 4080) a first start had 77,164 pipelines to make and not
  100,914, which is 99 s of threads and 570 MiB of disk; in play nothing is faster or slower for it. The first start with this compiles the shapes, and what was kept of
  them before stays for `LEONIDA_NATIVE_BIAS_IN_LISTS=0`.
* **What was met on other PCs** and the list of `leonida.exe` does not have can be handed in when it is built, too (`LEONIDA_NATIVE_ELSEWHERE=<file>`, in the
  form of `created.rs`: hashes of programs and states, no program). The step before play makes them with the rest
  (`LEONIDA_NATIVE_PIPELINES_ELSEWHERE=0`: not). Neither file is kept in the source; without them there are none.
* **What no list has** is made as soon as the engine creates it, when it creates only a few at a time, and not first when a draw wants it: between the two
  there is often time enough (`met.rs`, thread `pc-met`; `LEONIDA_NATIVE_PIPELINES_SOON=0`: when it is drawn with).
* **`preload.rs`: from disk while the game loads.** On a PC with 20 GB and more, what is likely to be drawn with is made from disk behind what this PC drew with,
  until the game has less than 14 GB to itself or only 2,048 places are left of those that may stay; it pauses while somebody plays. In play those that were
  never drawn with are the first to go. `LEONIDA_NATIVE_PRELOAD=<n>`: so many, whatever the PC has; `0`: only what was drawn with here and the usual ones.
* **In play two threads at the most make what may be wanted**, the others wait for draws (`LEONIDA_NATIVE_PIPELINES_IN_PLAY=<n>`; `0`: six, as while it loads).
  A thread that makes what a draw stands still for has a rank above the usual, also when the draw comes while it is at it.
* **What the driver refuses in play may be asked for again** (`pipelines.rs`, `AGAIN`): 250 ms after the first refusal, then after 1, 4, 15 and 60 s, each time
  only if a draw still wants it. The PC may only have been out of memory for a moment, and what such a pipeline draws was missing until the game was
  started again: black skin, for instance. Meanwhile those draws are left out and none waits, nor does any other: such a pipeline goes with what is made ahead, in front. A description that is wrong (E_INVALIDARG) is not asked for
  again, nor what we leave out by a rule or by the list of `broken.rs`, nor what the driver refused after more than ten seconds, nor anything once the
  card is gone. The log says `it is asked for again` at each refusal, and `there after <n> refusals` when it came. The step before play has its own way (below).
  Of the first 40 refusals each has its line, after that only every one at which their number has doubled.
  `LEONIDA_NATIVE_PIPELINES_AGAIN=0`: one refusal is for good, as up to 2.2.6.
* **Not all stay.** The driver has 0.3 to 0.5 MB of ordinary memory for a state, and AMD's some 70 KiB of the card's besides (from players' logs). The engine's 84,000 are out of the question, and all
  that was ever drawn with grows with every hour of play. So 4,096 stay at the most on a PC with 16 GB, 8,192 on one with 24 or 32 and 16,384 on one with 48 or more
  (`LEONIDA_NATIVE_RENDER_PIPELINES=<n>`). A long trip draws with some 4,500, so a PC that keeps 4,096 keeps up to twice as many as long as 3 GiB of its memory are
  free beside them, and 4 GiB of what Windows can promise; what the cache of textures has in ordinary memory counts as free, for it makes room by itself.
  Where less is free as many go as were too many (`LEONIDA_NATIVE_PIPELINES_SPARE=0`: never more than 4,096). On an AMD card of 12 GB or less it is 4,096 whatever the PC has (`kept_on`). Once a second
  (`Pipelines::turn`, the thread `pc-pipelines`) those nobody wanted for longest go, but none that a draw wanted within the last minute. When a
  draw wants one again it is made from disk, in two thousandths of a second. The driver does not give the memory back to Windows, but takes it for the
  next ones: 4,454 pipelines made one after the other took 1.1 GB when 1,000 could stay, and all of them together 2.0 (`ahead.rs` has the test that
  measures it).
  * A draw first notes the turn in the pipeline and then looks for its state; who takes the state away takes it first and looks at the note then. So one
    of the two always sees the other. A draw that finds none asks for it behind the same lock the state is taken away under.
  * A list does not hold on to the states set in it. One that was taken away goes when the card is through with all lists begun before that
    (`Submission::through`).
* **`prepare.rs`: the step before play.** What is kept is of use to one driver only, so a first start and every new driver leave nothing. The start then has
  everything compiled that the engine is known to create, and shows a window (`panels/waiting.rs`): how far it is, how long that takes, and "Play now" for
  whoever does not want to wait. What is done by then stays, and the next start goes on there.
  * Whether something is missing takes two seconds to find out (the lists have 111,000 pipelines, and each asks for its programs in the pack). From a hard
    disk it was 36, so the pack is read ahead there, in order: 6. Once nothing is missing, `ready-<number>.bin` says so (a number for each path the program
    was started from), with a name made of the card, its driver, the build of Direct3D, the pack and the lists, how long the list of what is kept was, and
    which file Windows had its half in. With that a start looks at six files.
  * Another process compiles: this program once more, from the same place, because of Windows' half. So what the compiler takes of memory goes with it. It
    runs below normal priority, on all of the processor's threads but two. The two share a page of memory: how many are done of how many, whether the game
    wants to begin, and at the end which files the driver and Windows have something of it in. If the game goes, the other one does, too, and one that
    gives no sign of life for two minutes before it has said how much there is to do is ended. Its log is a file of its own beside the game's
    (`...-pipelines.log`), and each one that follows a crash has another.
  * **When the driver's compiler crashes** it takes that process with it (`broken.rs`). What is written by then stays. In the shared page each thread also
    notes the name of what it compiles, and that outlives the process; so whoever started it starts another, which first makes what was in hand then,
    one at a time. A pipeline it crashes on alone, too, goes on a list, `broken-2.txt` beside the blobs, with its name and programs, and the log says so. What is on the list
    is not compiled, here or in play: what draws or computes with it is left out, as with one the driver refuses. The names are those of the
    blobs and the list begins with the same card, driver and build of Direct3D, so with another driver or another program everything is tried again.
    One the driver refuses after more than a minute goes on the list, too: a driver took all of the PC's memory and minutes over a program of ours, at
    every start again. And where it is one of ours that runs in the place of the pack's (`renewed.rs`), the pack's own runs again.
    Some older NVIDIA drivers refuse the 32 forms of one program at once, on RTX 30 and 40 cards, at every start: the pass that gathers the light of lamps. The pack
    has those in a second, plain form (MAKING_THE_PACK.md, form 3). When the driver refuses the usual form, that one goes on the list and the plain one is made in
    its place, in the same start; whoever has a driver that takes the usual form never sees the other.
    (They say "no memory", with enough of it. Where the PC was seen to have less than 2 GiB left, the other form is made all the same, but nothing goes on the list, and
    the step is no whole one: the next start makes the usual form. If it was in play, the usual one is made there again after the next start. Up to 2.2.6 it was
    listed in either case.)
    So that no PC stands still over such a program even once, the process looks at its own memory ten times a second (`filling.rs`). With 16 GB, or with
    half of the PC's while less than an eighth of that is free (or Windows has less than 2 GB left to give), it ends itself with Windows' error for no memory.
    That counts as a crash: what was in hand is made alone, and what takes as much again alone goes on the list. (4,000 pipelines on 14 threads: 1.2 GB at
    the most, no more at the end than after the first thousand.)
    Long before that no more are begun while others are being made: with a quarter of the PC's memory or 8 GB, or with 2 GB where little is left beside them. On
    an Intel card that shares the processor's memory fewer threads begin (one for each 2 GB of half the PC's, eight at the most): 20 threads had filled 16 GB with 13
    pipelines made there, the largest being the first. After an end for want of memory the next process has half of the threads. What was in hand at any crash is in the
    game's own log too, by name and programs. `LEONIDA_NATIVE_RENDER_COMPILE_ROOM=0`: none of the three.
    In play it is another question, for the game has 10 GB and more of its own there. So the game looks once a second at what the driver has been compiling
    for longest. When that is one pipeline for a minute, and since it began 4 GB have come to the process with little left as above (or 16 GB, whatever is
    left), the pipeline goes on the list and the game begins again without it, with its saves on disk. If the list cannot be written, the game only ends.
    (The longest of 1,043 pipelines that players' draws waited for was there after 3.3 seconds.)
    After 30 crashes, or three in a row that brought nothing, it is over, and the next start goes on there. Only an end by an error of
    Windows' (0xc...) is a crash; one that was ended from outside is none.
  * **When the compiler does not come back** from a pipeline, nobody can stop it but by ending its process, and the step stood still at the last few for good
    (`stuck.rs`). There are two cases. For five minutes the process, all threads together, takes less than a second of the processor while something is being
    made: then no compiler is at work, on however slow a PC. That counts as a crash (0xc00000b5): the pipeline is made alone, and goes on the list if it ends
    so again. With more than three such pipelines the step is over, and the next start goes on. (What is noted of the others counts on meanwhile, as below: from
    the seventh on they are the game's, and each holds one of its threads for good. No driver was seen to do that over so many.)
    Or the driver works. Then nobody can tell one that goes round for ever from a slow PC, so such a pipeline never goes on the list. As long as others are
    done beside it, it is waited for. When none at all was done for 46 minutes, the process ends (0xc0000120), and what was in hand is the game's: it counts as
    what cannot be made here; in play the driver may take as long as it wants (draws wait up to five seconds each until it has been at it for half a minute, then none does), and once it is there it is kept. (The longest a driver was ever
    seen to take over one is 924 seconds, with Vulkan; with Direct3D it was 37, and 15 in this step. 46 minutes are three times the longest.)
    When others have all processors, the process that compiles takes nothing either. So a look that comes late (the one who looks has the same rank as those
    who compile) is not counted as rest.
    Meanwhile nobody sits before a bar that stands still: when nothing was made for two minutes, the window says that the driver is at the same one, for
    how long, and that one need not wait, for what is done is kept. It opens then also where the launcher shows the bar, which has no button to play without
    the rest. When it stood still for two hours in all, with one more done now and then, the game begins without the rest, as with that button.
    And after those two minutes what is being made is written into `slow.txt` beside the blobs, by name and programs: whether the player goes, the launcher ends
    it all or the power fails, the next start does not stand at the same place. It makes those once more, but behind all others: a PC that was only slow is done
    then, and a driver that waits for good is found. What is noted a second time ("(twice)") is the game's, and no start begins with it before play again, with
    this driver. So is what had its 46 minutes. When all are made that can be, only the notes of those left to the game stay.
  * **When the card is lost** (Windows starts its driver again, or another program brings it down) nothing can be made any more, and every pipeline that is
    left fails at once. Up to 2.2.4 those counted as ones that cannot be made: the step said that all was compiled, no later start looked again, and they
    were compiled in play until another driver came. Now the process ends (0x887a0005), also while it still looks for what is missing, as it does where
    the driver finds no memory for a pipeline (0xc000012d; only where the PC had less than 2 GiB left at some time since that pipeline was begun, for a driver
    may say so of one it merely failed on). Another goes on after four seconds (8, 16, 30 and 30 where none was made), or once the PC has memory again (a start waits a minute for that in all, and only once it has made something), with
    what was in hand made alone, as behind a crash.
    But another program may have brought the card down, and all threads lose it together. So a pipeline goes on the list for it only when the card was lost
    twice while nothing else was made, and is there again behind that. One that was made before tells that, made once more before the suspects each time; where none is there yet,
    one that is no suspect. (Or the driver refuses all that are left, or nothing at all is there or left, and the next process got its device.) Until then nothing
    is written. One there is no memory for alone either is not listed, and the game makes it in play. The other processes of that start pass it over (else each
    would begin with the same ones again, and with more of them than threads none would come to the others). But such a start is no whole one: the next looks
    again and tries them once more, the player reads that it helps to close other programs, and the old list below stays. A card that is lost whatever is made ends the step after five processes. `ready-<number>.bin` has
    another first word since, so that every PC looks once more whether something is missing. The list of what
    the driver crashes on begins anew as well, in `broken-2.txt`: up to 2.2.5 one loss was enough for `broken.txt`, or a PC without memory, and nobody can tell
    which of its lines are such. The step does not read the old one; what crashes the driver is found again. But the game leaves out what is on it until a step
    has gone through everything (it may be cut short, or not be wanted): then the old list is deleted.
  * **Where this step differs from the other renderer's** (`apps/leonida/src/warm.rs`, `docs/pipeline-recipes.md`). The same in both: five processes in a row
    that made nothing are the most, with 4, 8, 16, 30 and 30 seconds before the next; "no memory" is believed under 2 GiB; a start that was short of memory
    is no failure, and the next one goes on.

    | | The other renderer | This one | Why |
    |---|---|---|---|
    | The most in one start | 20 losses of the card, 20 times without memory (all within 30 s are one) | 30 ends of any kind | There up to 16 processes lose the card together, here there is one. |
    | No memory for one alone | tried twice | tried once | Before that one this step waits for memory, if it has made any at this start; a minute in all. The processes behind it pass over what was tried alone. |
    | A PC that never has the memory | after three starts in a row that made nothing the game begins without the list, until half as much again is free | each start tries what is left once more, each alone, and does not wait for memory if it made nothing | Here nobody counts the starts. |
    | An allocation of our own that fails | not the pipeline's fault under 2 GiB | a crash: made alone, listed if it fails there as well | There what the process said is read, here only how it ended. |
    | Listed for a lost card | out until the next start makes it, for good after the second such start | for good, with this driver | Once all is there no start here goes through the pipelines any more; there each one that has any to make does. |
    | Gives the whole list up | after two failed starts | never | Here it takes two seconds to see what is missing, and the window has a button to play. |
    | A compile that does not come back | ended after 180 s and listed; 20 minutes with none done end the start | 5 minutes without the processor: listed. At work: 46 minutes with none done, then the game's, on no list for crashes. What it stood at for 2 minutes comes last at the next start, and is the game's if it stands there again | There a process makes one at a time, so its silence is that pipeline's. Here an end of the process costs what all threads are at. |
  * How far it is goes by what is left to do and not by how many: a pipeline whose two programs the driver has just had takes it 3 ms, the first of a pair
    220 on average and one of the large programs of compute 15 seconds. The driver's time goes with the length of a program's code
    (`Pipelines::work`: so many milliseconds for each KiB, by kind), and what is expected this way was within 5 % of what it took.
  * Where there is no list at all (a build of `leonida.exe` without one, below), the pipelines of compute are compiled, for each is a program of the pack and nothing else (`alone`): 2,682, the very
    ones the engine creates. By `Pipelines::work` that is 2,909 s of a thread, 860 of them take more than a second each and have 83 % of it; on 14 threads
    some three and a half minutes. In a first session up to the world (12-23) they were 85 % of what was drawn with. What draws has a state besides its
    programs, which only the engine says: that is still compiled when it is first drawn with. Such a step never says that nothing is missing.
  * With less than a minute of one thread's work missing there is no window, unless it takes longer than six seconds. What this PC's own list has (below)
    is compiled beside the game, a few after each run.
  * The window stays until the game's own is in front: otherwise Windows gives the foreground to another program, and the game begins behind that one.
  * `LEONIDA_NATIVE_RENDER_COMPILE=<threads>` (1: all of the processor's but two) starts a process that only does this and ends, by hand as well.
    `LEONIDA_NATIVE_RENDER_PREPARE=0`: the start does not look. `later: <why>` is leonida.exe's: it looked just before, so this start and those the menu
    makes after it do not, and the log says why; Preload shaders and Clear shaders do not heed it.

  `render.pipelines` is made on the player's PC at a start (`an earlier port pipeline-list <out>` by hand): from the list `leonida.exe` carries and those the runs
  here wrote. The one it carries is handed in when it is built (`LEONIDA_NATIVE_LIST`) and has the hashes of the programs and the states the engine draws
  with, no program. `an earlier port pipeline-list <out> --carry --from <list>` makes it: each pipeline once, sorted, all padding nought. It has 99,168, and all of
  the 83,498 that the engine created in a run here (12-24). In a build without it the game has to have been in its world once; until then only the
  pipelines of compute are compiled before play. A run lists the shadow maps' pipelines of one map size alone. The
  engine multiplies the clamp and slope of their depth bias, four values each, by 1024 / the size, and the command makes the other sizes' pipelines with
  the values and sizes it reads from the player's `game_scarlett_master.exe` (one known build). Measured on 12-23: one run's list of 83,506 became one with
  98,506 of the ready file's 99,168 (`--against <list>` counts them), and 5,000 for maps of 4096 that the ready file does not have.

  Known is what this PC saw (`created-pipelines.bin`, which grows with every run) and what any run saw (`<name of the pack>.pipelines` beside
  the pack, in the same format). It takes both: the engine makes nearly all of its pipelines while it starts, but some only where it needs
  them. A trip over the whole map met seven that a list of 83,600 did not have; the lists of four caches together have 99,168. In order of how much
  they are wanted: what was drawn with, what shares its programs, the rest, and at last the forms with the quad mask (what fades in or out is drawn with
  those) of every kind that was ever drawn with it, and of the world's passes (`ahead::WORLD`) also when nothing was drawn yet. Among those that are wanted alike, first one of each pair of programs, the largest first, and then all
  the others, which cost next to nothing by then; so no long one is left for the end, when only a few threads would have something to do. All 99,162 took
  8.5 minutes with 14 threads (on a Ryzen 7800X3D, 12-23), 3.2 GB of memory at the most and 2.2 GB on disk; breaking off and beginning again is fine.
  Six cannot be made: a pixel program without a plain form. Where the blobs are there and only Windows' half is missing (the program lies somewhere else
  now, or the folder was emptied), 111,426 took 2.9 minutes and 1.0 GB in Windows' folder.

  Making only what is likely to be drawn with is no way out: of 368 pipelines that a drive through the city met for the first time, 120 stood among the
  first 16,000 of that order and 139 among the first 64,000.

The driver keeps something of its own besides, in files that belong to the path of the program, too (`NVIDIA\DXCache`). Where Windows is
set up for developers a program can switch that off (`ShaderCacheControl`), but with it goes Windows' half, by which a pipeline from disk is fast: v2026.12.23.01
did so, and each took 33 to 72 ms there. So both are switched on (`driver.rs`), and names that version wrote down as finished count only if Windows' file is
large enough for them (`finished.rs`). The driver opens its file at the first pipeline it has
to compile itself, and reads it whole. With one of 4 GB, which is what compiling everything once left, the game stood still for 2.3 seconds in the
middle of play and had 3.6 GB less memory from then on; and it is of no use to us, as the table says. Hence:

* the process that compiles says at its end which files these are, and the game deletes them before the driver has opened them there;
* at every start the driver gets a small program to compile that it cannot know (`driver::wake`), so what it loads and opens, it does then.

`LEONIDA_NATIVE_RENDER_KEEP=0` keeps nothing of them on disk and uses nothing kept; the driver's small program is still compiled at every start.

**What a start costs can be tried** (`trial.rs`): with `LEONIDA_NATIVE_RENDER_TRY=<folder>` the process of `LEONIDA_NATIVE_RENDER_COMPILE` makes pipelines as a run does
instead, and writes how long each took into `trial.csv` there, and what it could keep of them into `trial.kept`. `_MOST=<n>`: so many of those drawn with
(1,000); `_PART=<from>-<to>`: of the step's whole order, on all threads; `_FROM=<trial.kept>`: with the blobs of another trial (an empty file: with none);
`_LIBRARY=write` or a file: with a library of Direct3D's; `_WAITS=0`: ends without waiting for the driver's own threads. It says nothing true about a first
time in a program at a path that was there before.

### Samplers in programs

Most of the game's programs have samplers of their own ("static" ones, in the root signature). NVIDIA's driver has a table of all different ones, in the
order it hears of them, and what it compiles has their places in that table in it. So has what we keep, and the driver takes it in the next run
whatever the places are then: the pipeline reads through other samplers, and neither an error nor the log says so. (Seen as few colours and
blotches on faces: the table the last pass looks colours up in was read without mixing. The driver's own files do not have this mistake.)

Hence `sampler_places.rs`: the 27 samplers of the game's 27,649 programs, and three more of ours (below), are named to the driver before anything else is
made with the device, always in one order, and stay. **New ones may only go behind the last of ours (`WIDE`).** A pipeline with a sampler that is not in it is not kept. And because somebody else may
have been first, an overlay or a mod, one program is kept with the others (`places.bin`) that reads through all 27 and has to read what it should;
if it does not, the kept pipelines are left alone in this run, and the log says why. That takes 5 ms.

**On Wine** naming them with root signatures does nothing: vkd3d gives the driver a program's samplers with the pipeline that has them, and the
driver frees their places with the last such pipeline. The places then came from whatever was compiled first, which is another pipeline in the game
than in the step before play. The driver does see this there, and compiles again: about half of what was kept was of no use, and the first picture of the world
took minutes. So on Wine the program that reads through all 27 is made with the device, too, and stays (`take`).

Four of the 27 are anisotropic with 4 or 8 samples: 254 pixel programs have such ones, and most of them read the ground and other surfaces through them. They
get 16 in the root signature, as the engine's own samplers do (`samplers.rs`). (15 compute programs have some, too, and keep them: they name the level they read,
where more samples change nothing.) A fifth with 2, in 22 programs (the cracks in car windows),
has a level bias of its own, -1.5, and stays as it is. The three that makes have places behind the 27, whether they are used or not, so the places
before them and `places.bin` stay good; on Wine a second program reads through them. Pipelines with them have other names, and one more preparation
compiles those. The program that draws the water's surface (`87e1b24c2ba5f304`) reads nine textures through the plain sampler that goes round, and gets
16 for that one too: the ripples of far water are fine with it and a smear without (seen on an RTX 3090). That the foam is among the nine is taken from its
name and its reads. `LEONIDA_NATIVE_STATIC_ANISO=0`: as the game has them.

## Structures for rays

On the console the engine builds these with programs of its own, in the console's format. Ours are the card's: `rays.rs` (memory and what is in it),
`structures.rs` (the builds), `hooks_rays.rs` (the engine's fifteen places: memory, sizes, release, files' structures, and the build, copy and unpack
functions of both kinds of contexts), `shaders/rays.hlsl`.

* **Memory.** The engine asks for memory for a structure and gets an address of a reserved buffer of ours (2 GiB, filled as it is dealt out). It is
  the card's own address, so the engine's instance descriptions and views name the right structure without any translation. Sizes come from the
  driver. On a Mac, with rays on, the buffer has all of its memory from the start (`Field::new`, `whole`): D3DMetal dies of a structure of triangles
  built in a reserved one.
* **The engine's arena.** Structures that change each frame lie in one stretch the engine deals out itself; it gets a stretch of the same buffer.
* **The notes of the console's builder have no memory** (`ray_notes.rs`). The engine keeps a buffer of 64 MiB for them on every card, rays on or off, and hands its address to the two functions that build,
  which ours stand in place of. Ours take their notes elsewhere, and nothing else asks where that buffer is. So it keeps its address and gets no memory of the card's; the log says "64 MiB of the card's memory
  spared" when the engine makes it. It is known by where the engine keeps it, its size, its use and its memory flags. Anything else has memory as before, and the log says why. `LEONIDA_NATIVE_RAY_NOTES=0`: it has some, too.
* **Structures of the game's files** are in the console's format. What we build comes from the geometry the file's record names, at the time the
  engine asks for the copy.
* **Packed geometry.** Triangles packed by the console's tool and positions of 8 bytes are unpacked on the card before the build
  (`triangles`, `corners` of `rays.hlsl`).
* **What an update takes over** (`Stands` in `rays.rs`). D3D12 lets an update move corners and change nothing else. So a structure that may be brought up to
  date has its unpacked triangles behind its corners in the pool, 6 bytes each, and its updates read them there; and they work in as much memory as the
  driver said when it was built. They are unpacked again when it is built anew, and when the record names others. In a scene at 1440p, before this, 13
  structures were brought up to date in a frame, 90 buffers were unpacked for them, a dispatch each, and the driver was asked 24 times for a size. Of
  instances it is asked once for each number of them. All work on these structures takes 0.37 to 0.54 ms of a frame there on an RTX 4070 Laptop; what this
  saves of it was not measured in the game. `LEONIDA_NATIVE_RAY_NUMBERS_STAY=0`: as before. The log's line "structures" says how many buffers were unpacked and how many were found as they were.
* **Corners.** One program (reflections) also looks up where the corners of the triangle lie that a ray hit. Each structure of triangles has them
  in a pool (`u254`), and a top level has a list, one word for each instance, of where (`u248`, `u249`). The word is `all ones` where there is
  none: the program has a path for it.
* **Smaller copies.** A finished size is written into the engine's own buffer for it; nought there means "not yet, ask again". On NVIDIA cards an update
  neither carries the flag for this nor asks for a size: the driver may hang.
* **One call, two kinds.** Builds that are asked for in one call run beside each other, but structures of geometry and those of instances never do: those of
  geometry are built first, whichever is asked for first, then comes a barrier, then the instances. (Should a call ever ask for both at one address, that of
  instances is what stays: nobody has seen one.) The engine asks for them in two calls, as far as anybody has seen; the log's line of structures counts the
  calls that ask for both.
* **Waits that name builds.** In front of a batch of builds or smaller copies, between builds that must not run beside each other, and behind a batch there
  are two waits in one place: the one there always was, which says "all" for what has to wait, and one that names building, with the memory builds work in
  (`BEFORE`, `BETWEEN`, `AFTER` in `rays.rs`; the classic renderer's own). Microsoft's specification of these barriers says in words that "all"
  is all work; its table of what "all" stands for leaves out building structures, copying them and telling how large a smaller copy gets. Which of the two a
  driver goes by is not known here. The last is a stage apart from building, and nothing says whether "build" holds it where a build is asked for its size; so
  the waits name it as well. One
  Arc B570 was lost in this renderer with rays on and not in the classic one, which names builds; that the waits are why is not shown. Where a batch is cut on
  Intel's cards the next list begins with both as well. The debug layer does not look for waits that are missing. Every card has them;
  `LEONIDA_NATIVE_RAY_BUILDS_NAMED=0` leaves the old one alone, and the log says once which there are.
* **A wait of the older kind on Intel's cards** (`waits_the_old_way`). Behind the waits above stands one of Direct3D's older kind, for all that was written
  through views. The owner of an Arc B580 found it: with rays on the card was lost within seconds of the world at every try, and with this barrier it was not
  in two (3 and 10 minutes). That was before the waits that name builds, so which of the two it takes is not known, nor what the driver makes of the newer
  kind. Not tried on another card. `LEONIDA_NATIVE_RAY_OLD_WAIT=0` leaves it out, `=1` puts it in on every card.
* **AMD's cards** (`Rays::may_be_updated`, `at_once`): a structure of instances is always built anew, never brought up to date, and so is one whose
  flag for a smaller copy is another than at its build; both can stop the card for good. On RX 6000 cards at most four builds run beside each other, and
  nothing of ours beside them.
* **What cannot be built** becomes an empty structure and is counted, so that rays come through.
* **A geometry with nothing to build** keeps its place among the others, and the builder is told of one triangle (or box) that is a point there: three equal
  corners in 32 bits each, at an address of ours (`Geometry::for_builder`). D3D12's text calls such a triangle degenerate, and no
  ray hits it; of a box of no size it promises less: rays may be told of it, falsely. (Nobody has seen the engine have boxes.) That text says nothing of a geometry with none at all; Windows' own software card divides by how many there are where another beside it has some, and ends
  the process. What a driver does with it is not known. (For some hours of 12-30 an "inactive" triangle stood there, whose x is no number, which the text
  allows as well. Of a structure with nothing but such the software card made an instance behind which it lost a real one in some 3 of 100 builds; with a
  point in none of 18000. In worlds of up to 21 instances that card loses a real one now and then whatever is beside it: in 1.8 of 100 with points, 1.6 with
  full ones in their place, and 30 to 35 with the "inactive" ones. An RTX 3090 lost none.) In our own books it stays empty, so that one that gets corners is built anew and not brought up to date with another number of
  them; and the engine is told of enough memory for it when it asks. Two kinds end up here: those the engine's record has no triangles of, and those that
  **lack their corners** (triangles, but no corners, or no bytes from one to the next, or corners that have numbers and none of those; boxes may lie at one
  place, that is no lack). The recorder looks up no address for what has no bytes, and with a nought in its place the builder read from address 0 on, or took the corners as they came. The line on structures counts both kinds, and the
  log says what each of the second was (`a geometry without corners is built of none`): "but there is memory at their address" means that it may be a real one,
  which rays then miss. An Arc B580 stopped at a read of 0x4000; that either was the cause has not been shown. A vertex buffer at an address the card has no
  window for is told to it as one with nothing in it.
* **An entry's address says nothing about which structure it is.** The engine keeps its entries (one a structure) in two pairs of hash tables and
  carries those in use over from one half to the other each frame, so the place an entry stood in belongs to somebody else soon after. What was not
  carried over goes on a list, and the function that works that list off is the only one that gives a structure of a file back. Ours are given back
  there and nowhere else (`hooks_rays.rs`). (Until 12-22 a structure was also given back when a new one came to the same entry: other builds
  got its memory while instances still named it, and in some runs a piece of far scenery stood over the street and kept the sky's light out.)
* **As many materials as on the larger console.** The engine has a list of the materials of all that rays may hit in a frame: 16384 on the larger
  console, 8192 on the smaller one. What finds no room there is left out of the frame, and its structure is given back; a frame later it may have
  room again, and is built anew. In some places runs with the smaller console's settings built some 7000 structures of files a second for minutes
  (with the other's hardly ever, and then for seconds), while something behind glass came and went from frame to frame. That this list was the
  reason is likely, not proven. One function says how many fit (the tables are made by it as well); it says 16384 for both now. The log's line on
  structures tells how full the lists were (`State::how_full`).
* **Lists of instances are cleaned** all the same, as a guard: a card's builder may never come back from an instance whose address is no structure.
  The build takes a copy of the list, in which `instances` of `rays.hlsl` gives every instance whose structure is not a built one of ours, that names none
  or that lies nowhere a structure of ours with nothing in it but a point, and a mask no ray looks for. Whatever its rows were, it lies at the eye, from
  where all places are counted: rows of 3e38 on such a one took every good instance of its list away on Windows' software card. Its number stays, and where
  its hits go. **None leaves it with address 0**, whoever wrote that. Who reads the list behind it asks for the mask (`rr_objects.hlsl`), not for the address.
  D3D12's text calls such an instance legal, but Windows' own software card reads at that address and ends the process (0xC0000005); an RTX 3090 takes
  it, and of other drivers nothing is known. (Until 12-30 those were struck out by a 0, and the engine's own 0 went through.) The card counts them and tells
  it before it builds anything of them, in memory that is still there when the device is not. The line on structures says how many there were and why (`name no
  structure`, `one that is not built`, `one that is not ours`, `lie nowhere`), and so do the reports on a card that is lost and on a game that has stood
  still for half a minute. (Of how many: that count has 32 bits, and begins anew after some six hours.)
  The list of places tells: `all ones` is "no structure here", `0xffffff01` to `0xfffffffe` "a structure without corners", anything else where in the pool its
  corners are. The processor writes that list as it records a build. The card may be a frame or two behind, so an instance of a structure that is recorded and not
  built yet passes as good. When a world comes in, a great many are new at once. A structure that was given back stays in the list until its memory goes: the engine
  gives one back a frame or two after its last use. (Until 12-24 it was struck out at once: what the structure belonged to could be missing from that frame's reflections.)
  **With `LEONIDA_NATIVE_RENDER_RAYS_PLACES=1` the card writes that list itself** (`places` of `rays.hlsl`, `Places` in `rays.rs`), 32 MiB of its own memory, behind the
  builds of the same list and in the order it runs them: a structure is there once it has been built, and until something is built over it. Two games each on an RTX 4070
  laptop, 30 million instances looked up in each: without it some 92,000 were left out as not built, and none with it. Those were still whole for the card: the processor
  strikes an old structure as soon as its memory is dealt out again, a frame or two ahead of the card, and what it belongs to is missing from reflections for a moment. No
  structure was named before it was built. No card has it by itself: rays may still read a structure when something is built over it, which the processor's way left out
  in most cases, and nobody has counted whether the engine ever asks for that. Where the card keeps the list, its count of those `not built` has them too, together with those that were never built. A structure that was given back is struck out by a list
  at the end of the fourth frame after: one that names it, or builds it, may be open on another thread for three. One built over others takes their words away, and
  one built again at the same address stays what it was until the new one is built. A word is taken away by its own name (compare and exchange): a newer one that is there by
  then stays, whichever of two lists the card runs first. Its last eight bits are a number for that, which no old structure at that address has. With the crash record on (`LEONIDA_NATIVE_D3D12_DRED=1`) the processor goes through the
  lists as well, and writes the first bad instance of each kind down with its reason. It asks its own books, in which a structure is built once its build is
  recorded, so it does not find those the card has not come to yet: the card's own count has them, where the card keeps the list.
  For those it follows the lists as they go to the queues (`unbuilt.rs`): an instance counts if the build of what it names has not gone, or has gone to another
  queue and nothing was waited for since (that one may be there all the same: nobody knows when the card is through with it). Every frame until the world has been drawn for ten seconds, then one in 31; the report on a lost card and a line of
  the log (then, and once a minute) say how many there were, of how many looked at, and in which frame the last. Beside them: those behind a wait for a word
  nobody was seen to write yet (nobody can tell), those of a structure nobody built (they get the empty one above and do no harm), and those of one that was built and given back. It
  knows the order the lists were given in, not what the card did; and where another structure of geometry begins at the address of one that was given back, it
  takes a name for the new one's. A structure of instances that is left out in the end, for want of room, has its instances counted all the same.
* **What the sun's rays trace is in the log** (`suns_rays.rs`). Several Radeon cards were lost with one of the three programs of the sun's ray-traced shadows (`7ec122fc9eedf367`, `693d1d787d4a22eb`,
  `ffd9788ba9fec033`) as the last work begun, and no log said what it went through. The first dispatch of each has a line now ("the sun's rays for the first time"): by which place of which table, and for each
  structure how many instances it has, in which frame it was built and how long before. So these three names stand in the log of every player with rays, lost card or not. As a card is lost the log has a line more for each of them ("what the sun's rays were given before the card was lost"), with what it
  was given in the last four frames (eight dispatches at the most), for the card is up to three frames behind what is recorded: each with its list's number in the log, what was in a list the card had begun
  and not finished first, then the newest. (Less than 8,000 letters: the launcher takes the middle out of a line with more than 24,000.) And of each structure: the bytes it has and those the driver asked for; whether a wait stands behind its build;
  whether the list with the build went to the card before the one with the dispatch, with it, behind it or not at all; in which frame it was built anew, and whether that went behind the rays or in front of them; and in
  which its own memory was built over, given back or dealt out since. "The first there": our book knew no whole structure at that address before. Every game has it where one is built for the first time, and
  it is no finding. Only if the build had also gone behind the dispatch would the rays have had what was left in that memory. Built anew in front of the rays is no finding by itself either:
  lists are recorded beside each other and run in the engine's order, and in two played games programs were given the structure of the frame before in every stretch of 300 frames. The rays went through the
  newer one then, and the wait, the bytes and the instances told here are the older one's.
  No instance is read for it, nobody waits, and nothing comes back from the card. It says what the programs were given, in the order of recording: the card may be some frames behind, and may
  have found that there is nothing to do. Why a card was lost it does not say.
* **Addresses as numbers.** The 13 programs that trace also read their structure's address (they compare it to tell what a hit is in). The word
  comes out of the same view (`Source::Address`).

A program names a structure by a view in a table; it is bound as a root view (`t248` and on). `rt_pack.py` of the notes puts these rows into the
binding data. The setting `ray_tracing` = off (`LEONIDA_NATIVE_RAY_TRACING`; `LEONIDA_NATIVE_RENDER_RAYS=0` does the same) builds nothing: every structure is an empty one,
and the engine is told that one of geometry takes no memory, so it keeps none for them. It counts from the start of the program.

**Programs written by hand take a table's word as a view's number** wherever they do not read constants with it. The binding data has to
name those entries (`slot_views`), or the recorder hands out the short address the other programs understand as well, the program looks up
an empty view and reads zeros. Six of the 13 are such programs. (Until render-3.pack those rows were missing: every ray of the reflections and of the shadows that go with
them began at "not a number", which looks like glass that reflects nothing but sky.)
Which entries those are is read out of the compiled program (`table_reads.py` beside the pack's tool): every load from t252 is followed back to the word of `b0` and the entry it belongs to, and
an entry counts as "a number only" when nothing asks for its top bit. All 64 programs of the game that trace rays are written by hand or converted and in the pack since render-4.pack, with them
the six that do not convert at all (their data comes from their `.interface` files), so no program of the game is missing.

What to look at when rays go wrong: `LEONIDA_NATIVE_RENDER_LOOK=rays` with a `shot` keeps all structures of the frame, each one's life (`-past.txt`), the lists of
instances and the corners.

### Calls made of what rays hit

`hits.rs`, `shaders/hits.hlsl`. The engine sends the rays of its probes and mirrors, counts how many hit something of each material, and one program (`8dd8d739047fe557`) makes calls
of that for some hundred others, six or seven times a frame: along x a group for each 32 rays of the material most of them hit, along y the materials. The card then takes its groups from
there, and nobody looks at the numbers. A group too many along x looks and stops; one too many along y finds an old entry of its list and may do all of a material's work once more.
Of the first twelve NVIDIA cards players told of as lost, eight had this batch as the last thing they began: the marks of 2.2.6 name `b48d48f8304e5bd3` (rays that hit
nothing), those of 2.2.5 the program right behind it. In three captured frames 365, 364 and 404 of these calls stand right behind each other, and that one is the last,
record 361 of 362 of such a table; one report counted 260 before it since the last wait. So its name says that the batch had begun, not which of its calls stood. That a
number was wrong there is not known. But nothing limited them in this engine. The usual one has such limits (65,535 groups along an axis, 2^20 in all), and not for these
calls either: it makes them as they stand. Whether this saves a card is not known.

In one of the five passes that program runs in it counts two kinds of rays at once and makes a second table of calls; the engine leaves that place empty in the others. No other program fills these
two tables. (Others make calls of what rays hit too, of up to 29,672 groups; nothing holds those yet.)

So a program of ours holds each call of both tables to 2^19 groups along x, 2^12 along y, one along z and a little under 2^20 in all, and a whole table to 2^20. The largest calls seen had 5,487
groups, the largest table 19,441 (of the second kind 328 and 888). A call within the limits stays to the bit.

The limits are chosen by time, against wrong numbers: with a y too large each group can be a full one. On a card 3.5 times slower than an RTX 3090 a table at its limit stays under Windows' two
seconds up to 545 ns a group; of the programs with 200 groups or more in a call the dearest took about 153 ns there by the middle one of 70 times, and 632 by the longest, with the call
itself in it, by which a table at its limit takes 2.3 s on such a slower card, over the two seconds (an order of magnitude: times and counts are from different runs, and 94 of the 318 programs were in the times). It is a limit for a table, not for a frame, which has up to ten: with all of them wrong an RTX 2080 has some 5.6 s of work by these figures, so a
loss is less likely and not ruled out.

An honest frame can be over them in theory, and is cut then too. It would be in no danger, for nearly all groups of such a call look and stop, but the numbers do not say whether they are honest. The
work of that call's last materials is missing then in each such frame. With all rays of the probes on one material a call has room for 30 materials at 1920x1080, 17 at 2560x1440 and 7 at 3840x2160
(the size that is drawn, before an upscaler), with a ray for each point for 15, 8 and 3. No call near that was seen.

No call may ask for more than was hit either. The program goes through a count of rays for each of 16,385 materials (16,386 where it counts two kinds): each that is not nought makes its call one material longer, and as many groups
wide as those rays fill, if no other of that call fills more. A program of ours goes through the same counts beside it, and each call is held to as many materials as have rays, and to the groups the most rays of
one fill. So a call that was made of these counts is never cut by this, at any size of the picture, and a y that was left from another frame is. Which call a material belongs to is not asked. Where the
counts are not there the limits by time are all there is. All calls of a table together are for exactly the materials that were hit: a table where that is not so is counted (`of other materials than
were hit` in the line `recorded` and in the report on a lost card), and not cut for it. It is one more read of 64 KiB for each table.

None of this asks for a wait of its own where the engine has two: behind the program that makes the calls it runs one that writes the counts, then others that use them, and only then the first call.
The calls are held behind the first of these waits, beside that next program, which touches nothing of them, and the second wait serves both. The order is looked at in each frame: where a wait is
missing, or something else comes there, ours is laid (`with N waits the engine did not ask for` in the line `recorded`). An earlier form with a wait of its own in front took 0.19 to 0.25 ms of a frame
of 20 to 25 ms on an RTX 3090, that wait in it. This one takes
0.025 ms of a frame of 19.7 ms there (0.024 to 0.027 with 95 %), nearly all of it the counting, in what rays hit and the programs on those calls. The frame was 0.06 ms
longer (0.01 to 0.1), all of the card's work 0.02 ms, which may be none. (30 pairs of stretches with it off and on, one place, by day, dry, the world standing still.)

The first call of a game that was held stands in the log with how many groups it asked for and how many it got (`a call the card makes of what rays hit was held`), then with the program it was for; the line `recorded` has how many tables were looked at and how many of them were cut. The report on a lost card has for how many tables a cut was recorded, how many were cut, and the first
cut: such a card has no frame more for the log. The card's count may be lost with it, and the report says so: no cut there is no proof that there was none. `LEONIDA_NATIVE_HITS_CUT=0`: the calls stay as they are.

## Light the player leaves out

`light.rs`. Some of the engine's passes are known by the sums of their programs, and a draw or dispatch with one is not recorded while the player wants it so:
shadows of far lights by rays (`distant_rt_shadows`), the light in the depth of water (`water_light`), and the heap's defragmentation with the shimmering air
(`leave_out`). What they write stays as it was. Without rays the memory of the layer one sees through is left out as well: glasses glow indoors with it.
A left-out draw counts as `left out` in the log's line of counts.

## Light without rays

`estimate.rs`, `shaders/estimate.hlsl` (from an earlier port's `ambient.rs`, `mirror.rs` and `light_records.rs`). With `ray_tracing` off the engine's rays find
nothing, and its programs leave the sky's light or none where walls, floors and lamps should give some. Programs are known by the sums of their code, and
passes of ours follow right behind them in the same list; with rays on none of this runs. The engine's own scene for the rays rests then
(`engine/ray_scene.rs`): nothing is built of it, and going through it in every frame is work for nobody. The sun's shadows reach 160 metres then, in
four layers, where the consoles' profiles stop at three and 40 metres (`engine/small.rs`).

| Behind the engine's program that | Ours | Setting |
| --- | --- | --- |
| keeps the light surfaces send out | adds it up in 64x36 cells, and their slow mean | |
| resolves the light from others | gathers the cells at 160x90 points and writes the light of each pixel in place of the engine's | `light_estimate` (0.8) |
| the same | writes one grey light everywhere instead | `neutral_probe` (off) |
| lights the air, and the layer one sees through | no brighter than a multiple of the light around | `fog_cap` (1; for the second always 1) |
| gives reflections without a hit the sky | the sky is left out; with the setting, the gathered light along the reflected ray | `reflection_estimate` (off) |
| measures light at places (a phone's screen has its light from there) | by day no less than the light around, at night no less than an eighth of it, for lamps are off where it is light (by the game's clock, an hour in between from 6:00 and from 19:00 on) | |
| makes a mirror's mask, then draws the sky into the mirror's view | the light around on the colours of what the mirror shows | `mirror_light` (1) |

A light of the engine's without end counts as the brightest there is, and one that is no number as none: dimmed as it was it became no number, and that spread.

The settings count from the next frame on; their variables are `LEONIDA_NATIVE_AMBIENT`, `LEONIDA_NATIVE_PROBE_NEUTRAL`, `LEONIDA_NATIVE_AMBIENT_AIR`, `LEONIDA_NATIVE_AMBIENT_SPECULAR` and
`LEONIDA_NATIVE_MIRROR_AMBIENT`, with any number. Water keeps the sky it reflects. The log says once for each program
`light estimate: follows the engine's program that Resolves, 2560x1440, at 0.8`; if a program takes the depth from the heap by its number instead of
at a register, as ours for AMD's cards does, it is looked for among those numbers too; if something is not where it is looked for, the reason is among those
of the line of counts and the engine's light stays.

## Filters of our own

`smooth.rs`, after another port's filters. Two of the engine's steps make a picture of a few rays a frame and lean on the frames before for the rest. Ours run
right behind them, over what they wrote, in a list by itself (`Recorder::aside`; one stays in the engine's, see there). Whatever is not as it has to be (a texture that is not found, another
size or format, a camera that is none) leaves the engine's picture as it is, and the log says once why. Both are off until the player asks, but for lone dots in the fog of RX 9000 cards, which go by themselves (F1) and count
at once.

* **Fog and smoke** (`smooth/fog.rs`, `fog_even.hlsl`). The engine traces one point in four of them in a frame. Where the light in them moves, new points
  and old ones differ in a pattern that comes again every four points. Five points in a row with the shares 1, 2, 2, 2, 1 of 8 have it no more, along rows
  and then along columns; points far before or behind count for nothing. Only the picture the engine goes on with is changed, not the one it keeps for the
  next frame. The program is found by its hash: `db967f7b25eba39a` and `e1a4af1d3785a7ab` for the whole picture, `982f3cccd5c04294` for tiles, which runs
  behind `d9978c76c746d809` (the tiles where something hides part of the fog). For tiles all textures are one entry further in the table.
  On an RX 9000 one point of each block of 8 by 4 that the engine traces comes out too bright and blue, a grid of dots; why is not known. There, asked for
  or not, a point is held between the least and the most of those of the eight three points around it that are about as far away as it is (a tenth of the
  distance, as above). Where none is, as on a leaf or a wire, its light is only no brighter than the brightest of the eight: a dot there that is wrong in
  another way stays. Without the depth a dot beside the edge of a wall stayed as bright as the fog behind it, and something small before the fog got that fog.
  A lamp's light less than about four points wide goes with the dots (`LEONIDA_NATIVE_RENDER_FOG_DOTS`).
* **Dots in the fog as it is traced** (`smooth/dots.rs`, `fog_dots.hlsl`), on RX 9000 cards alone. By the time the filter above runs, the engine has
  spread each traced point over those around it and keeps the picture that comes of it for the next frame. This one goes before that: behind
  `c7feccae4e01e454`, the last of the 32 programs that trace the light of the sun and the sky (it was so in every frame that was captured), before the lamps'
  light is added and before the frame's fog is put together from what was traced. It looks at the first four by two points of each tile of 8 by 4 and writes no other: one that is more than eight times as
  blue, by its green, as every one of the 16 points around those eight gets the light, and what is seen through it, of the one of them that is as far away.
  The same for the part of the fog before glass. It runs in the engine's own list (`Recorder::behind`): there is no list more and no change of layout. Other
  cards have neither the pipeline nor the call.
  *What it mends* is the traced picture, and with it the frame's fog and the one the engine keeps of that. *What it does not*: what the same programs write
  beside it at such a point, which is the light in the volume that glass and particles read (`e10bafd88a7467ad` blends it with the frame's before), the
  point's motion, and two sums by which the lamps' programs choose their steps. Whether the fault reaches those is not known; without this it was no better.
  *What it can take that is real*: what is very small and has hardly any green, blue or violet or pink, if all of it lies in those four by two points (32 by
  16 pixels of a picture 3840 wide where 480 points are traced across) and it is that much bluer than the fog around. Of the 32 places in a tile a spot of one
  point is lost in 8, one of two by two in 3, one of four by two in 1, so it may come and go as the camera moves. A larger one stays to the bit, and so does
  light that fades out over half a point or more (but for the picture's first row, above which there is nothing). No lamp is in the picture yet: there are the sun, the sky and the light around, and boxes of fog. A police
  car's light, a neon sign and the cones of spotlights are added behind it.
  *Where it does not run*: the engine can also trace all of its fog at once, without kinds of tiles (`b2711644ca5566cc`; not seen in a game here). Then the
  filter above is the only one, and the log says so once; it also says if one of the 32 comes behind the one that was the last.
  Not tried on a Radeon: no card here makes the dots (`LEONIDA_NATIVE_RENDER_FOG_DOTS_TRACED`).
* **What water mirrors** (`smooth/water.rs`, `water_gather.hlsl`). The engine sends one ray for each four points of water and blends the frames before over
  them (`9a33a94e28209a2f`). Ours takes for each point the rays around it that fit the slope of its own wave, and its own light of the frames before from
  where that wave was, held to what the rays around it say. The camera of the frame before stands in the engine's constants (at 0x1a0). Two pictures of 8
  bytes a point are kept for it. Not with Ray Reconstruction, which wants the rays as they are. With a ray for each point the engine uses another step
  (`441c0b3940ddfa2d`); that one is left alone.

One more goes **before** a step of the engine's, and is on:

* **Double glass** (`smooth/panes.rs`, `glass_panes.hlsl`). The engine draws two panes that lie one behind the other in turns, as a chessboard or the one in one
  point of four, and sends rays for some of the points only, others every few frames. Where the two are not quite parallel, as in the doors of some flats,
  all that they mirror jumps to the side and back. Before the engine chooses its rays (`d2b169b82f67ec5b`) both get the direction of one of them; the layer is entry 117 of the
  table every program can read. Bent glass, and panes more than 2 degrees or a hundredth of their depth apart, stay as they are. A first step looks at one point of
  each eight by eight and writes down whether it found such glass; only while it did in the last 30 frames does the rest run, and the texture for that (8 bytes a point) goes
  after 1800 frames without. The log's line "double glass" says how often it looked and how often there was some. `LEONIDA_NATIVE_GLASS_PANES=0`: as the engine draws it.

What they take of the card at 2560x1440 (`what_the_filters_cost`, a measurement to run by name): 0.04 ms for fog, 0.05 ms for a picture without water, 1.1 ms
where all of it is water. Taking the dots out of the traced fog
(`what_taking_the_dots_out_costs`, both pictures, RTX 3090, driver 621.40): 0.06 ms at 480x270, 0.09 at 640x360, 0.21 at 960x540; what it
costs an RX 9000 card, the only ones that have it, was not measured. None of them has been looked at in the game yet.

## Copies

`transfer.rs`: clears with the values the engine keeps for them, copies between textures, buffers and rows of texels in memory, and queries with
heaps of ours whose answers go where the engine reads them.

## Submission

`objects.rs` (what the engine takes for the console's queues, lists and fences) and `submit.rs` (what goes to the card).

The engine's lists are the order. A list of the engine's is an object of ours with a row of orders in it: run this list of ours, wait until a word is at
least so much, write a word, tell when the card is here. Our recorder's lists are filed there as they end; the waits and writes come from the
engine's own code, which calls the list's methods for them. When the engine gives a list to its queue the row is taken out at once: it uses the list
again right after the call.

The queues: one for graphics and four for computing, each a queue of the card's. `Submission::go` works the rows off: what follows one another without a
wait goes to the card in one call (110 calls a frame before, about 5 now).

* **Words.** The engine's waits compare for "at least", and its values only rise; each word is a place in the title's memory. A write behind work of ours
  becomes a signal of the queue's fence, and a wait for that word a wait for the signal, on the card. A wait for a word the processor writes
  (one a frame) holds that queue's row back until the word is there. Direct3D answers a wait for good once the fence has said enough at any time since the wait was handed in, also before the queue comes
  to it and whatever the fence says by then (seen on the software card; the documentation fits it): a fence that is brought down does not hold who was told before that to wait for no more than it had said.
* **Words nobody was seen to write.** A queue may wait for a word before anybody writes it: 14 to 29 times in a start with the engine's compute queue on (RTX 3090, RTX 5070 Ti, RTX 5090; on the 3090
  nearly all of them in the first half minute), and one to three times with it off. Our thread looks at such a word's memory every millisecond and lets the queue go on once it says enough. That ends when
  somebody writes the word, for its fence follows what is written from then on. What memory said until then goes to the fence first (`Signals::fence`): the queue that writes may be the one that waits, and
  its write stands behind its own wait. Until that was so that queue stood: in a test on Windows' software card for two seconds, until the test let it go; by reading until somebody else wrote the word,
  for good if nobody did. Two queues that wait for each other's words stood in such a test as well. The game then ends itself after half a minute without a frame. Nobody has seen it in a game.
  The log's line "words between the queues" says how many such waits there were; how many went on by what memory said; how many still stood as the word was first written though memory said enough; how
  many of those were on the queue that writes it; and how many waited on the queue that writes it for more than memory said. That the fourth is 0 does not say that no queue would have stood: where two
  wait for each other's words each word is written by the other queue, and such a wait is in the number before it alone. What the fifth counts goes on only once somebody else is seen to write the word.
  That is as it should be where the processor or another queue does; where nobody does it is the first of the cases below.
  Five cases are left, all but the fourth seen on Windows' software card, none on a real one:
  - Memory comes to say enough only after the queue was told to write, and nobody is seen to write that. From the first write that is told on nobody looks at the word's memory any more.
  - Another queue is told to wait for what memory says only after that write was told. It waits for the write; if the queue that writes waits for it, until somebody else writes the word.
  - Where memory says more than is written, memory gets the lower value, and each later one up to what it had said, before the queue has come to those writes. It was so where our thread had looked before
    the write; where it had not, what goes to the fence first brought it.
  - Where the word fell in memory before the first write that is seen, the fence has the higher value until that write is done: a queue told meanwhile to wait for the new, lower value goes on ahead of it.
    It was so where our thread had looked; without Resizable BAR it is so since then also while copies are on their way.
  - Where a queue writes a word lower than before (9, then 6), a later wait for a value between (7) goes on ahead of its write if the fence still said 9 at any time since the wait was handed in (see "Words"
    above). It is so wherever a word falls. Where memory says more than the first write, and our thread had not looked before, what
    goes to the fence first brought it. To close it the waits behind a fall need a fence of their own that never said more.
  The last three need a word that falls. No log we know counts one; but in logs whose line does not say yet what became of these waits, the first write of a word was compared with nothing.
* **Whoever sleeps on a word has to be woken.** On the console the engine's threads watch the memory of a word; here they sleep on it (`Word::wait`, in
  place of the engine's `+0x4FB0A90`), so `Word::reached` stores and wakes. Without the call they woke by their time-out: 40 frames a second
  instead of 47. The log says how many waits ended which way; "not woken" has to stay at nought.
* **Allocators.** The engine has an object "memory for lists" for each page of its arena (216 for each kind) and nobody there checks for an empty
  pool. Two noted on one page are one too many when many threads record, so `tokens.rs` gives the older one back. Ours are only there to be asked for: the
  allocators of our lists are the recorders'.
* **The card's queues are made and let go of one at a time** (`queues.rs`). One thread that makes them while another lets go of them loses the card on
  NVIDIA's driver 621.40 (RTX 3090): with nothing else on the card three times of three, after 19 to 718 queues, and with one lock around both never. Six
  of the things the tests do, at once, lost it in each of nine runs, after four of 60 rounds at the most, and with the lock went through all of them five
  times. In play the window's queue comes and goes with generated pictures, one beside the engine's comes with the first of them, DLSS 5 (RTX 50) has one
  each time it is made, and one is asked for the card's clock at frame 328, with the first regular lines of the log (`work.rs`; before that if F1 or F3
  asks). So every queue of ours is a `Queue`, whose end takes the lock too. A test looks through the sources for any other, and one that somebody else
  still has when we let go of it fails the tests, and is said once in the log of a game. By hand, with no game open: `queues_alone` in `queues_tests.rs`,
  which may lose the card with `LEONIDA_NATIVE_QUEUES_BESIDE=1`. Not known: other cards and drivers, and what libraries do with queues of theirs.

* **A queue beside, on a Mac.** One job a frame builds the structures for rays and works out what goes with them, and draws nothing. The engine's own async compute runs it while the
  g-buffer is drawn; that is off with more recording threads than five, and then its list stands among the g-buffer's. `Submission::along` takes it out again: it goes by a second queue
  of the card's, behind all that stood before the g-buffer's lists, and all behind them waits for it. Which lists it may run beside goes by the engine's jobs that only draw (`ALONG`).
  An M4 Max at night: 28.5 frames a second without, 29.9 with (two and five runs). `LEONIDA_NATIVE_QUEUE_BESIDE=0`: everything by one queue, as it was. Other cards have it with
  `1`: nobody has measured it there.

What this brought: the frames of a still camera follow each other within 0.1 ms (2.3 to 2.8 ms before), and computing beside the graphics works
(50 frames a second at the beach against 47 without, with five recording threads instead of eight).

## Present

`present.rs` knows when a frame ends, `screen.rs` shows it. When the engine calls its queue's present, on the thread that feeds the queues, one small list
draws a triangle into the next buffer of the window: the engine's picture, its interface over it, the panels, and for a test scene a copy to read back.
Then the window's present (`screen.rs`; the window itself is `system/window.rs`). The picture's
buffers are ours, three of them. On a Mac these lists go by a queue of the window's own, as they do everywhere while we make pictures between the engine's: there macOS may shut
the engine's queue, and the whole screen may wait for a buffer of the window's that is never finished ([macos.md](../../docs/macos.md), "When the card gives up").
After a frame reset ([Upscalers](#upscalers)) the engine's first frame is white and its fourth and fifth are without the sun's light: on a Mac the window keeps the picture it had
for those five (`upscaler.rs`, `Torn`; not where Streamline or Intel's library present). Elsewhere nobody has looked yet. HDR is the player's setting and changes the buffers' format and the last step of the shader (`shaders/screen.hlsl`).

`canvas.rs` says where the picture lies in them. If the window has another shape there is black beside it (`stretch`: it is stretched instead). If
the engine draws a larger picture than the window is for (`supersampling`), or than the screen the window is on, a pixel is the mean of what is under it, as
light: the buffers are never larger than the screen, so that neither Windows nor the display's own hardware has to make them smaller. Beside an interface that
is narrower than the picture all is black while a menu stops the game (`pause_bars`), and the engine's bars of its scenes go on there. A picture of a
size the engine does not have gets into its list of sizes (`engine/shapes.rs`).

### HDR

`render/hdr.rs`. The engine asks once, as it starts, whether its picture goes out in high dynamic range. With the setting `hdr` (`LEONIDA_NATIVE_HDR`; off by
itself) and HDR on in Windows for the screen the window is on, it is told so, with the screen's darkest and brightest. Then the window's buffers are
HDR10 (ten bits a colour, PQ, BT.2020) until the program ends. Otherwise nothing changes, and the log says why. Windows' own switch is never touched.
`LEONIDA_NATIVE_HDR_PAPER_WHITE` (80 to 500 nits, 150 by itself; the menu changes it at once) is how bright the interface's white is, `LEONIDA_NATIVE_HDR_MAX_NITS` stands for the screen's brightest,
`LEONIDA_NATIVE_HDR_MIN_NITS` (0.0001 to 10) for its darkest.

At 3840x2160 the interface is added to the picture as light, by the engine's own sum, which it uses there where it draws the interface into its picture. Mixed as the
numbers the screen gets, as at the other sizes, a panel one can see through darkens the picture under it far more. Its white is the engine's own there (worked out from
the brightness and the black level in the game's settings) unless the player or the variable names one. The sum is an earlier port's reading; not yet seen on a screen in HDR here.

### Reflex

`render/reflex.rs`. On an NVIDIA card the driver may hold the engine's thread before each tick of the game until the card can take the frame the tick
makes, and it is told where a frame's simulation, its lists and its present begin and end. The frame's number goes from the tick over the turn of the
frame heaps and the thread that draws to the one that feeds the card. The setting `reflex` (off, on, boost; `LEONIDA_NATIVE_REFLEX`) counts at once. The log says
how often and how long a tick waited, and how many presents had a tick's number.

Every ten seconds the log says how old frames are by the driver's own times (`Reflex: latency by the driver, ...`): from a tick's beginning until its present is
over, and until the card is through. What an input waits before the tick and what the screen takes are not in it. Two runs can be compared by it. There is none
through Streamline, nor with Reflex off.

A program that measures latency from outside (NVIDIA's app and FrameView, PresentMon with `--track_pc_latency`) is told of the same marks by Windows' event
tracing, in the format NVIDIA publishes (`leonida_core::pcl`), with Reflex off and on other cards too. For what an input waits a message is posted to the game's
window a few times a second, while it is in front, and the first tick after it has come is marked. The engine takes its window's messages once a frame, so that
wait can be somewhat longer than the mouse's own. While no program listens nothing is sent and there is no thread; nothing leaves the PC. Streamline sends these
events itself and its message is answered. Not yet tried with such a program.

While we make pictures between the engine's, the driver takes each present of the window for a frame: it reckons with half of one and never holds a tick.
(Telling it of the window's queue, or marking the presents on it, does not help: v2026.12.24.04, driver of an RTX 5070.) How long a tick waits is our own
reckoning then (`render/lead.rs`), and the driver's low latency mode is off for as long, and `boost` with it (a player's RTX 40 held
pictures back at 3x when it was asked for boost alone). A tick begins sooner than the card is through with the frame
before, by a lead that follows how early the lists were and how much that varies; a frame takes no longer than 1.75 times what lies between two frames; and
ticks are kept as far apart as the card works on a frame. A frame the card is through with before it is handed over counts as well: left out, the next
tick waited for one frame too many, and the card stood, again and again. At 2560x1440 (RTX 5070, DLAA, 2x) over the city: 74.0 to 45.7 ms from the tick until the card is
through, for 38.2 to 36.5 frames of the engine's a second. While Streamline makes the pictures its own sleep is asked. On a card that is not NVIDIA's
there is no wait, as before.

What the player wants of the finished picture stands in `laid.rs`, and the same draw does it. `exposure` multiplies the light of the engine's picture, on a
screen in HDR in nits, on another one with a gamma of 2.2; the interface and the panels stay as they are. `color_temperature` multiplies
red and blue of the same light, one up and one down, so that grey stays as bright as it was. `hud_scale` and `hud_placement` are for the radar: the
lower left corner of the interface's picture (a fifth of its width, a quarter of its height) is laid down larger, smaller or further left than the rest.
A menu may have something in that corner, so this is done only while the engine draws into the texture its radar has for itself. On a picture wider than
the interface, that lies in the middle in its own shape.

The interface has a picture of its own at every size. The console's program draws it into the picture where that is 3840x2160 itself, and then whatever makes others
of the picture takes the interface along: generated pictures and Frame Warp bent it, and exposure, colours and filters changed it. So the engine is told to keep it
apart there too (a field of its settings; `engine/budget.rs`), whether pictures are generated or not: it makes its back buffers once, and the player may turn that on at any time.
It takes 64 MiB more on the card (two pictures of 3840x2160), 32 more for each set of generated pictures, as at the other sizes, and one more texture read a pixel in the present's
draw. Without an upscaler the engine also has a depth of its own for the interface then. `LEONIDA_NATIVE_INTERFACE_APART=0`: it is drawn into the picture at 3840x2160 as before,
from the next start, and `hud_scale` does nothing there. The log's line "MiB for the back buffers" says which it is.

On an output wider than 16:9 the interface's picture is as wide as the output (`engine/budget.rs`: 7680x2160 for 5120x1440, 64 MiB more on the card), and
`engine/wide_interface.rs` has the engine use all of it. Until then what stands beside something in the world was too close to the middle: the engine works
out its place for the whole picture, and the interface lay in the middle 16:9. What the engine lays out, draws or shows for 16:9 is put back to the place
and the shape it has there by `crates/leonida-wide`, which the usual engine has too: the HUD, menus and whole pages, films, title cards and what cameras lay
over the picture, and the mini-games. Cutscenes have no black bars at the sides, `cutscene_bars` says whether they have those above and below (on a Mac the window
draws them, or the blur of near things would run out of them: `engine/cutscene_bars.rs`). The world,
backgrounds, fades and the map have the whole picture. `hud_placement` says, from the next start on, whether
the HUD and the menus stand in the 16:9 middle or at the screen's edges (left alone: at the edges up to 21:9, in the middle beyond); `hud_scale`, the radar's, does nothing there.
`LEONIDA_NATIVE_INTERFACE_SHAPE=disabled` keeps the engine's 16:9 interface; `enabled` also gives one of its own shape to a picture that is
narrower than 16:9 (16:10, 4:3). `LEONIDA_NATIVE_INTERFACE_SCALE` (80, 100, 120) is how large it is where it has a shape of its own; it never has
fewer lines than the output, so 120 does nothing on a wide output of 2160 lines. Both count from the next start, and neither has a row in F1.

### When generated pictures are shown

`screen.rs` (`Front`), `screen_generated.rs`, `Pace` in `generate.rs`. While we make the pictures ourselves, the window's buffers belong to a queue of their
own with a high priority. On the engine's queue a picture whose time has come would wait for all the engine has sent since, and with a card that has all it
can do, that is a frame or two. A thread of ours shows a frame's pictures at even steps from when the card has made them; the steps are as long as the
card takes for a frame lately. A high priority does not break off what the card is at: a long piece of work (a large effect, neural rendering) keeps a
picture waiting for what is left of it, and at 6x a step is only 7 ms. So each picture is drawn into the window's next buffer as soon as the one before is
shown (`draws_ahead`), and only handed over at its time. If another one is due by then, that one is drawn over it. Up to three frames wait, each with textures of its own. What is not generated (a menu, a film) goes by the same queue, behind
the engine's drawing and before what it draws next. Without generated pictures, and with Streamline, there is no such queue. The buffers are made anew when
that changes, but not for a cutscene.

On a Mac each present also says for how many refreshes its picture stays (`Stays` in `refresh.rs`): the queue does not go first there (`docs/macos.md`). The
log's figures are the card's clock at the end of each picture's list, and beside them when they were sent: uneven only in the first, it is the card's doing.

The test `generated_pictures_come_evenly_on_a_busy_card` measures it: with 26 ms of work a frame and the processor two frames ahead, half of the pictures
came right behind the one before when all went by one queue, and none do now. (Copies are its work, not the game's own drawing.) Half of the work is
programs of 5 ms each, or of `LEONIDA_NATIVE_DLSSG_LONG`. On an NVIDIA card at 6x with 38 ms a frame, the middle eight of ten pictures came so far apart:

| pieces of | drawn at their time | drawn ahead |
|---|---|---|
| 2 ms | 4.2 to 9.1 ms | 6.7 to 7.5 ms |
| 5 ms | 0.0 to 12.3 ms, a fifth right behind the one before | 6.8 to 7.6 ms, none |
| 10 ms | 0.0 to 17.6 ms, a third | 4.7 to 10.0 ms, one in twelve |

The log says it every ten seconds (`even.rs`), and for how many pictures the card was not through when their time came.

**Beside the next frame.** DLSS's pictures and MVFG's are only computed. On the engine's queue its next frame would wait until they are. So that queue only
copies what they are made of (the picture, the interface, depth and movements), and they are made on a queue that computes, while the card draws the next
frame. They are made of the same, in the same order, so the pictures are the same. Each set of textures has its own copy of depth and movements: the
engine's queue waits only for the last use of the set it is about to copy into, which is some frames back. AMD's library stays on the engine's queue, as it
has its own way with queues. Nor on a card with 10 GiB or less, which has no room for the copies. `LEONIDA_NATIVE_RENDER_PICTURES_BESIDE=0`: all on the engine's queue, as before; `1`: small cards too.

Now and then a present takes some tens of milliseconds in the driver. The thread that shows our pictures lets go of the window's lock before it presents and
only keeps the window's turn (`State::turn`), so the engine's next frame need not wait for that. Not with AMD's library.
`LEONIDA_NATIVE_PRESENT_UNLOCKED=0`: it keeps the lock, as before.

**With a mod that draws over the picture** (`guests.rs`). A mod's menu puts itself before the window's present and draws into the buffer that is about to be
shown, by the queue it saw the engine's lists go to. Direct3D lets only the queue a window's buffers were made on write them, and removes the device for a
list of another's (`DXGI_ERROR_ACCESS_DENIED`, 0x887A002B). So with generated pictures on, the game ends as such a menu comes up. Most menus draw in another
way, and nobody can tell beforehand. So the loss itself is kept in `window-by-engine.txt` beside the settings, and from the next start on the buffers are made on
the engine's queue. The pictures wait there behind what the engine drew and come out less evenly (on an RTX 4070 with FSR's: a tenth of them under 9 ms apart
and a tenth over 23, where with a queue of its own they were 15 to 17 ms apart).

### Frame generation through Streamline

`render/streamline.rs`. DLSS's pictures come from our own path (`dlssg.rs`, shown by a thread of ours: `screen_generated.rs`) or from NVIDIA's Streamline, which
makes them and sees to their times at the window's present. F1's row "Frame generation pacing" (`fg_backend`, `LEONIDA_NATIVE_FG_BACKEND`) says which, from the next
start on. It is settled once, before the card is opened, because Streamline has to be there by then; never do both make pictures.

* Automatic: Streamline on an RTX 40 or 50, if DLSS frame generation is on and the upscaler is not off at the start, and `sl.interposer.dll`, `sl.common.dll`,
  `sl.dlss_g.dll`, `sl.reflex.dll`, `sl.pcl.dll` and `nvngx_dlssg.dll` are there, Streamline's five signed. They are looked for where `LEONIDA_NATIVE_STREAMLINE_DIR`
  says or in `streamline` beside `leonida.exe`, then where DLSS's libraries are (`nvidia_files.rs`). Else ours. Ours too with the RTX 40's unlocker on (Streamline
  stays at 2x with it), with Frame Warp on, and under Wine.
* `streamline`: tried on any NVIDIA card, and loaded at the start even if frame generation is off then (DLSS-G off until asked for), so F1 turns it on live. `an earlier port`: ours, and nothing of Streamline is loaded.
* An RTX 20 or 30 has it only with MFG Unlocker: the launcher's option, which names that mod's file (`LEONIDA_MFG_UNLOCKER`: its path, or `1` for
  `mfg/MFGUnlocker.dll` beside `leonida.exe`). It is loaded before Streamline and works through that alone, so automatic is Streamline then, with Frame Warp and
  under Wine too; loaded at the start even if frame generation is off then, DLSS-G off until F1 asks for it, so F1 turns frame generation on live. It asks NVIDIA's `nvcuda.dll` which card this is. Under Linux that is GE-Proton's, which the launcher has it set up; without it nothing is loaded.
  Under Wine the window's buffers then keep the size they were made with, and the picture is fitted into them: made anew, they faulted an RTX 3060 (Xid 31).
* Turned on in F1 after a start where Streamline was not loaded, frame generation is ours until the next start. On an RTX 20 or 30 with MFG Unlocker there is no own path for DLSS: it then waits for DLSS at the next start instead of using FSR in its place, and the menu says so. It does the same where Streamline gives up while the game runs: the window's buffers stay its own, and nobody else's pictures are shown in them. `LEONIDA_SL_PRELOAD=1` loads Streamline at the start on an RTX 40 or 50 whose backend is automatic. Where Streamline was loaded at the start (named, with MFG Unlocker on an RTX 20 or 30, or preloaded), F1 turns it on and off live.

The queue for graphics is then the one behind Streamline's, and the window has four buffers, made by its factory. Before each present it is told the frame's
constants (camera, jitter, scale of the movements) and given depth, movements and the picture without interface and panels, if there are any over it. Reflex and its
markers go through it, and Reflex is on while it generates, whatever the setting says. It rests while another window is in front, in menus, films and loads.

What fails at the start leaves all of it to ours. A failed present, buffers that are refused, or 60 frames one after the other that should have had pictures and
got none, do so while the game runs: the window's buffers are made anew without it (not with MFG Unlocker on an RTX 20 or 30: see above). So does a Streamline that stands still again and again: five times in a minute
it said that it had waited half a second for the card, for which the window shows nothing (`Late`). Not where it was chosen by name, nor with MFG Unlocker on an RTX 20 or 30: the log says once that it stays, and why. A start that does not come to its 60th present, or to 60 frames with
pictures, is counted in `streamline-tries.txt` beside the pipelines; after two before its first pictures, or one at them (two on an RTX 20 or 30 with MFG Unlocker, which has no other way to DLSS's pictures: the game can end there twice before it is left out), the next ones go without it, `streamline` chosen by name or not, until the player picks
Streamline in F1 again ("Frame generation pacing"; a click on it counts where the row says so already; with the keys or a controller, one step away and one back) or deletes that file. The player's own end is none, but only a
start that came to its pictures forgets that they ended an earlier one.
Frame Warp turns the picture first and names its field (a tag as well) where Streamline was chosen by name; with automatic, Frame Warp has ours. With black beside the picture in the window (1440 lines on
a screen of 1600) the window's buffer has a tag of its own that names the picture's part: pictures are made of that part, and the rest is copied as it is. With
Frame Warp on as well it gives up as above, because the field is for a picture that fills the window. (With MFG Unlocker on an RTX 20 or 30 it goes on, and such a
picture is not turned: ours makes none there.) "Out of VRAM" is a warning of its own that comes with every
answer while Windows gives this program no more of the card's memory than it has: its pictures go on, and the log says it once. The log says `Streamline:` for
all of this, and has a line with the other figures. `files of others in the game` (`strangers.rs`) names every
library that is neither Windows' nor NVIDIA's own as it signed it: overlays, and mods that make the pictures in Streamline's place.

### Neural rendering

`render/neural.rs`, the options that begin with `neural_` (off unless chosen, changed while the game runs). It is the usual engine's own code
(`crates/leonida-gpu/src/dlssnr.rs` and the files in `dlssnr/`, which `build.rs` takes from there), recorded over the picture DLSS just made, in the same
list: it runs only where DLSS makes that picture. Its passes, its levels and how it makes way on a full card stand at the head of that file.

An RTX 50 has it by NVIDIA's signed `nvngx_dlssnr.dll`, which the driver's part loads from the folders of `render/nvidia_files.rs` or the one
`LEONIDA_DLSS_NR_DIR` names. An RTX 20, 30 or 40 has it by a build of that library NVIDIA did not sign, which the launcher fetches when the player asks for
it: past the driver's part, from the folder `LEONIDA_DLSS_NR_COMPAT_DIR` names (`dlss-nr-compat` beside the program without it), and only the one build whose
SHA-256 is known, with driver 610.88 or newer.
There it never shares the card with DLSS frame generation above 2x (`dlssnr/apart.rs`): the player's 3x or more goes first, the network stops, 24 frames pass
at 2x, and then the generator makes more. The other way round the network waits as long. Both at once lose the card, by a report from another port.
If the card, the file or the driver will not do, the log and F1 say why, and the picture stays as it is.

### Panels

`src/panels/`: Mandy's settings menu (F1), how the game runs (F3: a line, the panel, nothing), the trainer (F4) and words for the player. The first three are
the usual engine's own, painted by the same code with the same words (`leonida-native-menu`, over `crates/leonida-menu` and `locales/` of the repository).
Nothing of a panel is drawn by the card but the panel itself: a thread of ours makes a picture of it in ordinary memory, and the present lays that over the
frame, texel for texel, from memory the card reads directly. A panel is painted anew when something on it changes, the figures twice a second at most.
What a session with other players shows (the names over them, who is there, the messages: `panels/session.rs`) moves with every picture: the same texels lie elsewhere, more
or less solid, and go to the card once (`Sheet`, which knows them by their place in memory).
While none is open, that is a look at one number a frame, and the thread sleeps.

**What a row of F1 does here** stands in one place, `leonida-native-menu/src/does.rs`: which of this engine's settings it is, with what a value is called
there, or that there is nothing for it yet. Such a row is grey, says "Not yet with the native engine" and takes no value. Tests hold both ways: each row that is
not grey is heard of by this engine with every one of its values, and nothing at all comes of a grey one. A new row of the usual engine's is grey here
until it is given its place, and a test says so.

What the player chooses goes into Mandy's own files, `settings.ini`, `menu_style.ini` and `controls.ini`, in Mandy's words. So it does at the start: these files say
what this engine begins with (`given`), Mandy's defaults with them, which are others than this engine's own.

The keys come from the window (`panels::message`, before the input side sees them) and are the player's (`menu_key`, `panel_key`, `first_person_key` and
`trainer_key` of `controls.ini`); pads are read by the thread while the menu is open, and the game hears of neither then. The trainer goes on beside the game: only
the keys and buttons it reads are kept from that (`leonida-native-input/src/beside.rs`). Its actions are the usual engine's too (`leonida-native-online`): they call the
game's own functions from the place where it runs its cheats, and none of those is one this engine has taken the place of.

Pixels are drawn four at a time, and at a panel's edge some of the four lie outside of it. Nobody sees what comes of those, but they read too, and
memory given by its address alone has no length the card could hold them to: the first version lost the device. The shader keeps them inside.

## Very many dispatches

A frame has two to three thousand dispatches. In a few places, most of all where many people stand together, it has ten to seventeen thousand, and then the
card takes a third longer. After a frame with 6,000 and more the next one is looked at (`many.rs`), at most once in 1,800 frames and 40 times in a run: "very
many dispatches: 16715 in a frame, of 212 programs: 8210x cs=<program> (4 groups each), ..." with the eight programs that have the most.

## Leaves off plants: too many groups on one side

`folded.rs`, and `emit/folded_groups.rs` of the pack's converter. Direct3D promises 65,535 groups along each axis of a dispatch. One program of the engine's is given more: the
leaves that come off plants where something goes through them (`e75ab410050ae3e0`), once for each box that does, a group for each 64 plants in x and one for each random point of
the box in y. That is the box's volume times the effect's density, and nothing bounds it. That this call is this program's goes by what it binds and by its shape in recorded frames
(2 x 52), not by watching it. Another project met 1 x 140,559 at the end of the airport's heist, where an RTX 5070 ran none of them (`native/NOTICE.md`); that it was this program
there is a second conclusion, from the shape of that call.

* Such a dispatch is folded: `(1, 140559, 1)` runs as `(1, 46853, 3)`, and the program reads the number of its group in y as `y | z << 16`. No side is over the promise, on any card.
* Up to 65,535 in y nothing is folded and z is 0: what the program leaves behind is the same to the bit.
* Over that the numbers are others than the engine's 0, 1, 2 and so on: each comes up once, not in one row. The program takes its number as the seed of the point and for nothing
  else, so the points are other random ones, as many.
* Rounded down: at most one point less than there are folds is missing (140,949 of 140,950), and no group runs that was not asked for. The program could not leave early by the
  true number, which nothing tells it.
* More than 2^22 groups in all are not given, but never fewer than 65,535 in y: such a card ran nothing of a count gone wild, and would run all of it now. The log says so once, and the
  first fold as well.
* Numbers the card reads stay as they are, and nobody here would see one over the limit: to look at them takes a wait. This program is not known to be called so. (The usual engine
  looks at one record in two hundred of all programs' and names one that is over.)

## Long frames

`render/slow.rs`. A player feels the few long frames. Whatever of ours can hold one up adds how long it did to a sum of its kind: a draw that waits for its
graphics program or for a texture, a texture that is made, memory that is mapped or comes from Windows, lists and pictures handed over, a thread that
sleeps until the card is so far. When the window shows a frame that took half as long again as they did before (and 6 ms more), the sums' growth since the
last frame is kept; with the rate, every five seconds, the log has the four longest: their number, how long they took, when they were over, and what there
was of each kind. All threads count together, so it can be more than the frame took. What is usual is the middle one of the last ninety.

A frame of the world over 50 ms and half as long again as usual (and 6 ms more) has a line at once, `long frame <n>`: the longest wait of each kind and how many there were, what is left unexplained
when the usual time and the longer of two are taken away (the longest wait of all, or all waits of the thread that waited most), the card's memory against its budget, and how much the driver's own threads work (they compile
again what it learnt: `LEONIDA_NATIVE_RENDER_LEARN=0`). Then what the PC did meanwhile: the longest of the engine's last ticks and how much of it its thread was
at work (`tick.rs`), and (`meanwhile.rs`) how many processors this program and all others had, the pages Windows put in place for it and what it read. Many
pages at once mean memory that was taken away or is new; a tick mostly not at work waited for somebody. `compiling programs`: a pipeline that was not on disk; `programs from disk that stood still`: Windows'
lock; `lines for the log`: the many lines every 300 frames, which are spread over 35 frames in play, one part in each: made in one frame, with every lock of the
renderer, they were a hitch of their own every few seconds (`LEONIDA_NATIVE_REPORT_SPREAD=0`: all in one).

`waited most: thread 4711 (engine: records lists), 178.6 ms in 70 waits: waiting for graphics programs 177.0 ms (64), buffers 1.6 ms (6)`: the thread whose
waits in this frame, one after the other, were the longest together, with up to three kinds (`whose.rs`). Seventy waits of a few milliseconds hold a frame up
as one long one does, and the longest of them does not show it. A wait inside another counts once, as what it was itself. Threads of ours that work beside
the frame (files, textures, pipelines, copies) are not named, nor is a thread that waited less than a millisecond. The words are those of the line "busy
threads", with the same numbers.

A frame here is the time between two pictures of the window, for all threads. Threads are ahead of the window by a frame or two, so waits are told apart by
the clock and not by whose picture they were for: of a wait that began before the last picture was shown only the rest counts, and one that still goes on
when the next is shown did not keep that one and counts in the frame it ends in. So the line does not say that the picture waited for that thread: it may have
waited for work of the next frame, and what it waited before the last picture was shown is missing. A note costs no look at the clock that was not there
before, no lock and no call to Windows, but for the first of a thread.

`the main thread's longest wait in it was 45.0 ms for its jobs, at +0x67b779 < +0x...`, behind the longest tick: where in the engine its main thread stood
longest in that tick, if that was more than 5 ms (`engine/waits.rs`): for `its jobs`, or for `the render thread`. The places are the engine's functions that led
there, the nearest first, as addresses in the program. `outside of that tick the main thread waited ...`: one that was longer still and ended between ticks or in
another one, since about then. Only its waits for jobs and for the render thread are seen: a lock, a sleep or a file it reads have no such words, and why
the jobs took that long the line does not say. Neither is taken off what is unexplained. `LEONIDA_NATIVE_WAIT_PLACES=0`: they are not looked at.

`the render thread's round took 58.1 ms, 4.9 of it at work: 52.3 asleep for 71 jobs, 1.2 handing their lists over, 3.9 in 3 phases of its own, 1.2 of that
at work (end of the frame's draws 3.5, begin of the frame's draws 0.4; the frame's end 2.1 of all), 0.2 waiting for the main thread, 0.1 for its list, 0.4
elsewhere; it slept longest for lighting, 47.3 ms: queued at 0.2, taken at 0.3 by thread 4711, stood 12.0 ms until the lists of view 7 were there, begun at
12.3, done at 47.9, 6 % of it at work; in it long calls of the driver 31.0 ms (12), waiting for textures 4.1 ms (1); all jobs were done 48.0 ms after the
first was queued, 16.2 as a rule` (`engine/round.rs`): what the render thread did for this picture, for a long wait of the main thread's for it says nothing
of what it was for. A round goes from one end of a frame to the next, cut where the renderer is through with the frame and the engine is about to have it
shown, and each picture has the one that ended last before it: `no round of the render thread's ended for this picture` stands there if none did. As a rule
that is its own. Where the same line has `handing the picture over` with a frame's time or more, the thread that shows pictures stood, and the round may be
the next one's: then it explains too little. Look at the two lengths as well: a picture is counted from one that is shown to the next, and where a round is
some milliseconds shorter the rest of the delay lies outside it. What the engine does behind the cut, it waits for the card there too, is in the round of
the next picture. The render thread waits for the main thread and for the frame's list, queues the frame's recording jobs, sleeps for one after another,
hands the lists of each over, and runs a few phases itself. Most of a round it sleeps. So the one job is told of that it slept for longest: moments are in
milliseconds after the first job was queued. `stood`: a job that draws what is seen in a view cannot begin before the engine's workers have gathered that
(`+0x317F0` is the end of it), and its thread stands until then; a job that waits for no view has no such words. `at work`: how much of the time from its
beginning until it was done its thread was on a processor (with a job of a millisecond or more); on one with cores of two kinds `begun on a slow core`,
`done on a slow core` or both behind it. `long calls of the driver`: a program was being set for half a millisecond or more (`taken_in.rs`); the driver may
compile it anew there. Of those, of our waits, of what Windows was asked for and of `waiting for jobs of its own` (the render thread's, with the place
further on in the line) the three longest are named, each from 50 microseconds on; a wait inside another counts once. Of the phases of its own the three
longest have their times, and behind them stands the same for those. `as a rule` is the middle one of the last 31 rounds.

How to read it. A large `stood` is no fault of that job's: it waited for the engine's workers, and what is late is the gathering of what that view sees.
Then look whether the same view comes again in the next long frames. (How many processors the program and others had stands behind it in the same line, but
over one frame that is coarse: lean on it over many frames alone.) A view's number is its place in a table of the engine's. With little `stood` the job
itself took long: with `at work` near 100 % it had much to do, or sat on a slow core; with `at work` low it slept, and what stands behind `in it` says for
what; if that is little too, it slept for something nobody notes: a lock, the driver, or Windows. `taken` long behind `queued` means that all recording
threads were busy. If the round has little sleep and much `in phases of its own` or `elsewhere`, no job was late: the render thread did it itself, or stood
there, which the time `at work` behind its phases tells apart. (`asleep until the card was so far` behind them: it waited for the card.) Much `waiting for
the main thread` sends one on to the longest tick in the same line.

What has a name there beyond what has one as a rule (the middle one of the last 31 rounds, for that much is in the usual time of a frame) is taken off what
is unexplained, if it is longer than what was noted elsewhere: of the sleep for that job the time it stood for its view and what was noted inside it; or the
phases of its own, if those were longer, as far as the thread was at work there or noted what it waited for. (What it noted and may have worked at, a
program that compiles, counts once: where the two cannot be told apart too little is explained, never too much.) A job that simply had much to do has no
such name, and stays unexplained; then `at work` is high. Programs of the lighting that a thread of ours sets (`noted.rs`) are not in it, but for the first
time each is set. `LEONIDA_NATIVE_LONG_ROUNDS=0`: none of this is measured, and what the next paragraph has of the render thread and the recording stands in
its place.

`the render thread's longest wait was 38.0 ms for its jobs, at +0x...`: the same of the render thread, for jobs of its own with the place. Without the round
above also for a job of the recording by its name, or for the main thread or its list. Then what was at work so long (`engine/longest.rs`): the longest
stretch of a worker from one look for a job to the next, by the engine's function it began with; and without the round above the render thread's phases and
what it did from one frame's to the next, and the longest job of the recording (`45.0 ms from 0.1 on`: that long after the frame's first job was queued).
Each has how long its thread was on a processor and on which one it began and ended. Nearly all of the time: it worked, and the processor's number tells
whether on a slow core. Little of it: it stood, at a lock, in a call to Windows, or because others had the processors. Each is the longest that ended since
about then, for the picture that came late or for the one behind it. `LEONIDA_NATIVE_WAIT_PLACES=0` leaves it out.

Whoever waits for a lock can say how long, and not for whom. Two locks of the files' textures, the books and the jobs, remember where in the code they were
locked last (`slow::Kept`; a write of eight bytes each time). A wait of 50 ms or more for one of them has a line with the next frame, for each of the two
every 15 seconds at the most and then with the longest: `the textures' books were waited for <n> ms at files.rs:<line>, until <time of day>; when that began
they had been locked at files.rs:<line>, and last at files.rs:<line>`. The first is who had them when the wait began, the last who gave them back, if that
was another; who else came in between is not named, nor what kept any of them so long. Who has the books may stand at the jobs: then the line of the jobs
says who is behind both. Whoever only tries for them, as a wait for a texture does (`Files::wait`), never makes such a line, however long he goes without.

If next to nothing is there, the engine itself was slow. `LEONIDA_NATIVE_RENDER_LOOKS=1` shows with what (`render/looks.rs`): a thread waits for the next picture,
and when that is late it looks at the stacks of all threads, every eight milliseconds until the picture is there. Each is stopped then while its registers
and its stack are copied, up to 512 KiB, and goes on before the copy is followed. In usual frames nobody is, but for one look every three seconds to compare
with. The log has the stacks by numbers.

With the same switch the calls into the driver are timed (`slow::begins`): one that takes a millisecond or more has a line of its own, with the programs,
how long ago their state was made and how often a list had it set. (The first dispatch or draw with a program costs no more than the others, a microsecond,
measured with 300 of the game's programs that came from disk. What takes long now and then is the driver putting another version of a program in place, one it
compiled behind our back while the game ran.)

Nothing slow happens under a lock that every draw needs: textures of the engine's are made outside the book's lock and only entered under it (two threads
may make the same one at once; the first in stays), and each of the engine's shared tables has a lock of its own while it is written (`engine/tables.rs`).

### Busy threads

Every 30 seconds the log has the process's busiest threads (`render/busy.rs`): `threads over 900 frames (33.3 ms each), by their share of one processor ...`,
up to twelve of them, each with how much of its time it spent in Windows. The line ends with how busy all processors were with the game and with everything. A
thread near 100 % works all the time, and what waits for it cannot be faster. Far below, it waits, or the PC is full.

The engine gives most of its threads no names. So they are called by what they were seen to do: `does jobs`, `records lists`, `ends frames`. A mod's is
called by the file it began in (never its folder). No thread is stopped for it, and one of low priority asks: no frame waits.

## New versions

`render/taken_in.rs`. For minutes after pipelines were made NVIDIA's driver compiles their programs again behind the game, better fitted to how they are
used. A new version counts from the next `SetPipelineState` on, and that call does the rest of the work, on the thread that makes it. In a drive on an RTX 4070
Laptop with every such call timed, 353 on pipelines that had been set before took more than a millisecond within forty seconds, 914 ms together, the longest 10.9;
the log stopped counting there. One recording job had twelve of them, 37.6 ms, in a frame of 57. Where nobody times the calls such a frame is unexplained.

So while the driver's threads work, a thread of ours sets the pipelines drawn with in the last second or two, every few milliseconds, in a list the card never gets.
It only takes those some list has had already. Two threads that meet the same new version are nothing new, for recording threads do all the time, and the second
waits for the first. While the driver has one in hand for that thread, a recording thread that wants the same one waits for the rest of it, as it did for another recording thread before.

The very first set of a new pipeline is such a call as well (147 in that drive, 305 ms). Whoever made the pipeline does it, before anybody else has it, with every
card (`Shared::set_once`); two threads at the same first set have brought NVIDIA's driver down, which cannot happen then. Neither is done while lists are looked into:
written down, timed, or kept by the runtime.

`LEONIDA_NATIVE_RENDER_LEARN=enough` is no way around it. In two drives with every call timed 324 calls took 902 ms with that word and 343 took 883 without, and four
drives without the timing had the same mean (32.7 and 32.9 ms a frame) with longer longest frames (161 and 120 ms against 71 and 79). The thread does not depend on it.

The log says with the other lines what came of it, of calls over half a millisecond: `of new versions beside the frame <n>, <ms> in all, the longest <ms>; of new pipelines
by who made them ...; by whoever drew ...`. The last is counted with the switch off, too, and is in a long frame's line as `long calls of the driver`. What it gains in play is not
measured yet.

## Looking at it

* Every `LEONIDA_NATIVE_RENDER_EVERY` frames (300) each part writes a line of counts. What was refused, and why, is in the first and the last line.
* F3 and F1 say how busy the card is: the driver's word, or how much of a usual frame the graphics queue worked on our lists (`work.rs`),
  whichever is more. A pause makes the driver's far too little. Lists have that clock only while one of these is open, and for three seconds after each of
  the log's regular lines.
* `LEONIDA_NATIVE_RENDER_TIMES=1`: the card's own time for each program, target and kind of work (`clock.rs`); `=2` names more. Without it eight frames of every
  3,600 are looked at, and the log says "the card's time per frame over 8 frames": a session that gets slower can be held against its own beginning.
  Eight are looked at as well once 20 in a row took 150 ms or more (or five a second or more), at most every five minutes: at half a frame a second the
  3,600th never came.
  `=0`: never.
  **On Intel's cards with Intel's driver neither this nor the clock of the line above begins by itself**, only with `=1` or `=2`, or with `=auto` as on all other cards; the log says so.
  Four reports of a lost Arc B580, one of an Arc 140V and three of an A750 that stood still end in the same way: all else in the list the card was in was done, and it was, or most likely was, at these
  timestamps or at reading them back. Why is not known, and this mends no fault that was found: every timestamp that is read back is written in the same list, with ray tracing off an A750 ran for
  570 s with both, it stood five times more in none of our lists (once for certain without them), a B580 was lost with no list of the game's begun, and one drove for long with rays and both of these, generated pictures off. What these cards lose by it: F3
  and F1 say that how busy the card is, is not measured (only NVIDIA's driver is asked for that), and F3 names the frame limit where that is reached; `pace` on `auto` does not learn how long the card works for a frame, so a lower rate is held on to for longer after a scene has become lighter; the advisor (`perf_alerts` 2) does not say that the card or the processor holds the frames; the log has no line of the card's
  time. "Crawling" (`crawl.rs`), which lives off the same looks, goes by the processor's clock there. What the game itself asks of its card's clock, and the times of generated pictures (`even.rs`), stay.
* "the card worked 28.3 ms for a frame" in the regular lines (`work.rs`): with a limit of the frame rate, a card that needs longer and longer shows in nothing else.
* `shot` also writes `<shot>-list.txt`: each draw and dispatch with its programs and what was bound, the order the lists ran in (`RAN`) and what was
  left out (`LEFT OUT`). `t2.5=` is entry 5 of the table in slot 2; `n2.5=` one a program takes by its number alone.
* `LEONIDA_NATIVE_RENDER_LOOK=<hash>+<hash>` with a `shot`: `<shot>-look.txt` says from where in the engine such a program was called (`called from`), and has
  the buffers it read, word by word; `<shot>-tex<n>.bin` is each
  of our textures it named, whole: `HTEX`, then width, height, depth, format, bytes of a row and rows as words, then the rows.
  Its buffers are there as they were right behind the call, in `<shot>-<program>-<entry>.buf`.
  The word `rays` among the hashes keeps all that rays can hit: each list of instances (`-top-<address>.bin`, 64 bytes an instance), every
  structure's line (`-structures.txt`), what became of each since the start (`-past.txt`), the corners of every triangle (`-corners.bin`) and
  where each structure's are (`-places.bin`).
* `LEONIDA_NATIVE_RENDER_LEAVE_OUT=<hash>,<hash>`: nothing is drawn or dispatched with these programs (`leave_out.rs`), to find which one does what is
  seen, or stops a card. Their pipelines are not made either. The log says once which they are, and how often each was left out in the line "pipelines".
* `LEONIDA_NATIVE_CARD_MARKS=0`: the card does not note how far it is. It does unless told not to, on every card and from the first start: a number
  as it begins each of our lists, one once all of the list is done, and one as each program or piece of our own work is begun, behind the barriers it
  waits at (`stood.rs`). They stand in memory of the process that stays when the device goes. When the
  card is lost, the failure line says how many lists it had finished, which it had begun and not finished, the program it went on with last there, those
  before it, and which of them were in use for the first time; behind that, how many instances for rays had nothing in them, and
  why. "Most likely at the last one" means that it waited for all before it, so that this was done; "or at one of the 5 before it",
  that those ran beside it and any of the six can be the one. (Reports from before 12-30 name the last one alone, and their mark stood in front of the
  barriers: what they name may never have run, and the work before it is as likely.)
  A line by itself for each list that was begun and not finished names every program at which the card may be, once in the order the list came to it, with how often that was and `NEW` where
  no list before had it (`stood.rs`, `which`): a list of the world's things has more than three hundred pieces that wait for nothing, and any can be the one. Such lists have many programs in
  common anyway; what two or three reports have in common narrows it down. (Of a lost card such a list may only have been under way when Windows cut all queues off.)
  Of lists that were not begun it names the first by the order they were recorded, with all that is in it, and the programs no list recorded before had, forty of each at the most: a driver may have to do with a program as a list
  with it is given to a queue for the first time.
  A game that has stood still for half a minute says the same, though its card may well be
  there. So does the log once a card has stood for three seconds (`standing.rs`): it was given work, and none of the engine's five queues comes further. (Those for textures, mappings and copies are
  not looked at for that.) The line begins with `THE CARD STANDS` and says to which signal each queue has come; the next says for what it waits. It is written once a minute at the most, or when the card has stood for ten, and
  another says when the card goes on. A queue that waits for a word the game's processor writes late has it too, at a load for instance.
  Both say as well what memory Windows was asked for and has not given (`asked.rs`): the call or the fence it waits for, how much, for what, by which thread and for how long; then the last that
  was done, and how often each was asked for since the start. (Not followed: small buffers of our own, and the title's memory as it is opened once at the start.) The next line, by itself, says how
  much of the card's memory is in use then and how much Windows gives.
  On Intel's cards the card notes its work on structures for rays more finely (`steps.rs`): each build and each update by a number of its own, and each row of our
  programs or copies by one. All of that is one piece else, of up to sixty commands and more, and an Arc A750 stood still in a list of which the report named nothing else.
  The report then says how many of the list's steps were begun, how many are done for sure, the last twelve with how much is in each, and what there is in all. It
  costs four bytes written for each build and each row; on an Intel card that time was not measured, and no other card writes any. `LEONIDA_NATIVE_CARD_STEPS=0` leaves
  these writes out and nothing else: they stand between the builds, and may change what a card does there. The log says at its beginning which it is.
  A list is noted as it is closed: one that is not begun may wait behind another, or no queue was given it yet. The lists without programs of the game's have
  marks too, and are told of by name behind the others: the window's picture, generated pictures, copies of textures, copies of what the processor wrote
  (those only where it cannot write into the card's memory itself). They are noted as a queue is given them. Where the driver takes no marks, or they are off, the line says that the place is not known. (No lock is waited for
  there: if a thread that stands has these notes, the line says that.)

  How to read that line of a game that stood still. (It names the lists in the order they were recorded; the four compute queues are told apart by number where
  a word is waited for, not among the lists. A card that Windows can stop in the middle of a program may stand in one without being lost.)

  | The queue's part | The lists' part | What it means |
  |---|---|---|
  | at a word "nobody has written yet", the last by the processor | begun and not finished 0 | The card is well. A thread of the game's or ours does not come to write that word: look at the stacks. |
  | at a word "nobody was seen to write" | begun and not finished 0 | The same; and if the memory has the value already, our thread that looks at such words stands. |
  | at a word "the processor has written, and the card is still to hear of it" | begun and not finished 0 | What the processor wrote does not get through: see "copies of what the processor wrote". |
  | at a word that another queue writes behind a signal | begun and not finished 0 | Read that queue's own part next. |
  | at a word, memory says enough and the card less, and a queue writes the word behind a signal (it may be the one that queue has come to: the write is in the same batch then) | begun and not finished 0 | Once a write of a word is told nobody looks at its memory any more, and memory came to say enough after that, or the wait was told after it ("Submission", words nobody was seen to write). If the queue that writes is the one that waits, or waits for it, they stand until somebody else writes the word. Without Resizable BAR see also "copies of what the processor wrote". |
  | any | one list BEGUN AND NOT FINISHED | The card stands in that list: at the program named first, or at one of so many before it, as the line says. |
  | "waits for no word" | begun and not finished 0, memory "asked for 4867 times, there after 4866" | The queue waits for memory behind addresses. "Our own thread has handed over" fewer: that thread stands in the driver. |
  | "waits for no word" | begun and not finished 0, all memory there | See the lists without programs of the game's: one of them "BEGUN AND NOT FINISHED" is where the card stands. If none is: work of the driver's or of Windows' own. |

  A lost card says of every signal that it has come. So its report has what our own thread saw before: "for the last 2013 ms before the loss was seen no signal
  came: its queues had come to signal 130 of 435". Windows cuts all queues off at once, so of a lost card a list "BEGUN AND NOT FINISHED" may only have been under
  way; of one that is still there after half a minute it is where it stands. (The word of a wait is compared with the memory then, which has what the processor wrote; what another queue was to write may be on its way.)
  Behind that stands what no list and no word tells of: "memory behind addresses, as it was seen 3 ms before: there after 4866 times, and a queue was told to wait until it is after 4867". The queue that
  puts memory there has no lists, and the engine's queues wait for it (`mapper.rs`). "No queue waited for more": that was not it. (It is looked at twice a second at least. Without
  Resizable BAR a queue also waits for our copies of what the processor wrote, which this does not tell.)
* `LEONIDA_NATIVE_CARD_MARKS=behind`: the same marks, but behind a wait the mark of a dispatch comes after it, not in front of it, so that the card has
  work while it writes it; a program that loses the card in that very dispatch is then named as the one before it. `=lists`: only where a list begins
  and ends. Both are for measuring; the marks are as always without them.
* **The end is put off on Intel's cards while the card has begun nothing** (`put_off.rs`). The engine ends itself when no frame got anywhere for 30 s. Of the reports of Arc A750s that stood still
  with rays on, five had no list begun, and in all of them the driver's own threads were at work in its compiler half a minute after the last picture; whether the one is for the other nobody has
  seen. So where a card of Intel's has stood for 15 s with work, is still there and has no list begun, the engine is told that it gets on: for three minutes in one start at the most, whether it
  stands as the world comes or later. The engine then counts its half minute anew. The log says every ten seconds how far the queues are, how much each of the driver's threads worked, and how much finished code is kept by Windows and Intel's driver and when it last grew; the window's
  title asks the player to wait. With a list begun and not finished, one without programs of the game's among them, or where every queue with work waits for a word the game has yet to write, or
  where either is not known, nothing is put off, and the game ends after 30 s as before. Nobody has seen an Arc go on after that.
* **Two lines for programs that were in lists lost cards were at** (`first_drawn.rs`): when `6ce785f9a3e65af2` with `a5650efaef2741c6`, `6004555f2283c316` with any pixel program, or
  `c5ffa556ab926155` with `c4a269f4eeba3cac` is first drawn with in a start, and ten frames later that the game goes on. In the usual engine lost RTX 50 cards were at lists with the first
  of them, new there as a rule; the last was in lists that RX 7000 cards were lost at, in both engines. A run that goes on says that the pair alone does not lose that card. If the second line is missing, the game ended
  within ten frames of that draw, for whatever reason. `indirect`: how much is drawn the card says; if that was nothing, the second line proves nothing. What the launcher sends of a long log lacks
  its middle, and these lines with it; so the report on a lost card says itself of each that was drawn how many frames before if that was fewer than ten. It names none that was not, and `WATCHED` in
  front of a name says that this is no list the card was at.
* **What was unusual** (`unusual.rs`): the report on a lost card holds the last one or two seconds against every second before them in the same run, an hour back at the most. For
  each of twelve totals (frames, draws, slots that got another view, pipelines and textures made, memory put behind addresses and given back, structures for rays...) it says how much
  there was, in brackets in how many of the times two seconds before there was as much, and the most; `NEVER SO MANY` if there is more now than ever. They are amounts and not rates, so a
  burst like those before it is no news; one that is a little larger can go unnoticed. Loading screens count like all else. It ends with the last frame, for a card may stand for seconds
  before it is given up; what was counted since is told behind it. With less than twenty seconds before there is no habit, and nothing is said. Of each program in
  the list the card was at the report says `NEW` if no list had it before, and `~n` if some had it for `n` frames and that is less than a thousand.
* **What nobody bound** gets 1 MiB of noughts, by an address alone, which has no end for the card (on Intel's cards 4 GiB of addresses without memory). A program that reads a root view of the
  title's own may read behind it at any place up to 2 GiB; all others stay in the first 2048 bytes. The log says once the world is up where the noughts lie and what of ours is behind them
  (`behind.rs`), and the line on what was recorded how many `root views named nothing`, or an address that could not be reached. (Where the title has memory in its first 2 GiB, a view of
  address 0 gets the beginning of that stretch and not the noughts. A structure without places and a constant view of the title's that named nothing get the noughts, and are not counted.)
* `LEONIDA_NATIVE_D3D12_DRED=1` (by itself in the one start after a lost card, where a frame takes the card about a fifth longer, without the slow look at ray lists, not under Wine, where the record stays empty and each draw takes four times as long; `0`: never): when the card is lost, the host's failure line says which command of which of our lists it was at, by name (an indirect one with the size the card read for it), what other list (the window's, Streamline's) it stopped in, and where it stood in none the end of the last list it finished and the beginning of the first it did not; and which textures' memory went in the 8 s before (`crash.rs`:
  a marker in front of every draw, dispatch and build), and the address it could not read, if it kept one, with what lies there and what went
  lately. (What lies there is known of the title's memory and its windows, of every buffer of ours that is counted or lies in a heap that is (`ours.rs`), of the descriptor
  heaps, of what stands for constants nobody bound, and of the structures for rays and what is kept beside them: with whether memory is behind the address by our books at the time of
  the report, which need not be what the card had. Where textures lie nobody is told. So "in nothing this log knows" does not say that nothing of ours is there.) The report also
  says that no slot of the table was written over for a texture of the files in a heap that a list had, how many got another view for the next heap since the last second or the one before
  began, and how often the engine's own writes replaced such a texture at once. (With `LEONIDA_NATIVE_RENDER_VIEWS_AT_ONCE=1`: how many were written over without waiting for lists on their
  way. The line "views:" has both numbers, and the most within a second, to compare with.) Of an address in a heap of views it says in which of the three. Beside that it has, as of that moment, how
  much of the ring of views and of the tables' buffer was taken, at most in a frame and too much, and how many frames did not count: lines of the log say the same, but only every 300 frames, and some
  cards are lost in the world's first seconds. It counts the structures of instances the
  engine had built with none in them as well. On Intel's cards an address below 2^44 is looked up a second time, as a place among the tiled addresses at the top (`crash.rs`): there our
  windows, the structures for rays and what is kept beside them lie, and that such an address has lost its upper bits is inferred, not known. A hit there proves little: there are many of those
  buffers, 2 to 4 GiB each, so a small multiple of 4 GiB easily falls into one, also if it is only two numbers read as an address. (Windows' system log has the driver's own record beside it, source `nvlddmkm`: the same `ESR` address in two losses is the same
  instruction.) With it the lists of instances are also gone through on the processor, slowly, and the first bad instance of each kind is
  written down.
  On a Mac a card that is stuck is not taken away from the game: it goes on for ever, and nothing says that the device is lost. So there the card also
  writes down how far it came: in front of every dispatch and of the first draw into each set of targets (`=draws`: of every indirect draw too, slower).
  When the game ends because the card stands still, that line of the log says for each queue the last such place it came to, the next it did not, and
  how many dispatches had more groups than can be.
* The scene runner's `shot` also asks for a contact sheet (`sheet.rs`): `<shot>-targets1.bmp` and on, every texture we draw into in a tile of 320 x
  180 with its number, and `<shot>-targets.txt` with size, format, least, greatest and mean value and texels that are no numbers. The first
  tile that is wrong names the pass to look at.

* Scenes (`docs/scenes/test-spot.txt`): `camera X Y Z PITCH HEADING` takes the picture from a camera of the scene's own, so that two builds or
  this renderer and the old path can be compared texel by texel; `ready S` waits until every pipeline asked for is made. The title's idle camera is
  sent away while a scene runs, and time is not stopped while the title saves.
* What a pass costs, by the frames without it: `without into=6`, `measure`, `without nothing`, `measure`, in one run (`leave_out.rs`). Where passes
  overlap, as on a Mac, `LEONIDA_NATIVE_RENDER_TIMES` gives the time they share to one of them. What reads the picture of a pass that is left out
  works on an older one, so its own cost may change with it. `measure` says how long the card worked for a frame beside how long the frame took: where
  the first is much less, the card is not what limits the frames there.
* **Pads, keys and mouse always reach the title, in a test too.** Whoever sits there can take over: from the first touch to ten seconds after the
  last the scene lets go of its camera, of time and of the player, and the title does not end before a minute without a touch. The log has `the
  player takes the controls` and `has left the controls`; what is measured or pictured in between is not compared.
  Ten seconds after the last touch the scene goes back to its place, its time of day and the title's camera (`scene: back to`), and goes on from there;
  a wait begins again.

### A switch against itself in one run

What a change is worth is often less than what one start of the game differs from the next. `LEONIDA_NATIVE_AB=<NAME>` turns a switch off and on within one
run instead, every 12 frames, from when the world is drawn (`ab.rs`). Every 768 frames the log has what came of it so far; the last line counts:

`LEONIDA_NATIVE_RENDER_RUNS_KEPT in turns: +0.084 ms a frame saved by it, give or take 0.061; 19.912 with it off (50.2 fps), 19.828 on (50.4); 40 times 8
blocks of 12 frames, 3 long frames left out with it off and 2 on; the last: +0.11 -0.02 +0.19 +0.07 ...` (the numbers are made up)

* **More than nought means on is faster.** The truth lies within "give or take" 95 times of 100. Where that is more than what was saved, nothing was found,
  and that is all it says. The numbers at the end are those since the line before, for whoever wants only a part of the run.
* **`,same` first.** `LEONIDA_NATIVE_AB=<NAME>,same` does all that and turns nothing. What it finds then is what the method makes up.
* `<NAME>+<NAME>` turns several together; `LEONIDA_NATIVE_` in front of a name may be left out. `,block=<frames>` and `,skip=<frames>`: how long a block is,
  and how many frames at its beginning do not count because their lists were recorded before the turn (12 and 4). What the variable of the switch itself says
  counts until the turns begin, and while a menu stands before the world: nothing is turned or counted then.
* It sees how far apart the engine's frames end, nothing else. A limit of the frame rate hides every gain; the card's time is only in it where the card is
  what frames wait for, so try what the card does standing still at a high resolution. (`LEONIDA_NATIVE_RENDER_TIMES=1` has the card's own time.) A frame
  that takes three times what is usual is left out, and counted for its side.

Where this comes from it was tried on the frame times of 80 recorded flights with an RTX 4080 in which nothing was turned: "give or take" was 0.29 ms
after 60 s through the city at 22.5 ms a frame, and 0.16 ms after 30 s of standing still at 18.2, and nought lay within it 95 and 97 times of 100. Four times as long
halves it. It was not measured here yet.

These can take turns; for any other name the log says after 2,000 frames that nobody asked, and nothing is turned:

| Switch | What takes turns | Why it may |
|---|---|---|
| `LEONIDA_NATIVE_BARRIERS_SETTLE` | changes of a texture in front of one command are given to the card as one or step by step | both end in the same layouts |
| `LEONIDA_NATIVE_DETILE_FAST` | whole tiles of textures that arrive are laid out past the caches or not | the same bytes; only while textures arrive |
| `LEONIDA_NATIVE_JOB_SHORT_RAISED` | the rank of who records a short job | each job puts its own back |
| `LEONIDA_NATIVE_LISTS_NEAR` | the lists vertex programs read come to the card first, or are read where they are | each draw has its own copy |
| `LEONIDA_NATIVE_RAY_BUILDS_NAMED` | the waits around builds of ray structures name them as well | each wait is whole by itself |
| `LEONIDA_NATIVE_RENDER_CONSTANTS_KEPT` | the address of a program's constants is known again or looked up | asked once for a list, which begins with nothing set |
| `LEONIDA_NATIVE_RENDER_LOOK_ONCE` | a slot found right is not looked at again | without it the marks of the turn before are passed over |
| `LEONIDA_NATIVE_RENDER_PLACES_KEPT` | addresses of memory are known again or looked up | once for a list; what is kept goes as memory does |
| `LEONIDA_NATIVE_RENDER_RUNS_KEPT` | a run of views is known by its tables or gone through | once for a list; what is kept goes with its frame |
| `LEONIDA_NATIVE_RENDER_SHORTCUTS` | formats and constants' marks by a table, or one by one | both say the same |
| `LEONIDA_NATIVE_RENDER_VIEWS_APART` | a draw's own view is written where it is copied from at once, or when it is copied | once for a list; each view says which it is |
| `LEONIDA_NATIVE_RENDER_VIEWS_ONCE` | a view another draw of the frame had is used again or made again | as the two above |
| `LEONIDA_NATIVE_RENDER_WAITS_THERE` | a wait for what the card has done already is left out | each wait is decided by itself |
| `LEONIDA_NATIVE_TABLES_STAY` | volumes of curves that would come out as they are, are not filled | who fills one has it opened first, so one filled meanwhile is filled again |
| `LEONIDA_NATIVE_WRITTEN_PARTS` | of a buffer the written part is copied, or all of it | the card has the rest already |

**To add one**, ask with `super::ab::ab_on!("LEONIDA_NATIVE_...")` where `stays_on` stood behind a `OnceLock` (it costs no more), and give it a row here and a
name in `ab_tests.rs`. It may take turns if each use is decided by itself, both ways leave everything as either expects it, and the picture is the same. What is read
once when something is made is none of these (a pipeline: the shorter programs), nor what has to agree in several places of a frame. The test
`what_is_drawn_is_the_same_whatever_each_use_says` has all of them answer by chance at each use and runs the tests that draw.

## Switches

| switch | |
|---|---|
| `LEONIDA_NATIVE_RENDER_PACK=<file>` | the finished programs, with the list of the engine's pipelines beside them (`.pipelines`); without it `render.pack` beside the program |
| `LEONIDA_NATIVE_RENDER_COMPILE=<threads>` | compiles every pipeline that is not kept yet, and ends; the title does not run |
| `LEONIDA_NATIVE_ONLY_PREPARES=1` | the program ends where the game would begin, with 0 when nothing is missing for it and 75 otherwise (`leonida-native prepare`, "Compile only" of the launcher) |
| `LEONIDA_NATIVE_DLSS_AUTO_EXPOSURE=<0\|1>` | by itself a program of ours says how bright DLSS is to take the picture, from the light in it: up to 8 times brighter at night, for fewer dark specks on roads under headlights, and by day the darker the brighter it is, for fewer dark specks in a bright sky around rain and cables (`exposure.rs`; `LEONIDA_NATIVE_DLSS_EXPOSURE_BY_DAY=0`: 1 for the whole day). `1`: the library finds it, as before; `0`: 8 times always, too much by day. `LEONIDA_NATIVE_DLSS_EXPOSURE_LIGHTS=<day>,<night>`: other lights than -3 and -7 (logarithms, base 2), to find them |
| `LEONIDA_NATIVE_RENDER_PREPARE=0` | the start does not look whether pipelines are missing, and compiles none before play |
| `LEONIDA_NATIVE_RENDER_PREPARE=only` | the start makes the pipelines that are missing and ends; no game begins |
| `LEONIDA_NATIVE_RENDER_REPAIR=0` | the game does not look whether the driver's finished pipelines were lost, and none are gone through again for that |
| `LEONIDA_NATIVE_RENDER_BUFFERS_IN_PLACE=0` | on a Mac pages that only the processor fills have a copy on the card again. Without this they are read where they lie (`render/lent.rs`), which saves 470 MiB of copies in the street; macOS counts those pages as the card's as well. Four drives of 12 minutes on an M4 Max, two with and two without: on average 490 MiB more of the Mac's memory free and 530 MiB less packed up by macOS. No frame is quicker or slower |
| `LEONIDA_NATIVE_RENDER_READ_FINISHED=0` | the finished programs are not read into memory at the start; draws want them from the drive one by one |
| `LEONIDA_NATIVE_LATENCY_MARKS=0` | programs that measure latency are not told of the frames, as it was, and their pings go to the engine |
| `LEONIDA_NATIVE_LATENCY_REPORT=0` | no line in the log of how old frames are, as it was |
| `LEONIDA_NATIVE_LIMIT_BEFORE_INPUT=0` | where nobody else holds the ticks for a limit of frames a second, all of it is waited for at the picture's turn again, behind the input (`before_input.rs`) |
| `LEONIDA_NATIVE_REFLEX_LIMIT=0` | not: the limit of frames a second is also kept by the driver's sleep before a tick, not only by our clock before a present, where finished frames wait and grow old; while no pictures are generated. On by itself: at a limit of 24 on an RTX 4070 Laptop a frame was 69 ms old when the card was through with it, and 121 without |
| `LEONIDA_NATIVE_REFLEX_LIMIT_DRAINS=0` | not: while the driver's sleep keeps the limit, our clock takes a finished frame off the line that waits before the screen. The clock and the sleep have the same period, so such a line never got shorter: at a limit of 60 with the camera still, 46 ms from a tick to the card's end, and 22 with this on (RTX 5090). After 32 presents in a row that all waited the clock goes ahead by 1/32 of a frame each, until 1/8 of a frame is left; one that comes late ends it. On by itself |
| `LEONIDA_NATIVE_RENDER_KEEP=0` | compiled pipelines are neither kept nor used from disk |
| `LEONIDA_NATIVE_PIPELINES_SPARE=0` | a PC with 16 GB keeps 4,096 pipeline states however much of its memory is free, and not up to twice as many (`pipelines.rs`, `with_spare`) |
| `LEONIDA_NATIVE_RENDER_PIPELINES=<n>` | so many pipeline states stay at the most, whatever memory the PC has (few of them: a test of taking away and making again) |
| `LEONIDA_NATIVE_CARD_BUDGET_MB=<n>` | no more of the card's memory than this is to be in use, other programs included (4096, 6144, 8192, 10240, 12288) |
| `LEONIDA_NATIVE_RRB=1` | textures of the files that the card has no room for lie in the PC's memory |
| `LEONIDA_NATIVE_PIPELINE_RELEASE=0` | no pipeline state is taken away while the game runs, however many there are |
| `LEONIDA_NATIVE_PIPELINES_ELSEWHERE=0` | pipelines met on other PCs, which a build can carry, are not compiled before play |
| `LEONIDA_NATIVE_PIPELINES_SOON=0` | a pipeline no list has is made when a draw wants it, not when the engine creates it |
| `LEONIDA_NATIVE_PRELOAD=<n>` | so many likely pipelines come from disk while the game loads (by itself: as the PC's memory allows); `0`: only those drawn with here and the usual ones |
| `LEONIDA_WORKER_STACK_MB=<n>` | the threads pipelines are made on, before play and in it, have a stack of so many MiB (64); `0`: the 2 MiB of any thread (`driver.rs`) |
| `LEONIDA_NATIVE_PIPELINES_IN_PLAY=<n>` | so many threads at the most make pipelines ahead in play (2); `0`: as many as while it loads |
| `LEONIDA_NATIVE_PIPELINES_AGAIN=0` | a pipeline the driver refuses in play has failed for good; without this it is asked for again up to five times within a minute and a half, unless its description is wrong, and what it draws is left out meanwhile |
| `LEONIDA_NATIVE_FILES_NEW_MS=<ms>` | once the world has been drawn, new streamed textures get 4 ms per frame by default in `CreatePlacedResource2`. A creation already started runs to completion. Urgent jobs, cache hits and finer levels do not spend this budget. A deferred job keeps later work for the same handle behind it. The worker retries while jobs are deferred and renews the budget after 100 ms without a new frame. `0` or `off` disables the limit. |
| `LEONIDA_NATIVE_FILES_NEW_RELIEF=0` | what that budget holds back waits for as many frames as it takes; without this for 100 ms at the most, and not at all while somebody waits for room for rows ("New textures in play") |
| `LEONIDA_NATIVE_FILES_AHEAD=0` | first views of textures and urgent reads do not go before finer levels and reads that may wait |
| `LEONIDA_NATIVE_ROWS_GO=0` | buffers a rush of textures needed stay as long as any texture comes |
| `LEONIDA_NATIVE_RENDER_HAND_ALL=1` | a depth texture is copied to its twins before every program that writes them, also before the two that write all of a plane (`layouts.rs`, `whole`) |
| `LEONIDA_NATIVE_AB=<NAME>[+<NAME>][,same][,block=<frames>][,skip=<frames>]` | a switch is turned off and on every 12 frames of one run, and the log says what a frame gains ("A switch against itself in one run") |
| `LEONIDA_NATIVE_BARRIERS_SETTLE=0` | several changes of a texture in front of one command are given to the card one by one |
| `LEONIDA_NATIVE_SOONER_CURVES=0` | the engine's own function runs, as it did, not ours with the same outcome (`engine/sooner.rs`, `leonida-sooner`): how long the engine's curves (roads, paths) are and where on them something is or is nearest, worked out by eight pieces at once |
| `LEONIDA_NATIVE_SOONER_HIDDEN=0` | the engine's own function runs, as it did, not ours with the same outcome (`engine/sooner.rs`, `leonida-sooner`): the triangles of what hides others are put in the tiles of the engine's small picture by eight at once (drawing them stays the engine's) |
| `LEONIDA_NATIVE_SOONER_WAITS=0` | the engine's own function runs, as it did, not ours with the same outcome (`engine/sooner.rs`, `leonida-sooner`): when a job is done, one is taken from what the others wait for by 32 bytes at once |
| `LEONIDA_NATIVE_RENDER_TABLES_AHEAD=0` | the engine's objects a table names are not asked for ahead: each is waited for where it is read (`recorder.rs`) |
| `LEONIDA_NATIVE_SOONER_FILTER=0` | the engine's own function runs, as it did, not ours with the same outcome (`engine/sooner.rs`, `leonida-sooner`): a filter of the sound mixer's, on a worker no frame waits for |
| `LEONIDA_NATIVE_SOONER_BALLS=0` | the engine's own function runs, as it did, not ours with the same outcome (`engine/sooner.rs`, `leonida-sooner`): which of many balls a place is in |
| `LEONIDA_NATIVE_SOONER_KEYS=0` | the engine's own function runs, as it did, not ours with the same outcome (`engine/sooner.rs`, `leonida-sooner`): the values that change with time (movements) are added up from their packed keys once at the end, not step by step |
| `LEONIDA_NATIVE_SOONER_STAGES=0` | the engine's own functions run, as they did, not ours with the same outcome (`engine/sooner.rs`, `leonida-sooner`): what waited for a piece of work is let go with its nodes given back to their pool together, not one by one |
| `LEONIDA_NATIVE_RENDER_CLOSE_UP=0` | what is left in heaps of buffers that are nearly empty stays there, as before, and with it those heaps; `1`: it moves with any card that is short of memory, not only with one of at most 10 GiB (`space/close_up.rs`) |
| `LEONIDA_NATIVE_FILES_HEAPS_HURRY=0` | on a card with at most 10 GiB that is all but full the heaps of the files' textures become empty and go at the pace of any card that is short of memory: looked for four times a second, three of a kind at a time (`files_card.rs`) |
| `LEONIDA_NATIVE_DLSS_MEMORY=0` | NVIDIA's library makes the memory DLSS works in itself, as before: it counts less than what is drawn into, and the log has it under the rest (`dlss_memory.rs`) |
| `LEONIDA_NATIVE_SOONER_MARKS=0` | the engine's own functions run, as they did, not ours with the same outcome (`engine/sooner.rs`, `leonida-sooner`): the marks of what is streamed and used are looked at before they are written, so that threads do not take the same memory from each other when nothing changes |
| `LEONIDA_NATIVE_REFLEX_WITHIN=0` | the driver's Reflex sleep weighs the overlap from frame to frame alone, as before, not that of a frame's own submissions (`render/reflex.rs`) |
| `LEONIDA_NATIVE_LOADS_SOONER=0` | the load waits for the loading screen's next picture again, as the engine has it (`leonida-sooner`, `loads.rs`) |
| `LEONIDA_NATIVE_FAR_TREES_FADE=0` | flat trees far away and the far model of their group fade into each other over the engine's own 25 m, not 50 (`leonida-sooner`, `trees.rs`) |
| `LEONIDA_NATIVE_SOONER_LINES=0` | the engine's own functions run, as they did, not ours with the same outcome (`engine/sooner.rs`, `leonida-sooner`): what becomes of what is seen (marks, what is to be loaded and how urgent it is) in one pass over the lines, not two |
| `LEONIDA_NATIVE_SOONER_GRIDS=0` | the engine's own functions run, as they did, not ours with the same outcome (`engine/sooner.rs`, `leonida-sooner`): the bounds of grids of small things, and whether one is near, eight cells at a time |
| `LEONIDA_NATIVE_RENDER_CLEAN=0` | the upscaler gets the engine's own picture and movement, as before; without this, copies in which no point is no number or endless: it would spread one over those around it and keep it, as black or grey squares. In the picture such a point becomes the mean of the sound ones around it, or the brightest of them where it was endless, from as far as 16 points away; only where there is none it is black. The log says so without any switch ("what the upscaler gets"): in how many pictures there were any, since when and where, how many were no number and how many endless, how many had no sound one within 4 points (2.2.6 and 2.2.7 made those black) and how many none within 16; at once, then once a minute while there are any, and that there are none a minute after the start and then every ten. With Ray Reconstruction and raw reflections (off by themselves) the picture does not come by here: another program cleans it by the same rule, and nothing of it is counted or shown, only how things moved |
| `LEONIDA_NATIVE_RENDER_CLEAN=show` | the broken points of the picture are shown: those that are no number magenta, endless ones cyan (none with raw reflections, see above) |
| `LEONIDA_NATIVE_DLSS_DROPS=0` | DLSS's models J and K get how things moved with the drops of rain as the engine draws them, as before; without this, while drops fall, whoever chose the weather, and three seconds after, a point that goes as next to nothing around it does goes as most of those do (`drops.rs`): these models leave small dark and light crosses where a drop fell. A line that goes on to both sides keeps its way (a cable, a pole), and so does what moves less than two points a frame, or less than that against what is behind it; a thing under some ten points across that moves more loses it. Super Resolution only; the engine's own texture and generated frames stay as they are |
| `LEONIDA_NATIVE_RENDER_CONSTANTS_KEPT=0` | the address of a program's constants is looked up for every draw; without this, one found through a table put together for the draw is used until that table, the list or the root signature is another (`Recorder::lasts`; the line "recorded" counts them) |
| `LEONIDA_NATIVE_RENDER_ROWS_END=0` | a view of up to 64 bytes is named to a dispatch by its short address, which has no end; without this it is a view, behind whose end there are noughts: what a ray hits is shaded by such a row, and props in windows turned black for single frames |
| `LEONIDA_NATIVE_RENDER_PLACES_KEPT=0` | where vertices, indices and root views lie on the card is looked up for every draw; without this a recorder keeps it until memory goes or is other memory (`Space::gone`) |
| `LEONIDA_NATIVE_RENDER_VIEWS_APART=0` | a view of a buffer made for one draw is written into both heaps at once; without this into the one runs are copied from only when it is copied (the line "recorded" counts both) |
| `LEONIDA_NATIVE_RENDER_RUNS_KEPT=0` | the views of a run are gone through for every draw; without this what came of it is known by the tables it reads, until the frame ends or a view goes (`Recorder::known_run`; the line "recorded" counts them) |
| `LEONIDA_NATIVE_RENDER_VIEWS_ONCE=0` | a view of a buffer that a draw brings itself is made for that draw alone; without this once for a frame and a recorder, until memory or a view goes (`Recorder::own`; the line "recorded" counts them) |
| `LEONIDA_NATIVE_RENDER_VIEWS_AT_ONCE=1` | there is one heap of views, and when a texture of the files comes or moves its slots are written over at once, whatever list reads them, as before; without this it goes into the heap of the next lists (`views/heaps.rs`, "Views that stand still") |
| `LEONIDA_NATIVE_RENDER_LIST_COUNTED=1` | every call counts a reference to the list it records into, as before |
| `LEONIDA_NATIVE_RENDER_DRAWN_BESIDE=0` | the thread that draws with a new pipeline writes it into `drawn.bin` itself, as before; without this a thread of its own does |
| `LEONIDA_NATIVE_QUEUE_BESIDE` | `0`, `1`: the list that builds the structures for rays goes by a queue of its own while the g-buffer is drawn; by itself `1` on a Mac, `0` on every other card (`submit.rs`) |
| `LEONIDA_NATIVE_JOB_ORDER=0` | the recording threads take the frame's jobs in the engine's order, not the longest first (`engine/order.rs`); the lists are handed over in the engine's order either way |
| `LEONIDA_NATIVE_REST_FOR_MODS=0` | under Wine: pipelines are made although mods or the benchmark's library are just being loaded, which may stop a thread that has the C library's lock; the start can then stand still for ever (`rest.rs`) |
| `LEONIDA_NATIVE_ASYNC_KEPT=0`, `=1` | not, or on any card: with the added recording threads the title's work for the compute queue stays on that queue, by itself on NVIDIA's cards of 10 GiB and more under Windows (`engine/async_kept.rs`): its contexts are lent job by job to every phase that ever asked whether the queue is on, and to those nobody has seen. Without it that work runs on the graphics queue. The log says "recording threads: 8 … async compute on", and each phase once, with or without a context. Measured on an RTX 5090 (4K, DLSS Quality: +8.7 % in the town, +6.6 % on the road), an RTX 3090 (4K, DLSS Performance: +5.2 %), an RTX 5070 Ti (0 to +10 %) and an RTX 4070 of a laptop (8 GB, 1440p: nothing either way, and with a card that is nearly full 30.7 frames a second with it beside 30.2 and 33.0 without). Targets and depth rest in `COMMON` then, also on AMD's cards, where nobody has measured it |
| `LEONIDA_NATIVE_JOB_SHORT_RAISED=0` | only whoever records a job of 3 ms or more is raised meanwhile, above the engine's workers; without this whoever records a short one is too: above them with twelve processors or fewer, level with them with more (`engine/order.rs`) |
| `LEONIDA_NATIVE_JOB_FILL=1` | a recording thread that would stand in the oldest job, which waits for something, takes the first one behind it that can begin, as long as half of the threads keep the order; off, not measured in play (`engine/order.rs`; the log's line "recording" says when all jobs were done) |
| `LEONIDA_NATIVE_JOB_RULES=0` | when a job can go ahead of its turn is learnt from the frames before, as it was, not read from what it waits for; it goes without looking at the pages left for commands, at the structures for rays built before it and at the distance; and the longest of all has no place of its own (`engine/order.rs`) |
| `LEONIDA_NATIVE_PHASES_WAKE_LATE=0` | the engine's recording threads are woken with the first job of a frame, as it has it, not once all are queued (the usual engine's `wakes.rs`; with the engine's own five threads they always are) |
| `LEONIDA_NATIVE_LISTS_NOTED=1`, `=0` | the driver's part of the lighting, the job the frame waits for, is done by a thread of its own: the calls on its lists are noted and made there in the same order (`noted.rs`; the log's line "noted" says what that took and who waited). Without it, on where the processor has 12 logical processors and six fast cores or more, as in the classic renderer, and with eight fast cores of a thread each |
| `LEONIDA_NATIVE_PHASE_STATS=1` | a line every ten seconds, `phases: ...`: for how long the render thread waits for the frame's recording jobs and for which, when each of the longest is queued, taken, begun and done, how much of it is in calls of ours, and what no order of the jobs could go below (`engine/phases.rs`, which says how to read it). Off without it; it is only there to measure with |
| `LEONIDA_NATIVE_JOB_SHARE=0` | the engine's own numbers count again: without it every job counts for a whole worker when the engine decides how many to wake, so jobs that can run side by side do (`engine/job_share.rs`); the engine has five sixteenths for most |
| `LEONIDA_NATIVE_WAIT_LOOK=<microseconds>` | the main thread looks on for so long whether its jobs are done before it sleeps (`engine/waits.rs`; it keeps a processor busy). Without it 50 where the lighting's lists are noted by themselves (12 logical processors, six fast cores), else 0; `0`: it sleeps at once, as the engine has it |
| `LEONIDA_NATIVE_LONG_FRAMES=<ms>` | from how long on a frame can have a line of its own ("Long frames"; as a rule 50). One still has to take half as long again as the usual ones, and 6 ms more |
| `LEONIDA_NATIVE_WAIT_PLACES=0` | a long frame's line does not say where the engine's main and render threads waited longest, nor which work took longest (`engine/waits.rs`, `engine/longest.rs`, "Long frames"), and the render thread's round has no `waiting for jobs of its own` |
| `LEONIDA_NATIVE_LONG_ROUNDS=0` | nor what the render thread did for that picture, and for which job it slept longest; the longest waits and work of the last moments stand there instead (`engine/round.rs`, "Long frames") |
| `LEONIDA_NATIVE_WAITS=1` | says with the log's other lines where the main and the render thread wait, for how long a frame, and what the engine's workers do meanwhile (`waits: ...`). Off without it; it is only there to measure with |
| `LEONIDA_SPARE_JOBS=0` | a thread that finds the engine's pool of jobs empty waits for one, and the engine ends the game after 10,000 looks (the usual engine's fix, `leonida-native-usual`: without this the job is one of 16,384 of ours) |
| `LEONIDA_JOB_ROOM=0` | the engine's own number of places for its jobs, and for what somebody waits for, where the engine ends the game at once with none left (the usual engine's: four times as many each) |
| `LEONIDA_PART_LIST=0` | a list of parts says how many records it has before they are there, for other threads to read (the usual engine's: it is empty until then) |
| `LEONIDA_RESET_ORDER=0` | a reset of the picture that is wanted while a frame is being begun works on that frame (the usual engine's: it waits for the next one) |
| `LEONIDA_NODE_STEP=0` | the step of an animation node may keep the node's lock when somebody falls in the middle of it, and the game stands still (the usual engine's: a step that has begun also ends) |
| `LEONIDA_GONE_JOB=0` | a job worker may wait for ever for the lock of an object that is gone (the usual engine's: the object is looked at first, and its job left out) |
| `LEONIDA_SCRIPT_READS=0` | what a script reads through nothing ends the game, where this engine's own guard (`LEONIDA_NATIVE_SCRIPT_NULL`) has no answer (the usual engine's: the value is 0 at 49 places of the interpreter, and two copies onto the script's stack leave zeros) |
| `LEONIDA_SCRIPT_GUARD=0` | a part of an object that goes between two looks at it (`+0x19bb7f5`) ends the game (the usual engine's guard, asked after this engine's own; the crashes of the scripts are only all back with this, `LEONIDA_SCRIPT_READS=0` and `LEONIDA_NATIVE_SCRIPT_NULL=0`) |
| `LEONIDA_NATIVE_TABLES_STAY=0` | the nine volumes of curves that hardly ever change are filled in every frame, as the engine has it (`again.rs`, "Tables that stay") |
| `LEONIDA_NATIVE_NO_EFFECTS=0` | in every frame the target of the effects is cleared and the picture's tiles are sorted by what it holds, also when no effect was drawn into it, as the engine does (`engine/no_effects.rs`) |
| `LEONIDA_NATIVE_FADE_IN=0` | what is streamed in close by, and the things that stand about, stand there at once, as in the engine, instead of fading in over 15 frames (`engine/fade_in.rs`) |
| `LEONIDA_NATIVE_SHARED_PAGES=0` | when the picture's size or the upscaler's mode changes, which pictures lie in the same memory is found by holding every page against every other, as the engine does; with a table of bits what is written down is the same (`engine/shared_pages.rs`) |
| `LEONIDA_NATIVE_HAIR_SHADOW=0` | no hair stands in the sun's shadow, as the engine has it where lamps' traced shadows are not at a high level: with the sun behind a head all of its hair glows (`engine/hair_shadow.rs`) |
| `LEONIDA_DETAIL_POINTS=0` | the list of points a car's detail goes by grows without end while the game is paused, and past 35 the function that reads it writes over its own way back (the usual engine's fix; in place before `LEONIDA_NATIVE_FAST_SIM=1`, which leaves that function out in most frames for cars that stand) |
| `LEONIDA_PHOTO_FLASH=0` | the phone's photo is taken so many frames after the press, with the shutter's white still over it at a high frame rate (the usual engine's fix) |
| `LEONIDA_SCRIPT_RATE=0` | with no limit of the frame rate the game's scripts are told 1,000 frames a second, and wait too long by it (the usual engine's fix) |
| `LEONIDA_NATIVE_HITS_CUT=0` | the calls made of what rays hit stay as the engine's program made them; by itself they are held to what a card does in time (`hits.rs`) |
| `LEONIDA_NATIVE_PARTICLES_BOUND=0` | the program of the screen's particles (`186de5778eb555c8`) is dispatched with whatever count the engine has, not with 65,535 groups along an axis at the most and none past 2^20 (`runaway.rs`; dispatches whose numbers the card reads are the engine's either way) |
| `LEONIDA_NATIVE_LAMP_SHADOWS=0` | with "Ray-traced local shadows" above Low the pack's own seven programs of the lamps' shadows run, as they did: the lighting reads the root of the visibility (`renewed.rs`, "The lamps' shadows") |
| `LEONIDA_NATIVE_SUN_STAYS_LOW=0` | on a card of the Radeon RX 6000's generation under Windows the sun's ray traced shadows are what the player chose, and not low whatever he chose ("The sun's shadows stay low on an RX 6000"). Such cards were lost with them: to find out whether a mend holds. `LEONIDA_NATIVE_SUN_LEAVES` is the other switch for that, one at a time |
| `LEONIDA_NATIVE_SUN_LEAVES=0`, `=checked` | on AMD's cards three of the sun's ray traced shadows take a leaf as its whole card, as the title does, or ask first whether the places they read the leaf from show what is read ("Leaves in the sun's shadows"). For a card that is lost there, to find out why; by itself the pack's own run |
| `LEONIDA_NATIVE_RR_SCREEN_RAYS=0` | with Ray Reconstruction, mirrored rays do not look at the picture first, and what they hit is not lit as the picture is, as it was: a lit sign is missing in the puddle before it (`rr/filters.rs`) |
| `LEONIDA_NATIVE_RR_ENDLESS=0` | with Ray Reconstruction, a mirrored sample that is endlessly bright is black, as it was, not the brightest the picture holds (`rr/energy.rs`) |
| `LEONIDA_NATIVE_RR_RAW_GRAIN=0` | with raw reflections (`rr_raw`), each point of a dull surface shows its own ray alone, as it was, not the average of its surface's rays around it: more grain at rest (`rr/energy.rs`) |
| `LEONIDA_MESH_PLAIN_RASTER` | `0`: an RX 7000 under Windows draws mesh pipelines with the conservative rasterization the engine asks for, with which AMD's driver was seen to hang there; `1`: every card goes without. The classic renderer's switch |
| `LEONIDA_NATIVE_KILL_BY_DEPTH=0` | on RX 7000 cards nine pixel programs behind mesh programs (seven for scenery that fades from one level of detail to the next, and two more an RX 7900 XT was lost in; `STOPPED` of `leonida-native-pack`) leave pixels out by `discard`, as on every other card. Without it they give those pixels a depth of 0, which the test against the depth throws away, for such cards were reported to stop for good in the other form (`render/by_depth.rs`; not seen here: no such card is at hand). The same pack either way |
| `LEONIDA_AMD_LENS_PREPASS=1` | AMD's cards draw the pass before a car lamp's lens, too (`3f1c61d954b46f31`; `pipelines.rs`, `LAMP_LENS`), with which lamps were reported to glitter like a TV without a signal there; without this they go without it, and the lens itself stays. The classic renderer's switch. Not tried on a Radeon here |
| `LEONIDA_NATIVE_CONSTANTS_END` | on AMD's cards 19 compute programs that work out where in their constants they read get those as a view with an end: past it lies nought, as on the console, where a root address leads on into whatever follows, and a Radeon can stop over it. `0`: root addresses for all, as before; `1`: the 19 on every card; `all`: every program that does so (`pipelines.rs`, `ANYWHERE`). Their pipelines have other names on disk |
| `LEONIDA_RT_FAST_UPDATES` | `0`, `1`: ray structures of geometry that the engine brings up to date later are built as it asks, fast to trace, or fast to build; by itself `1` on Intel's cards under Windows but the Arc A series and the graphics of a Core Ultra 100 or 200H, `0` on every other card. The classic renderer's switch, for an Arc B580 that stopped at such an update (`rays.rs`) |
| `LEONIDA_DEPTH16_AS_32` | `0`, `1`: the title's 16-bit depth textures are made in 32-bit float, with their views, their pipelines and the bias of those; by itself `1` on an Arc B570 or B580 and the graphics of a Core Ultra 200V under Windows, `0` on every other card. The classic renderer's switch, for an Arc B580 that stopped reading arrays of 16-bit shadow maps; the memory of these textures doubles |
| `LEONIDA_MESH_REST` | `0`, `1`: a mesh pipeline stays in place behind its draws, or a plain pipeline that draws nothing takes its place before anything else is recorded; by itself `1` on Intel's cards under Windows, `0` on every other card. The classic renderer's switch, for an Arc B580 that stopped (`0x887A0006`) with one left in place (`mesh_rest.rs`) |
| `LEONIDA_LIST_CUT=<n>`, `LEONIDA_LIST_CUT_MESH=<n>` | a list of ours goes on in the next one once it is so long (4 a draw or dispatch, the second number, 16, a mesh draw that puts its pipeline in place, 12 one behind it with the same, 10 a copy or a clear, 4 a ray structure's build, 1 a barrier; `mesh_rest.rs` has the measurement these come from); `0`: never. By itself 256 on Intel's cards under Windows but the Arc A series and the graphics of a Core Ultra 100 or 200H, `0` on every other card. The classic renderer's switches, for an Arc B580 whose driver went wrong behind the first 64 KiB of a list's memory |
| `LEONIDA_NATIVE_RENDER_RAYS_WAIT` | `0`, `1`: work whose ray structure is not built yet gets an empty one, or is left out until it is there; by itself `1` on AMD's and Intel's cards, where it was seen to stop the card as the world is entered, `0` on NVIDIA's (`Rays::waits`; `LEONIDA_DROP_UNBUILT_RT` in the classic renderer) |
| `LEONIDA_NATIVE_RENDER_RAYS_PLACES` | `1`, `0`: the card itself keeps the list of ray structures that are there, so that one is there once it is built, or the processor does as it records; by itself `0` on every card (`Places` in `rays.rs`) |
| `LEONIDA_NATIVE_PLANTS_IN_TURN` | `0`, `1`: the plants a car throws up in a field (mesh program `b09233175cb86373`) are drawn as the engine asks, or each draw waits for the one before it, and of the shadows lamps give to power cables (`32c5e0e62380b489`) the first eight of a list and then one in eight; by itself `1` on an RX 7000 under Windows, where they are reported to have stopped an RX 7900 XT, `0` on every other card (`programs.rs`) |
| `LEONIDA_MASKED_BLEND` | `0`, `1`: a colour target the engine masks whole is not written, or written with what it holds, which is the same picture; by itself `1` on Intel's cards under Windows but the Arc A series: their compiler ended the game over some pixel programs with such a target |
| `LEONIDA_COPY_QUEUE_BARRIER` | `0`, `1`: a list of copies of the files' textures has a barrier before each texture that takes levels from an older one, or it ends before one whose older texture it fills itself, which the next list then copies (`Card::next`); and where what the processor writes goes by copies (without Resizable BAR, for one), a list of those has one before each piece that lies over another, or that piece begins a list of its own (`Carrier::send`); by itself `0` on AMD's cards and Intel's under Windows, `1` on every other card and under Wine. The classic renderer's switch, for AMD cards that stopped (`0x887A0006`) over a global barrier on a queue that only copies; Intel's have it because five of eight lost Arc cards had a copy of a texture begun and not finished; an Arc B580 that ran so was lost all the same, with its copies finished (`card.rs`, `files_card.rs`, `carry.rs`) |
| `LEONIDA_KEEP_COMMAND_MEMORY` | `0`, `1`: the memory of the few lists of our own that run once (the empty ray structure, the samplers' check) stays until the game ends; by itself `1` on Intel's cards under Windows, `0` on every other card. The frames' lists keep theirs on every card. The classic renderer's switch (`card.rs`) |
| `LEONIDA_RT_EMPTY_TOP` | `0`, `1`: the ray structure with nothing in it has one instance of a triangle ten thousand kilometres away, which no ray reaches: Radeon cards stopped for good walking one of no instances. By itself `1` on AMD's cards under Windows, `0` on every other card, as in the classic renderer |
| `LEONIDA_RT_STAYS_MAPPED` | `0`, `1`: memory behind the addresses of structures for rays, and of what is kept beside them, stays there once it was needed as long as the card has room, and does not go some seconds after the last piece in it did; on a card short of memory it goes once nobody came for it in 300 frames or 5 s. A Radeon of another port was lost where it went at once. By itself `1` on AMD's cards under Windows, `0` on every other card, as in the classic renderer |
| `LEONIDA_RT_GATHER_BARRIER` | `0`, `1`: a full barrier before and behind each dispatch of the two ray traced gathers of far light, where Radeon cards stopped on the way into the world. By itself `1` on AMD's cards under Windows, `0` on every other card, as in the classic renderer |
| `LEONIDA_RT_EMPTY_APART` | `0`, `1`: the ray structures with nothing in them, the one which rays get where the engine names none that is built and the one that instances without a structure get, are pieces of the memory of all structures, or have a buffer of their own each; by itself `1` on Intel's cards under Windows, `0` on every other card. The classic renderer's switch (`rays.rs`) |
| `LEONIDA_NATIVE_SHADER_NO_LIVE_QUADS=0` | the programs for Intel's cards have killed pixels ask their quad whether to go on, as on the console; by itself none asks: they leave, or all go on where the quad is read behind the kill (Intel's compiler read a null pointer over the other form). For this switch and the three below: the shaders are made ready again at the next start, and once more when it is taken away; that is the way back. Read for the cards named alone |
| `LEONIDA_NATIVE_SHADER_BYTES_APART=0` | the programs for Intel's cards swap bytes by shifts and masks of the whole word; by itself each byte is taken alone, for Intel's compiler made a wrong swap of the other form on the B series |
| `LEONIDA_NATIVE_SHADER_LDS_FENCE=0` | the programs for Intel's cards have no fence before each access to a group's memory; by itself they do where a console wave is one of the host's, for Intel's compiler moved reads ahead of writes (tiles of shadow lit or dark at random) |
| `LEONIDA_NATIVE_SHADER_DWORD_COMPARES=0` | on AMD's cards 64-bit whole numbers are compared at once, which AMD's compiler gets wrong where both have a dword alike; by itself dword by dword |
| `LEONIDA_NATIVE_SHADER_HEAP_INDICES_APART=0` | on AMD's cards the clean-up of the programs makes one of two equal places in the heap, whatever is opened there; by itself a view that differs between the lanes and one that does not keep a place each, for AMD's compiler crashed where a buffer's size and its bytes were asked for at one (`LEONIDA_HEAP_INDICES_APART` in the classic renderer) |
| `LEONIDA_NATIVE_SHADER_SPLIT_JOINS=0` | on AMD's cards the whole wave takes a branch behind which a compute program goes on with a descriptor of either side; by itself each lane goes its own way and keeps its own descriptor, for AMD's compiler crashed on the other form, and RX 7000 and RX 9000 cards were lost on the way into the world (`LEONIDA_SPLIT_JOINS` in the classic renderer) |
| `LEONIDA_NATIVE_SHADER_RAY_SOUND=0` | on AMD's cards, and on Intel's under Windows, a ray that comes from or goes to infinity, or goes nowhere, is traced like any other; by itself it is a miss and never reaches the card, for Radeon cards were lost at times where the title traces such rays, and Direct3D says of none what a card is to do with one. On Intel's the ends of a ray are looked at too: a near end below 0 is 0, as in every translation (two of our own programs hand it on as it is on other cards), and a ray whose far end lies before its near one, or whose ends are no numbers, is a miss. (Not tried on an Intel card here.) NVIDIA's cards get every ray |
| `LEONIDA_NATIVE_SHADER_TYPED_COUNTS=0` | on Intel's cards under Windows a program counts in the game's buffers of a format (`RWBuffer<uint>`) by raw atomics, as on every other card; by itself through the typed view the renderer has of such a buffer. A raw access through a typed view is not defined in Direct3D 12: NVIDIA's and AMD's cards do it, and an Arc B580 reached a quarter of the buffer (seen in the usual engine, whose lamps lit the left quarter of the picture). 823 of the game's programs count so (26 of them typed on every card before, three more in part): reflections, indirect light, trees and props, tessellated ground, particles, and effects behind the picture (another pack, made at the next start). Each such count reads first what kind of view it is; what that costs was not measured. (Not tried on an Intel card here.) |
| `LEONIDA_NATIVE_SHADER_JOINED_ADDITIONS=0` | on Intel's cards under Windows each ray of the indirect light is counted by itself where they are sorted by their ways (`cb6adcc6da2613ff`); by itself the rays of a wave that go into one counter are counted together, once. The counters end the same. On an Arc B580 0.67 ms of a frame became 0.19, by a report of an earlier port; not measured here. Another pack, made at the next start |
| `LEONIDA_NATIVE_SHADER_WHOLE_WAVES=0` | on RX 9000 cards (under Wine on RX 7000 ones too) 22 compute programs leave it to the driver how many lanes run at once; by itself they ask for 64, as on the console. A few hundredths of a millisecond each on an RX 9070, by a report of an earlier port; not measured here. Another pack, made at the next start |
| `LEONIDA_NATIVE_SHADER_EXACT_REPLACEMENTS=0` | on AMD's cards our own programs are the builds every other card has; by itself they are compiled without the `fast` flag (dxc's `-Gis`), which lets AMD's compiler take out guards against infinite numbers and those that are none (another pack, made at the next start) |
| `LEONIDA_NATIVE_SHADER_LEAN_BOUNDS=0`, `_VALUES=0`, `_GUARDS=0`, `_READS=0`, `_WAVES=0` | on every card but NVIDIA's the programs do without that part of the clean-up those get whole: the bound that reads of one view share; whole numbers, tests, selects and blocks folded; selects whose readers want one side; reads of one place made once and of neighbours together; votes and counts of lanes in their shortest form. By itself each is on (another pack each, made at the next start; `pack/README.md`, "The clean-up on the other cards") |
| `LEONIDA_NATIVE_SHADER_ONCE_AHEAD=0`, `LEONIDA_NATIVE_SHADER_ONCE_BEHIND=0` | a read both sides of a branch make stays in both; what two sides end with alike stays at the end of both. By itself the first is made once in front of the branch and the second once behind it (another pack each, made at the next start; `pack/README.md`, "What is done once") |
| `LEONIDA_NATIVE_SHADER_FIELDS_ONCE=0` | numbers of a few bits that a program packs into one word and takes out again go through that word; by itself they are taken straight out of what was read (another pack, made at the next start; `pack/README.md`, "What is done once") |
| `LEONIDA_NATIVE_SHADER_OUTPUTS_ONCE=0` | a mesh program makes a vertex, looks at the triangles, and then hands the vertex on behind a second question whether its thread has one, as on the console; by itself it hands it on where it was made, and nothing waits in registers in between (another pack, made at the next start; `pack/README.md`, "What is done once") |
| `LEONIDA_NATIVE_SHADER_QUADS_IN_TWO=0` | a pixel that asks its quad whether one of the four lives on reads all four; by itself it asks the one beside it and then the two above or below, which gives the same with half the reads (another pack, made at the next start) |
| `LEONIDA_NATIVE_SHADER_ROWS_ONCE=0` | a program that picks a row of a small table (a material's eight colours) by a number reads all of its rows and then asks for each which it is; by itself, but on AMD's cards, it reads the one it wants (another pack, made at the next start; `pack/README.md`, "What is done once") |
| `LEONIDA_NATIVE_SHADER_KILLS_FORGOTTEN=0` | a pixel program goes on choosing for the pixels it has killed, as the console's registers held it; by itself what goes to its outputs alone is made as if the pixel lived, for one that is killed writes none (another pack, made at the next start; `pack/README.md`, "What is done once") |
| `LEONIDA_NATIVE_SHADER_FRACTIONS_PLAIN=0` | every fraction a program takes is compared with one, which a card can give for a number a little below nought and the console never does; by itself not where the number cannot be below nought, as in the noise the game makes of a pixel's place (another pack, made at the next start; `pack/README.md`, "What is done once") |
| `LEONIDA_NATIVE_SHADER_ONCE_FOR_ROUNDS=0` | on NVIDIA's cards a mesh program of 128 threads, which is one of 32 that go round four times there, reads what its group draws again in each round; by itself once, in front of them (another pack, made at the next start; `pack/README.md`, "What is done once") |
| `LEONIDA_NATIVE_SHADER_LEAN_REPEATED_TESTS=1`, `LEONIDA_NATIVE_CLASS_CONE=1` | for `make-pack` on every card but NVIDIA's: two branches in a row on one condition are one; the console's rule that 0 times anything is 0 stays only where the program itself can make an infinite number. By itself neither is done there: the first takes a place away where lanes come together, the second trusts what is read from memory to be finite |
| `LEONIDA_NATIVE_SHADER_SUN_TRANSLATED=0` | on AMD's cards the program of the sun's shadows from its maps (`191ecaed66eea3b1`) is ours, as on every other card; by itself it is the translation, of which AMD's compiler makes half as many instructions, as in the classic renderer (another pack, made at the next start) |
| `LEONIDA_NATIVE_SHADER_LOOPS_LEAVE=0`, `LEONIDA_NATIVE_SHADER_PROBE_LOOP=0` | on AMD's cards a lane at a loop's limit in a compute program returns from the program again, not by the loop's own end; and the program that places the light probes asks its eight cells as the title wrote it out. Both ask AMD's compiler for much memory of each lane's own, which is slow once the card is full (another pack each, made at the next start; `pack/README.md`, "What an AMD compiler has no register for") |
| `LEONIDA_NATIVE_SHADER_FOG_TRANSLATED=0` | on RX 9000 cards (under Wine on RX 7000 ones too) one program of the fog, that of its tiles of class 4, is ours as on other AMD cards; by itself it is the translation, as on NVIDIA's: tried against blue points in the fog, one place in each group of 8 x 4, seen on an RX 9070 XT; whether it helps is not known (another pack, made at the next start) |
| `LEONIDA_NATIVE_SHADER_FOG_EXACT=0` | on RX 9000 cards (under Wine on RX 7000 ones too) that translation, and since version 6 of the pack a second one of the fog (`90f66a7ce8cd6085`, the tiles of class 7, for which only rain is said to ask), have the fast floats every other one has, which suppose that no number is infinite or none; by itself they are made as with `LEONIDA_NATIVE_FAST_FP=0`: tried against the same blue points; whether it helps is not known, and what it costs was not measured on such a card. It is one switch for both: the second alone cannot be tried with it (another pack, made at the next start) |
| `LEONIDA_NATIVE_SHADER_FOG_BURSTS=0` | on NVIDIA's cards the march through the fog is the translation for all of its 32 kinds of tile, as on every other card; by itself it is ours for seventeen of them, which asks for what a step reads in a few bursts (another pack, made at the next start) |
| `LEONIDA_NATIVE_SHADER_CABLES=0` | power cables are as the game has them: a thin one up to half again as wide as it is, with the pixels that are too many taken away by a noise of the frame, which is made for the game's own filter and which an upscaler makes a frayed rope of; by itself a cable of the main picture keeps all of its pixels (another pack, made at the next start) |
| `LEONIDA_NATIVE_SHADER_VIEW_ENDS=0` | on NVIDIA's cards a program takes a view from wherever in the heap the number says that it read from the game's memory, past the heap's end, too; by itself such a place ends with the game's own views, at one that is empty, as on every other card (another pack, made at the next start) |
| `LEONIDA_NATIVE_SHADER_VIEW_ENDS_ALL=0` | the same for all but the 318 programs that a ray's hits call |
| `LEONIDA_NATIVE_SHADER_ENDLESS_LIGHT=0` | on NVIDIA's cards 25 programs that blend the traced reflections' rays over neighbours and frames, the water's among them, take every light they read for finite, as all others do; by itself they keep the console's rule that 0 times anything is 0, by which a ray of infinite light counts for nothing; without it such a ray gave no number, which can spread as black or bright points (another pack, made at the next start) |
| `LEONIDA_NATIVE_SHADER_MESH_ROWS=0` | on NVIDIA's cards the mesh programs read the constants of their tables at the rows their code names; by itself at rows the driver does not know, as the pixel programs behind them do, for the driver returns stale values for some of the others (another pack, made at the next start; `pack/README.md`, "Constants at rows the driver does not know") |
| `LEONIDA_NATIVE_LAYER_GRADIENTS=0` | on NVIDIA's cards a texture read behind a branch that only some pixels of a quad take is left to the card, which reads the finest level there: the layers of a road glitter as white grain under headlights at night; by itself it is read at the level the whole quad asks for, as on the console (another pack, made at the next start; `pack/README.md`, "The level of a texture behind a branch") |
| `LEONIDA_NATIVE_SHADER_CHANGES_ONCE=0` | on NVIDIA's cards each of those reads asks the card first whether it has changes of its own, and takes those of the values above for itself; by itself a read at a coordinate from above asks nothing, for the card would say the same, reads at one place ask once, and no change is taken twice (another pack, made at the next start; `pack/README.md`, the same part) |
| `LEONIDA_NATIVE_SHADER_LIGHT_APART=0` | on RX 6000 cards the light around says that its lanes have one place in the heap together; by itself that they differ, for a card was lost in it |
| `LEONIDA_NATIVE_SHADER_HELPER_AT_ENTRY=0` | on RX 7000 cards the pixel programs that discard ask in each round of their loops whether a pixel is a helper; by itself they ask once, as they begin, for AMD's driver hung in some of them |
| `LEONIDA_NATIVE_RENDER_COMPILE_ROOM=0` | before play as many pipelines are compiled at once as there are threads, whatever that takes of the memory; by itself fewer begin on an Intel card of the Arc A kind or inside a Core Ultra 100 or 200H, and on every PC one waits for another while the process has much already (`filling.rs`) |
| `LEONIDA_NATIVE_RAY_NUMBERS_STAY=0` | each update of a structure for rays unpacks its triangles again, and the driver is asked for sizes each time, as it was (`rays.rs`, `Stands`) |
| `LEONIDA_NATIVE_RAY_INPUTS_ANEW=0` | corners of a ray structure in streamed memory whose buffer is gone are not copied where another such copy lies in the same 64 KiB, as it was: rays may see old ones (`Space::only_copied`; the log's line "space" counts the copies) |
| `LEONIDA_NATIVE_RENDER_WORDS_WAKE=0` | words the card writes are looked for every millisecond until they are there, as it was, and not when their fence wakes the thread that follows the queues (`Signals::write`) |
| `LEONIDA_NATIVE_RENDER_COPY_FIT=0` | a copy between textures is given to the card as large as the engine asks for it, also into a level that is smaller; by itself it is cut to what fits, or the small levels of what is painted on a character (tattoos, dirt) keep what lay in their memory |
| `LEONIDA_NATIVE_RENDER_WAITS_THERE=0` | a queue waits for a word also when the card has it by then, which ends a call of `ExecuteCommandLists`, as it was (`Signals::is_there`; the log's line "lists" counts them) |
| `LEONIDA_NATIVE_RAY_FILES_OWN=0` | whatever lies at the address an entry of the engine's names is taken for that file's structure, and what the engine gives back for a file goes even if it is another's by then, as it was (`Rays::is_of`, `file_back`; the log's line "structures" counts both: "of files") |
| `LEONIDA_NATIVE_RAY_BUILDS_NAMED=0` | around builds of structures for rays there is the old wait alone, which says "all" for what has to wait, without the one that names builds on both sides (`rays.rs`, `BEFORE`). For a comparison on a card that is lost with rays on |
| `LEONIDA_NATIVE_RAYS_WHOLE=0` | on an NVIDIA card under Wine the ray structures of what moves are made smaller as the engine asks, and then brought up to date (without this they keep their full size there, for the driver can lose the card over that; nowhere else is anything different, and the log says how many were) |
| `LEONIDA_NATIVE_RAYS_AMONG=0` | the engine deals memory for the ray structures it makes itself out of its own stretch, where the few that are left after a place has loaded keep the memory of every block that was full once (without this each lies among all other structures, in gaps between them) |
| `LEONIDA_NATIVE_RAYS_GAUGE=1` | on an NVIDIA card under Windows the card is asked how small the ray structures of the game's files could be: about one in eight of them and 1,024 at the most, and the line `structures:` of the log says what came of it. None is made smaller, but those asked about are built with another flag, which can make them another size |
| `LEONIDA_NATIVE_RAY_OLD_WAIT=<0\|1>` | behind the waits around builds of structures for rays stands one of the older kind (`rays.rs`, `waits_the_old_way`): by itself on Intel's cards, where it kept an Arc B580 with rays on. `0`: on none, `1`: on all |
| `LEONIDA_NATIVE_BUILDS_ROOM_MB=<n>` | each context that records has so many MiB for the builds of structures for rays to work in, at first; without it 32, and 8 on a card with at most 10 GiB (there are eight contexts: 64 MiB of the card and not 256). A build that needs more gets it (`structures.rs`) |
| `LEONIDA_NATIVE_TWINS_WHEN_WRITTEN=0` | a depth texture shaders may write has the second one for that from the beginning and as long as it is there, as it was, not from the first time one does (`Textures::to_be_written`; the log's line "textures" says what this saves) |
| `LEONIDA_NATIVE_TWINS_NOT_ZEROED=0` | Windows writes noughts all over that second one before it is there, and whoever records waits for it; without this nobody does, for it is filled before it is read (`textures.rs`, `twins_memory`) |
| `LEONIDA_NATIVE_PICTURES_SLEEP=0` | on a card with at most 10 GiB that is short of memory old pictures stay on it (`asleep.rs`) |
| `LEONIDA_NATIVE_PICTURES_SLEEP_CLOSER=0` | old pictures leave such a card only while the PC has 2 GiB free besides, however little memory it has (`limit.rs`) |
| `LEONIDA_NATIVE_NOUGHTS_REST=0` | on a card with at most 10 GiB textures the card finds nothing but noughts in keep their memory (`noughts.rs`) |
| `LEONIDA_NATIVE_SHOWN_IN_ONE=0` | on a card with at most 10 GiB the two pictures the window shows in turn, and the two of the interface, are textures of their own, as they were, and not one each (`Textures::share`) |
| `LEONIDA_NATIVE_RENDER_TABLES_MB=<n>` | the buffer for the draws' tables has so many MiB (32 to 256); without it 64, and 32 on a card with at most 10 GiB (the log's "pieces: at most 23 a frame, 0 too many" says whether that lasts: there are about 100 for each frame) |
| `LEONIDA_NATIVE_KEPT_RULE=age` | of the textures nobody shows the one let go first goes first, and each size of a picture is kept and brought for itself; without this it counts how often one was wanted and how large it is, and a smaller size is copied out of a larger one that is there (`files.rs`, `Store`) |
| `LEONIDA_NATIVE_STREAM_BESIDES=0` | on a card with less than 10 GiB the budgets for textures do not go lower for what generated pictures, Ray Reconstruction and the like hold of it (`system/aim.rs`) |
| `LEONIDA_NATIVE_STREAM_PRESS=0` | on a card with less than 10 GiB the engine is not told to show less of what matters least while textures are over their budget and the card is far too full (512 MiB over its line); the budgets are only said, as before (`system/aim.rs`, `Press`) |
| `LEONIDA_NATIVE_STREAM_RAISE_EARLY=1` | on a card with less than 10 GiB the budgets for what is streamed grow while the game loads, too, as they did, not only once the world has been drawn for 12 s (`system/aim.rs`) |
| `LEONIDA_NATIVE_OTHERS_MB=<n>` | on a card with less than 10 GiB other programs are taken to hold so many MiB of it when the game decides how much to stream at first; `0`: as before, a third of the card whatever they hold (`system/aim.rs`) |
| `LEONIDA_NATIVE_ROOM_IN_HEAPS=0` | on a card with less than 10 GiB what is free in the heaps the files' textures lie in counts as full when the budgets of what is streamed follow the room (`Card::room_in_heaps`; without this the long free stretches count as room) |
| `LEONIDA_NATIVE_BVH_LOW_CORNERS=0` | on a card of 8 GB with memory to spare, structures for rays at Low have the engine's own room for the corners of moving objects, 1,048,576 a frame, and not Medium's 3,145,728 for 40 MiB of the card (`engine/bvh_pool.rs`); then cars can leave the reflections while others are near the camera |
| `LEONIDA_NATIVE_BVH_LOW_ROOM=0` | on a card of 8 GB with memory to spare the structures for rays the engine builds itself may take 250 MiB at Low, as it has it, and not the larger console's 500 (`engine/bvh_pool.rs`); what finds no room is left out of the frame and built anew in the next, in a crowd up to 256 a frame. It is a limit, not memory in use. The log's line about structures says how much of it was counted, how many frames left some out and how many those were |
| `LEONIDA_NATIVE_RENDER_SHORTCUTS=0` | a format's family is looked for in a list each time, and materials' constants are marked as taken 16 bytes at a time, not by a table and by whole words (`decode.rs`, `pool.rs`; the results are the same) |
| `LEONIDA_NATIVE_BOOKS_ONCE=0` | a view of a texture of the files takes the books twice, and the round over the textures in the title's memory takes them once for all of them, as it was; by itself once, and 64 handles at a time, between which a thread blocked on the books is let in (`files.rs`, `view`, `look_over`) |
| `LEONIDA_NATIVE_FILES_AGAIN=0` | every texture of the files is made anew; without this one that nobody has any more is the next of its shape for three seconds (`files_spares.rs`; the log's line about the files' textures counts them) |
| `LEONIDA_NATIVE_FETCH_BACK=whole` | textures on their way back into the card's memory do not stop when the room runs out; `0`: none come back (so by itself on Intel's cards), `1`: they do |
| `LEONIDA_NATIVE_MAKE_ROOM=0` | textures nobody shows leave no more of the card free while Windows has some of its memory outside (`strayed.rs`); `1,0`: by turns, as `LEONIDA_NATIVE_FETCH_BACK=1,0` does |
| `LEONIDA_NATIVE_KEEP_ON_CARD` | `1`: pictures of up to 16 MiB that the card writes count most when its memory is full, `2`: those of up to 64 MiB and the memory of the engine's buffers (`stale.rs`); by itself neither |
| `LEONIDA_NATIVE_FETCH_BACK_CALM=1` | they begin to come back only after the card was full, and not within five minutes after they last all had (`files_card.rs`, `MayBack`) |
| `LEONIDA_VRAM_RESERVE=0` | Without it, Windows is asked to hold the card's memory for the game when other programs want some, on any card with memory of its own (`reserve.rs`): no more than it says it can, and no more than the player allows. No byte is taken by it, and it helps where other programs want the card, not where the game alone is too large for it. What it can cost: another program loses its place on the card first. On by itself on cards of 8 GB and smaller, as in the usual engine (`leonida.exe`), which goes by the same word; `1` turns it on for larger ones |
| `LEONIDA_NATIVE_RAYS_DROP=0` | buffers of old builds of structures are freed at the end of a frame, not on a thread beside it |
| `LEONIDA_NATIVE_RAY_SCENE_REST=0` | with ray tracing off the engine still prepares its scene for the rays in every frame |
| `LEONIDA_NATIVE_REPORT_SPREAD=0` | the lines of the log are all made in one frame of 300 |
| `LEONIDA_NATIVE_GLASS_PANES=0` | each pane of double glass keeps its own direction, and what they mirror jumps where they are not parallel; without this both get one (`smooth/panes.rs`) |
| `LEONIDA_NATIVE_RENDER_FOG_DOTS` | `0`, `1`: a point of the fog stays as the engine makes it, or is no brighter or darker than all those three points around it that are about as far away; by itself `1` on Radeon RX 9000 cards under Windows, where one point of each block of 8 by 4 comes out too bright and blue, `0` on every other card. The cause is not known (`smooth/fog.rs`). It also decides for the next line, unless that is set |
| `LEONIDA_NATIVE_RENDER_FOG_DOTS_TRACED` | `0`, `1`: points that are far too blue are taken out of the fog right where it is traced, or not, whatever the line above says; by itself as that one: on RX 9000 cards under Windows alone (`smooth/dots.rs`) |
| `LEONIDA_NATIVE_FOG_FILTER=1` | the pattern in fog and smoke is evened out (`smooth/fog.rs`) |
| `LEONIDA_NATIVE_PATH_TRACING=lite` or `full` | some of the light is traced by programs of ours, with Ray Reconstruction (`path_tracing`); `LEONIDA_NATIVE_PATH_TRACING_SPLIT=0.5` leaves the left half |
| `LEONIDA_NATIVE_WATER_FILTER=1` | what water mirrors is gathered from its rays (`smooth/water.rs`) |
| `LEONIDA_NATIVE_TAKEN_IN=0` | whoever draws does the work the driver leaves to who sets a pipeline, of a new one and of one it compiled anew, not its maker and a thread beside the frame (`taken_in.rs`, "New versions") |
| `LEONIDA_NATIVE_RENDER_LEARN=0` | tells the driver every second that what it learnt about the programs is of no use any more, so that it compiles none again beside the game (`driver.rs`) |
| `LEONIDA_NATIVE_RENDER_LEARN=enough`, `1` | `enough` tells it every ten seconds that it has learnt enough, which ends that work: so by itself while DLSS generates pictures, for NVIDIA's compiler can fail in it then and end the game. `1`: it is told nothing |
| `LEONIDA_NATIVE_DRIVER_ASIDE=<0\|1>` | on by itself on Intel's cards, and with any card on a processor with four slow cores or more: what the driver compiles behind the game goes on on the slow cores, or on the last eighth of twelve or more of one kind, in Windows' efficiency mode (`driver_aside.rs`). RTX 4070 Laptop, 22 processors of two kinds, one run between two without it: 1, 0 and 6 frames over 50 ms in its three laps, against 6, 3, 13 and 13, 6, 28; as many frames a second |
| `LEONIDA_NATIVE_DRIVER_ASIDE_WAITS=0` | these threads stay aside also while a draw waits for its program. By itself they get back their processors, full speed and a usual rank once a draw has waited 4 ms, for 250 ms at the most and once a second at the most: one of them may have the lock of Windows' file ("And Windows' file is not always at hand"), and aside it goes on slowly with it. In the players' logs of v2.2.5 and v2.2.6 the six frames that stood 168 ms to 1.9 s at a program from disk were all on PCs with the threads aside, and without that none stood longer than 107 ms. The log says how often it was done. Not measured in the game yet |
| `LEONIDA_NATIVE_SCALE=<0.2 to 1>` | how much of the output's width and height the title draws itself under its own upscaler (`scale.rs`). Its own is two thirds: 1706x960 for 2560x1440. 1 draws every pixel, as does `upscaler = off` |
| `LEONIDA_NATIVE_RENDER_RESERVE_IN_HOLES=0` | the reserve for buffers is empty heaps on a card with little memory too, and not the holes in the others |
| `LEONIDA_NATIVE_RENDER_RESERVE_FOLLOWS=0` | the reserve for buffers stays as large as it is at the start, whatever single frames take |
| `LEONIDA_NATIVE_RENDER_HEAP_MB=1`, `2`, `4` | the size of the heaps buffers are dealt out of |
| `LEONIDA_NATIVE_RENDER_BUFFERS_BESIDE=0` | no buffer goes beside a card of 8 GB that is short of memory |
| `LEONIDA_NATIVE_RENDER_FIRST_HEAPS=0` | no heaps are made ahead for the first buffers |
| `LEONIDA_NATIVE_PIECES_LATER=0`, `=1` | with one of AMD's cards under Linux the title's own memory is opened as a whole when it is new (`0`), or portion by portion also where `radv_wait_for_vm_map_updates=true` is not set (`1`); on Windows it says nothing |
| `LEONIDA_NATIVE_PIECES_CLOSE=0` | there, a portion that was opened stays open |
| `LEONIDA_NATIVE_FILES_LISTS=<1 to 16>` | so many lists with textures of the files are on their way at most (3; 1 where the title's memory is opened by portions) |
| `LEONIDA_NATIVE_RENDER_GPU_UPLOAD=0` | Windows is taken not to have heaps of the card's that the processor writes, to try those of NVIDIA's driver (`LEONIDA_NATIVE_CVV=1`), or copies in their place |
| `LEONIDA_NATIVE_COPY_ROOM_SHARED=0` | by copies, each list of them has pieces of memory of its own for the bytes that wait, made while others wait for it (`carry.rs`) |
| `LEONIDA_NATIVE_RENDER_FRAMES_ON_CARD=0` | by copies, the card reads the frames' data that the processor reads too over the bus, and not in its own memory (`mirror.rs`); the pages of the next line too |
| `LEONIDA_NATIVE_RENDER_PAGES_ON_CARD=0` | by copies, the card reads the pages that contexts fill while they record over the bus, and not in its own memory (`filled.rs`) |
| `LEONIDA_NATIVE_RENDER_TABLES_AGAIN=0` | by copies, the tables a pass goes on filling behind a list closed in its middle go to the card only as far as they were filled then, as before (`filled.rs`) |
| `LEONIDA_NATIVE_VSYNC=1` | every present waits for the screen's refresh (as `sync_interval`) |
| `LEONIDA_NATIVE_NO_TEARING=1` | presents are left to the desktop, which shows them with the refresh (the menu's VSync, `LEONIDA_VSYNC` of the usual engine); pictures of Streamline's frame generation wait for the refresh, where it says that they can |
| `LEONIDA_FPS_PANEL=off`, `=small`, `=full` | what F3 shows from the start, whatever it was left at |
| `LEONIDA_NATIVE_BARYCENTRICS=0` | the card is taken to have no barycentrics, and gets the programs made for such cards (Intel's Arc A series), to see on another what they draw. The pack is made again, and once more without it. For a comparison set `LEONIDA_NATIVE_SHORTER=0` on both sides: the shorter versions stand in for the pack's own programs on either. A card that has none gets those programs by itself |
| `LEONIDA_NATIVE_SHORTER=0`, `=1`, `=<hash>[,...]`, `=lighting`, `=+<hash>[,...]` | shorter versions of 151 of the game's programs, on with NVIDIA's cards (but `b22a16a178976e1b`, for the others alone; and an RTX 50 does without `be6ce5d849d51127` and `922e1d0ee1e19a85` until somebody has seen it compile them: `=1` has them there too). Of them AMD's cards have none yet, and Intel's `10efcf59eb60cca7`, `2809db6c31de483d`, `9d1d228b02e56a96`, `fd46520032208bed`, `d3e5b737ea7cc150`, `2f03a2df10503cef`, `b22a16a178976e1b`, `65de113e23fa4fdd` and `804b342cb4b9d1e9`: what counts on nothing an NVIDIA card does and came out the same bit for bit as the pack's program, or as that without its fast floats; not timed on either. A Mac has twenty compute programs, each set beside its own pack's on an M4 Max and 13 to 91 % quicker there (`ON_A_MAC`). `render/shorter.rs` says what keeps the others from it. `1`: all there are for the card, hashes: all but those, `0`: none. `lighting`: those that are on by themselves with the card (none with AMD's), and the tiled lighting too (`1cd9bc634417a981`, `48e74d16cbfa45e3`, `a9a0b814cd938ec0`, `1702071f810bed34`), which has a form of its own for AMD's and Intel's cards; none of those has run it yet. `+` and hashes: those that are on by themselves, and those named. Of what these two ask for the log names each the first time it goes into a pipeline. Anything else, a hash of fewer than 16 digits too, counts as if it were not set, and the log says so. What the game has under several hashes, byte for byte, runs under all of them (NVIDIA's cards). Each is used only where its bindings, signatures and wanted features fit the pack's own. `render/shorter/alike.rs` sets one beside the game's own on the card. Five of them, the usual engine's, take 35 to 88 % less than the pack's own there (RTX 4070 Laptop, made-up inputs): the local exposure's grid `fd46520032208bed`, the sun's shadow outside the cascades `65de113e23fa4fdd` and `804b342cb4b9d1e9`, the bins of rays `2809db6c31de483d` and `9d1d228b02e56a96`; not measured in the game. The light from the probes for leaves, cloth and skin (`940c2635dc1312f4`) takes 7 to 12 % less there where a surface is large, and the same where every pixel is another one. The light that bounces (`34fb51b8a0312e82`) is ours in the pack already; the one here reads the light round a point four places at a time, for 4 to 18 % less with the same words written. The journal names once, with the reason, those that are on and that the pack has no place for. The mends the pack makes in whatever program has the fault do not reach these: `shorter/list.rs` says of each what it has of them |
| `LEONIDA_NATIVE_SHADER_LANES=1`, `=0` | NVIDIA's cards under Windows: some mesh programs take several of the console's lanes in a thread (on; "Several lanes in a thread"). The first start with it makes `render.woven.pack` within seconds and compiles the pipelines of those programs; `0` is the way back, and finds the usual pipelines as they were |
| `LEONIDA_NATIVE_HALF_PAIRS=1`, `=0` | NVIDIA's cards under Windows: 16-bit values go from mesh to pixel programs two to a dword (on; "16-bit values two to a dword"). The first start with it makes `render.packed.pack` and compiles the pipelines of those pairs; `0` is the way back, and finds the usual pipelines as they were |
| `LEONIDA_NATIVE_ANISO=<0 to 16>`, `LEONIDA_NATIVE_ANISO_ALL=0` | samples for surfaces seen at a slant (16); only where the engine's sampler asks for several itself |
| `LEONIDA_NATIVE_STATIC_ANISO=0` | the anisotropic samplers in programs (the ground and other surfaces) keep the engine's 4 or 8 samples instead of 16. They keep them too where `LEONIDA_NATIVE_ANISO` or the player's `anisotropic_16` says something else than 16 |
| `LEONIDA_NATIVE_ROAD_NORMALS=0` | the bridges' concrete reads its normal maps at the finer level the upscaler asks for, as the engine has it. Otherwise it reads them through a sampler without that (`render/samplers.rs`, `TWINS`): its grooves made rings under headlights |
| `LEONIDA_NATIVE_WINDOW_QUEUE=1`, `=0` | while pictures are generated, the window has a queue of its own whatever happened, or never one. By itself it has one until the card was lost because somebody drew over the picture by the engine's queue (0x887A002B); from the next start on the buffers stay on that queue (`guests.rs`, `window-by-engine.txt` beside the settings) |
| `LEONIDA_NATIVE_GDEFLATE_GB=<8, 16, 32 or another number of GiB>`, `=all` | the streamed textures are packed for the card as one plays and kept on the disk, this much at the most (all of them: about 190 GiB); from then on the card reads and unpacks them itself through DirectStorage, and the processor has neither to inflate nor to unpack them (`render/gdeflate_*.rs`). Not set or `0`: nothing of it. Needs DirectStorage 1.4. Textures of another set of mods or of changed archives are others; with a mod that has textures in its name it stays shut |
| `LEONIDA_NATIVE_GDEFLATE_DIR=<folder>`, `LEONIDA_NATIVE_DSTORAGE_DIR=<folder>` | where it is kept (by itself `gdeflate` in the cache folder), and where `dstorage.dll` and `dstoragecore.dll` are (beside the program) |
| `LEONIDA_NATIVE_GDEFLATE_ENCODE=0` | nothing new goes into it; what is there is used |
| `LEONIDA_NATIVE_PRESENT_UNLOCKED=0` | the thread that shows generated pictures keeps the window's lock while it presents |
| `LEONIDA_NATIVE_RENDER_PICTURES_BESIDE=<0\|1>` | generated pictures are made on the engine's queue (`0`) or beside its next frame (`1`); by itself beside it on cards with more than 10 GiB |
| `LEONIDA_NATIVE_RENDER_WAIT=0` | a draw whose pipeline is not made yet is left out instead of waiting up to 5 s |
| `LEONIDA_NATIVE_RENDER_NOTHING_BY_KIND=0` | views of nothing that programs write to are views to read, as they were |
| `LEONIDA_NATIVE_RENDER_KEEP_EMPTY_UAV=1` | when a writable texture view is cleared or its described texture is unavailable, its null descriptor keeps the known view format and dimension. The renderer logs activation and counts typed empty texture UAV writes. Off by default. Compare both settings on RTX 50 before deciding whether to keep the switch or make the behavior the default |
| `LEONIDA_NATIVE_RENDER_NEAR=0`, `=1` | targets and depth rest in `COMMON` also with AMD's cards, or in the graphics queue's own layout with any card ("Where targets and depth rest"), to compare |
| `LEONIDA_NATIVE_RENDER_RAYS=0` | no structures for rays are built: all are empty |
| `LEONIDA_NATIVE_RENDER_ROWS_ASKED=0` | every row is carried to the title, as it was. Without it the rows of textures the game made without a processor view (function at 0x29134B0, water query targets excepted) are not carried to the title, until it asks for that view (`rows_asked.rs`; lines "rows asked") |
| `LEONIDA_NATIVE_WRITTEN_PARTS=0`, `=check` | large buffers the engine fills in part only are copied whole at each unlock, as they were; or it is looked at whether anything had changed behind what was copied, and the `buffers:` line says how often (`written.rs`) |
| `LEONIDA_NATIVE_OWN_AT_ONCE=0` | a small picture that the title keeps writing in memory of its own is waited for by what reads it, and not taken along in its list (`small.rs`; "Work that is done only once") |
| `LEONIDA_NATIVE_LISTS_NEAR=0` | a list in the title's own memory that a vertex program reads itself, by an address the title sets, is read over the bus, and not copied to the card before the draw (`transfer.rs`, `list_near`: the lights of the city at night are 25 such lists; 0.21 ms a frame less, give or take 0.11, where this is from, on an RTX 5080) |
| `LEONIDA_NATIVE_RENDER_TABLES_WHOLE=0` | the engine fills the tables its passes share entry by entry, and each entry is told of twice ("Copies of records") |
| `LEONIDA_NATIVE_RENDER_LOOK_ONCE=0` | each round looks at every persistent slot that shows a texture, also at those found right before and not written since |
| `LEONIDA_NATIVE_RENDER_RINGS=0` | the bounds of the particles' emitters and the list of what the reflections' rays hit stay in the title's memory, across the bus, as they were; without this they are the card's own and come back by a copy (`rings.rs`) |
| `LEONIDA_NATIVE_RENDER_TIMES=1`, `=2`, `=0`, `=auto` | the card's clock for all frames, or for none; `=auto`: on Intel's cards as on all others (else a few of every 3,600, and on Intel's none) |
| `LEONIDA_NATIVE_RENDER_TIMES_NAMED=<n>` | how many kinds of work it names (36, and 14 kinds of draws) |
| `LEONIDA_NATIVE_RENDER_TOP_BUILD=1` | a trial: structures of instances are built as the engine asks (fast to build), not to be traced fast |
| `LEONIDA_NATIVE_INSIDE_AS_RX7000=0` | a Radeon 740M to 890M or 8000S inside a processor is not spared what an RX 7000 is (thin cables drawn wider, plants thrown up all at once, a question asked in every round of a loop), and has the shaders of the newer cards |
| `LEONIDA_NATIVE_PATCH_INSERTQ=0` | on processors without `insertq` (Intel's) each one the game runs is an exception done in software, some 4 microseconds each; without this the first one at a place makes that place a call to native code, some 4 nanoseconds |
| `LEONIDA_NATIVE_TARGETS_AHEAD=0` | the engine's own pictures for the entry to the world, some 650 at once, are each made when they are needed; without this a thread makes those of the last run while the game loads, as long as 2 GiB of the card stay free, and lets go what nobody wanted |
| `LEONIDA_NATIVE_STREAM_READS=0` | what the processor reads of the card's memory (constants that are copied, instances of structures) comes by plain loads, a few bytes over the bus at a time, and not 64 at once (`space.rs`, `copy_from_card`) |
| `LEONIDA_NATIVE_FILES_GO_FIRST=0` | the files' textures count as much as what DLSS, frame generation and the driver make for themselves when Windows puts something away for want of room; `=1`: they count less with every card, not only those of 8 GB and more |
| `LEONIDA_NATIVE_TARGET_SPARES=0` | a small texture the engine draws into (a lamp's shadow map) is always made when it is needed; without this one or two of each kind that comes again lie ready (`target_spares.rs`) |
| `LEONIDA_NATIVE_RAY_NOTES=0` | the engine's buffer for the notes of the console's builder of ray structures has memory, 64 MiB that nobody uses (`ray_notes.rs`) |
| `LEONIDA_NATIVE_HAIR_PIECES=0` | the engine's buffer of hair strands has memory as a whole, and not where its parts lie (`hair_pieces.rs`) |
| `LEONIDA_NATIVE_RENDER_VIEW_HEAPS=3` | three heaps of views from the start on a card with 10 GiB or less too, 30 MiB of it each; `=2`: two on any card, and one more when it is missed (`views/heaps.rs`) |
| `LEONIDA_NATIVE_BIAS_IN_LISTS=0` | every depth bias of a shadow is a pipeline of its own again (`list_bias.rs`) |
| `LEONIDA_NATIVE_FADES_FIRST=0` | the forms with the quad mask of what the start makes are made when something first fades, where no list has them (`Programs::fades`) |
| `LEONIDA_NATIVE_UPSCALER_ANSWERS_AT_ONCE=0` | the engine's questions to the upscaler (where the next picture lies within a pixel, and how many such places there are) wait until nobody records a picture with it, as before; without this only those to AMD's FSR, which answers them itself (`dlss.rs`, `asks_context`) |
| `LEONIDA_NATIVE_UNHELD=0` | the last job of a view looks without end for a thing the frame's map does not have, which stops the game; without this such a thing is left out of that view for the frame |
| `LEONIDA_NATIVE_CACHED_PARTS=0` | a block of 64 KiB in which a thread was at work while it was copied is copied again whole; without this only the parts of 2 KiB somebody was at |
| `LEONIDA_NATIVE_HEAPS_LATER=0` | a new heap for the files' textures has its memory when it is made, and whoever makes it stands for that; without this Windows finds it meanwhile (`Card::new_heap`) |
| `LEONIDA_NATIVE_HEAP_STAYS=0` | while the card is short of memory every empty heap of the files' textures goes at once; without this one of each kind stays five seconds for the next texture (`Heap::goes`) |
| `LEONIDA_NATIVE_SIZES_KNOWN=0` | the driver is asked for the bytes of every texture that is made; without this once for each shape |
| `LEONIDA_NATIVE_CACHED_LASTING_DIFF=1` | the lasting data is sent to the card only where it changed, not whole every frame (to compare) |
| `LEONIDA_NATIVE_RENDER_CACHED_CHECK=1` | looks for what the engine wrote into memory it shares with the card and never said it is done with (slow) |
| `LEONIDA_NATIVE_RENDER_LEAVE_OUT=<hash>,<hash>` | draws and dispatches with one of these programs (vertex, mesh, pixel or compute; 16 digits, `0x` before them or not) are left out, and their pipelines are not made; what is no hash is named in the log and passed over (`leave_out.rs`). The classic renderer's is `LEONIDA_LEAVE_OUT`. Not `LEONIDA_NATIVE_LEAVE_OUT`, the setting `leave_out` |
| `LEONIDA_NATIVE_RENDER_RTX50_LEAVE_OUT=0` | disables the GeForce RTX 50 list described in [environment variables](../../docs/environment-variables.md). Use this to measure `KEEP_EMPTY_UAV` on draws the list would skip |
| `LEONIDA_NATIVE_RENDER_RTX50_LEAVE_OUT_MAP=1` | adds the experimental map entry on GeForce RTX 50 while that list is enabled |
| `LEONIDA_NATIVE_RENDER_LOOK=<hash>+<hash>+rays` | with a `shot`: what these programs were given, word by word, what they wrote, and all that rays can hit |
| `LEONIDA_NATIVE_D3D12_DEBUG=1` | the debug layer of Direct3D (very slow) |
| `LEONIDA_NATIVE_D3D12_DRED=1`, `=draws` | when the card is lost, or on a Mac stands still: which command of which list it was at, by name, and of what size an indirect draw or dispatch was; every instance of a ray list is looked at (slow). `=draws`, on a Mac: every indirect draw is such a place too (slower). On a Mac the log also has what the card left out in the middle of a call |
| `LEONIDA_NATIVE_RENDER_SWAP=<folder>` | `<hash>.<stage>.dxil` in it run in the place of the pack's |
| `LEONIDA_NATIVE_RENDER_EVERY=<frames>` | how often the counts are logged |
| `LEONIDA_TUNE=0` | F1's **Recommended for your PC** has no **Measure** (the game tries settings by itself and proposes what helped; both engines, `docs/recommended-settings.md`) |
| `LEONIDA_NATIVE_RENDER_LATE_FILES=<ms>` | every texture of the files comes so much later (to find work that does not wait for one) |
| `LEONIDA_NATIVE_RENDER_LATE_FRAMES=<ms>` | the data of every frame is copied so much later (to find work that does not wait for it) |
| `LEONIDA_NATIVE_BUSY_THREADS=0` | no line of which threads are busy ("Busy threads") |
| `LEONIDA_NATIVE_LOCKS_HELD=1` | the log says every 15 s at the most how long the books and the jobs of the files' textures were held, and from which six places in the code longest (`slow.rs`, `Kept`) |
| `LEONIDA_NATIVE_RENDER_LOOKS=1` | while a long frame goes on, the log gets the stacks of all threads ("Long frames") |
| `LEONIDA_NATIVE_RENDER_WATCH=<width>x<height>x<format>` | logs every call, in every frame, that writes a texture of this size and format of the card's |

## Its neighbours

| | |
|---|---|
| `system/window.rs` | the window; it hears how large the pictures are |
| `system/memory.rs`, `streamed.rs` | the game's memory; the renderer hears of memory before it goes back (`memory_goes`), and lends the engine's own allocator for the device's few structures |
| `system/files.rs`, `reads.rs` | reads into textures (`landing`, `landed`) |
| `system/ending.rs` | the end when the card is lost, with what is known of it (`crash.rs`) |
| `engine/textures.rs` | the engine's streaming of textures, which names them by handles (`handles.rs`) |
| `streamline.rs` | the same pictures by NVIDIA's Streamline; its functions' shapes are an earlier port's own file (`crates/leonida-native-gpu/src/slfg/abi.rs`) |
| `generate.rs`, `dlssg.rs`, `fsr_generated.rs`, `screen_generated.rs` | `frame_generation`: pictures between the engine's frames, by DLSS or FSR ("Generated pictures") |
| `frames.rs` | which frame it is, how long one takes at least, what the log says about them |
| `pictures.rs` | pictures of the window for whoever asks |
| `libraries.rs` | what the game asks of the console's graphics libraries: the device, sizes of structures, the few that have a meaning here |
| `driver_profile.rs` | NVIDIA's profile for the program: room for all of its shaders; how busy the card is |
| `src/panels/` | what of ours lies over a picture |

## Upscalers

`upscaler.rs` has the player's choice and the engine's questions about it, `dlss.rs` the engine's calls to its upscaler, which are answered in a
list of ours where they stand.

| Setting | Environment | What it does |
|---|---|---|
| `upscaler` | `LEONIDA_NATIVE_UPSCALER` | `dlss`, `fsr`, `xess` (its `libxess.dll` in a folder `xess` beside `leonida.exe`), `dittosr` (its folder `dittosr` there), or `off` for none: the engine draws every pixel and its own upscaler only smooths edges (`LEONIDA_NATIVE_SCALE` and `scaling_mode` say another size; an output over 4,096 pixels wide or high keeps the engine's two thirds, as its list of lamps does not reach further). Not set: DLSS where the card has it, else FSR where its library is there, else the engine's own. `LEONIDA_NATIVE_UPSCALER=off` loads nothing of NVIDIA's or AMD's at all |
| `upscaler_mode` | `LEONIDA_NATIVE_UPSCALER_SCALE` | how much of the output's width and height is drawn: `quality` (two thirds) if not set |
| `ray_reconstruction` | `LEONIDA_NATIVE_RR` | DLSS takes the noise out of traced light too (`rr.rs`): `off` if not set |
| `rr_preset` | `LEONIDA_NATIVE_RR_PRESET` | the model for that, a letter: the library's own choice if not set |
| `rr_raw` | `LEONIDA_NATIVE_RR_RAW` | from the next start, with that: the five programs behind the reflections in their raw forms (`render.raw.pack`: random numbers of its own for every pixel and frame, no ray left out), and the picture cleaned for the library (`rr/light.rs`): `off` if not set |
| `dlss_preset` | `LEONIDA_NATIVE_DLSS_PRESET` | DLSS's model, a letter. Not set, or `auto` in the menu: K, and on an RTX 40 or 50 M at Performance and L at Ultra Performance, by the usual engine's own rule (`crates/leonida-gpu/src/dlss/by_mode.rs`, taken as it stands). A letter counts at every quality |
| `fsr4_int8` | `LEONIDA_NATIVE_FSR4_INT8` | from the next start: FSR with the player's `amd_fidelityfx_upscaler_dx12.dll` in `fsr4-int8` in the earlier port folder (`LEONIDA_NATIVE_HOME`, else `%LOCALAPPDATA%\an earlier port`), in a copy of AMD's folder, whichever of those below that is |
| `upscaler_sharpening` | `LEONIDA_NATIVE_SHARPENING` | how much the picture is sharpened after it (`sharpen.rs`), 0 to 1: 0.2 if not set. Nothing with the engine's own |
| `upscaler_sharpener` | `LEONIDA_NATIVE_SHARPENER` | with what after DLSS: `rcas`, `cas` or `nis` |

The first two count while the game runs: once a choice has stood for 1.2 s and the world is there, the engine is asked for its frame reset, which makes its
targets anew; the log says `upscaler: from now on ...` when it did. `LEONIDA_NATIVE_DLSS_PATH`, or the folder `dlss` beside the program, has `nvngx_dlss.dll`. AMD's `amd_fidelityfx_loader_dx12.dll` and
`amd_fidelityfx_upscaler_dx12.dll` are taken from the first folder with both (`fsr_files.rs`): the one `LEONIDA_NATIVE_FSR_PATH` names, `fsr` beside the program, `fsr` beside
`leonida.exe` (one folder above `native`), and what `an earlier port get-fsr` fetches, `amd-fidelityfx` in the earlier port folder, once all three of its files are there. The log names
the folders it passed by, or, where there is none, all it looked in. AMD's library records with the older kind of barriers, so what it reads leaves home for
`SHADER_RESOURCE` and what it writes for `UNORDERED_ACCESS`, and all of it is at home again behind it. (With `LEONIDA_NATIVE_FSR_PATH` and `LEONIDA_NATIVE_D3D_DEBUG=1` a test has AMD's library do that
under Direct3D's debug layer: no complaint on an NVIDIA card. FSR 4, which wants a card of AMD's, was not tested so.) FSR sharpens by itself, with the same strength.

Ray Reconstruction wants `nvngx_dlssd.dll` beside `nvngx_dlss.dll`. Older fetches of `an earlier port get-dlss` lack it; the driver may have models of its own instead. If the
library has none and no folder has the file, the log and F1 say that it is missing. It needs the surfaces' colours, normals and roughness, how far mirrored light
went, and the camera; all of those are the engine's, found by the formats of its targets and by a few of its programs. What is not found is said once
(`Ray Reconstruction: a picture without it`). Up to eight such pictures in a row are the engine's own, stretched (`stretch.rs`); from the ninth on DLSS
makes them alone. That takes memory of its own, up to half a gigabyte at 3840x2160, which goes back once Ray Reconstruction has made every
picture for five seconds (or 300 pictures, if those are over sooner). It can be switched while the game runs, but the engine's own two
filters of mirrored light can only be left off if it is on at the start. With them goes what else keeps
the model from seeing the rays themselves (`raw_reflections` in `leonida-native-game`): light of earlier frames, and one ray for four points. (Until version
2.2.6 the rays of screen space went too. But a lit sign is bright in the picture and dark in the rays' scene: it was missing on the wet road before it. So
rays look at the picture first, and a point the picture shows is lit as it is there; the engine would trust the picture for that only eight frames behind a
cut, so it is told to at once.) The
engine's own budget still says how many of the points get a ray, but its passes for reflections work on four times as many, and up to four times the rays
are traced where the budget allows it. The last of the engine's four presets has that grid by itself. What it costs is not measured.
Once Ray Reconstruction is off, given up, DLSS is not the upscaler, or it made no picture for 300 frames, the filters and all of that are back from the next
frame on (`rr/filters.rs`; the log: `the engine's own filters of reflections are back`), but for the finer grid, which stays until the game ends, and the step that makes a half grid larger, which has nothing to do there (`engine/full_reflections.rs`): F1 says so.
What it does now stands beside its row in F1, with the reason if it does nothing (`rr::state`), and short behind the upscaler's name in F3: `+ RR`,
`+ RR (RESTART)` (switched on during play, so the engine's filters run too), `NO RR`.

What the model gets besides, each found by a program of the engine's and each by itself: what one of them lacks is said once, and the picture is made without it.

* **As much mirrored light as there is** (`rr/energy.rs`, `rr_energy.hlsl`): the engine presses bright samples together before it takes their mean. Its resolve
  without its filters writes them as they are, and their plain mean is brighter than the engine's picture. So right behind it each traced point's own sample is
  scaled by its weight in that mean. Only with the engine's filters off. The log: `mirrored light is as bright as the engine makes it`, or `may be too bright`
  and why.
* **Dull surfaces without their grain** (`rr/energy.rs`, `rr_energy.hlsl` with `GRAIN`), only with raw reflections: with a ray of its own for each point the
  model leaves much of a dull floor's grain at rest. So a point shows the weighted average of the rays of its own surface around it, no wider than the
  surface spreads what it mirrors (by how rough it is, how far the ray went and how far the eye is): 9 x 9 points, then one in four of 17 x 17 where it
  spreads wider. What mirrors sharply is as its rays gave it, to the bit. Four bytes a point of the card's memory. The log: `dull surfaces show the average of
  their rays`, or `keep their grain` and why. `LEONIDA_NATIVE_RR_RAW_GRAIN=0` turns it off. Not seen in the game yet, nor its time on the card measured.
* **Each point's own ray in glass and water** (`rr/own.rs`, `rr_own.hlsl`): the engine's resolves of those take bits of the ray's word for which of four points
  it went from. With a ray for each point they are 0, and three of four points get a neighbour's sample, so that what a window mirrors is blurred before the
  model sees it. Right behind them each point with a ray gets its own sample. Only with the engine's filters off. The log: `glass and water mirror by each
  point's own ray`, or `stays blurred` and why.
* **Glass** (`rr/glass.rs`, `rr_glass.hlsl`): where the engine lays glass over the picture, the guides say how the glass mirrors, how it is turned, how rough it
  is and how far its mirrored light went, in place of what lies behind it. The log: `knows of glass`.
* **How far mirrored light went** (`guides.hlsl`): with a ray for each pixel, one that left the scene counts as far away, and a point the engine left out for its
  budget takes the distance of a neighbour on the same surface. Without that both would move as the mirror itself does, and be smeared as the camera turns.
* **How mirrored light moves** (`rr/motion.rs`, `rr_motion.hlsl`): where the mirrored thing was in the picture before, from how far the light went and both
  cameras. DLSS gets that in place of the distance. Only with a camera that fits the picture exactly, and a picture of Ray Reconstruction right before.
* **How mirrored things move by themselves** (`rr/objects.rs`, `rr_objects.hlsl`): the ray's hit names an instance of the scene it was traced in; where that
  instance stood in the scene before is added to the above. The last four scenes are kept for it, on the card.
* **Water** (`rr/water.rs`, `rr_water.hlsl`): the same guides as for glass, for its surface. Glass before water goes over it. The log: `knows of water`.
* **Raw reflections** (`rr_raw`, "a contributor RR", off by default; from an earlier port and an earlier port). Five programs run in another form while the engine's filters are off
  (`rr::raw`): the three that begin rays take their two random numbers from a hash of the pixel and the frame in place of a table of 128 by 128 that repeats
  (`leonida-native-shader`, `emit/lower/raw_rays.rs`), the one that leaves rays out for the budget keeps all of them, and the one that says which points get a ray takes
  those that are certain in place of a moving pattern (`leonida-native-pack`, `build.rs`). They bind what the usual ones bind. `leonida.exe` makes them into
  `render.raw.pack` at the first start with both rows on, within seconds; `render.pack` stays. With them go twenty-one programs of the light
  (`emit/lower/raw_light.rs`). The engine's filters average its random places over many frames; without them the darkest corners and small shadows move by themselves,
  because a pixel draws from the same few places again and again. In the raw form the light's probes look at the 64 places of their tile one after another, sixteen
  in a round, and the table of random numbers moves on by some texels every eight frames, once each of its eight layers was read: nineteen programs get the count of
  the frames for that (`Source::Frames`), beside what the usual ones bind. For the same reason a corner is shaded by four cones a quarter of a turn apart where the
  engine traces one, and glossy light comes from the four probes around the pixel by their weights where it draws one of them. Without that file, or until the
  card's driver has made them, the usual
  ones run. The picture goes to DLSS without values no light has, and with a mask of lone bright points, or the engine's own mask, whose earlier frames count for
  little (`rr/light.rs`, `rr_light.hlsl`). The log: `knows of a clean picture`. More rays cost time; how much, and how it looks, is not measured here.

Not here, though Classic has it: the smudges of glass, and how many rays a point gets by how far away or rough it is.
Classic changes the engine's own programs for those as it translates them with Ray Reconstruction on. The pack is made without that, once for every player. For
the smudges the same converter would do it here too: with `LEONIDA_NATIVE_RR=1` 151 pixel programs come out otherwise (all pass the validator), and three replacements
of ours do not fit any more. So it takes a second, small pack for Ray Reconstruction, or every player's pack made anew; and the renderer would have to give
those programs a place to write to, which is nought now, and hand it to DLSS.

## Light by rays of our own

`path_tracing` (F1 > Quality, Shadows, light and reflections; `LEONIDA_NATIVE_PATH_TRACING=off|lite|full`) is an experiment and off by itself. The engine adds
all light up from textures: one with the light from other surfaces, one with the sun's shadow. With the option on it is given two of ours
(`engine/path_tracing`), which programs of ours fill right before with rays through the engine's own structures (`render/path_tracing`,
`shaders/path_tracing`):

| program | mode | what it makes |
|---|---|---|
| `contact` | `lite` | the engine's light from other surfaces, less where something stands within 1.75 m of a surface: two rays a point, as far as 100 m |
| `guide_fill` | both | how far away what a smooth surface mirrors is, for Ray Reconstruction, where the engine's rays say nothing |
| `sun_shadow` | `full` | the sun's shadow: two rays a point, leaves and fences as their pictures cut them out, the ground's own height, the clouds' shadow |
| `bounce` | `full` | contact, and what stands within 8 m sends on: the light of the engine's own probes there, and the sun's |

- **When it runs.** Only with DLSS Ray Reconstruction, for the rays are few and nothing else here cleans them, and where ordinary programs trace rays (DXR 1.1). The
  game's program is changed at a start with the option on and at no other: ten places of five bytes, all compared first with 46 others the hooks rest on, and one
  for the plants. After that a change counts from the engine's next reset on, which is asked for. Off at the start, nothing of it is there, and what is asked in
  a frame is one word at each place.
- **What the engine is given** is decided by whether the frame before was filled; what was given is filled in any case, with the engine's own light if rays
  do not go. So the first picture after a reset is the engine's.
- **The heap's places.** The sun's program finds pictures and corners of what it meets by numbers in the engine's records. It looks at a table first with what each
  place of the heap shows (`slots.rs`), which is read anew only where a view changed. What it cannot read counts as the engine's own shadow.
- **The sun's inputs** (`sun.rs`) are those of the engine's own dispatches for the sun's shadow, known by their programs. At night, when the light in the
  sky is the moon's, the shadow stays the engine's. So it does while the clouds' shadow cannot be read.
- **Plants.** While the sun is traced, the scene for the rays has all plants, and those within 48 m bend with the wind.

To compare: `LEONIDA_NATIVE_PATH_TRACING_SPLIT=0.5` leaves the left half of the picture as the engine has it. `LEONIDA_NATIVE_PATH_TRACING_CLOUDS=0` and
`LEONIDA_NATIVE_PATH_TRACING_PLANTS=0` leave out the clouds' shadow and what is done for plants. In the log, `path tracing: the first shadow of the sun by rays`
says that it runs, and each reason for which a picture stays the engine's is there once.

Measured in the game on 30/12/2026, RTX 4070 Laptop (8 GB), 2560x1440, DLSS Quality, Ray Reconstruction on in all, a drive by day and by night at 220 km/h: off 30.1 and
30.3 frames a second, `lite` 29.9, `full` 28.3 and 28.8. Without Ray Reconstruction the same drive had 36.5. No fault was seen in 123 pictures of such a drive, one a
second, with the left half as the engine has it. Not looked at yet: on foot, indoors, people close by.

## Generated pictures

`frame_generation` (`LEONIDA_NATIVE_FRAME_GENERATION`) says how many there are to each of the engine's frames, `frame_generator` (`LEONIDA_NATIVE_FRAME_GENERATOR`; left open, FSR on a Mac, else MVFG: `docs/macos.md`) who makes
them. Both count while the game runs.

| | `dlss` | `fsr` | `xess` |
|---|---|---|---|
| Made by | `nvngx_dlssg.dll`, looked for where DLSS's libraries are (`dlssg.rs`) | `amd_fidelityfx_framegeneration_dx12.dll` beside AMD's other two, in the folder those are taken from (`fsr_generated.rs`) | `libxess_fg.dll` with `libxell.dll`: `LEONIDA_NATIVE_XESS_PATH`, `xess` beside the program or `leonida.exe`, or what `mandy get-xess` fetches (`xess.rs`) |
| Cards | those the driver offers it for | those AMD's library has a version for: the log's line `FSR: ready` names them | any the library takes; on those that are not Intel's it makes one picture |
| To a frame | as many as the driver says, at most 5 | 1 | as many as its swap chain says, at most 3 |

Not set, it is DLSS where that is offered, else FSR where its library is there. `dlss` is the same, and F1 says who does it instead (FSR, or MVFG where AMD's library is not there; the usual engine has nobody then). If one fails eight times in a row it is given up until the next start, with
the reason in the log; the other goes on only if none was named, or DLSS was. A size a library refuses to begin with is not tried again, and the menu says so.

* Depth, movements and camera are gathered where the engine calls DLSS or FSR to make its picture as large as the screen; it does not matter which of the two. With
  `upscaler = off` the engine calls neither, so there is nothing to make pictures of: none are made, and the menu says why.
* The interface is laid over each picture afterwards and does not go through a generator. (At 3840x2160 with `LEONIDA_NATIVE_INTERFACE_APART=0` it is in the picture, and does.)
* The window shows them at even steps by a thread of ours, for both alike, unless Streamline makes DLSS's (`streamline.rs`). AMD's own swap chain and its pacing are not used.
* With `frame_generator = fsr` at the start Streamline is not begun: the window would be its own. Changed to that while Streamline runs, it counts from the next start.
* On a card of AMD's or Intel's under Windows, FSR and XeSS make none to the world's first 120 frames, nor to the 120 after a loading screen: those are shown as they are
  (`LEONIDA_FSR_FG_HOLD_FRAMES`: another number, on any card; 0: none). Some of AMD's cards stopped there in another port, while the world was still being made.
* On a screen in HDR FSR is told that the picture is in PQ, up to 10000 nits.
* Intel's is another kind: a swap chain of its own that stands in place of the window's and makes the pictures at the present, and shows them at their times itself. So the
  window's buffers are made anew when it is chosen or left, which it can be at any time. It needs Intel's library for low latency (XeLL), and NVIDIA's Reflex rests as long. That
  library is told of the frames in Reflex's place, and holds a tick of the game back before it reads the pads: the line "XeLL: N sleeps before a tick" says for how long. It is
  only taken by name. Frame Warp stands aside and `sync_interval` does not count. With black
  beside the picture in the window it is told where the picture lies, and leaves the rest as it is.
* `LEONIDA_NATIVE_FG_RECT=<top>,<bottom>` (pixels, or `%` of the height) has FSR make only what is between those rows, for a picture with bars.
* FSR gets each frame's depth as the camera of the frame before saw it (`shaders/earlier_depth.hlsl`). It takes a place to have been as far away in the last frame as
  in this one. The road that comes out from under a car driving on is nearer than the car by then, so for FSR it had been before the car, and the car's back was drawn on
  it a second time. What stands still was where the two cameras say; what moved otherwise by its movement keeps its depth. Without a camera before it, it is the frame's own.
  A shadow under a car lies on the road, whose movement it has, but goes with the car: FSR drew it again behind the car, with the exhausts over it. So where the picture
  before does not fit a standing place by its movement, and does by the movement of what drives above it (up to a fifth of the picture), the place gets that one. For
  this the last picture is kept (8 MB at 1920x1080).
* Frame Warp stands aside while FSR makes them.

Tested for FSR: what the library is given, and, where `LEONIDA_NATIVE_FSR_PATH` names a folder with it, that AMD's library puts a square that moves in the middle of its way and draws no
second car on the road under one, and (`LEONIDA_NATIVE_DLSSG=fsr`) that a window nobody sees gets its pictures between ours. That was on an NVIDIA card, not in HDR.

## Frame Warp

`warp.rs`, for `frame_warp = on` (`LEONIDA_NATIVE_FRAME_WARP=1`), on cards that have DLSS. Right before a picture is shown it is turned to where the camera looks by
then. The player's own `nvngx_latewarp.dll`, version 310, does it; it is looked for where DLSS's libraries are.

* Whether the player looks through the camera is known from the game's own look function, whoever turns it: `mouselook.rs` watches it, or an earlier port tells. While
  nobody looks nothing is turned.
* What the mouse and the right stick said after the engine read its camera comes from `leonida-native-input`'s `aim.rs`; `warp/foretell.rs` makes an angle of it. By
  how much a count of the mouse turns the camera is checked against the camera itself, and until that is known nothing is turned. The stick is read once a
  frame, while a frame's camera is noted as its lists are written, so between two cameras there are none, one or two readings: the stick's mean is over the
  time that was read. (Taken over the time between cameras, the turn jumped between nothing and all of it from picture to picture: up to a degree.)
* `frame_warp_reach` (`LEONIDA_NATIVE_FRAME_WARP_MAX_DEG`) is the most a picture is turned, 1.9 degrees if not set: from 2 on NVIDIA's library works another way, which can
  leave holes.
* `warp_edges.hlsl` lays 96 mirrored pixels around the picture, so that the strip a turn brings into view shows something.
* The interface and the panels are laid over it afterwards and stay where they are. (At 3840x2160 with `LEONIDA_NATIVE_INTERFACE_APART=0` it is in the picture, and turns too.)
* With DLSS frame generation the engine's picture is turned before the others are made from it, only about the eye, and `warp_field.hlsl` writes for DLSS where
  everything went. If DLSS refuses that, pictures of that size are not turned any more. Streamline is told the same. With FSR's nothing is turned.

`LEONIDA_NATIVE_FRAME_WARP_...`, for trying: `WITH_FG=0` (not with generated pictures), `FG_FIELD=0` (DLSS is not told), `EDGE_PAD=<0 to 256>`, `ORBIT` and `PITCH` (the
camera behind a person moves as it turns), `INPUT_DELAY_MS`, `TRACE=1` (every turn in the log). The log says `Frame Warp: turns the pictures now` at the
first one, and with the figures how many there were and how it stands. Nobody has yet seen the game run with it.

## Not done yet

* XeSS as the upscaler. Its frame generation is there; in the game it has been tried on one NVIDIA card (2x, no HDR), and on none of AMD's or Intel's.
* Frame generation through Streamline has not been seen in the game yet.
* HDR and Reflex are there, but only their parts are tested: nobody has yet seen the game run with them.
* What an earlier port tells Ray Reconstruction besides: smudges of glass, colours before what is seen through.
* HDR on a screen that has it: only the shader is tested, and the engine is told that there is none.
