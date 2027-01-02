# Lua mods

`leonida.exe` runs Lua 5.4 mods. A mod is a folder in the mods folder with a `mod.json` and a script next to it:

```
mods\
  my_mod\
    mod.json          {"name": "My mod", "enabled": true, "script": "main.lua"}
    main.lua
    helper.lua        require("helper")
```

The scripts run in a sandbox on a thread of their own and can use what the runtime itself controls: frame, key and
menu events, an overlay drawn over the picture, the live settings the F1 and F4 menus change, pages in the F4 trainer
menu, and checked reads and writes of the title's memory with a byte-pattern scan. Single player only; nothing here
touches anything online. The code is `crates/leonida-lua`, `crates/leonida-menu/src/overlay.rs` and `mods.rs`, and
`crates/leonida-gpu/src/overlay/trainer.rs` (where the overlay is drawn).

The same mods folder also takes native mods: `leonida.exe` loads every `.dll` and `.asi` in it at start
(`apps/leonida/src/mods.rs`; `LEONIDA_NO_MODS=1` turns that off, and the Lua mods of the folder too). The launcher's Mods page installs third-party mods
of its catalogue there, and imports the ones you bring (a `.dll`, an `.asi`, the folder of a Lua mod, or a `.zip` that
holds one): it shows what is in them first, and can turn them off and remove them afterwards. This page is about Lua mods
only.

They load by name. `mods-order.txt` in that folder changes it: one file name to a line, `#` before a remark. The listed
files load in that order and the others after them, by name; a file under the name of a library of Windows' loads before
them all, and the `.asi` files beside `ViceHook.dll` are still left to it. The launcher writes it (*Mods > Load order*).

## Trying it

1. The Lua mods are in every build; for screenshots, build with diagnostics
   (`cargo build --profile diag -p leonida --features diagnostics`).
