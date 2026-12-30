# The trainer menu (F4)

An in-game menu drawn by the runtime over the presented picture, against its right side. In a session with other players
([online](online.md#what-you-make-appear-and-what-you-give)) they see the vehicle, the people and the objects made with
it, and a page *Together* comes first: go to a player, bring them, give them something. Alone, nothing in it touches
anything online.

It is **off by default**: F4 opens nothing, and no key or pad button is kept from the game, until the *Trainer menu
(F4)* option is on: in the F1 menu (*Display* tab, *Menus*), in the launcher (*Game & Paths*, *In game*) or as
`trainer = on` in `settings.ini`. Turned on in F1 while the game runs, F4 works at once, without a restart; turned
off, the menu closes and F4 opens nothing again. The Lua mods run whether it is on or off: only their *Mods* page
(below) is out of reach while it is off.

Its items that need the title's own code (the game actions, below: teleports, vehicles, weapons, wanted level,
time, weather) start with the game: they are on when the option is on at the start, with no variable to set (the
launcher clears every `LEONIDA_` variable before it starts the game). They hook the title's cheat update before the
title runs, so the option turned on in F1 while the game runs gives the menu at once and these items from the next
start; until then they say so. A run with the option off keeps the title's code untouched. A mod with a trainer of its own
can run beside them: what is hooked is one call near the end of the title's cheat input function, and the code such a mod
looks for to have its turn there (ViceX does) stays as the title has it, so both are called once in each update.
Mandy's menu: its pages, backend and input thread
are `crates/leonida-menu`, the game's side `apps/leonida/src/game_actions.rs`; this document is a short form of
Mandy's `docs/mod-menu.md` (on `main`, with the history of how the title's functions and natives were found).

## Controls

| Key | Pad | Does |
|---|---|---|
| F4 | LB + RB held, then Menu held about 0.4 s (PlayStation: L1 + R1, then Options held) | open / close. Menu is kept from the game while held; let go sooner, the game gets its press (the pause menu). LB and RB always reach the game. Read on every pad (XInput, native PlayStation, SDL3). Players reported that RB with the d-pad switches the character, so no combination here uses it |
| Up, Down or numpad 8, 2 | d-pad Up, Down | move (repeats while held, wraps round) |
| Left, Right or numpad 4, 6 | d-pad Left, Right | change a number or an option |
| Enter or numpad 5 | A | select: open a page, flip a toggle, run an action |
| Backspace or numpad 0 | B | back; on the first page, close |
| Insert or numpad + | X | the selected line among the favourites (a star before it), or off them |
| letters, digits, Space | — | on the search pages and the one that names a position only: typed into the search, kept from the game while that page is open; Backspace erases a letter first, then goes back; no typing on a pad |

The menu reads the keys only while one of the runtime's windows is in front. While it is open those keys and the
pad's d-pad, A, B and X are kept from the title, whatever reads the pads (XInput, SDL3, a script; in
`crates/leonida-hle/src/modules/gameinput.rs`, beside Z-ROX's hold). A key, or a button of a pad XInput reads,
still held when the menu closes stays kept until it is let go, so the press that closed it does not reach the
game.

While the F1 settings menu is open it has the input: the trainer keeps nothing from the title and acts on no
press, and after F1 closed on none until every key and button is let go of, so the press that closed F1 is not
one in the trainer.

## Variables

