# Mandy on a Mac (not finished)

Mandy is a Windows program. On an Apple Silicon Mac it runs under CrossOver's Wine with Apple's D3DMetal, which makes Metal of Direct3D 12; Rosetta 2 runs
its x86-64 code. The way there is [WinMac](https://github.com/sahib453/WinMac)'s, and so is much of what is known about it ("What comes from WinMac", at the end).

**Where it stands.** Only the native engine ([native-engine.md](native-engine.md)) has been tried in play, on one Mac (M4 Max, 36 GB, macOS 26.7, D3DMetal 4.0 beta 4).
It reaches the world and holds the 30 frames a second it is limited to (Series S, 1920x1080 by the game's own upscaler): 29.6 over a minute in the
city at noon without ray tracing, 30.0 and 29.5 with it, by a script that stands still, and less while pipelines are still being compiled. In 12 of 25 starts
the card read an address where nothing is, and twice that took the Mac's whole screen with it; since the reason was found and gone round, none of 19 starts did ("When the card gives up", below). Without rays what lies in the shade is nearly black. Clothes and roads were black until their mesh programs
fitted Metal's 32 KiB (below); in the two places looked at since, nothing is. By night, in fog and in heavy rain, one street corner was looked at from three sides: lamps,
signs and headlights light what they should, roads and skin are wet, at 26.7 to 30.0 frames a second. Falling drops could not be made out for certain in still pictures. A tour of
fifteen stops in the city (760 s, with rays) had 28.8 or more at thirteen of them, 26.2 at one, and 16.3 at one where programs were compiled for 8 s in one frame; the next one 30.0 at
thirteen, 28.6 at one and 25.5 at one, where the camera stood lower and saw down the street. Views that full come to some 25 in both. Those starts had
`LEONIDA_NATIVE_RENDER_PREPARE=0`, with which the pipelines are compiled as they are first drawn with. It has been played by hand for an hour, on that Mac, with no address fault
in the system's log. The launcher runs there as a program of the Mac's own ("The launcher", below); what is given out is built for Windows alone.
On a PC nothing of this counts: it goes by `wine_get_host_version` (`on_mac`) or by the kind of card.

## Building it on a Mac

What is given out is built with MSVC. On a Mac the target is `x86_64-pc-windows-gnullvm`: it keeps Rust's thread-locals in static TLS as MSVC's does, which
the loader relies on. `.cargo/config.toml` names the linker, the C compiler and what runs the tests, all in `tools/macos`:

| | |
|---|---|
| `gnullvm-cc.sh` | Homebrew's clang and lld with its mingw-w64: `brew install llvm lld mingw-w64` |
| `dxc-wine.sh` | Microsoft's `dxc.exe` under Wine: it signs what it compiles, which the layer asks for. A few programs are changed behind it with the two libraries beside it (`mended` in `leonida-native-pc`'s `build.rs`), which goes by way of `wine-run.sh` |
| `wine-run.sh` | runs what `cargo test` and `cargo run` built, with D3DMetal's `d3d12` |

They look for Wine in `target/wine-cx` and for the compiler in `target/dxc` (a release of DirectXShaderCompiler); `WINE`, `WINEPREFIX` and `DXC_EXE` name others. Wine is
CrossOver's, built from CodeWeavers' source; a stock Wine will not do for D3DMetal. D3DMetal comes from Apple's Game Porting Toolkit: everybody
downloads it from Apple, and nothing of it may be in this repository. `d3dmetal-package.sh <Apple's image> <out.tar.xz>` packs what Mandy needs of that image, with Apple's
licence, for the launcher to fetch: only version 4.0 beta 4, only as Apple signed it, and the same bytes each time. (The licence lets it be handed on for non-commercial
purposes only.)

```sh
export DXC="$PWD/tools/macos/dxc-wine.sh"
cd native
cargo build --release -p leonida-native -p leonida-native-pack --target x86_64-pc-windows-gnullvm
cargo test -p leonida-native-pc --target x86_64-pc-windows-gnullvm --lib -- render::space
```

## Playing

`tools/macos/mandy.sh` starts it, once it knows the game's folder and Mandy's own program:

```sh
MANDY_GAME_DIR="/path/to/the game" MANDY_PROGRAM="/path/to/the folder with leonida.exe" tools/macos/mandy.sh
```

Both can stand in `~/Library/Application Support/Mandy/mandy.conf`, a line `NAME=value` each, as can any `LEONIDA_*`. Saves, cache, logs and the Wine prefix are in
the same folder. It looks first whether Wine, D3DMetal, Microsoft's `d3dcompiler_47.dll`, the game and the program are there and names all that is not (`mandy.sh check` does only
that). `tools/macos/make-app.sh --program "/path/to/the folder with leonida.exe"` makes `target/macos/Mandy.app` of it, for a double click: it asks once where the game is and says
in a window what is missing. It is for the Mac it was made on. Where there is no `settings.ini` yet, a start writes one for the picture (`data/7952987A`; the menu, F1, changes it, which no variable would let it): 2560x1440 made by
MetalFX of 1280x720, or on a MacBook's own screen 2304x1440 of 1152x720, one generated picture to a frame. It also tells Wine once to use the screen's own pixels (`RetinaMode`): else it draws for a screen of half the
size each way. The console is the one the menu was told last, else Series S; `MANDY_CONSOLE` goes before both. A first start makes `render.pack`, some six minutes, and then compiles the pipelines, about 110,000 ("Pipelines before play" in PC_RENDER.md): 7 min 33 s on that Mac with 10 threads on 28 December 2026, a sixth of them known to D3DMetal from play before, and 4.3 GB in D3DMetal's own file. Whoever breaks off goes on there the next time. Compiled in play each new one held the picture up for some 0.4 s. In the launcher "Compile only" under PLAY and "Compile now" on MAC SETUP do that and begin no game (`LEONIDA_NATIVE_RENDER_PREPARE=only`). How long the rest takes begins there with what was measured on that Mac, and the bar goes by the time: the largest go first and count once they are done, and most of the others take next to none (`Speed` in `prepare.rs`); a small window (`tools/macos/progress.js`) says how far it is until the game has one.
`tools/macos/tests` tests all three with a made-up Wine.