2. Find the mods folder: `LEONIDA_MODS=<folder>` if set, else `mods` beside `leonida.exe` or in a folder above it (so
   a build in `target\...` finds the repository's `mods\`), else `mods` in the current folder. The log says which
   (`Lua mods` line, target `lua`).
3. Set `"enabled": true` in `mods\example_lua\mod.json` (it ships disabled), start the title, and look at the lower
   left corner: a frame-rate line. F4 opens the trainer menu once its option is on (*Trainer menu (F4)*, off by
   default: F1 or the launcher, [mod-menu.md](mod-menu.md)); its last item, Mods, has the example's page. After
   editing a script, F4, Mods, *Reload Lua mods* loads them all again (each in a fresh Lua state). With the trainer
   off the mods still run, draw and react to keys; only their Mods page cannot be opened.

`LEONIDA_LUA=0` turns it off completely: no thread, nothing per frame but one atomic load at present, no Mods page.

## Events

```lua
leonida.on("frame", function(dt) end)         -- once per presented frame (see below); dt in seconds
leonida.on("key", function(key, down) end)    -- "W", "F4", "Space", "Shift"...; true on press, false on release
leonida.on("menu_open", function() end)       -- the F4 menu was opened
```

Handlers run on the Lua thread, never on the present. If the Lua thread is slower than the frames, frames are
coalesced: the handler runs once for all the presents since its last run, with `dt` the time since then. Key events
come only while one of the runtime's windows is in front. Up to 64 handlers a mod. An unknown event name is an error.

## Input

```lua
leonida.key_down("W")            -- bool. Names: letters, digits, F1-F24, Enter Esc Tab Back Space Shift Ctrl Alt
                                 -- LShift RShift LCtrl RCtrl LAlt RAlt Up Down Left Right Insert Delete Home End
                                 -- PageUp PageDown Num0-Num9 NumAdd NumSub NumMul NumDiv NumDot CapsLock Pause
                                 -- MouseLeft MouseRight MouseMiddle Semicolon Equals Comma Minus Period Slash
                                 -- Tilde LBracket Backslash RBracket Quote. An unknown name is an error.
local p = leonida.pad()          -- the first connected pad: p.connected, p.a p.b p.x p.y p.lb p.rb p.back p.start
                                 -- p.ls p.rs p.up p.down p.left p.right (booleans), p.lt p.rt (0 to 1),
                                 -- p.lx p.ly p.rx p.ry (-1 to 1)
leonida.hold_keys({"W", "Shift"})  -- the title sees these keys down, as LEONIDA_KEYS_FILE feeds them
leonida.release_keys()
```

`hold_keys` sets the whole list (it replaces the mod's previous one); the title gets the union of what all mods hold.
The stand-in pad the keyboard drives when no pad is connected sees them too. A mod that fails lets its keys go.

## Overlay

```lua
leonida.text(x, y, "hello", {size = 20, color = "#FFE08A"})   -- (x, y) is the top left of the text
leonida.rect(x, y, w, h, {0, 0, 0, 150})
leonida.text(x, y, "118", {font = "light", align = "center", base = "line", even = true})
leonida.line(x0, y0, x1, y1, width, color, {cap = "round"})
leonida.arc(cx, cy, r, from, to, width, color, {cap = "round"})  -- radians, clockwise from the right
leonida.disc(cx, cy, r, color, {blur = 8})
leonida.path("M0 0H40V20Q20 30 0 20Z", {x = 100, y = 50, scale = 2, rotate = 0.1, fill = color,
                                        stroke = color, width = 1.5, cap = "round", blur = 0})
```

Coordinates and sizes are pixels of a 1080-line picture and scale with the real picture's height. The list is cleared
at the start of each pass: draw again each frame (in a `frame` handler) for what is to stay. Colours: a table
`{r, g, b[, a]}` or `{r=, g=, b=, a=}` (0 to 255), a string `"#RRGGBB"` or `"#RRGGBBAA"`, or an integer (`0xRRGGBB`, or
`0xRRGGBBAA` when it is above 24 bits); the default is white for text and translucent black for a rectangle. At most
1024 commands and 65,536 points of shapes, 300 characters a text, text 6 to 200 px; shapes that would take some tenths
of a second to paint (very wide strokes of many points, large blurs by the dozen) are left out. The system's own fonts
draw the texts (Segoe UI on Windows).

- A text's options: `font` is `body` (the default), `bold`, `mono`, `light` (thin, for large figures) or `digital` (thin,
  the shapes of a road sign's); `align` is `left`, `center` or `right`, the part of it that is at `x`; `base` is `top`,
  `line` (what the letters stand on) or `middle` (of a figure), the part that is at `y`; `even` gives every figure the
  width of a 0, so that a number that changes does not move. With another value for one of these four, the text is drawn
  without them and the log says why, once.
- Lines, arcs, discs and paths have smooth edges. A `cap` is `butt` (the default) or `round`; joins are round. `blur`
  spreads the shape as a canvas's `shadowBlur` does (64 at most): a shadow, a glow.
- `path` reads SVG's letters M L H V C S Q T Z and their small ones, not A; 8192 characters and points at most. It is
  turned, scaled, then moved; the width, the blur and a gradient's places are in the path's own units. With neither
  `fill` nor `stroke` it is filled with white.
- Where these four take a colour, a gradient does too: `{linear = {x0, y0, x1, y1}, stops = {{0, color}, {1, color}}}`,
  `{radial = {cx, cy, r0, r1}, stops = ...}` or `{conic = {cx, cy, angle}, stops = ...}` (clockwise from that angle).
- What a frame draws first and the frame before drew too is not painted again: draw a panel and its shadow first, the
  figures that change last.

The list is painted on the CPU into one picture and laid over the frame in one blended quad, where the F3 panel and
the F4 menu are; an unchanged list is not painted again. A present pays one atomic load while nothing is drawn. The
drawing is part of the picture frame generation sees; screenshots and saved frames do not have it.

## Settings

```lua
leonida.get("fps_cap")                 -- nil when this run does not have it
local ok, why = leonida.set("fps_cap", 60)
for _, name in ipairs(leonida.settings) do ... end
```

| Name | Value | Same as |
|---|---|---|
| `fps_cap` | frames a second, `0` for none, `"game"` for the title's own pace | the F1 menu's frame-rate cap |
| `dlss_sharpness` | 0 to 1 (there when the title's upscale is DLSS) | DLSS sharpness |
| `panel` | true or false | the F3 panel |
| `menu_scale` | menu size | F4, Settings, Menu size |
| `game_speed` | 0.1 to 2 (experimental) | F4, World, Game speed ([mod-menu.md](mod-menu.md)) |

Any other name is refused: `set` returns `false` and why, `get` returns `nil`. Values outside the range are clamped.
Nothing else of the runtime is reachable (`crates/leonida-lua/src/settings.rs`).

## Trainer menu pages

```lua
local page = leonida.menu.page("My mod")
local on   = page:toggle("Enabled", true, function(value) end, "help text")
local num  = page:number("Amount", 2.5, {min = 0, max = 10, step = 0.5, decimals = 1, suffix = "x"}, function(value) end)
local pick = page:choice("Style", {"Cautious", "Normal", "Aggressive"}, 2, function(index) end, "help text")  -- the index starts at 1
page:action("Do it", function() end, "help text")
on:get(); on:set(false)          -- read or change what the menu shows
```

The pages of all mods are under F4, Mods (the last item of the main menu), after *Reload Lua mods*, while the
trainer menu is on (off by default, [mod-menu.md](mod-menu.md)). Callbacks run on
the Lua thread when the player flips, moves or runs the item. At most 64 pages and 64 items a page (shared); labels
are cut at 48 characters. After a reload, or when a mod fails and its pages go, the menu is on the Mods page again.

## Memory

Single-player modding of the title's own memory, through the runtime's checked copies: an address that is unmapped,
or a write to a protected page, gives `nil` or `false` and never faults.

```lua
local m = leonida.memory
m.read_u8 / read_u16 / read_u32 / read_i32 / read_u64 / read_f32 / read_f64 (address)   -- value or nil
m.read_bytes(address [, n = 16])                                                          -- Lua string or nil (n <= 1 MiB)
m.write_u8 / write_u16 / write_u32 / write_i32 / write_u64 / write_f32 / write_f64 (address, value)   -- true or false
m.write_bytes(address, string)                                                            -- true or false
m.base()                                      -- the title's executable image: base, size
m.scan("48 8B ?? 05", {max = 100, start = address, size = n})   -- list of addresses, or nil and why
```

Little-endian, as the x86-64 title is; addresses are Lua integers (64-bit). Addresses below 64 KiB or above the user
range are refused. Patterns are hex bytes with `??` (or `?`) for any byte, spaces optional, at least one real byte;
`scan` covers the whole image by default, skips pages that are not mapped, never matches across a gap and returns at
most `max` (default 100, ceiling 10,000) addresses in order. One scan covers at most 256 MiB, and the time it takes
does not count against the mod's time budget. `start`, `size` and `max` are whole numbers; anything else is refused
with the reason.

There is no table of the title's data here: a mod author finds addresses with `scan` and their own tools and takes
the risk that a write corrupts the title. A write is checked to land on a page that can be written, not that it is
sensible. Reads and writes race with the title's threads, as any trainer's do. A mod holds its own script and the
addresses its author found, never pieces of the title.

## Misc

```lua
leonida.api_version       -- 1. It changes only when something a mod may rely on does.
leonida.version           -- the runtime's version, a string
leonida.log("a", 1, tbl)  -- values joined by spaces, to the runtime's log (tracing target `lua`, the mod's name)
print(...)                -- the same, joined by tabs
leonida.screenshot()      -- the path the next frame is saved to, or nil and why (diagnostics builds)
leonida.frame()           -- presents counted so far (as the Lua thread last saw them)
leonida.time()            -- seconds since the mods started, a float
leonida.title_menu()      -- true while the player is not playing: a menu of the title over the world (pause, map, shop,
                          -- weapon and radio wheel, the camera's choices), a cutscene, a black screen: time to hide
                          -- what a mod keeps on the screen. false when Mandy cannot tell
leonida.read_file("data.txt")           -- the contents, or nil and why
leonida.write_file("sub/data.txt", s)   -- true, or false and why
leonida.keep("unit", "mph")             -- kept for the next runs, with the F4 menu's favourites: true, or false and why.
                                       -- A name and a string, number or boolean, 40 characters each at most, no spaces
leonida.kept("unit")                    -- what was kept, as a string, or nil
leonida.tr("Saved positions")           -- a text of the F4 menu in the language it shows; as given if it has none
require("helper")         -- helper.lua (or helper/init.lua; dots are folders) of the mod's own folder, run once
```

Files: only the mod's own folder, plain relative paths (no `..`, drive letters, streams or reserved device names; a
link that leads out of it is refused), reads up to 4 MiB, writes up to 1 MiB, never `mod.json` or a program (`.exe`,
`.dll`, `.bat`, ...). There is no `io`. The rule holds for `require` and for the script the manifest names, too.

## Game actions

`leonida.teleport(x, y, z [, hold_seconds])` and `leonida.player_position()` move and read the player, once the
runtime knows where the player is (until then they give `nil` and why).

With the game actions on (the trainer menu on at the start, or `LEONIDA_GAME_ACTIONS=1`), a mod can also act in the
title through the title's own code, on the title's own thread (`apps/leonida/src/game_actions.rs`):

- `leonida.game(command)` queues one of the game actions' commands (time of day, pause, weather, spawning...): true,
  or nil and why. With `LEONIDA_GAME_ACTIONS=1`, for a test, also `menu world.empty <0|1>` (no people or traffic
  around the player), `fgsep`, `fgdilated`, `fgformats` and `fgcar` ([mod-menu.md](mod-menu.md)), done at once;
- `leonida.natives({ {hash, slot, ...}, ... })` calls natives by their hashes on the title's next update (at most 64 a
  batch, 32 argument slots each) and returns the batch's ticket; `leonida.native_results()` gives this mod's finished
  batches. `leonida.f32_bits(x)`, `leonida.bits_f32(slot [, high])` and `leonida.vector_slots(x, y, z)` convert
  values to and from slots, `leonida.native_scratch(i)` is the address of a scratch slot a native can write through,
  and `leonida.spawned_vehicle()` gives the vehicle the last spawn made. The arguments are the mod's: a wrong one can
  end the title;
- `leonida.look(x, y)` pushes the right stick that far (-1 to 1 each axis) until told otherwise;
- `leonida.exit([seconds])` ends the run.

Two hashes of `leonida.natives` are Mandy's own, not the title's; both take a vehicle's two slots and only read:

- `0x4C454F4E44415348` (`VEHICLE_DASH`): the real gearbox, engine speed and lights' state of that vehicle, packed in the
  four slots as `Game::vehicle_dash` says (`apps/leonida/src/game_actions.rs`);
- `0x4C454F4E4C495445` (`LIGHTS_DUMP`), with an offset as a third slot: 256 bytes of its lights component, in the batch's
  `scratch`.

`mods\autopilot` (the title's own driving tasks drive the player's vehicle), `mods\speedometer` (a dash with the speed,
the gear, the revs, the headlights and the indicators, in ten styles) and `mods\leonida_benchmark` (the same flight for everyone along
`route.txt`, its frame rate in `report.txt`) are made of these. The first two are compiled into `leonida.exe`
(`crates/leonida-lua/src/files.rs`): with the trainer menu on they need no file, and have their pages in F4, Vehicles.
A mod of yours with the same name (its folder's, or the `"name"` of its `mod.json`), on or off, stands in the place of
Mandy's: a copy of `mods\autopilot` is how its `config.txt` is changed (`key = F9` there gives the autopilot a key; it
has none as shipped). The benchmark ships disabled.
`mods\gate_driver` takes an unattended run from the menus into the world for in-game tests (its logic is in
`driver.lua`, tested by `crates/leonida-lua` on a stub with a simulated clock). A route of your own, a saved place
to start from and a run's screenshots come from the game: keep them on your machine.

## The sandbox

Each mod gets an environment of its own: copies of `assert error getmetatable ipairs next pairs pcall rawequal rawget
rawlen rawset select setmetatable tonumber tostring type xpcall` and of the `coroutine`, `table`, `string`, `utf8`
and `math` libraries, `os.time os.clock os.date os.difftime`, and `print`, `load`, `collectgarbage` and `require`
made for it. One mod changing `string.rep` or `math.floor` changes nothing for another.

Not there: `io`, `package` (so `package.loadlib` and any C module), `debug`, `dofile`, `loadfile`, `string.dump`,
`os.execute`, `os.remove`, `os.rename`, `os.exit`, `os.getenv`, `os.tmpname`, `os.setlocale`. `load` takes text
chunks only, in the mod's environment unless one is given; `collectgarbage` does `"collect"` and `"count"`. There is
no socket, HTTP or any other network function.

Limits (`crates/leonida-lua/src/sandbox.rs`): a call into a mod (a handler, a menu callback) may run for 200 ms of
Lua, loading it longer; a loop that does not end stops with an error, also inside `pcall`, `xpcall` and
`coroutine.resume`, which hand that error back. The time is looked at before every function call and every 4,000
instructions. Each mod has a Lua state of its own and may use 128 MiB.

An error anywhere (the script's own, a handler, a menu callback, a bad argument, an exceeded limit) is logged with the
mod's name and **disables that mod only**: its handlers, its menu pages and the keys it holds go, the other mods go
on. A panic in the runtime stops the Lua thread's work, not the title.

`mod.json`: `"script"` (a `.lua` path inside the folder), `"enabled"` (default true; the shipped mods are `false`),
`"name"` (shown in logs). A folder without `"script"` is not a Lua mod and is left alone. Load order is the folder
names', sorted.

## Tests

`cargo test -p leonida-lua --lib` (the sandbox, event dispatch, a mod failing alone, endless loops, memory on a local
buffer with unmapped, protected and out-of-range addresses, scans, overlay, menu pages, settings, files, require,
manifests, the gate driver) and `cargo test -p leonida-menu --lib` (the Mods page, the overlay painter). No GPU, no
title.
