# Controls, Mouse & Keyboard, DualSense & Trainer Guide

---

## 1. Mouse & Keyboard (`LEONIDA_CONTROLS=auto|mnk|pad`)

Stock `leonida` only supported keyboard-as-gamepad buttons with no mouse input. Our **Enhanced Fork (v2+)** adds Raw Input (`WM_INPUT`) mouse camera look, mouse triggers, scroll-wheel cycling, PC keyboard key-cap prompts, and customizable `controls.ini` keybinds.

### Capturing & Releasing the Mouse
- In `auto`, a controller and the keyboard and mouse count at the same time: hold the weapon wheel with LB and go through it with the mouse, or hold it with its key and use the controller's stick. The prompts show the keys of whichever you used last. A stick of the controller that is pushed goes before the keys and the mouse. A key that goes down within 40 ms of a controller's button or of a push of its stick is taken for a remapper's copy of it and left out until it is let go; with `mnk` every key counts. `pad` (F1's `Gamepad only`) gives the game no key and no mouse at all; `F1`, `F3`, `F4`, `F7` and `Alt+Enter` still work.
- While captured, a sampled short button/trigger press remains available to the next current pad reading for up to 100 ms. This does not change key bindings, extend mouse movement or generate repeated presses.
- **Capture mouse:** Wait for startup shader compilation to finish, then **left-click inside the game window** (in `auto` and `mnk`, with a controller in use or not).
- **Release mouse:** Press **`F1`** (opens the settings overlay) or **`Alt+Tab`** out of the window.

- **The mouse's motion** is read as the mouse sends it, whatever its rate, and not once a frame (`LEONIDA_MOUSE_THREAD`): the view turns by what the hand did up to the moment the game asks, at any frame rate, a slow frame included.

### Default PC Keyboard & Mouse Bindings

The letters below are those of a US keyboard, and stand for a **place**: the ready-made layouts are under the same fingers on every keyboard. On a French (AZERTY) one you move with `Z` `Q` `S` `D`, take cover with `A` and aim with `W`; on a German (QWERTZ) one `Y` and `Z` change places. The keyboard is the one Windows has for the game's window, and changing it while you play (`Win` + `Space`) takes the keys along. `M` stays `M`, for the map. `F1` → Keys and the key caps show the letters of your own keyboard (the key caps on the screen may show the old keys until the next start, in either engine, as for any key you change).

| Action | Default Key / Mouse Button | Xbox Equivalent |
|---|---|---|
| **Move / Steer** | `W` `A` `S` `D` | Left Stick |
| **Camera Look / Aim** | **Mouse Movement** | Right Stick |
| **Shoot / Accelerate (Gas)** | **Left Mouse Button** *(or `X`)* | Right Trigger (`RT`) |
| **Aim / Brake / Reverse** | **Right Mouse Button** *(or `Z`)* | Left Trigger (`LT`) |
| **Sprint** | `Shift` | `L3` |
| **Confirm / Accept** | `Enter` | `A` |
| **Jump / Handbrake** | `Space` | `A` |
| **Crouch / Back** | `Ctrl` / `Backspace` | `B` |
| **Melee** | `B` | `X` |
| **Interact / Enter or Exit Vehicle** | `F` or `E` | `Y` |
| **Weapon / Item Wheel** | Hold `Tab` | Left Bumper (`LB`) |
| **Next Inventory Panel** | Middle click while holding `Tab` | `LB` + `RB` |
| **Take Cover** | `Q` or middle click | Right Bumper (`RB`) |
| **Cycle Weapons / D-Pad Left-Right** | **Mouse Scroll Wheel** | D-Pad Left / Right |
| **Look Behind** | `C` | Right Stick Click (`R3`) |
| **Focus / Special** | `CapsLock` *(default; configurable as `focus` in `controls.ini`)* | Left + Right Stick Click (`LS+RS`) |
| **Phone / D-Pad** | `T` for phone, arrow keys for D-pad | D-Pad Up / Down / Left / Right |
| **Map** | `M` or `V` | View |
| **Pause** | `Esc` or `P` | Menu |
| **Leonida Settings Menu** | **`F1`** | View + Menu, or `LB` + `RB` + View (PlayStation: Create + Options, or `L1` + `R1` + Create; Create is Share on a DualShock 4). View first, then Menu (or `LB` + `RB`) within 0.1 s: F1 alone, no map behind it. View alone reaches the game 0.1 s late and stays down as long as it is held; a short press is handed back for about 0.15 s. Same for Create and the touchpad click on a PlayStation pad. Menu first, then View: the game gets Menu at once and may open its pause menu behind F1 |
| **Leonida Trainer Menu** (when turned on) | **`F4`** | Hold `LB` + `RB`, then hold Menu for about 0.4 s (PlayStation: `L1` + `R1`, then hold Options); a short press of Menu still pauses the game |
| **First-person view** (on and off) | **`F7`** | — |
| **Leonida Performance Overlay** | **`F3`** | — |
| **Borderless Window Toggle** | **`Alt + Enter`** | — |