| Variable | Does |
|---|---|
| `LEONIDA_MENU=0` | no trainer menu whatever the `trainer` option says: no thread, nothing read, nothing drawn |
| `LEONIDA_MENU=1` | the trainer menu on whatever the `trainer` option says (off by default) |
| `LEONIDA_MENU_OPEN=1` | the menu on, and open on its first page from the start, for a run that cannot press F4 |
| `LEONIDA_GAME_ACTIONS=1` | the game actions (below) on even with the trainer off at the start, for the Lua mods or a test |
| `LEONIDA_GAME_ACTIONS=0` | the game actions off even with the trainer on: the menu's items that need them say why not |
| `LEONIDA_GAME_ACTIONS_RUN` | commands with their times, `<seconds>:<command>` parts between `;`. Camera: `lookpush <x> <y> <seconds>` pushes the right stick by x and y (each -1 to 1; a turning speed, not an angle; 0 to 60 s, then it ends; 0 seconds leaves the push on with no end, until the next `lookpush` or `leonida.look`), for example `120:lookpush 0.4 0;122:info`. `info` writes `camera: heading ... deg, tilt ... deg` (heading clockwise from +Y with Z up, tilt positive up; read from the last frame drawn, `camera: not read` if none; the axes are to be confirmed in the game). `online host`, `online host:<port>`, `online join:<code or address>`, `online leave` and `online status` do what F1's Online tab does, for a test with no keyboard (also `online mode:free`, `shoot:1`, `untouched:0`, `stars:1`, `traffic:0`, `world:0`, `race:1`, `story:yes`; `online share` says in one line what the players made appear, `share:object:<copy, undo or clear>` places and removes objects, `share:all:<0 or 1>` is *Share everything*; `online together:<goto, bring, effect:0 to 8 or off, tag:1, stars:1, give:<weapon, heal or dollars>, answer:<0 or 1>>` does what the *Together* page does with the first of the others; `online point:<x>,<y>` is where the next race ends, in metres, in place of the point on the game's map, which stays as it is), and log the session in one line (a room code included: keep that log to yourself); a Lua mod cannot. `setting <key> <value>` gives a row of F1 a value by the words of `settings.ini` and of the menu's file (`setting full_reflections 1`, `setting texture_sharpness full`, `setting rr_preset F`, `default` too), with the row's own checks and as a pick there: the file is written, so keep a copy of it. The log says what it had, what it has, and whether that is taken now or waits for the next start; a key or a value it does not know, one a variable fixes and one F1 does not offer are refused, with why. It takes `LEONIDA_GAME_ACTIONS=1` itself, not the trainer alone, and a Lua mod cannot. `fgsep <metres|0>`, `fgdilated <0|1>`, `fgformats <0|1>` and `fgcar <0|1>` change what DLSS frame generation is told while the game runs, in place of `LEONIDA_FG_SEPARATION` (0: DLSS-G's own), `LEONIDA_FG_DILATED`, `LEONIDA_FG_FORMATS` and `LEONIDA_FG_CAR_FIX_DLSS`, to compare its pictures within one run |
| `LEONIDA_TELEPORT_BY_TITLE=0` | a teleport farther than 150 m sets the player's place at once, as a near one does, instead of the title's own teleport (START_PLAYER_TELEPORT) |
| `LEONIDA_GAME_ACTIONS_WARP=1` | an experiment, apart: where the title's teleport native was not found, a teleport writes the ped's position instead |
| `LEONIDA_VICE_CITY=x,y,z` | another place for Teleport, To Vice City to go to, in metres |

The other `LEONIDA_MENU_*` variables belong to the F1 settings menu and its launcher.

## What it does

- It looks as the F1 menu does: its letters, colours, switches and keys (`crates/leonida-menu/src/settings.rs`), the
  logo at the head, the way to the page over its title (`Trainer › Vehicles`), the selected line in full white on a
  lighter box with a pink edge, the keys at the foot and the line's help in a card under them
  (`crates/leonida-menu/src/paint.rs`; `cargo run -p leonida-menu --example preview` shows it without the game).
- Player, Appearance, NPCs, Vehicles, Weapons, Teleport, World, Weather (33 types by name, any other by its
  number), Time, Misc (radio, camera shake, colour filters), Favourites, Search (every item of the menu by its
  name, in English or in the language shown), Settings (the menu's size) and, while Lua mods run
  (`mods/`), Mods with the pages they add (Autopilot and Speedometer, Mandy's own, are in Vehicles; the speedometer has ten styles and a size from 60 to 160 %). The 33 weather names are those of the title's 167 types whose hashes
  match a name of ScriptHook VI's lists; "(ambient)" marks its `am_` variants.
- The menu speaks the language chosen in the launcher or the F1 menu, and changes with it while the game runs: the
  texts are in `crates/leonida-menu/src/i18n_trainer/table.rs`, by their English wording. A text or a language that
  is not there shows the English. Names of people, vehicles and models stay as they are.
- Appearance: the player takes the looks of any of 798 people and animals (`crates/leonida-menu/src/peds.rs`, from
  the GTA VI NativeDB of ScriptHook VI, CC BY 4.0), or of the NPC closest to them (15 m), by SET_PLAYER_MODEL. On
  foot only. "Be yourself again" gives back the model there was before.
- NPCs: the same models spawned 3 m ahead of the player, one to 50 at once and 80 at most, who then walk around,
  stay, follow, put their hands up or attack; the closest NPC duplicated; those within 15 m frozen. The title's
  native for a spawn belongs to a running script, so the function under it is called instead, found through the
  native's own code (`game_actions/peds.rs`); in another build where that code differs the items say so and nothing
  is called. **Not yet seen in game**: written from the title's code.
- What the player keeps (`crates/leonida-menu/src/shelf.rs`): 60 favourites, the last 15 vehicles and NPCs spawned
  (on the same page) and 40 positions, named or numbered, in `trainer.txt` beside the title's `settings.ini`.
- Teleport > Known places: where 149 of the story's missions start, by their names
  (`crates/leonida-menu/src/places.rs`, from ViceHook, MIT).
- Free flight and Super jump (`apps/leonida/src/game_actions/flight.rs`), after ViceHook's menu. The flight holds the
  player, or the vehicle driven, frozen and without collision, and moves it the way the camera looks: the left stick
  or the movement keys as bound, Space, Ctrl and Shift (X, B and A) for up, down and faster (15 and 60 m/s). The jump
  throws the player some 8 m up as a jump starts. **Not yet seen in game.**
- A teleport holds the player (with the vehicle driven) frozen at the new place until the title has the ground there,
  8 s at the most; To waypoint then stands them on it. **Not yet seen in game.**
- World: the game's speed, the world paused, fires put out, and "Empty streets", which clears people and traffic
  within 150 m at every update as the autopilot mod's benchmark does (the densities alone change nothing to see).
  It takes the vehicles the player is not in, and the NPCs spawned, too.
- Game actions (on with the trainer at the start, or `LEONIDA_GAME_ACTIONS=1`): the title's own code does the work
  on its own thread, where it runs its own cheats: its wanted-level, time-of-day and weather functions, its cheat
  table (heal, vehicles), and its script natives called by their hashes (`apps/leonida/src/game_actions/effects.rs`
  names each one's confidence). The teleports (To waypoint, the known places and the saved positions, Forward 10 m, To Vice City) are
  the title's own SET_ENTITY_COORDS and need nothing more (To Vice City its place: `LEONIDA_VICE_CITY`, or
  `vice.txt` in `%TEMP%\leonida-player\` when the launcher starts the game). `LEONIDA_GAME_ACTIONS_WARP=1` stays
  a variable of its own: it is used only where that native was not found, and then writes the ped's position for
  some frames, a write of the title's memory not seen to be safe, which no player gets without asking for it.
- Vehicles > Spawn vehicle: "Spawn inside", a search by name, every vehicle model by name in 13 categories
  (`crates/leonida-menu/src/vehicles.rs`; models and keys from the GTA VI NativeDB of ScriptHook VI, CC BY 4.0),
  then the title's nine vehicle cheats. The title's own spawn makes it (the vehicle spawned before is removed).
  It is then stood ahead of the player, 4 m for a car, motorcycle or bicycle and up to 14 m for a plane (where the
  player is with "Spawn inside", who is then put at the wheel), facing the player's way, on the ground
  (`game_actions/placed.rs`). "Spawn inside" from the vehicle spawned before puts it in that one's place, at its
  speed. With the player in a vehicle that stays (not one spawned before), it is stood 4 m further, past that one.
  Boats, trains and the two airliners keep the place the title gives. The title's spawn makes its vehicle 5 to 7 updates
  after the call, the one before gone at once: it is looked for every update and placed as soon as it is there. One
  vehicle is made at a time: called again meanwhile, the title made a second one and forgot the first, left in the
  air. The spawns asked in that time wait, and only the last of them is done. No vehicle after 90 updates: the
  title's spawn is called again, once, and if none comes of that either, nothing is moved or entered. A vehicle
  cheat run from the menu or a script in that wait gives it up: the cheat's vehicle stays, it is
  not replaced (a cheat typed in game is not seen). A spawn first asks the title for its model and waits for
  it; a model still not loaded (or with no answer) once both 300 updates and 30 s have passed is given up and
  nothing is spawned (called with a model not loaded, the title's spawn waits for it inside the title's update:
  twice on 13/12 the game made no frame for 20 s and the title's watchdog ended it). The log has what HAS_MODEL_LOADED answers
  every 60 updates of the wait. Nor is a model spawned that IS_MODEL_IN_CDIMAGE or IS_MODEL_A_VEHICLE says no
  to, or that cannot be asked for or waited on (REQUEST_MODEL or HAS_MODEL_LOADED not found or failing).
- Left out: what in-game tests showed does nothing (moon gravity, no traffic, no pedestrians, no random police,
  blackout, strong wind; tried again on 12/11 with the natives' "this frame" forms: the traffic and the city's
  lights stay; the toggles for random trains and boats went with them, not seen to work), and what nothing provides on this base
  (frame recording, screenshots, the frame-rate cap, DLSS sharpness, the FPS panel).
- "Unlimited breath" off sets 30 s under water: the title's own value is not read back.

## Cost

A thread of its own samples the keys and pads every 16 ms while the menu is closed (the letters only while the
search page is open), 8 ms while it is open, and
paints the menu on the CPU only when it changes. A present with the menu closed reads one flag; with it open, a
new picture is made straight-alpha by another thread (`crates/leonida-gpu/src/overlay/trainer.rs`), and the
present copies it to the overlay (1 to 3 ms in 4K for each new picture, nothing while it stays the same).