**The game begins in a window** with nearly all of the screen, as other programs do on a Mac: its green button gives it a full screen of its own, right below the camera. (The menu's "Borderless" covers the screen by itself and
has no such button; what is chosen there or in the launcher stays.) Command-Q ends the game as the red button does. Wine itself knows Option-Command-Q and the Dock's "Quit" alone, and would take
the program away whatever it was saving: they end it in the same way now (`wish` in `system/window.rs`). The launcher reads a byte of the game as it opens (`ask_for_the_game` in `mac.rs`), so that macOS
asks for the folder then and not over a game that has just begun. It asks again for an app that was made anew: `make-app.sh` signs it without a certificate, and macOS knows it by its contents alone.

### The launcher

It is built for the Mac itself, and starts the game through the `mandy.sh` that lies beside it in the app, which stays the one place that knows Wine (`launcher/src-tauri/src/mac.rs`):

```sh
cd launcher && pnpm install --frozen-lockfile && pnpm build && (cd src-tauri && cargo build --release --locked) && cd ..
tools/macos/make-app.sh --program "/path/to/the folder with leonida.exe" --launcher launcher/src-tauri/target/release/leonida-launcher
```

That `Mandy.app` has its icon in the Dock, and nothing of Apple's, Microsoft's or the game's in it. It plays with the native engine alone, takes the folders and the console `mandy.sh` had before it, and
shows the settings a Mac has (`ON_A_MAC` in `crates/leonida-game/src/settings.rs`): DLSS is called MetalFX there, which is what answers to that name. Its advice goes by the chip. Of Windows' packages it
fetches AMD's frame generation alone; the others (SDL, Direct3D's own files, NVIDIA's) are neither fetched nor missed. **An engine in `scripts/native` of the program's folder goes over the one in `native/`** at the launcher's start, as after an update: a published folder with an engine built here in
`native/` loses the latter so, and `make-app.sh` makes no app of one. Tried twice on 28 December 2026: from PLAY to the world 31 and 26 s, from STOP to no program left 3 and 8 s, no address fault.

### What is given out

`tools/macos/build-release.sh --wine wine.tar.xz --from "/path/to/a release's folder" Mandy.pkg` makes an installer with a `Mandy.app` for any Mac with Apple Silicon and macOS 26. It is the only file a release has for a Mac (`make-dmg.sh` still makes a disk image of the same app, which is not given out). In it are the launcher, Mandy's
program and Wine (35 MB packed); nothing of Apple's, Microsoft's compiler or the game's. `make-app.sh --whole` and `make-pkg.sh` look for that, and for the name of its maker's folder in what was built.

| | |
|---|---|
| `wine-package.sh` | packs a Wine that WinMac's `build-crossover-wine.sh` built, without the files D3DMetal puts in their place, debug data or its maker's name. It has to be offered with where its source is (`SOURCES.txt` in it, an address for each library) and with the licence of each of them (`licenses/`): without one of those it packs nothing |
| `parts.sh` | in the app: puts Wine and D3DMetal into `~/Library/Application Support/Mandy`. Nothing is written into the app, which would no longer be as it was signed |
| `dmg/` | the window the image opens in: `background.html` and the picture `background.sh` makes of it, and the places of the icons, which `layout.sh` has the Finder write down |
| `make-pkg.sh` | the installer: the app goes into the player's own `~/Applications`, which wants no password, never over a `Mandy.app` elsewhere, and nothing else is run. What an installer writes is not marked as downloaded, so macOS should want "Open Anyway" for the installer alone (not seen yet) |
| `d3dmetal-package.sh` | see above. The launcher fetches the package it made of 4.0 beta 4 from this site's packages (`generic/d3dmetal/4.0-beta4`), and takes that one file alone, by its SHA-256 |