### Function keys a mod uses too
`F1` (the settings menu), `F3` (the frame-rate counter), `F4` (the trainer menu) and `F7` (the first-person view) can be
another key from `F1` to `F12`: `F1` → Keys → Function keys, at once, or `menu_key`, `panel_key`, `trainer_key` and
`first_person_key` in `controls.ini` (`F9`, `none`). A key that already does something here is refused: `F5` and `F6` with
mouse and keyboard, `F8` where it changes the vehicle camera, the others of the four, and one bound to a control. A layout
chosen in F1 leaves them as they are, and the texts that name them name the key that is set. With no key the trainer menu
still opens with the pad's buttons.

The settings menu always has a key: Delete does not take it away, and in `controls.ini` a `menu_key` that is `none`, no
function key or not readable is `F1`. Another line on the same key gives way to it. A controller's View + Menu opens it
whatever the key, and with the game closed, taking the `menu_key` line out of `controls.ini` brings `F1` back.

### Controls profiles
`F1` → Keys lists every key: choose one, press Enter, then the key to use; it works at once. Its first row is the **Layout**. **Classic PC** is the default above and uses the game's **Default** controller scheme. **Modern PC** is the previous built-in layout. Choosing a layout replaces every key and keeps the mouse options; changing one key makes it **Custom**.

Pressing either mouse button while `F1` waits for a key binds it, like any other key. The left button shoots and the right one aims by themselves, beside the key those two have; give one to another control and it does that alone. To swap them, bind **Shoot** to the right button and **Aim** to the left one. (A button bound to the horn, the radio, the headlights or the handbrake is taken at the wheel only, and the aircraft's keys go first in the pilot's seat, as before.)

Use `profile = classic`, `profile = modern` or `profile = custom` in `controls.ini`. A file with an older or unknown profile name is recognised by its layout: the Classic PC layout loads as Classic PC, anything else as Custom. Existing Classic PC preset files pick up the inventory and puzzle shortcuts automatically. Edited layouts retain their bindings. Some INI names predate the game's Default layout. For example, `sprint` sends Xbox A, `crouch` sends L3, and `reload` sends Xbox B. The table above lists what those buttons do in the game.

### Keys from another port
Several ports of the game keep their keys in a file named `bindings.ini`. `F1` → Keys → **Import keys from another port** looks for one, says where it is, how many keys it has for here and what it has that does not exist here; a second press takes them, at once. It looks beside `controls.ini` and `leonida.exe` first, so put the file there if it is not found, then in the game's folder, its data folder and each folder of `%LOCALAPPDATA%`, one level deep.

- Your `controls.ini` is copied to `controls.before-import.ini` beside it before anything is written (the copy before that one is kept as `controls.before-import.older.ini`). To go back, put it in place of `controls.ini` with the game closed; **Reset every key** and a ready-made layout work as before.
- A file that names all four ways to move replaces every key. One with a few lines changes only those.
- Taken: moving, aiming, shooting, the pad's buttons, focus, horn, handbrake, headlights, the walk key and how fast it walks (`WalkScale`), the aircraft's keys, the mouse on the right stick, `InvertY`, and `AimSensitivity`, which is the same angle per mouse count as `sensitivity` here (0.0015 there is 1.00 here).
- The buttons go to what they do under the game's **Default** controller scheme, the one Classic PC is made for: with `AutoPadLayout` on, or a file made for the Classic scheme, their `A` is the key that runs and becomes the left stick's click here. Of the lines by the game's own names (`INPUT_RELOAD = R`), those with a control here are added to it, and the aircraft's are taken.
- Not taken, and named: a key on the wheel, actions with no control of their own here (quick throw, shoulder swap, dive, drive-by aim, auto-sprint), a key that is one of this program's function keys, and `Sensitivity`, the speed of an emulated stick, which has no equal here. A line that does not read is passed over.

