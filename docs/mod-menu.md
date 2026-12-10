# The trainer menu (F4)

An in-game menu drawn by the runtime over the presented picture, against its right side. Single player only:
nothing in it touches other players, money or anything online. Mandy's menu: its pages, backend and input thread
are `crates/leonida-menu`, the game's side `apps/leonida/src/game_actions.rs`; this document is a short form of
Mandy's `docs/mod-menu.md` (on `main`, with the history of how the title's functions and natives were found).

## Controls

| Key | Pad | Does |
|---|---|---|
| F4 | RB + d-pad Left | open / close |
| Up, Down or numpad 8, 2 | d-pad Up, Down | move (repeats while held, wraps round) |
| Left, Right or numpad 4, 6 | d-pad Left, Right | change a number or an option |
| Enter or numpad 5 | A | select: open a page, flip a toggle, run an action |
| Backspace or numpad 0 | B | back; on the first page, close |

The menu reads the keys only while one of the runtime's windows is in front. While it is open those keys and the
pad's d-pad, A and B are kept from the title, whatever reads the pads (XInput, SDL3, a script; in
`crates/leonida-hle/src/modules/gameinput.rs`, beside Z-ROX's hold). A key, or a button of a pad XInput reads,
still held when the menu closes stays kept until it is let go, so the press that closed it does not reach the
game.

While the F1 settings menu is open it has the input: the trainer keeps nothing from the title and acts on no
press, and after F1 closed on none until every key and button is let go of, so the press that closed F1 is not
one in the trainer.

## Variables

| Variable | Does |
|---|---|
| `LEONIDA_MENU=0` | no trainer menu: no thread, nothing read, nothing drawn (on by default) |
| `LEONIDA_MENU_OPEN=1` | the menu open on its first page from the start, for a run that cannot press F4 |
| `LEONIDA_GAME_ACTIONS=1` | the items that need the title's own code (below) work; without it they say why not |
| `LEONIDA_VICE_CITY=x,y,z` | the place Teleport, To Vice City goes to, in metres |

The other `LEONIDA_MENU_*` variables belong to the F1 settings menu and its launcher.

## What it does

- Player, Vehicle, Weapons, Time, Weather, Teleport, Misc (HUD, mobile radio), Settings (the menu's size) and,
  while Lua mods run (`mods/`), Mods with the pages they add.
- With `LEONIDA_GAME_ACTIONS=1`, the title's own code does the work on its own thread, where it runs its own
  cheats: its wanted-level, time-of-day and weather functions, its cheat table (heal, vehicles), and its script
  natives called by their hashes (`apps/leonida/src/game_actions/effects.rs` names each one's confidence).
- Vehicle > Spawn vehicle: the title's nine vehicle cheats, then every vehicle model by name in 13 categories
  (`crates/leonida-menu/src/vehicles.rs`; models and keys from the GTA VI NativeDB of ScriptHook VI, CC BY 4.0).
  The title's own spawn makes it (the vehicle spawned before is removed), then it is stood where the player is,
  facing the player's way, on the ground (`game_actions/placed.rs`). Nothing changes until one is picked.
- Left out: what in-game tests showed does nothing (moon gravity, no traffic, no pedestrians, no random police),
  and what nothing provides on this base (blackout, strong wind, game speed, slow motion, frame recording,
  screenshots, the frame-rate cap, DLSS sharpness, the FPS panel).

## Cost

A thread of its own samples the keys and pads every 16 ms while the menu is closed, 8 ms while it is open, and
paints the menu on the CPU only when it changes. A present with the menu closed reads one flag; with it open, a
new picture is made straight-alpha by another thread (`crates/leonida-gpu/src/overlay/trainer.rs`), and the
present copies it to the overlay (1 to 3 ms in 4K for each new picture, nothing while it stays the same).
