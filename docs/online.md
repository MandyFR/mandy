# Playing together (F1 > Online)

The Online tab opens or joins a session with other players: they appear in your world with their looks, moves,
weapons and vehicles, and share the host's time, weather, passers-by and traffic. What you make
appear with the F4 menu, they see too, and you can give each other things. The engine is Menyoo DX12's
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

Until you are in a session the first page says it plainly: nothing is encrypted, the other players, the server for the
codes, Cloudflare and Google see your IP address ([who sees what](#what-it-touches)), so play only with people you know.

**More options**, closed until you open it (Enter, a click or the right arrow), has what is seldom needed:

- On *Create a session*:
  - **Share everything**, on: cars and things from the F4 menu, teleporting, wanted stars, radio, games and effects
    pass from one player to another ([what exactly](#share-everything)). Turn it off to play with strangers
    (`share = 0` in `online.ini`, beside `settings.ini`).
  - **Host directly**: friends join your address, without a code. On the same network the one shown is enough; over the
    internet they need your public address and UDP port 7788 open on your router (`port = ...` in `online.ini` for
    another). Windows asks whether the game may be reached: click *Allow*, or nobody can get in. A session with a code
    does not need that: the PC calls the relay first, and only answers come in.
  - **Open the port on my router (UPnP)**: off unless you turn it on (`upnp = 1` in `online.ini`). On, hosting with a
    code asks your router to open a UDP port for the session.
- In a session: **Do not get hit**, **Share everything**, and what is shown in game.

F puts the whole tab back to its defaults, folded rows included; your name stays, and so does *Do not get hit*.

## What a session is for

Chosen before hosting, in *Create a session*:

- **Mode**: *Free roam* (the default at every start of the game): together in the host's world, each with their own
  missions. *Story for 2* and *Story for 4*: **the host plays their missions**, a guest takes the partner's place and
  the others go along. `LEONIDA_ONLINE_STORY=0` takes it away: it can be neither hosted nor joined on that PC, whose
  player stays in free roam beside a host who plays it.
- **Players**: 2 to 8, the host included (`players` in `online.ini`; more is brought down to 8). The engine and the
  relay in it hold to the same limit (`MAX_LOBBY_PLAYERS` in `crates/leonida-mp/src/myrl.rs`), also in a room or on a
  server another engine opened for more: this game shows 7 others at most. A story has its own number.
- **Shoot each other**: off at every start of the game. The host can change it during the session, the guests see it in
  the tab while it is on and are told when it changes.

**When the relay stops answering.** A session with a code lives on its relay. After 15 s without a word from it (of the
game's running: a loading does not count) the game says so, over the picture and in the tab, the code is shown as not
working and can no longer be copied; it says so too when the relay is back. Those who are connected straight to each
other go on playing, the others stop moving and go after 20 s.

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

## What you make appear, and what you give

- **The vehicle of the F4 menu** is there for the others as soon as you make it: where it stands, its colours, moved,
  driven by any of you, wrecked, gone. The title keeps one at a time for each player, so a new one takes the place of
  the one before, unless somebody sits in that one: then it goes once they are out.
- **The people and animals of the F4 menu**: the first 20 of yours, where they walk at yours. One who dies is gone at the
  others'.
- **Objects**: « Copy the object ahead » (F4 > Together) makes another of the closest object in front of you, 20 a
  player. The names of the title's objects are not known here, so there is no list to pick from.
- **A weapon you put down** (F4 > Weapons > Drop this weapon, or the game's own gesture) lies there for the others as
  well. Who comes to it takes it with the key, the first one gets it. The game's own pickup stays on your side.
- **Gifts** (F4 > Together > Give something): the weapon in your hand, health and armour, money. The other one is told
  « Tweek gives you: ... » and says yes with **U** (`online_accept` in F1 > Keys) or in F4 > Together, within 20
  seconds. Nothing is taken from you, and nothing enters anybody's pockets without their yes. If their game cannot give it
  (they carry that weapon already, or all the money they may), both of you are told.

The others' things go at the end of the session, or as soon as *Share everything* is turned off, and so do the objects you
placed; one you are sitting in goes once you are out. Your own vehicle and people stay with you. A host with an older
version does not pass these things on from one guest to another.

### Share everything

On by default (*More options*), for playing between friends. The others' things above are there only with it, and it lets
them do more to your game, each within its limits (`crates/leonida-coop/src/guard/open.rs`):

| What | How much, and what is given back |
| --- | --- |
| « Bring everyone here » of the host | beside the host only, every 10 s at most |
| Effects for everyone (sky, gravity, speed, size, cars, clothes, meteors) | the host's; a minute at most; undone at their end, and at the end of the session |
| Shared stars, if the host turns them on | 5 at most; your own come back at the end; those you lost are not given back at once |
| The radio of the car you ride in | your own station comes back at the end |
| A clock that stands still, snow | given back at the end |
| The host's passers-by and traffic, in place of yours around the host | each player's own come back with it off, and at the end; `LEONIDA_ONLINE_TRAFFIC=0` leaves them out alone |
| Your shots on the host's passers-by and cars, and theirs on yours | only while the host shares its traffic; the kills count for the host's statistics |
| Objects a host of the original engine places | 80, as one of ours' |
| In a story: the host's cutscenes and camera, being put at the partner's place | 300 m around the host; let go 8 s after its last word, or after 15 minutes |

A guest then also plays by the host's rule on shooting each other. **Off**, for playing with people you do not know:
none of the above passes, « Bring everyone here » only asks you, and a guest is out of the shooting between players.
What came of it until then is given back at once. A gift still needs your yes, as always.

Never, whatever is shared: your money or your things set or taken by somebody else, commands of a server (money,
vehicles, teleports), being made another character, and effects that would stay in your save (a random weapon, outfit
or walk).

The F4 menu's **Together** page is there only during a session: go to a player, bring everyone, give, and for the host
the effects, the game of tag (who is « it » passes it on by coming within 5.5 m) and shared stars.

## In game

- **Names**: each other player's name over their head with a thin bar of health (pink under a quarter), smaller and
  fainter with the distance. Out of view, a mark at the edge of the screen says which way they are and how far; from
  250 m on the mark is used in view too.
- **The card**, top right: how many players, the ping and their names, for 8 seconds when someone joins or leaves, and
  beside F1 while it is open.
- **Messages**, bottom left over the minimap: who joined or left and the chat, 6 seconds each, 5 at most.
- **Y** writes to everyone without opening F1 (`online_chat` in F1 > Keys): Enter sends, Esc cancels, and the game gets
  none of what you type.
- **U** takes what is held out to you, or the weapon a friend put down at your feet (`online_accept`).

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

What you accept is yours and is saved: a weapon, money (20 000 $ at most on you, the game's own limit), health. So are the
kills and the damage of what you do together, and where you are when you are brought somewhere. The others' vehicles and
objects are the session's; not checked in game: a save the game writes by itself while you drive one of them.

With *Share everything* off, a guest joins out of the shooting between players (the engine's passive mode): a host's word
alone does not get them hurt by the others, nor the others by them.

Of what a host, a player or a server sends, only what is named in `crates/leonida-coop/src/guard.rs` reaches the
game, by the mode **this player** agreed to. In free roam: the players with their vehicles, shots and explosions, and the host's traffic, passers-by, time and weather
(your own come back when the session ends: your time of day as it would be by then, and the weather you had; a save
written during it has the host's), what the players make appear and give, and what
[*Share everything*](#share-everything) opens. Everything else the original engine does is left out: a host or server
setting your money, placing vehicles by command, fading your screen, opening or locking doors, and its story mode, which
ends the guests' own missions. Joining still takes you next to the host, once.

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

With *Share everything* off a guest does not see the host's cutscenes, and a mission that moves the partner leaves them
behind.

## What a stranger can do

- **To a direct host.** Anyone may knock at the port. An address that has not shown it is real gets one question
  (20 bytes for the 160 it sent) and nothing else: no place in the session, nobody's position. The question is the
  relay protocol's Ping, which Menyoo DX12 4.3.2 and the engines made from it send back by themselves, so their
  players join as before; a client that does not answer it cannot join. A PC that runs such an engine answers for its
  own address, so this does not stop someone who targets one of them.
- **To a player.** Explosions count only within 100 m of the character of the player who sends them, four a second.
  Things made to appear: 3 vehicles, 24 objects, 20 people and 6 weapons a player, within 150 m of their character, a few
  new ones at a time, each of a model the game has of that kind. Only somebody who is in the session and seen in it is
  heard, and only for themselves.
- **From behind the same router.** A player is known by their address. Two who share one (a home, a shared connection) look
  the same to the others: once the address of the second has answered the host, they can speak for the first.
- **On your network.** In a session with a code, a private address speaks for a player only when that player is on
  the same network as you.
- **The relay itself.** The PCs believe what comes through it. Whoever runs it (Menyoo's public relays, or one you set
  yourself) can read everything that passes, chat, places and addresses, speak for any player, the host included, send
  somebody away or name another host, and hold packets back. The code and its password keep out other players, not the
  relay. What it says is held to the same limits as what a player or a host says (`crates/leonida-coop/src/guard.rs`), so
  that it gives nobody money, a weapon or a call without their yes, and runs none of the engine's commands. To do without
  one, *Host directly*.
- Nothing is encrypted or signed: someone on the path between two players can still read and forge.

## If it fails

An error inside the engine ends the session, and no other can be started until the game is started again. What the session
had made of your game goes in the updates that follow: the others' characters, cars and things, the effects, the stars,
the radio, the time and the weather (`leonida_clean_up` in `crates/leonida-coop/leonida_give_back.rs`). The F4 menu works
again as soon as that is done.

## The game's code

The engine changes the game's code at a few places while it runs, each only if the bytes there are the expected
ones and can be moved, in one exchange or with the game's other threads stopped for a moment
(`crates/leonida-loader/src/live_patch.rs`). A place that does not fit is left alone, named once in the log, and the
tab says that some things will not be shared.