The launcher does the rest at the first PLAY (`launcher/src-tauri/src/mac_parts.rs`): it unpacks Wine and fetches Microsoft's compiler, as on Linux, and D3DMetal. Where that cannot be fetched the player gets the Game Porting Toolkit from
[Apple's page](https://developer.apple.com/games/game-porting-toolkit/), for which an Apple account is enough. The launcher sees it among the downloads, or the player names the file; only version 4.0 beta 4 is
taken, and only as Apple signed it. An app with another Wine in it gives the player's folder that one at the next PLAY, with the D3DMetal that is there.

Tried on 29 December 2026 on the Mac above, with an empty home folder and Apple's image among the downloads: from the first PLAY to the game's first screen without anything else to do, and not a byte of
the app was changed by it. On another Mac it has not been tried. With
Metal's own store of programs put aside, and all but 13.7 GB of the memory held by another program, it took 13 minutes from PLAY to that screen: 6.1 of them for 110,143 pipelines. The game had 6.9 GB at the most
until then, and macOS was never short of memory (its pressure level stayed 1).

**Rosetta** is not on every Mac, and Wine needs it. PLAY looks for it first, by running a program for Intel that does nothing (`ensure_rosetta` in `mac_parts.rs`). Where that fails it says so, and puts the line that
gets it on the clipboard: `softwareupdate --install-rosetta`. Seen with the answer turned round, on a Mac that has it.

**macOS may say that support for Intel-based apps is ending**, as Mandy starts (seen on macOS 26.7.3). That is about Wine, D3DMetal and the game, which are x86-64 programs; `Mandy.app` itself is not one. Nothing
has to be done about it now: [Apple has Rosetta](https://support.apple.com/en-us/102527) on every Mac with Apple Silicon up to macOS 27. From macOS 28 on it is to be there for certain older games alone, so Mandy as it is built today is
not to be expected to start there.

Nobody's certificate has signed the app. macOS says so at the first start and does not open it: System Settings, Privacy & Security, "Open Anyway".

**The launcher updates itself** (`updater/mac_app.rs`), as on Windows: the same places say which version there is. They agree on the sum of
`mandy-win64.zip`; that zip is fetched first, and its `macos/SHA256SUMS.txt` (`make-release.ps1 -MacFile`) says what `Mandy.pkg` has to be, which lies beside it at every place, as the Linux launcher does. A release whose page names no `Mandy.pkg`
is none for a Mac. The installer is opened (`pkgutil --expand-full`) and not run. The new app is put beside the old one, has to be
signed as it was made, of that version, and to start once (`--starts`) before it takes its place; whatever fails, the old one stays. `--places` of `build-release.sh` names the list of places; an app built without it asks nobody. Mandy
does not update itself out of its disk image or where macOS runs it from a place of its own: it says to drag it into Applications. Rehearsed on 29 December 2026 with a made-up forge and a disk image, before it was the installer, in `~/Applications` too: 6 s, the settings were there,
macOS asked nothing; with a wrong sum nothing changed. Not seen: an app that a browser had downloaded, and one that macOS keeps from changing apps ("App Management").

**Memory before a start.** The game takes up to 21 GiB of a Mac with 36 (its own and the card's together, Series X), and keeps fewer textures with less. When less is free, PLAY names the programs
that hold 400 MiB and more, each with all it started (`launcher/src-tauri/src/hungry.rs`, by `top`'s figures, which count what macOS packed away). Those the player picks are asked to quit as from
their own menu, and one that stays, for unsaved work, is named before the game starts. None is ended by force. It is asked once while the launcher is open.

**A window of the launcher in sight costs the game frames**, though nothing moves in it. The same street at noon, Series X, 1280x720 shown at 2560x1440 over the whole screen, frames a second of the engine some 15 to 25 s after the world was there:

| | starts | |
|---|---|---|
| no launcher | 2 | 25.4 to 26.1 |
| the launcher behind the game | 3 | 22.8 to 23.4 |
| the launcher minimised once the game is up | 2 | 24.6 to 26.5 |

The Mac's window server took 45 % of a core with that window and 19 % without. So on a Mac the launcher minimises itself during play unless the player says otherwise (`minimizesByDefault` in `playWindow.svelte.ts`).

**macOS leaves the keyboard with the launcher** after a click on PLAY, minimised or not: the game stood over the whole screen and was not the program in front. So the launcher puts it there as soon as it has a window, unless the player went elsewhere
meanwhile (`hand_over` in `mac.rs`). Seen in one start: 8 s after PLAY the game was in front and stayed there; after STOP the launcher was.

## What is other there

Measured on the Mac above unless it says otherwise.

* **A pipeline that cannot be made is made all the same.** D3DMetal says yes, writes `marking PSO as no-op` into the log and draws nothing with it.
* **Raw views of a buffer of 4 GiB or more read nought** ("Memory" in [PC_RENDER.md](../native/docs/PC_RENDER.md)). The card got stuck in the world until the engine's
  buffers were made shorter there, and has not since.
* **A writable image has no size unless its level is named.** HLSL's compiler names none, for there is one alone; D3DMetal then says nought by nought, and the sun's shadows had
  the edges of the tiles they are reckoned in. The packs for Macs name level 0. WinMac does so for one program only, because with all of them it saw speckles on
  skin; here it is all of them, and a face from a metre away has none, by day and by night.
* **Programs are compiled for Macs alone** (`amd-32-later-mac`, [the pack's README](../native/pack/README.md)): the order of an export's values, the `HASH` part, the level of a writable image, the order of a mesh program's values, the clip distances.
* **Mesh programs hand on 32 KiB at most, and Metal counts more than D3D12**: the gaps between the values too. The packs for Macs put the values in the order with the
  smallest gaps where they would not fit, and where that is not enough leave out the clip distances that never clip. 67 of 8,765 mesh programs do not fit even so, and are not
  made. None of them was asked for on that tour; with the order alone it was 6 pairs of a mesh and a pixel program, and 33,305 draws were left out.
* **A structure for rays cannot be built in a reserved buffer**: D3DMetal dies of it ("Structures for rays" in PC_RENDER.md). In one with memory of its own, rays
  hit what they should in the tests, and light the shade in play. With ray tracing off none are built but the two with nothing in them, one of which has a triangle: those have
  memory of their own. The first start with them stands still while their programs are compiled, once for 130 s: that is no
  stuck card (it is at rest), and the next start has them.
* **The card's memory is the Mac's**, and D3DMetal's figure for it (28 GiB of 36) counts neither the game's own memory nor other programs. Going by it the engine kept textures
  nobody showed any more: 14,725 MiB on the card at the end of that tour, more than ever before, and 4,882 MiB of the Mac free. Now it goes by what is free of the Mac as well, and gives
  empty heaps back ("A limit for the card's memory" in PC_RENDER.md): on the same tour the card had 14,371 MiB at the most and 12,840 at the end, with 5,667 free. (One run of each.) Longer
  play, and a Mac with less memory, have not been tried.
* **DLSS is to be had, and is MetalFX.** D3DMetal brings a bridge that answers to NVIDIA's names (`nvngx-on-metalfx.dll`). It wants to be found as `nvngx`, which `mandy.sh` sees to
  with links in a folder of its own (`WINEDLLPATH`), and says it has nothing until files with the names of NVIDIA's models are there: empty ones do. `dlss.rs` asks it like the driver's
  part. In play it made 1920x1080 of 960x544 at 30 frames a second, as sharp to the eye as the game's own upscaler from two thirds. It says it takes the noise out of rays as well, which
  has not been tried. Its frame generation makes one picture to a frame, and refuses all of them (`0xbad00000`) without a place to copy the engine's own picture to
  (`DLSSG.OutputReal`), which NVIDIA's part may go without: `dlssg.rs` gives it one on a Mac. Behind MetalFX it and Mandy's own (MVFG) both had 60 pictures a second shown for 30, as even as
  each other by the card's clock. While the camera moves, one in some 27 of Apple's pictures has a black band across the left half of the middle row (960 by 16 texels of 1920 by 1080)
  and black dots every 16 texels below it: about two a second, in every one of eight films of the window, some 13 of the engine's frames apart. Neither waits before, between or behind its
  work, nor showing it later, other jitter, sizes or camera flags, the picture filled in beforehand, or either value of `D3DM_MTL4` changed that; without generated pictures, and with MVFG,
  there was none. Around hair every other picture is torn when the camera turns fast. So Apple's makes them only if it is asked for (F1, or `LEONIDA_NATIVE_FRAME_GENERATOR=dlss`). WinMac calls
  MetalFX itself, not by this bridge. With `D3DM_ENABLE_METALFX=1` the card says it is NVIDIA's, and all programs would be made anew for one: it is not set, and not needed.
* **AMD's frame generation runs on D3DMetal, and is what a Mac takes by itself.** FSR 3.1.6, one picture to a frame, seen on an M4 Max at 1728x1080 made of 864x544 and of 1152x720: hair, arms and shadows
  stay whole while the camera turns; what is left is a thin outline, and fingers that break up in a run, at some 26 of the engine's frames a second. Its three files (87 MB) are AMD's, and the launcher
  fetches them from AMD's repository into `fsr` in Mandy's own folder (`~/Library/Application Support/Mandy`), checks their SHA-256, and `mandy.sh` names the folder. They are not part of the app.
  Without them Mandy's own (MVFG) makes the pictures. Its upscaler is not offered on a Mac: it was not tried.
* **Mandy's own looks for a motion both frames agree on, on a Mac.** The engine says how the ground moves and nothing of the shadow on it, and an arm that swings hides and bares what is behind it: MVFG
  mixed both frames there, which is a ghost. Where they disagree it now tries no motion, and those close by (6, 24 and 96 texels away), and takes the one under which they agree. Measured on 45 pictures, each
  made of the frames before and after one of the engine's own and compared with that: texels more than 64 of 255 off went from 0.233 to 0.189 % for who walks, and from 0.698 to 0.599 % for who runs; more than
  24 off, from 1.75 to 1.48 % and from 3.99 to 3.31 %. A picture took the card 3.1 to 3.6 ms before, and 3.1 to 5.2 ms after (before the last change of how far it looks, which did not add a try). Not tried: driving, night, other Macs.
  Under a car at speed the frame before shows the car where the road is wanted: there its colours are not asked (a number plate as bright as the road stood on it a second time), and what
  is dark in both frames at one place, the car's shadow, stays there. Tried on real frames of a drive and of a walk, against the engine's own frame between two.
  `LEONIDA_MVFG_OFF=nomatch` turns it off.
* **A Mac with 16 or 18 GB begins with less, and is told so.** Half of its memory is the card's (`limit.rs`), and the whole game does not fit. A MacBook Air M3 with 16 GB stood still when the city loaded, with 6.3 GB
  taken of 5.8; without ray tracing the card had 1.4 GB less to hold. An M1 Pro with 16 GB (whose chip traces no rays) was over its limit at the same place, with a picture of 2304x1440: the size where none is chosen
  went by the screen alone. There it is no larger than 1920x1080 now, 1728x1080 on the Mac's own screen. Before such a Mac starts the game the launcher says what else to change, ray tracing off (from the M3 on) and
  a larger picture that was chosen, and does it at one click (`SmallMacPrompt.svelte`); its recommended settings have both. Nothing is changed without that click. Not tried on such a Mac yet.
* **The black bars of cutscenes are the window's, not the engine's.** The engine leaves the scene under its bars out and gives them the depth of what is nearest: the blur of near things ran out of them into
  the picture, a blurred band along each, in cutscenes and with the camera that comes when nobody touches the controls. Native has the engine draw the whole scene there and lays the bars over the finished
  picture, under the interface and the menus, as high as the engine says for each frame (`engine/cutscene_bars.rs`). Seen on an M4 Max at 2304x1440: as high as the engine's own to the pixel, and no band.
  "Black bars in cutscenes" in F1 leaves them out as before. The usual engine still has the engine's.
* **A picture is on the screen for as long as its present says.** Generated pictures are sent every 15 to 18 ms at 60 a second, but the card is at the engine's next frame then, and was
  through with them 5 to 28 ms apart. (The window's queue has a high priority, which D3DMetal shows no sign of handing on.) By Apple's own figures for the window (`MTL_HUD_LOG_ENABLED=1`), on the 120 Hz screen of a MacBook,
  none was lost, and one in three stayed for one refresh too few or too many. Drawing them ahead of their time changed next to nothing (70 % right for 66 %), and `Present(1)` made it worse (51 %). With
  `Present(2)` the system keeps each for two refreshes whenever the card was through with it: all of 6,421 to the nearest percent, where 70 % were right in the
  same run without, by turns of 20 seconds; on a tour of six minutes 21,585 of 21,641. The engine's own frames, 30 a second without any generated, gain as much: 72 % stayed for four refreshes, and to the nearest percent all with
  `Present(4)`. `refresh.rs` (`Stays`) counts how many refreshes that is, by how long the engine's frames are to be and the screen's rate, and one in 128 stays for one fewer, so that what is behind catches up; `sync_interval` and `pace` go before it. Not measured: a screen of 60 Hz, one with a variable rate, and what it adds to the delay of the controls.
* **An atomic writes four bytes for each texel, however few a texel has.** The title marks tiles of a picture of bytes (320x180, `R8_UINT`, which of them have hair) by atomics of 32
  bits. A program of our own did the same: of 57,600 marks 7,200 were right, and 72,704 words of buffers that lay behind such pictures had been written over; `R16_UINT` does it too, compute and pixel programs alike, and
  `R32_UINT` was right in every round. In play root arguments of a list had single bits too many as the world appeared, in 11 of 39 starts (Series X), and single frames were dark for it ("Two addresses of one memory"). So on a Mac `R32_UINT` stands in for both
  (`render/formats.rs`, `narrow`), but for the twelve textures that the title's processor reads in place, which no atomics change; since then in none of 16.
* **`GetCachedBlob` gives no bytes** ("Pipelines before play" in PC_RENDER.md).
* **A stuck card stays stuck.** No device is lost, and the process cannot be ended: it stays, with its memory, and the card goes on at full load until
  the Mac is started again. `LEONIDA_NATIVE_D3D12_DRED=1` says in the log what the card was at.
* **Work the card gave up is not told of** ("When the card gives up", below).
* **A place told to show nothing goes on showing what it did**: D3DMetal does not do `D3D12_TILE_RANGE_FLAG_NULL` over a tile that had memory (WinMac found it too). So a tile of
  noughts is put there instead (`render/mapper.rs`, `noughts`). What is written to such a place is seen in all of them, where on a PC it is lost.
* **Wine's `RtlVirtualUnwind2`** writes the handler without asking whether there is a place for it and does not look at the stack's limits (`leonida-native-loader`, `crash.rs`).
* `make-pack` died or stood still in Wine's own heap four times between 27 and 31 December 2026 (`find_free_block` in its `ntdll`). Wine broke a list there itself: `group_allocate` in `dlls/ntdll/heap.c` marked its
  block after it had let go of the heap's lock, and another thread that gave back or took the block before it changed the same byte then. One of the two was lost, and the heap took a block in use for a free one. A program of
  our own with nothing but `HeapAlloc`, `HeapReAlloc` and `HeapFree` on 13 threads broke it after 62 thousand million steps, and five times of five within 15 seconds where that moment was made longer; with the mark
  under the lock it held. The Wine given out since 2.2.7 has it so (`tools/macos/patches/ntdll-heap-group-flag.patch`); Wine 12.0-rc3 has not. One without it does not look whether its heap is whole, so there `make-pack` goes round in that list for ever, and says all the while how far it is. Started again it goes on where
  it was, and the game's start does that by itself: one that dies, or has made no program more for ten minutes, is begun again, three times in all at the most (`play.rs`, `to_its_end`, `one_turn`).
  The one pack that was finished behind such a stop has the same 38,088 programs as one made in one go.
* **The test of depth bounds is said to be there and is not done** (WinMac found it too): `draws_of_every_kind_make_the_picture_they_should` fails for it. 226 of the 99,323 pipelines ask
  for it, all with a stencil. In play they draw: 107,120 of 50 million draws had bounds that keep something out. The log names whose (`bounds of the depth that nothing tests`).
* **Two things WinMac has to go round are right here**, with beta 4 on an M4 Max: 64-bit maxima on images (1,406 pixel programs and 2 compute programs of the pack have one) and typed
  views of three floats. A program of our own had all 256 texels and all 24 numbers right, twice. Older chips and other versions have not been tried. Samples with a bias in compute
  programs, which D3DMetal is said to get wrong, the pack has none of.
* Some tests cannot pass there: Wine has no software device (WARP), tells no thread's cycles, and gives memory below the engine's own offsets, over which
  sums in the tests run past the end in a debug build.

## How large the picture may be

Measured on 28 December 2026 on the Mac above, by day, with rays and one picture generated to a frame by MVFG; one run each (what `mandy.sh` begins with: two), 25 s in a street and 25 s where much is to be seen. Frames a second of the engine:

| console | drawn at | shown at | street | much to be seen |
|---|---|---|---|---|
| Series S | 960x544 | 1920x1080 | 30.0 | 30.0 |
| Series S | 1280x720 | 1920x1080 | 29.4 | 30.0 |
| Series S | 1280x720 | 2560x1440, whole screen | 28.6, 27.7 | 30.0, 30.0 |
| Series S | 1704x960 | 2560x1440 | 24.0 | 30.0 |
| Series X | 1280x720 | 1920x1080 | 29.2 | 30.0 |
| Series X | 1280x720 | 2560x1440 | 27.4 | 30.0 |
| Series X | 1280x720 | 2560x1440, whole screen | 26.1 | 30.0 |
| Series X | 1488x832 | 2560x1440 | 25.9 | 30.0 |

To the eye Series S and Series X are nearly the same there. Not measured: other Macs.

**A MacBook's own screen is 16:10 below its camera**, which none of a PC's sizes are: the menu (F1) has 3456x2160, 3024x1890, 2304x1440 and 1728x1080 there as well, up to the width of the
screen. They come before the others and say MacBook, and what is recommended there, and taken where nothing is chosen, is 2304x1440. A screen beside the Mac is wider than 16:10 and is
offered none of them, nor is a PC (`mac-sizes`, `suits_a_macs_own_screen` in `leonida-game`). Over the whole screen such a picture begins right below the camera and ends with the screen; one
that is less high stays in the middle, where the camera covers black alone (`render/canvas.rs`, `camera`). In the same street on the same day, over the whole screen of 3456x2234, one start
each, 10 to 15 s once the world was there:

| console | drawn at | shown at | street |
|---|---|---|---|
| Series S | 864x544 | 1728x1080 | 30.0 |
| Series S | 1152x720 | 2304x1440 | 30.0 |
| Series S | 1512x944 | 3024x1890 | 25.6 |
| Series S | 1728x1080 | 3456x2160 | 22.0 to 22.9 |
| Series X | 1152x720 | 2304x1440 | 28.8 to 30.1 |

**What the upscaler's mode and the rays cost.** Measured on 30 December 2026 on the same Mac, shown at 2304x1440, no pictures generated, no limit of the frame rate, a street with its
people and cars, day / night; the mean of two starts for Series X, one start each for Series S. Frames a second:

| console | rays | Quality (1536x960) | Balanced (1336x832) | Performance (1152x720) | the card's memory |
|---|---|---|---|---|---|
| Series X | on | 28.7 / 25.6 | 31.2 / 27.7 | 34.2 / 30.6 | 11 to 12.5 GB |
| Series X | off | 30.2 / 27.2 | 32.2 / 29.3 | 34.7 / 32.3 | 9 to 10.5 GB |
| Series S | on | 28.7 / 25.5 | 29.3 / 27.2 | 32.4 / 29.2 | 11 to 12 GB |
| Series S | off | 29.7 / 28.0 | 33.2 / 29.7 | 36.1 / 33.3 | 8.4 to 9.4 GB |

Performance alone keeps about 30 at night, and is what a Mac begins with. How many people and cars there are differs from start to start, and with them the draws of a frame (5,000 to
11,000 in this street), so a few frames between two rows say nothing.

**Where the time of a frame goes.** The street at night without people and cars, Series X, Quality, rays on, a still camera, 31 December 2026: the card works 36 ms for a frame, and is what
limits it. By Apple's own trace (`xctrace`, "Metal System Trace") programs of dispatches take 21 to 22 ms of it, alone on the card for most of that, pixels 9 and vertices 3.4. There is no one
program to blame: some thousand of them run, and the ten longest take 5 ms together. Between dispatches the card has nothing to run for 3.4 ms at the most. Left out in turn during one run,
the pass into six targets gave back 2.0 ms, the shadows of 16 bits 1.5, the eight programs that trace rays 2.6. Barriers that name who waits for whom gave nothing that could be told from
chance (0.2 ms at the most, day and night).

**What the clean-up of the programs gives.** The pack's programs go through the whole clean-up NVIDIA's get (`emit::set_tidy`, since pack 7), without the rest that comes with it there: the
numbers of views keep their bounds. The same street without people and cars, Series X, Quality, rays on, a still camera, no pictures generated, no limit of the frame rate, on 31 December 2026; four
starts of one engine by turns, 25 s of each scene (the downpour 20). Frames a second:

| | day | night | rain at night | downpour by day |
|---|---|---|---|---|
| without | 30.5, 30.8 | 27.7, 28.0 | 25.0 (a bus stood in the picture), 26.8 | 27.0 (the same bus), 28.3 |
| with | 31.5, 32.1 | 29.0, 29.6 | 27.9, 28.6 | 29.3, 29.4 |

That is 4 to 5 % more, the starts with the bus left out. With all tests of the converter translated as for a Mac, no value the card works out is another with it. Tests on the card want an empty
cache of Metal's programs (`$(getconf DARWIN_USER_CACHE_DIR)d3dm/<program>.exe`): those of a test have no hash, and D3DMetal hands one the code of another of the same length.

## Two addresses of one memory

What the card wrote at one of its addresses it does not see at another address of the same memory. A program of our own wrote bytes in one dispatch and read them in the next, by two
reserved buffers over one heap, by two places of one, or by a reserved and a placed one (D3DMetal 4.0 beta 4, M4 Max, 28 December 2026):

| between the two | rounds with old bytes |
|---|---|
| a barrier of everything, an aliasing or UAV barrier, barriers of the buffers, transitions | 199 to 300 of 200 to 300 |
| the end of the list and another call; a signal and a wait; a list on another queue | 83 to 300 of 200 to 300 |
| the processor waits until the card has nothing to do | 0 |
| tiles mapped anew by the queue | 0 |
| the bytes copied to the address that reads | 0 |
| one address for both | 0 |

WinMac found it first, with Metal alone, which has a barrier for it (`MTL4VisibilityOptionResourceAlias`); nothing we tried makes D3DMetal ask for that one. Mandy's space has several
addresses for one memory: windows, short addresses below 2 GiB for constants and raw reads, windows that begin a little earlier for texels of twelve bytes ("Memory" in PC_RENDER.md).
With pauses between frames the card forgets by itself. So on a Mac

* the block of the frames' data has one address for everything, its short one (`Space::low`);
* what a list copies into a buffer it copies to every address of it (`Space::elsewhere`);
* all windows of a step are made at once. Two starts in which some were made as the world appeared had the card give up a tenth of a second later.

A census of a start found no other buffer that programs write at one address and read at another.

**Single dark frames were something else.** While other programs kept the processor busy, about every other start had single frames (up to 13 in a minute) with black or wrong light. We
took them for this at first, and six starts with all of the above still had 0, 0, 1, 10, 13 and 0 of them. The reason was the picture of bytes that the hair's programs mark by atomics ("What is other there"): they wrote
over the arguments of other work. Twenty starts of 24 s, by turns with `R32_UINT` in its place and without (Series S, 28 December 2026): without, five of ten had such frames, 42 in all; with it, none of ten.

## When the card gives up

When the card reads an address where nothing is, macOS ends the piece of work that did it. D3DMetal says none of that: the fence comes to its value, no device is lost, and
the game goes on at its full rate with a picture that is missing something, or everything. Only macOS tells: `gpuEvent-wine-*.ips` in `/Library/Logs/DiagnosticReports` has the
address ("BIF0 page fault"), and its log has `Caused GPU Address Fault Error`. After a second one soon after, the kernel takes nothing more of that queue (`Deny submissions`; each
piece of work ends with `SubmissionsIgnored`), and its fences come all the same.

Measured on 27 December 2026, over 25 starts of 19 to 760 s: 23 such addresses in 12 of them, nearly always as the world appears or the loading screen goes. In eight of the
twelve the queue was then shut. In two of the first five of those eight the Mac's screen stood still from that moment on: its window server says `display 1 has become stuck`, is ended
after 40 s, and with it every program of the session; once the kernel stopped as well. Ending the game a second later is too late.

**The reason: a texture was shown to work that did not know its memory.** The title's programs find textures by a number, in a table that is written while the card is at work
("Views" in PC_RENDER.md). On a PC a list that was sent before sees the old view or the new one. D3DMetal tells Metal what memory a piece of work may touch when that is sent. A
program of our own, one read in each process, showed which reads end the work:

| what is read | |
|---|---|
| views of nothing, places never written, a view of another kind, a buffer that is gone, a structure for rays that is null, never built or gone | noughts |
| a texture that is gone, alone or with its heap (one that shaders may write read noughts) | **address fault** |
| a texture made after the list was sent, and shown before the list began: with memory of its own, or in a heap made then | **address fault** |
| the same in a heap that was there already; a texture there before and shown then; one let go then | no fault |

In play the card had come to the program that puts fog and clouds into the picture and not to what lies behind it, both times that was looked at. So a view of a texture whose memory
is new goes into no heap of views that a list sent before that may have ("Views that stand still" in PC_RENDER.md). A texture of the files that comes is for the next heap, which only later lists get: nobody waits for
it. What the engine writes itself would go into the present heap at once: it stands aside, and is shown there just before the next lists are sent, once the card is through with those sent before that memory was made
(`render/fresh.rs`, `Views::before_sending`). A texture with more levels for a place that shows one already waits for nobody there either: it comes some frames later. Of 19 starts since the first form of this, one of
32 minutes through three tours of the city at noon, by night in rain and in fog, none had such an address; before, 12 of 25. At first whoever wrote the view waited, a thread that
records the frame: 6 to 8 s in some 200 s of driving about and 39 to 63 long frames. Now it is 2 s and 22. What the program of our own did not show is an address of nought or 0x40, which
was seen in play as often as the others; it has not come again either.

What else helps:

* Behind everything of a call the card copies a number to where the processor sees it, and what did not come is said in the log: `the card gave up` (`render/arrived.rs`, after
  WinMac's `Mark`). When it runs nothing of ours any more the game ends, and says why. D3DMetal makes several pieces of work of a call, though, and the end may come where the
  middle did not: with `LEONIDA_NATIVE_D3D12_DRED=1` the log has that too (`the card left something out`), and between which programs.
* The window has a queue of its own (`render/screen.rs`, `apart`). Its buffers were drawn into by the engine's queue, the very one that macOS shuts, and the last report before the
  screen went says `blocked by IOFence`: something waited for a surface that somebody had begun to write and never ended. That this was a buffer of the window's is a guess. With the
  queue of its own the engine's queue was shut three times, and the screen went on each time; before, it did in three of five. WinMac waits for the card before it presents, and
  its picture went on over such addresses.

## What comes from WinMac

[sahib453/WinMac](https://github.com/sahib453/WinMac) (GPL-3.0-or-later), by sahib453 and its contributors, as of `1e07684`. Its own `docs/macos.md` says why for each.

**Its scripts, adapted:**

| here, in `tools/macos` | there |
|---|---|
| `gnullvm-cc.sh` | its script of that name (`ec2ea91`) |
| `wine-run.sh` | the settings of its `tools/macos/test-wine.sh` (`ec2ea91`) |
| `mandy.sh` | Wine's settings of its `tools/macos/winmac.sh` (`1e07684`). Looking for all that is missing before anything starts, and the rest of it, is written here |
| `wine-package.sh` | leaves Apple's files, debug data and names out of Wine the way its `package-engine.sh` does |

**From its `crates/winmac-shader/src/emit`** (`ec2ea91`):

| what | there | here |
|---|---|---|
| every value of an export is made before its first store | `lower.rs` | `store_outputs` in `leonida-native-shader` |
| the MD5 in the `HASH` part | `container.rs`, `shader_hash` | `emit/container.rs` |
| the size of a writable image is asked of its level 0 | `lower.rs`, `lower/mac.rs`, `uav_level0`, `uav_size_tests.rs` | `only_level` |
| how Metal lays a mesh program's values out, with the measurements in its tests | `mesh_size.rs` | `mesh_bytes` in `leonida-native-pc`, `render/values.rs`; `metal_bytes` in `leonida-native-shader`, `emit/handed.rs` |
| another order of them fits where theirs does not | `lower/mesh.rs`, `plan_merge`, its level 6 | `for_metal` |
| clip distances that are constants of nought or more need not be handed on | `idle_clip`, its level 7, with the programs of its test | `emit/clip.rs`, `reach` |

**What it found, and how it goes about it:**

* Wine on a Mac is told by `wine_get_host_version`: its `wine_darwin` (`ab50fd9`, by dartersfloss).
* Textures go by what is free of the Mac's memory and not by D3DMetal's figure, and so much is left free: its host textures (`crates/winmac-gpu/src/resource.rs`, `ram_marks`, `WINMAC_RAM_LOW`;
  here `limit::room` in `leonida-native-pc`, `render/limit.rs`).
* A number copied behind each call shows what macOS ended: its `Mark` (`crates/winmac-gpu/src/host.rs`; here `render/arrived.rs`).
* A zeroed tile stands where nothing should, since a null mapping does not take there: its sink (`crates/winmac-gpu/src/tile_plan.rs`; here `noughts` in `render/mapper.rs`).
* What the card writes at one address is not seen at another of the same memory (`7f3814e`, `WINMAC_MTL4_ALIAS_VISIBILITY`, `tools/macos/tests/alias-visibility.sh`; here `low` and `elsewhere` in
  `render/space.rs`, which go round it without Metal's barrier).
* D3DMetal's depth bounds do nothing.
* The depth of the bars is what blurs the picture beside a cutscene's black bars (`WINMAC_NO_DEPTH_WRITE`, `1e07684`). Drawing them in the window in place of the engine is written here.

**Written here:** all of it for Macs' cards alone, under a kind of pack of their own; the level named in every program and not in one; the order found without a look at the pixel program (each
value stays one of its own, so the pair needs no joint translation); the proof that a distance never clips by the lane conditions of structurisation; the distances a pixel program does not
read left unnamed in every one of them; this renderer's side, and the tests. **Found here:** the raw views of 4 GiB that read nought, Wine's unwinder, the cached blobs without bytes.
