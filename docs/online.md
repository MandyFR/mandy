# Playing together (F1 > Online)

The Online tab opens or joins a session with other players: they appear in your world with their looks, moves,
weapons and vehicles, and share the host's time and weather (not its traffic: `LEONIDA_ONLINE_TRAFFIC`). The engine is Menyoo DX12's
([credits](credits.md)), so its players and ours can meet.

## Starting

Be in the game's world, open F1 and go to Online. The tab is three short pages; Esc (or B) goes back from the second.

- **Play with friends**: your name, *Join a friend* and *Create a session*.
  - *Join a friend*: type or paste (Ctrl+V) a code, `CODE:password`, an address or an invite. One you copied is there
    already.
  - *Create a session* opens the second page.
- **Create a session**: the mode, how many players, whether they may shoot each other, then *Create the session*: a
  short code (`K7M-9P2`) is made and copied; friends choose *Join a friend* and type it.
- **In the session**: over the page, how many you are, the mode, the code and who is there. Below, *Copy the invite*,
  the chat (press Enter, type), the race and the shooting (the host's; a guest sees them while there is one), and
  *Leave the session*.

Until you are in a session the first page says it plainly: nothing is encrypted, the other players and the servers used
see your IP address, so play only with people you know.

**More options**, closed until you open it (Enter, a click or the right arrow), has what is seldom needed:

- On *Create a session*:
  - **Share everything**, on: cars and things from the F4 menu, teleporting, wanted stars, radio, games and effects
    pass from one player to another. Turn it off to play with strangers (`share = 0` in `online.ini`, beside
    `settings.ini`).
  - **Host directly**: friends join your address, without a code. On the same network the one shown is enough; over the
    internet they need your public address and UDP port 7788 open on your router (`port = ...` in `online.ini` for
    another). Windows asks whether the game may be reached: click *Allow*, or nobody can get in.
  - **Open the port on my router (UPnP)**: off unless you turn it on (`upnp = 1` in `online.ini`). On, hosting with a
    code asks your router to open a UDP port for the session.
- In a session: **Do not get hit**, **Share everything**, and what is shown in game.

F puts the whole tab back to its defaults, folded rows included; your name stays, and so does *Do not get hit*.

## What a session is for

Chosen before hosting, in *Create a session*:

- **Mode**: *Free roam* (the default at every start of the game): together in the host's world, each with their own
  missions. *Story for 2* and *Story for 4*: **the host plays their missions**, a guest takes the partner's place and
  the others go along. Both are dimmed, and the help of that row says "soon", until `STORY_READY` in `crates/leonida-hle/src/online.rs` is true: it needs
  the host's cars and people, whose sharing still stops a guest's title. `LEONIDA_ONLINE_STORY=1` opens it for tests
  (on every PC of the session) and shares them for that session.
- **Players**: 2 to 8, the host included (`players` in `online.ini`). `PLAYERS_MOST` is the limit; the engine
  and its relays take 16. A story has its own number.
- **Shoot each other**: off at every start of the game. The host can change it during the session, the guests see it in
  the tab while it is on and are told when it changes.

In a session, everybody has **Do not get hit** in *More options* (the engine's passive mode: this player neither hurts nor is hurt by the
others, until the session ends). It does not depend on the story, and neither does the race.

**The race.** The host places a point on the game's map, at least 50 m away, and starts: 3, 2, 1, then the way to the
finish, who is where and the times at the top right, and a mark on the finish. A player within 18 m of the point has
arrived; the race ends when all have, or 15 s after the first. Nobody is moved: each starts from where they are, so a
guest is not asked. Players of Menyoo DX12 4.3.2 and the engines made from it take part; an older Mandy guest
only has no display of it.

**Joining a story** takes two yeses. The host's PC says that it is one with the first packets of a session, and a guest
waits at the door until the mode is known: for up to 2.5 s with a host whose game shares missions in every mode, as
Menyoo's does. If it is a story the guest is shown nothing of the host's world and nothing of theirs changes until they
answer *Yes* to the tab's one question, *Play Story for 2 with the host?*. An arrow only lights an answer, Enter or a
click takes it, and nothing is taken in the first 0.7 s. *No* leaves the session, or, when the story comes in the middle
of a free roam session, stays in free roam. A host too old to say a mode is free roam.

## In game

- **Names**: each other player's name over their head with a thin bar of health (pink under a quarter), smaller and
  fainter with the distance. Out of view, a mark at the edge of the screen says which way they are and how far; from
  250 m on the mark is used in view too.
- **The card**, top right: how many players, the ping and their names, for 8 seconds when someone joins or leaves, and
  beside F1 while it is open.
- **Messages**, bottom left over the minimap: who joined or left and the chat, 6 seconds each, 5 at most.
- **Y** writes to everyone without opening F1 (`online_chat` in F1 > Keys): Enter sends, Esc cancels, and the game gets
  none of what you type.

The three can be turned off in a session, in *More options* (`names`, `card` and `messages` in `online.ini`, `0` for
off). No name shows over the pause menu or the map.

## What it touches

- **Alone, nothing.** Until you host or join, no thread runs, no socket is open and no byte of the game is changed.
  `LEONIDA_ONLINE=0` takes the tab away as well.
- **The first session of a run** makes the game's update call the engine; the engine then places hooks of its own.
  They stay until the game closes, idle once you have left.
- **Who sees your address.** With a code: Menyoo's public relays, and the players, since the PCs also talk directly
  when they can. Hosting with a code also asks Cloudflare's and Google's STUN servers for your public address, and
  only if you turned it on, your router to open a port for the session (UPnP or NAT-PMP, given back when you leave,
  an hour at most). Hosting directly: the players who join, and every PC of your network, which the session is
  announced to (your name and addresses, every 2 s); a session with a code is not announced. Menyoo's relays are
  asked only when you host or join. No Rockstar or Xbox service is used.
- **Nothing starts by itself.** A `menyooStuff\auto_join.json` another program leaves is not read: a session starts
  only from the tab.
- **Logs.** The default log has no chat, no player's name and no address of a player; only a diagnostics build
  asked for the engine's debug lines (`LEONIDA_LOG=info,leonida_coop=debug`) has the names. For a player's
  character or vehicle that blinks or goes, `LEONIDA_LOG=info,leonida_coop::proxy=debug` in the same build says each
  time one is made, taken away, put back in place or shown again, and why, with no name and no address. It also says
  when a character stays more than 1.5 m over or under where its player is for half a second, and why as far as known.
- **Same game for all.** Only build 1.0.2.1 is accepted; any other is refused with a message.

## Your save

Nothing in a session writes a save by itself, but the game goes on saving as usual, and what happened stays: joining
moves you next to the host, and what you spend, lose or do counts. So before each session the saves are copied to
`online\saves-<date>` beside `settings.ini` (the five newest copies are kept). If the copy fails, the session does not
start; if there is no save to copy yet, it starts and F1 says that there is no copy. To go back: close the game, and
put the content of that folder in place of the `saves` folder beside `settings.ini`.

A guest joins out of the shooting between players (the engine's passive mode): a host's word alone does not get them
hurt by the others, nor the others by them.

Of what a host, a player or a server sends, only what is named in `crates/leonida-coop/src/guard.rs` reaches the
game, by the mode **this player** agreed to. In free roam: the players with their vehicles, shots and explosions, and the host's traffic, passers-by, time and weather
(given back to the game when the session ends). Everything else the original engine does is left out: a host or
server setting your money or wanted level, giving effects, placing props or vehicles by command, pulling you across
the map, fading your screen or holding your camera, opening or locking doors, and its story mode, which ends the
guests' own missions. Joining still takes you next to the host, once.

In a story, a guest who said yes takes these from the host only, during a mission of the host's and within 300 m of the
host's player:

| Opened | What may stay in the guest's save |
| --- | --- |
| Objective, subtitles, marks on the map | nothing: taken away at the mission's end |
| Starting again from the checkpoint: beside the host, once the host is there, every 10 s at most | where the player is |
| The mission's cars, people and things | nothing from the engine; a car the player goes on driving, if the game counts it as theirs |
| Doors locked or unlocked | their state, which the game keeps |
| Rooms kept loaded | nothing |
| The black between two scenes, 10 s at most | nothing |

The engine also ends **the guest's own mission** (the checkpoint is lost), keeps new ones from starting, and keeps the
guest's own partner out of sight and under the ground until the session ends: a save written meanwhile may have both
as they were at that moment (not checked in game). The copy made before the session has neither.

Refused in every mode: money, a wanted level, chaos effects, being summoned, being put somewhere at the host's word (the
engine's partner orders, which also change the character), props placed by command, the host's camera and cutscenes. So
a guest does not see the host's cutscenes, and a mission that moves the partner leaves them behind.

## What a stranger can do

- **To a direct host.** Anyone may knock at the port. An address that has not shown it is real gets one question
  (20 bytes for the 160 it sent) and nothing else: no place in the session, nobody's position. The question is the
  relay protocol's Ping, which Menyoo DX12 4.3.2 and the engines made from it send back by themselves, so their
  players join as before; a client that does not answer it cannot join. A PC that runs such an engine answers for its
  own address, so this does not stop someone who targets one of them.
- **To a player.** Explosions count only within 100 m of the character of the player who sends them, four a second.
- **On your network.** In a session with a code, a private address speaks for a player only when that player is on
  the same network as you.
- Nothing is encrypted or signed: someone on the path between two players can still read and forge.

## The game's code

The engine changes the game's code at a few places while it runs, each only if the bytes there are the expected
ones and can be moved, in one exchange or with the game's other threads stopped for a moment
(`crates/leonida-loader/src/live_patch.rs`). A place that does not fit is left alone, named once in the log, and the
tab says that some things will not be shared.