### Sharing `F1` settings (export / import)
`F1` → Display → **Export settings** writes every `F1` setting to `leonida-settings-export.ini` beside `settings.ini` and shows it in Explorer; **Import settings** (same tab) reads such a file chosen in the Windows file dialog and applies it through the menu's own save. The file has `[leonida-settings]` (`format`, `version = 1`), `[settings]` (the `settings.ini` options), `[menu]` (the menu's own options and start options) and `[controls]` (profile, mouse options, keyboard driving and, for a Custom profile, every binding). Unknown keys are ignored; invalid values are skipped, and the result line says how many were applied, skipped and ignored and whether some wait for the next start. Never exported or imported: folders and paths (`pipeline_cache_dir`, anything `*_dir` / path / DLL / device-like), and the memory budgets (`stream_budget`, `card_budget`), which depend on the machine. An option fixed by an environment variable or the command line is skipped.

### Vehicle Controls
- **Keyboard driving** (on by default in Classic PC, configurable with `keyboard_driving` in `controls.ini`). At the wheel, `W` / `S` are gas / brake, `A` / `D` steer, `Space` is the handbrake, and `Shift` / `Ctrl` lean.
- **No vehicle camera auto-center** (`vehicle_auto_center = 0`, or `LEONIDA_VEHICLE_AUTO_CENTER=0`): in a vehicle the camera stays where you left it.

- **Horn / radio / headlights** (Classic PC binds `G`, `Q` and `H`). With keyboard driving enabled, these keys sound the horn, open the radio / vehicle menu, and toggle headlights.

- **Flying** (in the pilot's seat only; the `flight_*` lines of `controls.ini`). Both engines fly on the same keys, in Classic PC, in Modern and with a file of your own that says nothing of aircraft:

  | | Keys |
  |---|---|
  | Throttle; climb in a helicopter | left click, `Num+` |
  | Brake; descend in a helicopter | right click, `Num-` |
  | Nose up | `S`, `Num5` |
  | Nose down | `W`, `Num8` |
  | Roll left / right | `A` / `D`, `Num4` / `Num6` |
  | Rudder left / right | `Q` / `E`, `Num7` / `Num9` |
  | Fire | `Space`, `Num0` |
  | Landing gear | `G` |

  **To take off in a plane:** hold the left mouse button until the plane is fast, then hold `S` as well to pull the nose up. The letters are places, as everywhere in these layouts: on an AZERTY keyboard `W` is `Z`, `A` is `Q` and `Q` is `A`, so nose down is `Z`, roll is `Q` / `D` and the rudder is `A` / `E`; `S`, `E`, `D` and `G` are the same. The keys that shoot and aim on foot (`X` and `Z`; `X` and `W` on AZERTY) are throttle and brake too, for a trackpad. With the phone up you fly on, and the clicks are still throttle and brake: choose there with the arrow keys and `Enter`, and go back with `Backspace`. Turn NumLock on to use the numpad.

  **In the Native engine this is new:** with keyboard driving on, as in Classic PC, `W` and `S` were throttle and brake in the pilot's seat there, as in a car, and only the numpad moved the nose. Now `W` and `S` move the nose, and the left mouse button accelerates. In cars and boats nothing changed. To have the old keys back, set these four rows in `F1` → Keys → Aircraft; all four, for a key you give to one row stays in another that has it:

  | Row | Key |
  |---|---|
  | `Speed up, climb` | `W` (`Z` on AZERTY) |
  | `Slow down, descend` | `S` |
  | `Nose down` | `I`, or `Num8` |
  | `Nose up` | `K`, or `Num5` |

  The left and right click still accelerate and brake then, and `I` and `K` turn the camera only outside the pilot's seat. Any other free key does as well. A row of `F1` takes one key, so `Num+` and `Num-` do nothing any more, nor do `Num8` and `Num5` with the nose on `I` and `K`. To keep both, name both in `controls.ini`: `flight_throttle_up = W, NUMADD`, `flight_throttle_down = S, NUMSUBTRACT`, `flight_pitch_down = I, NUM8`, `flight_pitch_up = K, NUM5`.

  Keys you gave an aircraft yourself stay. With `Nose up` on `N` and `Nose down` on `O`, say, the way out until now for a keyboard without a numpad, both go on working; `W` and `S` move the nose too, so accelerate with the left mouse button.

  Your own keys go first, and a key that flies does nothing else in the pilot's seat. Name all ten lines if you write them by hand: where a file has only some of them, the others have no key in the Stable engine, and in the Native engine their usual ones, but for those you gave to another line. In the Stable engine `flight_mouse = 1` (or `LEONIDA_FLIGHT_MOUSE=1`) has the mouse pitch and roll.

These need build 1.0.2.1 (checked at start) and change nothing when left off.

### Puzzle drag (swipe / drag / turn minigames)
When a puzzle shows the **R** stick icon, hold **R** or **Mouse5** and move the mouse in the indicated direction. You can keep the mouse still to hold the angle, or trace a circle to turn the stick. Release the button to center it. If a puzzle in a vehicle also needs the keys that move you, press **F5** first, and again afterwards.

Classic PC uses **Mouse4** for left-stick puzzles. Both drag bindings are editable in `F1` → Keys or with `left_stick_drag` and `right_stick_drag`. The camera pauses during a drag. `stick_drag_range` (default 400 mouse counts) sets how far you move the mouse to reach the edge of the stick's range.

In an [online session](online.md), **Y** opens the chat over the game (`online_chat`): type, Enter sends, Esc cancels. The game gets none of what you type. Out of a session the key does nothing. If your own layout already uses Y, the chat has no key until you give it one. **U** (`online_accept`) takes what another player holds out to you, on the same terms.

### Customizing Keybinds & Sensitivity (`controls.ini`)
`controls.ini` is **optional** (defaults work automatically without creating it). To customize bindings or sensitivity:
1. Copy [`docs/controls.example.ini`](controls.example.ini) into your main **`Leonida\`** folder and rename it to **`controls.ini`** (next to `options.ini`).
2. Edit any key or sensitivity value and restart the game. Edited with the game open, the file keeps your lines when F1 changes another one.

F1 and the key caps on the screen show the signs of your own keyboard (`$` and `!` on an AZERTY one). The file has names that are the same on every keyboard, those of a US one: `Semicolon`, or the key's number (`0xDF`) where it has none.

A letter you set, in `F1` or in the file, is the key with that letter: `move_up = Z` is `Z` on any keyboard, and `profile = custom` keeps every line as it is written. Only the ready-made layouts and controls without a line go by place (a control without a line keeps its own letter when another line already has the key at its place). A `profile = classic` file therefore says `move_up = W` on an AZERTY keyboard too, and plays with `Z`; when you change one key of it, `F1` first writes the others as they are on your keyboard. A custom file from before this that still says `W` `A` `S` `D` keeps them: choose the layout again in `F1` → Keys to have it by place.

### Showing PC Key-Cap Button Prompts In-Game
With `LEONIDA_PROMPTS=auto` (the default) the buttons on the screen follow what you have in hand: a key, a click or a moved mouse shows the keys, a button or a moved stick shows the pad's. Until something is touched they are those of the pad connected, else the keys; with `LEONIDA_CONTROLS=mnk` always the keys. Mouse buttons, the mouse's movement, Space, Shift, Enter and the arrow keys are shown as drawings. To force the keys (for example with a pad plugged in), set in `Leonida\bin\launch.ps1`:
```powershell
$env:LEONIDA_PROMPTS = 'keys'
```

---

## 2. PlayStation DualSense / DualSense Edge / DualShock 4

Enhanced `leonida.exe` includes **native HID support** over **both USB and Bluetooth** — no third-party remappers needed!

1. **Close DS4Windows and Steam completely** before launching! Both tools intercept or create virtual Xbox controllers that conflict with native HID polling.
2. Connect your DualSense or DualShock 4 via USB or Bluetooth and launch `series-s.cmd` or `series-x.cmd`.
3. **PlayStation Prompts** (`Cross`, `Circle`, `Square`, `Triangle`, `L1`–`R2`, `Touchpad`) activate **automatically** with `LEONIDA_PROMPTS=auto` as soon as a PlayStation controller is in use, and from the start when one is connected.
4. **Full PS5 DualSense Features** activate **automatically** whenever a PlayStation pad is connected — including pads woken from sleep or plugged in **after** `leonida` starts (build `1.0.2.1`; Xbox controllers keep stock Xbox rumble and trigger behavior while no PlayStation pad is connected):
   - **Adaptive Triggers** (`LEONIDA_DS_TRIGGERS=1`, default auto): byte-accurate PS5 trigger effects (`Weapon`, `Feedback`, `MultiFeedback`, `Slope`, `Vibration`, `MultiVibration`) on L2 & R2 over USB and Bluetooth. Active triggers are automatically released (`0x05`) and rumble motors stopped when the game exits so triggers do not stay stiff.
   - **R2 Vehicle Throttle Notch** & **PS5 Rumble Curve**: authentic PS5 70% R2 car throttle bump and PS5 dual-motor rumble split.
   - **Dynamic Light Bar**: follows the title's live PS5 light bar effects (e.g. flashing red/blue police lights) unless overridden via `LEONIDA_DS_LIGHTBAR`.
   - **Fine haptics** (`LEONIDA_DS_HAPTICS`, default auto), **by cable and over Bluetooth**: the PS5's own haptic sounds on the DualSense's actuators, the title's rumble in the same stream, a steady engine felt as a rumble rather than heard. By cable they go to the pad's USB audio and to no other output; over Bluetooth, to the pad's reports. A poor Bluetooth link goes down in quality, then back to plain rumble.
   - **Controller speaker** (`LEONIDA_DS_SPEAKER`, default on): phone, calls, GPS and police radio play on the DualSense, as on a PS5, by cable and over Bluetooth, and on the usual output too unless the pad alone is chosen. Headphones in the pad turn it off. The game's own sound leaves a DualSense that has no headphones in it, and comes back when some are plugged in; a DualShock 4's output is left as Windows has it.
   - **Capacitive Touchpad** (`LEONIDA_DS_TOUCHPAD`, default `auto`/`on`, USB and Bluetooth): on the world map (build `1.0.2.1`), **1-finger drag** pans the map and **2-finger pinch** zooms smoothly around the center reticle; during gameplay, deliberate **4-direction 1-finger swipes** emit D-pad taps (up/down/left/right) with deadzone and duration filtering to ignore accidental thumb brushes. Set `LEONIDA_DS_TOUCHPAD=map` for map pan/pinch only, `split` to also split right-half clicks to `Menu` (left half stays `View`), or `0`/`off` to disable capacitive gestures (physical click stays `View`).
   - **Not with `SDL3.dll`:** haptics over Bluetooth and the pad's speaker need leonida's own HID reader. The trigger effects and the light bar are sent by leonida's own HID reader, which only runs while pads are read through XInput. If `SDL3.dll` is in `Leonida\bin\` (or in the folder `LEONIDA_SDL_PATH` names) and starts, SDL becomes the pad source and reads the gamepads it recognizes, a DualSense included, and leonida's HID reader is not started, so the triggers and light bar get nothing from the game. `play.log` tells which path is active: `host pads: from SDL <version> (<path>)` means SDL, while `PlayStation pad connected` and `PlayStation pad active: ...` mean the HID reader. To get them, remove or rename `SDL3.dll`, or point `$env:LEONIDA_SDL_PATH` in `launch.ps1` at an empty folder. See #1083 for reading PlayStation pads over HID even with SDL present.
5. **Optional Customization** (live in **`F1 → Controls`**, or via `Leonida\bin\launch.ps1`):
   - **DualSense trigger intensity** (`LEONIDA_DS_TRIGGER_STRENGTH`): scale adaptive trigger strength live between `Strong` (default), `Medium`, `Weak`, or `Off`
   - **DualSense light bar** (`LEONIDA_DS_LIGHTBAR`): switch live between `Dynamic (game)`, `Off`, `Blue`, `Red`, `Amber`, `Magenta`, `White` (or set any `#RRGGBB` hex color in env)
   - **DualSense haptics**: on or off, their strength, and **Stronger than a PS5** up to about an Xbox controller's
   - **Controller's speaker**: in the pad and on the usual output, in the pad alone, or off; the phone and the police radio apart, its volume, and the mute button to turn it off and on
   - **One strength per trigger**: aiming and shooting on foot, braking and gas at the wheel can each have their own, or follow the strength of the triggers; **Triggers always firm** adds a steady resistance where the game sets none (off by default)
   - **Light bar per character** (Jason, Lucia, with the light on Dynamic; the police lights go first) and **wanted stars** on the DualSense's five small lights (both off by default)
   - **Touchpad**: map, swipes, both or nothing, its speed, the map's way round, and the button each swipe presses, or holds while the finger stays
   - **Cable or Bluetooth** for a pad that has both, and how hard its motors shake
   - While the keyboard and mouse, or another pad, are the ones in use, a PlayStation pad gives no vibration and no trigger resistance; it does again as soon as it is pressed or moved
   - `$env:LEONIDA_DS_TRIGGER_RUMBLE = 'wall'` (use rigid wall instead of 28–80 Hz vibration for scalar trigger rumble fallback)
   - `$env:LEONIDA_PROMPTS = 'xbox'` (if you prefer Xbox ABXY icons on a PlayStation pad)

---

### Giving the pad's buttons another press

**`F1 → Keys`** has, under *Controller buttons*, a row for each button of the pad, Xbox or PlayStation, in four sets that open: on foot, at the wheel, in a boat and in the air. Each says what the game gets instead while you play. The last three follow the on-foot one until a button of theirs is changed. The game's menus, its map and F1 keep the buttons as they are, and the icons on the screen keep naming the game's own buttons.

The two paddles and the two Fn buttons of a **DualSense Edge** have a row each below them: the button each also presses, nothing until one is chosen. (Not tried on a real Edge; and not with `SDL3.dll`.)

---

## 3. Other Controllers via SDL3 (Switch Pro, 8BitDo, Generic Bluetooth/USB Pads)

Without extra files, `leonida.exe` reads pads through **XInput**, which only sees Xbox controllers (and pads that pretend to be one). A Nintendo Switch Pro Controller, 8BitDo pads in Switch/Android mode, or a generic Bluetooth gamepad can work everywhere else in Windows and still do nothing in the game.

`leonida.exe` can read those through **SDL3**'s gamepad API. It loads `SDL3.dll` at startup if the file is there; the package does not ship it.

1. Download the official Windows build from the [SDL releases](https://github.com/libsdl-org/SDL/releases): `SDL3-<version>-win32-x64.zip` (leonida is built against SDL 3.4's headers; take a 3.4.x or newer release).
2. Extract **`SDL3.dll`** only, into **`Leonida\bin\`** (next to `leonida.exe`). To keep it somewhere else, set `$env:LEONIDA_SDL_PATH` in `Leonida\bin\launch.ps1` to that folder.
3. Start the game as usual. `Leonida\logs\play.log` says which reader is in use:
   - without the DLL: `host pads: from XInput, which sees no DualShock 4 or DualSense: SDL3.dll not loaded from …`
   - with it, when a pad connects: `host pads: connected: <pad name>`
4. As with the DualSense, close Steam (Steam Input) and remappers such as DS4Windows / BetterJoy, so the pad isn't seen twice.

Notes:
- **Button prompts follow the pad as soon as it is used**, also one connected after the start. To keep one style whatever you use, set it in F1 → Controls, or in `launch.ps1`: `$env:LEONIDA_PROMPTS = 'xbox'`. With `LEONIDA_CONTROLS` at `mnk` they stay on the keys.
- **Input starts once pipeline compilation reaches 100 %**, the same as for any pad.
- **A DualSense read by SDL gets no adaptive triggers or light bar effects** (see section 2). Leave `SDL3.dll` out if you only play with a PlayStation pad.

### Nintendo Layout: Buttons by Printed Letter Instead of Position

SDL reports face buttons **by position**: the bottom button is Xbox **A**, which on a Nintendo pad is printed **B**. So when the game shows "A", you press the button labelled B (and X/Y are swapped the same way). The shoulders, triggers, `+`/`−` and stick clicks already line up (L/R = LB/RB, ZL/ZR = LT/RT, `+` = Menu, `−` = View).

To have the printed letters match the on-screen Xbox letters instead, give SDL a mapping with A↔B and X↔Y swapped. SDL reads `SDL_GAMECONTROLLERCONFIG` from the environment when it starts, and `launch.ps1` only clears `LEONIDA_*` variables, so add this line to `Leonida\bin\launch.ps1` next to the other `$env:` lines. It covers the **Nintendo Switch Pro Controller** over Bluetooth (`0500…`) and USB (`0300…`):

```powershell
$env:SDL_GAMECONTROLLERCONFIG = "0500b7e67e0500000920000000006803,Nintendo Switch Pro Controller,a:b1,b:b0,back:b4,dpdown:h0.4,dpleft:h0.8,dpright:h0.2,dpup:h0.1,guide:b5,leftshoulder:b9,leftstick:b7,lefttrigger:a4,leftx:a0,lefty:a1,rightshoulder:b10,rightstick:b8,righttrigger:a5,rightx:a2,righty:a3,start:b6,x:b3,y:b2,misc1:b11,`n0300b7e67e0500000920000000006803,Nintendo Switch Pro Controller,a:b1,b:b0,back:b4,dpdown:h0.4,dpleft:h0.8,dpright:h0.2,dpup:h0.1,guide:b5,leftshoulder:b9,leftstick:b7,lefttrigger:a4,leftx:a0,lefty:a1,rightshoulder:b10,rightstick:b8,righttrigger:a5,rightx:a2,righty:a3,start:b6,x:b3,y:b2,misc1:b11,"
```

- The mapping is SDL's own default for this pad with only `a`/`b` and `x`/`y` exchanged; `` `n `` separates the two lines.
- Other pads have their own GUID (the first field). Take that pad's default SDL mapping and swap the same four entries.
- Remove the line to go back to positional buttons. It is read only at startup.
- Updating leonida replaces `launch.ps1`, so add the line again after an update.

---

## 4. Native `mods\` Loader & Trainers (WorldSmith / Z-ROX / Kerosene)

Enhanced `leonida.exe` loads `.dll` and `.asi` mods natively at startup — no `xinput1_4.dll` proxy needed:

1. Create a **`mods`** folder inside your `Leonida\` folder (`Leonida\mods\`).
2. Drop your trainer `.dll` or `.asi` (e.g., `worldsmith.dll`) into `Leonida\mods\`.
   - **VISE:** `mods\vise` is a folder of its own for [VISE](https://github.com/letilav0/VISE), which runs plugins (`vise\plugins\*.asi`) and scripts (`vise\scripts\*.luau`) and lets mods stand in for the game's textures and files (`vise\mods`). Mandy starts `vise\vise_core.dll` from there once the game is in memory, with either engine. The launcher installs it from its list, and puts such mods there when they are imported.
   - **ViceHook plugins:** a mods folder with `ViceHook.dll` in it is a ViceHook plugin folder. ViceHook loads **every** `.asi` beside it itself (its plugins, such as ViceMenu or Kerosene), from a copy in `%TEMP%` so that Insert can reload them. ViceHook hooks `GetModuleFileName` so that each copy still reports its path in the mods folder, and a plugin finds the files beside its `.asi` there. If that hook cannot be enabled, ViceHook loads the plugins in place instead. So once ViceHook has loaded, leonida leaves those `.asi` files to it instead of loading them a second time. If `ViceHook.dll` fails to load, leonida loads them itself, as without ViceHook. To have a standalone `.asi` trainer loaded by leonida alone, put it in another mods folder, such as `%LOCALAPPDATA%\leonida\mods`.
   - **A mod that waits for its host to load the game** begins with the call its host loads the game by (`LoadLibraryExW`). The native engine makes that call once for every such mod. The usual engine loads the game before the mods that do not go by the name of one of Windows' libraries, so there such a mod needs its starter in the mods folder under such a name (`xinput1_4.dll`). One that puts rows of its own into the pause menu (`bbc_mods.dll`) has them beside the *Save & quit* row, which stays the last, with either engine.
3. **Z-ROX Controller Hold (`LEONIDA_TRAINER=1`):** When `LEONIDA_TRAINER=1` is set, `leonida.exe` maps the shared Z-ROX memory page (`0x5A52_4F58_0000`) so navigating the Z-ROX menu on a gamepad pauses D-Pad / A / B / LB / RB inputs in-game automatically.
4. Set `$env:LEONIDA_NO_MODS = '1'` if you want to temporarily boot with all mods disabled.
