# Playing together (F1 > Online)

The Online tab opens or joins a session with other players: they appear in your world with their looks, moves,
weapons and vehicles, and share the host's time, weather, passers-by and traffic. What you make
appear with the F4 menu, they see too, and you can give each other things. The engine is Menyoo DX12's
([credits](credits.md)), so its players and ours can meet.

## Starting

Be in the game's world, open F1 and go to Online. The tab is three short pages; Esc (or B) goes back from the second.

- **Play with friends**: your name, *Join a friend* and *Create a session*.
  - *Join a friend*: type or paste (Ctrl+V) your friend's [invite](#the-invite), whole. One you copied is there
    already.
  - *Create a session* opens the second page.
- **Create a session**: the mode, how many players, whether they may shoot each other, then *Create the session*: a
  invite (`K7M-9P2-4HTQ-XB7P`) is made and copied; friends choose *Join a friend* and paste or type it.
- **In the session**: over the page, how many you are, the mode, the invite and who is there. Below, *Copy the invite*,
  the chat (press Enter, type), the race and the shooting (the host's; a guest sees them while there is one), and
  *Leave the session*. On the right, *In this session* says what is on for everybody, host or guest: the mode, the
  shooting (off for who chose *Do not get hit*), the host's traffic and passers-by (for a guest, whether they do come),
  the time and the weather, the wanted stars, *Share everything*, and a race or a game of tag while there is one.

Until you are in a session the first page says it plainly: the other players, the server for the
codes, Cloudflare and Google see your IP address ([who sees what](#what-it-touches)), so play only with people you know.

**More options**, closed until you open it (Enter, a click or the right arrow), has what is seldom needed:

- On *Create a session*:
  - **Share everything**, on: cars and things from the F4 menu, teleporting, wanted stars, radio, games and effects
    pass from one player to another ([what exactly](#share-everything)). Turn it off to play with strangers
    (`share = 0` in `online.ini`, beside `settings.ini`).
  - **Shared wanted stars**, off: when one of you is wanted, all of you are (`stars = 1`). The F4 menu's *Together* page
    has it too, for the session on.
  - **Shared traffic and people**, on: your passers-by and traffic are in your friends' streets, as long as *Share
    everything* is on too. Off, each has their own (`traffic = 0`).
  - **Shared time and weather**, on: yours, for everybody. Off, your friends' own come back at once (`world = 0`). Not in a
    story, which has the host's.
  - **Host directly**: friends join your PC itself, with the same kind of invite (`192.168.1.20:7788#4HTQ-XB7P`). On the
    same network the one shown is enough; over the internet put your public address in the place of that one, before the
    `#`, and open UDP port 7788 on your router (`port = ...` in `online.ini` for another). Windows asks whether the game
    may be reached: click *Allow*, or nobody can get in. A session with a code does not need that: the PC calls the relay
    first, and only answers come in.
  - **Open the port on my router (UPnP)**: off unless you turn it on (`upnp = 1` in `online.ini`). On, hosting with a
    code asks your router to open a UDP port for the session.
- In a session: **Do not get hit**, **Share everything**, for the host the stars, the traffic and the time and weather as
  above, which take effect at once, and what is shown in game.

F puts the whole tab back to its defaults, folded rows included; your name stays, and so does *Do not get hit*.

## The invite

What a friend needs is one text, copied by *Create the session* and by *Copy the invite*:

| Session | The invite |
| --- | --- |
| With a code | `K7M-9P2-4HTQ-XB7P` |
| Direct | `192.168.1.20:7788#4HTQ-XB7P` |
| With a code, when Menyoo's relays cannot be reached (the relay is on the host's PC) | `192.168.1.40:27019 K7M-9P2-4HTQ-XB7P` |

The last eight letters are a **secret** that the host's PC draws for each session. The game shows by itself that it knows
them, and who does not know them does not get in: nobody is asked anything at the door. They can be dictated: capitals or
not, spaces and dashes do not matter, and no letter looks like another (no `I`, `L`, `O`, `0` or `1`).

- **Copy it whole.** With the short code or the address alone, the game says « Copy the whole invite » and the session
  ends there. With the letters of another session it says that the invite is not for this one.
- **It lasts as long as the session**, also when the host leaves and another player becomes the host: the same invite
  still works. The next session has another.
- **An older Mandy, or Menyoo DX12**, cannot show it, and does not get into a session of this version. The player is told
  so in the chat, in the host's language and in English. The other way round nothing changes: with the short code,
  `CODE:password` or the address of an older host, this version joins it as before.
- **Two versions with the invite do not play together** when what is said in a session changed between them (the number in
  `MARK`, `crates/leonida-invite/src/wire.rs`). Who joins reads that the versions differ, and nothing is opened.
- **It is in no log**, no report and no captured frame: `***` stands for it there, and in F1 while the game may write
  frames (`LEONIDA_CAPTURE`, a diagnostics build), where *Copy the invite* still gives it. Treat it as a key to your
  session: who has it can come in and pass it on.

[What it protects and what it does not](#what-the-secret-protects).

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

**When the host does not answer.** A relay says that there is a room, not that its host is still there, and a direct
session has nobody to say it. A guest who has not heard the host for 20 s is told that a game that loads may take a minute,
and after 90 s the session ends with a word on what to ask the host; a host who was there and stops without a goodbye is
waited for as long, from when they are taken from the players (20 s after their last word). Only the time of the guest's
own updates counts: a game that loads itself gives nobody up. The name over a player goes sooner: it fades two seconds
after their last word and is gone a second and a half later.

**When the relay stops answering.** A session with a code lives on its relay. After 15 s without a word from it (of the
game's running: a loading does not count) the game says so, over the picture and in the tab, the code is shown as not
working and can no longer be copied; it says so too when the relay is back. Those who are connected straight to each
other go on playing, the others stop moving and go after 20 s.

**When a player quits the game**, from its pause menu (*Save & quit*) or by closing the window, the others are told
and that player's character goes at once, instead of after the 20 s of silence.

In a session, everybody has **Do not get hit** in *More options* (the engine's passive mode: this player neither hurts nor is hurt by the
others, until the session ends). It does not depend on the story, and neither does the race.

**The map and the pause menu** do not stop the game while somebody else is in a free roam session: the host's traffic
and passers-by are everybody's, and the title sends nothing while it is stopped. The player is told so the first time;
they can be hurt meanwhile. In a mission, in a scene, in a story and alone it stops as ever
(`crates/leonida-coop/leonida_pause.rs`; `LEONIDA_ONLINE_PAUSE=1` stops it always). While one of them is open, and while
a line is typed in the chat, the layer makes nothing of the mouse, the keys and the pad for the character: no turn of
the camera, no driving, no punch at the others', no getting in or out of a friend's vehicle (`is_title_menu_open` in
`crates/leonida-hle/src/mousehook.rs`). What stops it all the same (a loading, a hitch, another window in front) is
spoken for by the thread that reads the packets: the player stands at the others', and a host who is joined by address
goes on passing its guests' packets from one to the other.

**The race.** The host places a point on the game's map, at least 50 m away, and starts: 3, 2, 1, then the way to the
finish, who is where and the times at the top right, and a mark on the finish. A player within 18 m of the point has
arrived; the race ends when all have, or 15 s after the first. Nobody is moved: each starts from where they are, so a
guest is not asked. Players of Menyoo DX12 4.3.2 and the engines made from it take part; an older Mandy guest
only has no display of it.

**Two stories that are not at the same mission.** A guest's game goes on running what its own story has going, whatever the
host's is: a guest further on has places open, people gone and marks on the map that the host does not have yet. Each game
says where its story stands (the number the title names its saves by), and where the host's and a guest's were not at the
same mission as they met, both are told: once over the picture, and in the tab as long as the session is on. Nothing of
either story is changed; to see the same world, start from saves at the same mission. An older game says nothing of it.
`LEONIDA_ONLINE_STORY_AT=0` leaves it out.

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
  « Tweek gives you: ... » and says yes with **U** (`online_accept` in F1 > Keys), in F1 > Online or in F4 > Together, within
  20 seconds. Nothing is taken from you, and nothing enters anybody's pockets without their yes. If their game cannot give it
  (they carry that weapon already, or all the money they may), both of you are told. Only a weapon of the F4 menu's own list
  is given, by a friend as by « Get all weapons »; any other is refused, with a line in the log.

**What a paid edition or an order ahead of the release brings is not given**: the public pages of the title's editions were
read for it, and one revolver, six vehicles and the place where one of them is picked up are off the lists
(`crates/leonida-menu/src/weapons.rs`, `vehicles.rs`, `places.rs`). Where it is not known whether the title has a plain one
of its own beside the sold one, it is off as well. The pages name no more; the game's program has no mark for it that we
found. One that is found later goes off the list.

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
| The host's passers-by and traffic, in place of yours within 200 m of the host (235 m once they are there), and what flies near the host from further away | each player's own come back with it off, further away, and at the end; `LEONIDA_ONLINE_TRAFFIC=0` leaves them out alone |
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

### Without the F4 menu

The menu is off until the player turns it on, and its hook in the game is there only if it was on as the game started. A
session does not need it. The hook a session puts in for itself does the same, at the same place of the same call of the
game (`apps/leonida/src/game_actions/online.rs`): the characters, getting in and out of a vehicle as it happens (and so that
nobody throws a friend out of theirs), the indicators of both, and what a friend gives. What it goes by is looked for in the
game at the first session, and the log has a line for each: `online, without the F4 menu: ... as with it`, or `not ...: not
found in this game: ...`, and then nothing is asked of the game for that one.

*F1 > Online > Go to a friend* opens on who is there: each row puts you beside them, and one calls everybody; what is held out
to you stands over the rest, with yes and no, for who has a pad or no key for it. Giving, the effects, the game of
tag and copied objects are the menu's own: turned on in F1 during a session, its Together page works at once, and the rest of
the menu from the next start on. `LEONIDA_ONLINE_WITHOUT_MENU=0`: all of this only with the menu, but the characters.

## In game

- **Names**: each other player's name over their head with a thin bar of health (pink under a quarter), smaller and
  fainter with the distance. Out of view, a mark at the edge of the screen says which way they are and how far; from
  250 m on the mark is used in view too.
- **Friends on the map**: a friend's mark is on the minimap, the pause map and the compass; *More options > Friends on the map*
  takes them all away (`marks` in `online.ini`, `0` for off), only for who turns it off.
- **Friends' pin**: it hangs on that mark. The title's small map pin at their
  place on the picture, seen through everything, is off; *More options > Friends' pin on screen* has it when they are far
  (from 75 m on, gone again under 60 m) or always (`pin` in `online.ini`: `0`, `1`, `2`). The point a player puts on the
  map keeps its pin (`crates/leonida-coop/leonida_pins.rs`).
- **The card**, top right: how many players, the ping (at a host's with some friends, each one's beside their name) and their names, for 8 seconds when someone joins or leaves, and
  beside F1 while it is open.
- **Messages**, bottom left over the minimap: who joined or left and the chat, 6 seconds each, 5 at most.
- **Y** writes to everyone without opening F1 (`online_chat` in F1 > Keys): Enter sends, Esc cancels, and the game gets
  none of what you type.
- **U** takes what is held out to you, or the weapon a friend put down at your feet (`online_accept`).

Names, card and messages can be turned off in a session, in *More options* (`names`, `card` and `messages` in `online.ini`, `0` for
off). No name shows over the pause menu or the map.

## Where the others are drawn

A player gives their place to everybody at every frame of their game, up to 60 times a second, and 30 times while nothing of
theirs moves: however far they are, however many, and however long a word takes to them. Who is reached through a relay only
has it 40 times a second: a relay passes on 1,200 packets a second of one player and drops the rest, and with seven friends
behind it and a full street a host sends 970 of them; with 60 places it would be 1,120, and more in a game of 80 frames. It
was so within 50 m alone, less often from 120 ms there and back on, and 10 times at rest (`LEONIDA_ONLINE_OFTEN=0`: less often
from 50 m on and to more than four others, as before). More often than
their frames there is nothing to say: a game moves its player once a frame, and no thread finds them anywhere else in between.
How far each friend is a host knows from their own answers, one a second (`crates/leonida-coop/leonida_ping.rs`): the middle
of the last five, `?` for who has not answered for six seconds or whose game is too old to. Nothing is sent by it.
Each place has the time of their own clock. Past 260 m their character and vehicle
are taken away here, and only the mark says where they are; they are made again, as they are by then, once they are within
245 m. This PC asks the others what their clock shows, once a second, and carries the last place it heard on to this
very moment: with the speed it had and with how that speed was changing (`crates/leonida-mp/src/course.rs`). So a friend's
car beside yours is where your friend has it, at any speed, and how unevenly the packets come does not show. What was
foreseen wrong - somebody brakes, turns on the spot - fades within a tenth of a second, and never by a step the eye takes for a jump (6 cm from one frame to the next for a vehicle). Nobody is foreseen
further than 0.26 s in a vehicle and 0.12 s on foot: with a friend that far away (about 400 ms there and back) they are
drawn late by the rest. A player whose packets stop slows down and stands. A game that stands still (a loading, the map, a
hitch) says so for its player, who stays in the session however long it takes.

**A line that is cut** (`leonida_cut.rs`, `leonida_back.rs`). While nothing is heard of the host for more than a second, the
clocks of its things stand still at the guest's: its cars and people go on for a moment, stand, and wait, for up to the 20 s
after which a silent player is taken for gone. They went after 2.5 to 4.5 s, the guest's own streets came back after ten, and
went again with the line. When the host is gone its streets go and the guest's own are back at once. And a guest who is back, or
who says that most of what was sent did not come, is told of the whole street again, the nearest first, a full one within a
second: what stands, what burns or was repaired meanwhile, and what stands on its wheels again. That was said a few times when
it happened, and was lost with the line: a car stood where it was not for up to 20 s more, or burned at one of the two alone for
good (`LEONIDA_ONLINE_CUT=0`: as before). To try it without a second PC: `test_player --heberge neuf --coupe 15`.

**A hitch of theirs is no stop.** That word came a tenth of a second into every hitch, and was believed: a friend's car stood
still in the middle of the street, and set off again as from a light, up to three metres off for more than half a second; an
aircraft was put back 13 m, stood in the air, and leapt 38 m. Whoever goes is now taken to go on, ever slower (to a third in
0.3 s), and what was shown too far of them is made good over as long; only after six tenths of a second is it a loading, and
they stand where they will be. Who says so again within a fifth of a second did run into a wall (`LEONIDA_ONLINE_HALTS=0`: as
before).

With a hitch of 0.26 s every four, on the bench: 601 jolts of over 40 m/s² a minute became 165, the hardest 8.7 m/s became 1.6;
an aircraft is 16 m off at the most, and was 38. A car is not nearer to where it is for it (0.3 m as a rule and 2.9 at the
most, where it was 0.2 and 2.2): it goes on in front of theirs, instead of standing behind them.

**A car beside a player is not that player's** (`leonida_beside.rs`). Whatever the host had within 2.6 m of a player, or of a
vehicle of theirs, was neither heard of by a guest's game, nor made, nor moved: a parked car one walked along was not there,
and one that brushed somebody stood still and was then put further on. The host does not say its players' vehicles among its
streets; only a car whose middle is within 0.8 m of one is taken for it, or one of the same model within 2.6 m: that is how
the car a player has just got into looks by a word of a moment ago. One that is not here yet is made as soon as its box, three
metres wide at the most so that wings and decks are none of it, stands neither in this player nor in what one drives
(`LEONIDA_ONLINE_BESIDE=0`: as before), nor in the way of this one within the 0.7 s it may take to be made: a motorbike at
30 m/s was in it by then (`LEONIDA_ONLINE_AHEAD=0`: only where they are at that moment). One that comes to stand in them all
the same, made late or put metres on, passes through them until it is out of them, and is solid for all else
(`leonida_apart.rs`; `LEONIDA_ONLINE_APART=0`: they run into each other). So of two of the same model side by side, two police
cars or two taxis, the host's is not made at a guest's while a player's stands within 2.6 m of it; once it is there it stays
and goes like any other.

**Why the players are not shown a little late, on the way they truly took.** While their packets come, being where they are now
costs 1 to 3 cm, 12 at the most, with 20 to 40 uneven frames a second and 5 % of the packets lost. A tenth of a second late
costs 2 m at 20 m/s, and to both: of two who drive side by side each would see themselves ahead, and the one be touched by a
car that the other sees behind them. And it would not hide a hitch of a quarter of a second.

**Who falls is seen falling** (`leonida_fall.rs`). A player goes down faster than 2.5 m/s and this PC has no ground under
them: their character lets go of its walk and gets their speed at every update, with what it takes to come up to them, and
falls by the game's own fall. It is given no place, unless something holds it up for a fifth of a second. Of falls of 3, 10
and 40 m, on the engine's own code and a game of the tests: it was moved by hand up to 154 times and as much as 1.4 m off
its player's height; now once at most, and half a metre. In the game itself it was put by hand up to seven times in 40 m and
was 5 to 7 m off: the game had it fall with a loose body, which by those numbers takes nothing of the speed it is given. So a
friend's character goes loose only when its player does (`LEONIDA_ONLINE_FEET=0`: whenever the game has it so). In the next
trial it was put by hand up to four times in 40 m still, and the log saw no loose body: so whoever has hardly moved for a
seventh of a second is taken along by hand from there on, a step at every update along the way its speed would have taken
it, and goes on with what the game has it do (`LEONIDA_ONLINE_FALLS_BY_HAND=0`: never). Who is knocked
down is known by the state of their body, and their
character, once it tumbles too, is pushed towards them ten times a second when it is more than 35 cm away; it is put where
they are from 6 m on. When they get up, their character is let go and gets up by the game's own way, and nothing moves it
until it stands (it was taken for one under a ledge and lifted, and knelt in the air); one whose body is still loose two
seconds later is stood up. Nothing more is sent for any of it. The log has a line for each fall: how high and how long, how
far off the character was, how often it was put by hand, how far it went from the speed it was given, what the game's own
falls did with it (`begins, falls, lands, over` for the one, `loose` for the other), at how many updates it was taken along,
and the states its body was in (0 and 2: it does as it is told, 6: loose). `LEONIDA_ONLINE_FALLS=0` turns it off.

**A parachute is seen** (`leonida_parachute.rs`). How a player is in the air - falling free, opening, open, lost - is told as
their game has it, four times within a quarter of a second when it changes. Their character is told to jump, to open and to
cut by the game's own means, which the characters of the story follow each other with, and steers to where its player will be
in three seconds; the game makes the parachute and the landing. It has to have one on its back, and be seen to: the game ends
the jump of who has none, makes the parachute that opens only for who has the pack on their back, and hangs the character on
it before it opens. So it is lent one before it jumps, the sort and the way the game lends one to the characters who follow
their leader, and it comes off again once they stand. (In the game it had been given the player's sort and no pack: it fell
free for fifteen seconds.) Under a parachute it is that one which is moved, and the character hangs on it. One whose own is
not open four seconds after its player's comes down upright beside them, and is told to jump and to open again if what it
lacked is there later. It is told no more than six things until its player does something else, and stopped three seconds after
its player is down if it still hangs there. The log says at each step what is there: whether it wears one, of which sort, the
pack, the parachute, and whether the game is at it; and the same of this PC's own player, to compare. An earlier version sees
them fall without one.
`LEONIDA_ONLINE_PARACHUTE=0` turns it off.

What is said once - a hit, a word in the chat, who has a vehicle, the start of a race - is sent to each player on their own
and again until they say it came (`crates/leonida-mp/src/sure.rs`). Getting in and out of a vehicle is told at the press of
the key, and not once the title has its player in the seat: the others see the way to the door as it is walked.

**Nobody is thrown out of their vehicle** by a friend, and of two who sat down in one at the same moment one alone drives,
whatever packet is lost: who claimed it from the other asks again until they have the other's word, and gives way to it. The key sends a player who stands by a vehicle a friend drives, or is
just getting into, to a free seat beside them, from as far as it sends them to the wheel of an empty one; when no seat is
free nothing comes of it. Who sits at a wheel keeps it, whatever another game made of it meanwhile, and who sat down there
too goes on beside them; of two who sit down at the same moment one alone drives, the same on both PCs
(`crates/leonida-coop/leonida_wheel.rs`). A vehicle with nobody at its wheel is anybody's.

The host's cars and passers-by have the host's time as well (`crates/leonida-mp/src/streets.rs`) and are brought to now in
the same way. One the title takes away as soon as it is made (no ground loaded there, no room) is asked for again after half
a second, a second, two, up to half a minute, and not sixteen times a second (`crates/leonida-coop/leonida_again.rs`).
**Trains and trams are each game's own**: they go by a timetable, and another game can only make single wagons of them. A
host does not send its own, and a guest's go on while the streets are the host's, but are not seen and run into nothing
meanwhile, except the one the guest is in or stands on (`crates/leonida-coop/leonida_rails.rs`). Before the title is asked
to take any vehicle away, it is looked at whether it is all there and not on its way out already
(`crates/leonida-coop/leonida_removal.rs`).

**Each guest sees the host's world from where they stand**: what flies or sails from two kilometres on (a parked aircraft
from 700 m, a boat at rest from 120 m), cars that are driven from 300 m, parked ones from 170 m, people from 150 m, by the map, however high the one
is over the other. The nearest first: 120 cars, 60 people and 24 aircraft and boats at the most, aircraft before boats, fewer where the guest's
game has less room. Nothing goes off a guest's list for want of time or of line,
and whoever is within 25 m of somebody who plays comes before all others. What goes is said at every picture of the host's
game, cars, people, boats and aircraft, however far; only while that game labours at it (1 ms a picture) or more than one
packet in 25 does not come at a guest's, what is farther than 150 m is said less often, ten times a second at the least, and as
often as ever three seconds after. That words take long, or longer than before, changes nothing. What stands is said when it comes to
stand, six times again, and then now and then. The host's game is read a little at each picture (`leonida_eye.rs`),
and all the rest is done on a thread of ours (`leonida_teller.rs`), which goes on when that game hangs or is held: after a
quarter of a second everything stands where it was, the list goes on for ten seconds, and nobody goes or leaps. It lets the title's have the session's lock first; should
it fail, the title's does its work from then on. To the guests who are reached through a relay alone it says no more than 600
packets a second together, to each in turn: a relay passes on 1,200 of one player and drops all that come after them in that
second, places, hits and lists alike, which five guests came to at 30 pictures a second and three at 60;
once a second the host says by number which there are, so that none stays that is gone. Further than 235 m from the
host the streets are the guest's own again, and only what flies or sails is the host's. For an older game everything goes
as it did: 16 cars and 12 people within 140 m (`crates/leonida-coop/leonida_far.rs`, `leonida_sight.rs`,
`crates/leonida-mp/src/named.rs`). The host's line of the log says what is told to the guests and what it costs.

**Beside the host a guest sees all that the host has**: a busy street of the real game has 35 cars that go, 250 parked, 120
boats and 220 people around its player. A guest whose game says that it takes all is told of up to 540 vehicles and 440
people: what goes first, then what is parked by how far it is, then moored boats; vehicles from 600 m, people from 320 m.
What stands is said seven times in its first three seconds and then every 5 s, or every 20 s from farther than 150 m, and the host looks at it less
often than at what goes. What is parked
within 600 m of the host is the host's; beyond that the guest's title parks its own, which is so far from the guest that
none comes before their eyes. The guest's own table is read at each update: from 550 vehicles or 450 people on, whoever made them, nothing far is made
any more, and what is over goes, moored boats first and then what is parked from the farthest in, never what goes, is near
a player or in use; under 520 and 420 it goes on. What the title's scripts hold has a table of 400 places, and the title
ends when that is full: from 300 on no person of the host's is made there, from 340 on nothing, until it is under 270. The host's line has no most. Both logs have a line every
ten seconds that says what was told and what is there, by distance. `LEONIDA_ONLINE_ALL=0` on either PC: as above, and so
it is with a friend whose game is older (`crates/leonida-coop/leonida_all.rs`).

**The title has fewer places than that for what it is asked to make** (`crates/leonida-coop/leonida_places.rs`). It looks
through some twenty tables of its own first, two of them of 150 places, one for vehicles and one for people; with ten left it
makes nothing more, and the asking waits in its queue without a word. Its own cars and passers-by hardly take any there, ours
all do. So of a full street a guest had some 145 vehicles and 142 people, the first that came: the parked cars. They never
went; what drove by left, nothing came after it, and nobody was at a wheel, as measured on the recorded street of a real host.
Now what goes within 300 m and what is within 60 m has its place first, and a mission's own before all; what stands farther
off has the rest: none more is made with fewer than 40 places left until there are 54 again, and with fewer than 33 some go,
moored boats first and then from the farthest in, and people who walk where the camera does not look. Nothing of the streets is asked for with 25 left; of the
people who sits at a wheel comes first, then who is on foot near by, then passengers, of whom no more come with 33 left:
the guest's own missions make their people from the same tables. What a mission of theirs has taken is not given up, and what
the players make appear themselves waits for nothing here. For people the table that fills is none of those that every asking
takes a place in, but one of the parts of a person: of three of them there are 150, and all that a session makes have them,
where most of its own streets have none. They are read as well (`LEONIDA_ONLINE_PEOPLE_PARTS=0`: not). Of all those places who is seen
most has the most: while anybody on foot within 150 m of the guest waits for one, the cars farther off than that go without a
driver, whom nobody could tell from an empty seat, and passengers come along within 40 m alone. Of who is on foot the nearest
are there, and one behind the camera counts as twice as far off; when the guest turns, those behind them who are farther than
45 m give up their places, two at a look, to those they turn to (`crates/leonida-coop/leonida_walkers.rs`;
`LEONIDA_ONLINE_WALKERS=0`: as before). In a busy street nobody on foot was there past 62 m, and ten to twenty-five of them
came and went every ten seconds at that line, for the drivers of cars up to 660 m away had their places. The guest's line of the log says which table is the
fullest, how often something waited for it and how many gave up their place. `LEONIDA_ONLINE_PLACES=0`: first come, first
served, as before. And each vehicle is asked for once: the title asks before it makes it whether it is wanted still, and drops
it when the host has it no more or the session is over; one made all the same goes again (`leonida_askings.rs`;
`LEONIDA_ONLINE_ASKED_ONCE=0`: asked for again after 180 updates, and made whatever became of it, as before).

**They look as they do at the host's**: all a vehicle of the title's has on it is a list of items, by keys that are the same
in every game, paints and how they shine, rims, livery, windows and every part that could be another one; beside it are its
kit, which of its model's own colours it has, and a number that the title takes chance from. A guest's game asks for all of
it as soon as it hears of a vehicle, the nearest first, and again for what was lost; the host answers, and says it once more
when one is sprayed. The guest's game takes off what is not on the list and puts on what is missing, as the title itself
gives a vehicle a certain look, six vehicles an update at the most. A friend's own vehicle gets its look the same way, all of
it and not the first two dozen items. A vehicle is not seen before, for half a second at the longest. What a game does not have is left out; a vehicle of
the guest's own, or that a player had, stays as it is (`crates/leonida-coop/leonida_dress.rs`,
`crates/leonida-mp/src/cars.rs`; `LEONIDA_ONLINE_COLOURS=0`: each game gives them what it likes).

**The people wear what they wear at the host's.** Most of the title's people have an outfit with a key, and that key was
told. Some wear one that was put together of single pieces: they stood at a guest's in an outfit by chance, with another face
and another skin. The title keeps the recipe of each such outfit in one pool of 192: the pieces, each in its variation, and
lists that go over all of them, as the colour of skin and hair. A guest asks for it as it hears of somebody, the host reads
it, and the guest's title puts the same together, by the calls that dress the other players, whoever a player has to do with
first and then the nearest, 25 loading at a time and 120 at the most; for who rides as well as for who walks. Nobody is seen
before they are dressed, for 0.9 s at the longest, unless they are within 12 m. A piece a game does not have is left out, and
with fewer than three in four they stay as they were made. Both logs say every ten seconds how many there are
(`crates/leonida-coop/leonida_clothes.rs`, `crates/leonida-mp/src/clothes.rs`). This is off until it was seen in the game:
`LEONIDA_ONLINE_CLOTHES=1` on both PCs turns it on. Without it on either they wear an outfit by chance, as before.

**They do what they do at the host's.** Who sits on a bench, leans on a wall or sells something does what the title calls a
scenario: a kind of it, by its key, at a point of the map. The host's game looks at its people twice a second and says who
is at one, which, where and turned which way, when it changes; the guest's title gives those within 40 m the same, by the
call its scripts make, and nobody moves them until the host says that it is over or theirs goes. One that does not begin
within three seconds stands there as before. Read in the title, and to be seen in the game: both logs say every ten seconds
how many are at it (`crates/leonida-coop/leonida_busy.rs`, `crates/leonida-mp/src/busy.rs`; `LEONIDA_ONLINE_BUSY=0`: they
stand there).

**What you take is as your own game made it.** A copy of a friend's vehicle, or of one of the host's streets, can have parts
and paints you do not have, and some come with an edition of the game. From the moment you have its wheel it has what your
game gave it when it was made, its own kit, plate and lights included, and nothing of your friend's: only the colour its
model is made in stays. It keeps that for as long as it stands, so what you drive into a garage has no part of anybody
else's; at your friend's nothing changes. And whatever a friend does with a vehicle of your world, no part or paint is put on
it by their word (`crates/leonida-coop/leonida_taken.rs`). What the game itself keeps off a vehicle is never put on, by
anybody (`crates/leonida-coop/leonida_kept_off.rs`).

**Whom a player has to do with comes first**: whom they strike, aim at, shoot, carry or touch, who is after a player, and the
car they stand at or are about to run into. Each game finds that out for its own player and says it to the others. They are
on every guest's list, whatever there is room for, said at each update of the host's game, made before anybody else, and not
taken away as long as it lasts and ten seconds more, not by the host's title either when a guest fights them far from its
own player; and nobody on foot within 25 m of a player is left out (`crates/leonida-coop/leonida_pinned.rs`,
`crates/leonida-mp/src/pins.rs`; `LEONIDA_ONLINE_PINS=0`: everybody by how near they are).

**The host's cars, people and aircraft go the way they truly took** (`crates/leonida-mp/src/path.rs`,
`crates/leonida-coop/leonida_path.rs`, `leonida_follow.rs`). A guest's game carried the last word of each on to now, as it does
for the players: at a light or a corner a car went straight on until the next word, and was fetched back. It is shown a little
late now, between two places that were both said. How late follows the gaps there are, never less than they need, little by
little: 80 ms with a host at 60 frames a second, 120 at 20 to 40 uneven ones. Each word is heard with the time its places were
read; of those that came between two frames only the last was kept before, and all had the time of the last. Those times are
off by a few milliseconds, and by more when what this PC takes the host's clock for is put right: how far apart two places are,
and how fast it went, says better how long it was between them, and the clock only mends that little by little. And the speeds
are held against the way as well: one that is said wrong all along, or not at all, is found from the places.

- *Nothing came*: it goes on for 0.06 s as it went, and then ever slower (to a third in 0.3 s). When the host's game hung, and
  its whole street with it, what it is shown too far is made good without a stop or a step of its speed.
- *Somewhere else at once* (it was put there at the host's): it is put there.
- *Out of the title's physics*, as every vehicle far from its player is: no speed moves it, so it is put along its way at every
  update up to 300 m. It stood, and was put on once it was four metres behind and a third of a second of its way: from afar the
  street went by leaps of six to twelve metres (`LEONIDA_ONLINE_FAR_CARS=0`: as before).
- *About to be touched*: within 10 m of a guest who drives, or on its way to within 6 m of them in the next 0.9 s; or it runs at
  a guest on foot, to within 2.5 m. It is shown where it is now, as before, for who runs into it is to hit it in both games: at
  50 km/h a tenth of a second is 1.4 m. It goes there a quarter faster, and back as gently. Never an aircraft.

On the bench, at 20 to 40 uneven frames a second and 5 % of the packets lost: 1 cm from the true way as a rule and 5 at the
most, where it was 1 to 16 and 25. `LEONIDA_ONLINE_PATH=0`: carried on from the last word, as before.

**Two streets at the same time** (`LEONIDA_ONLINE_TWO_STREETS=1` on both PCs; off until it was tried). A guest has the host's
street within 200 m of the host, until 235 m: 6.5 s behind at 130 km/h, and the whole street changes at once each time. A
game makes a street around its own player only, cars that go as far as 300 m and people as far as 150 m, so to share the
host's farther out alone would leave the guest in an empty one. With the switch it begins at 560 m and ends 8 s after 600 m,
or at 800 m, and the guest's title goes on beside it: within 300 m of the host cars are the host's, those that are parked
too, and people within 150 m; farther from the host they are the guest's own, as many as the part of the guest's circle that
lies outside. One of the guest's own that drives before their eyes into the host's circle stays until they do not see it.
The guest's game says that it can (`crates/leonida-mp/src/able.rs`), and one that does not is told as before. Two guests who
are together far from the host still have a street each (`crates/leonida-coop/leonida_edge.rs`, `crates/leonida-mp/src/edge.rs`).

**Each change of street is in the log** of both games, with and without that switch: whose the street is from then on and how
far apart the two are, and ten seconds later what came and went - how many cars and people, how far from the guest the
nearest was, and the nearest where the camera looked - with the same of the ten seconds before it, for a title makes and
takes away its own all the time (`crates/leonida-coop/leonida_change.rs`). To see them with one game:
`test_player --heberge SECRET --scenario rue --s-eloigne KMH --modeles FILE` is a host that drives from 50 m to 800 m and back,
its street with it (`crates/leonida-mp/examples/test_player/leaves.rs`).

**Why cars vanished before a guest's eyes.** Two titles took them away, and neither for a fault of the line.

- The guest's. Whoever asks the title for a vehicle says whether it is to make room for it, and the engine always said so: a
  moment after it is made, whatever touches it goes, but what is of a mission's sort or of the one that stays, which the host's
  cars only get at the engine's next look. Cars do touch, in a row at the kerb, on a trailer, on a lorry: two that did and were
  made in one picture each had the other taken away, and so again each time. The title makes no room for the host's cars any
  more; what stands of the guest's own in the place of one goes before it is made (`crates/leonida-coop/leonida_side_by_side.rs`,
  `leonida_parked.rs`; `LEONIDA_ONLINE_SIDE_BY_SIDE=0`: as before).
- The host's, which takes away what is far from its own player, whoever else looks at it. What is near a guest is of the sort
  that stays for as long as it is near one: 70 vehicles within 200 m of them and 60 people within 100, with who sits in the
  vehicles, and no farther from the host than 250 m and 120 m, for past that a car may have no ground there. One that falls is
  let go (`crates/leonida-coop/leonida_seen_by.rs`; `LEONIDA_ONLINE_HOLD_SEEN=0`: as before). To see it end where a guest has
  gone: `test_player --invite INVITATION --scenario s-eloigne` drives 2 km away from a real host and back.

With `LEONIDA_ONLINE_WHO_TAKES=1` on both, the guest's log says of each of the host's things that the title takes away who did it, by the place in the title's code, and how
the thing was a moment before; the host's how many are held, and how far from its player the ground is there under its own
vehicles (`crates/leonida-coop/leonida_who_takes.rs`, `leonida_where_ground.rs`).

**How they are turned** is told as well where it is not as the ground has it: an aircraft that banks or climbs, a boat
with its bow up, a car on its side or its roof (`crates/leonida-coop/leonida_leans.rs`, `crates/leonida-mp/src/turned.rs`).
What stands on its wheels is told by its heading alone: the slope and the springs are the guest's own game's. A car that
was knocked over at the guest's alone is put as the host's is after half a second.

**Who sits in the cars**: every car of the host's that goes has a driver at the guest's, as far off as the car is told of (within 150 m while people on
foot wait for a place),
the nearest first and before the passers-by; there are fewer only when the guest's game labours or has little room for people
(no more are made with 325 entities held by scripts, and past that as many go as there are too many, if they are seen to take
places there). The host says who sits in which seat, by model and clothes, half a
second after it changed at the latest, passengers too, who are there within 120 m; of a host that does not say it, a driver is
one of the people around, and not the same for every car. A model this game does not have at hand is asked for and held until
who has it is there (`leonida_model_pins.rs`); after 120 updates it is somebody of the people around all the same. An animal is none of them: the title has no seat for one, and says
nothing when it is asked. A driver the title refuses is asked for again, another one after four tries whoever the host says it
is, and one who fell out of the seat is put back unless a player stands at the car. Of a few models the
title never seats anybody: after three no more are made for those for a minute, and they are seen at once (`LEONIDA_ONLINE_NO_SEAT=0`:
one after the other, as before). Nobody is made for a wreck, nor for a car
that has not all its parts yet, of which the title would read one that is not there. A car that was just made, more than 12 m
from the player and a second and a half before the two meet, is not seen before its driver is in it, for two and a half seconds
at the most. Every ten seconds the guest's log says how many of the
cars that go have a driver, how far off, and why the title refused some (`crates/leonida-coop/leonida_drivers.rs`,
`leonida_seats.rs`, `leonida_riders_net.rs`, `crates/leonida-mp/src/riders.rs`).

**Who is shot in them** is shot for all. What a guest's rounds do to a driver or a passenger of the host's is told to the
host, by a number each has by their car and seat, and the host's own are hurt and die of it. Who died there, by whoever's
hand, is said a tenth of a second later at the most, by a second form of the same packet that an older game drops; they die
in their seat at every guest's. One who is dead at a guest's alone, in a crash that was none at the host's, is made again after
three seconds, but not in a wreck. With an older host a passenger cannot be hurt, for it would not hear of it. Who is only
wounded there is so at a guest's as well (`crates/leonida-coop/leonida_riders_harm.rs`).

**Who gets out of them** gets out for all: a driver of the host's who runs from their car, or whom a player pulls out of it,
gets out of it at a guest's too, by the door where it stands, and is the one the host then tells of on foot, by their looks and
where they stand. It was another, made a second later, and the first was gone from the seat at once. Only within 80 m of the
player; whom the host tells nothing of within four seconds goes (`crates/leonida-coop/leonida_riders_out.rs`).

**What it costs**: all of this is done on the title's thread, and a picture waits for it. Every ten seconds the log of either
PC has a line `the session's step takes ... ms of an update`: on average and at the worst, and how much of it is which part:
making the host's cars and people, who sits in the cars, moving them, this player, the packets, the other players, the fights,
the streets, what they look like, doors and things, and the rest (`crates/leonida-coop/leonida_costs.rs`). Then how much of it
the thread had the processor for, how often and how long it asked the system what memory it may read or write, and how long it
waited for the session. A step of more than 20 ms has a line of its own, `one step of the session took ... ms`, at most one in
ten seconds. Before the game's memory is read Windows is asked whether it is there, and to say so it walks a region page by page,
milliseconds for those of the game. With `LEONIDA_ONLINE_READS=1` nothing is asked, in a session, and a read of what is not there
says so itself (`crates/leonida-coop/src/reads.rs`). Whether it may be written is asked either way. That the title makes characters itself, later in its update, is not in it. To see it without a
second game in a full street:
`test_player --heberge SECRET --scenario rue --modeles FILE` (`crates/leonida-mp/examples/test_player/crowd.rs`). Or a real
street: `test_player --invite INVITATION --scenario passager --enregistre FILE` writes down what a real host tells, and
`--heberge SECRET --rejoue FILE` tells it to a real guest again and again (`tape.rs`). The file stays on the PC and has no name,
no message, no other player and nothing of the invitation in it.

**They go at their own pace.** The title's walk, run and sprint are three speeds, and people go at any: whoever did was two
metres off before long and was then slid along by hand, for as long as they went. Now the pace of each follows how far behind
or ahead of the true one they are, as it does for the players' characters (`crates/leonida-coop/leonida_walk.rs`;
`LEONIDA_ONLINE_STREET_WALK=0`: as before).

**They stop where they stop.** What stands is looked after less often than what goes, and it was taken to stand by the host's
last word, a tenth or two of a second before it is shown to. A car that braked went on at the speed it had until its next
turn, past where it stops, and was fetched back in jerks. It is seen to at every update now until it has stood for a second
and a half, people as well. And a car that stands is left at the height its own springs have it, if that is within 15 cm of the
host's (a boat 80), where it was put back at the host's each time it was two off (`crates/leonida-coop/leonida_stands.rs`;
`LEONIDA_ONLINE_COMES_TO_STAND=0`: as before).

**They stay on their feet** as long as the true ones do: a car that grazes them here alone, or whoever is put beside them, throws
nobody down. Where this player can have a hand in it - a weapon out, a round or a blow a moment ago, before the wheels of what
they drive, within three metres of them - anybody goes down as ever, and the host is told (`crates/leonida-coop/leonida_feet.rs`;
`LEONIDA_ONLINE_STREET_FEET=0`: as before).

**Blows, and who goes down by them**: each move of a player's fight is made again by the character that stands for them, by
the title's own number of it, and so is each move of the host's people around the players, theirs when they are struck among
them. Whose body goes loose at the host's goes loose at the guests' in the same instant, lies where the true one does and
gets up with it, whatever the title says to the order to stand up; who dies there dies here. Whom a guest knocks down, by hand or with a car, goes down at the host's, and
the street there runs from that guest's character and not from the host's; what a blow took from somebody counts once, as
the one who struck says (`crates/leonida-coop/leonida_blows.rs`, `crates/leonida-mp/src/blows.rs`). Two of the very same
move without a pause between them are seen as one.

**Who carries whom**: somebody of the streets whom a player has over their shoulder, or drags, is in the arms of the character
that stands for that player at the others', the true one at the host's, by the title's own order; and by hand where that does
not take. It is told who is held, twice a second, not that somebody was picked up: whoever comes later sees it, and when a
player puts them down, leaves, or is not heard for three seconds, they are put down where that player's character stands. One
who was dead already when a guest came near is not there for them, but is once somebody has them in their arms
(`crates/leonida-coop/leonida_holds.rs`, `crates/leonida-mp/src/holds.rs`).

**Nothing of a guest's own is left in the host's streets**: their cars and people go as far around them
as the host's are sent, and never further than the host told of all there is, and the title is told that nothing parks there, as its missions tell it; both are undone
when the streets are theirs again. A car of theirs that stands where one of the host's is about to be made is out of the
way first (`crates/leonida-coop/leonida_parked.rs`).

**Who the title knows by name stays**: it makes some people itself wherever they belong, by their hours, and its scripts ask for
that very one. Who stands behind the counter of a shop is taken to be one of them. They went with the guest's passers-by, or were
kept out of sight, and the host's copy that stood there sold nothing. Now the guest's own stays, and the host's copy of the same one
is not made within 8 m of them. What is done to one of them is not told: each game has its own shops. Not tried in the game by
two players yet; the guest's log says how many stay (`crates/leonida-coop/leonida_own_characters.rs`;
`LEONIDA_ONLINE_OWN_CHARACTERS=0`: as before).

**The host decides what becomes of its streets.** A guest announces what they did to a car or a passer-by of the host's - a
round, a blow, somebody run over - and nothing else; what happens to one in the guest's game alone is undone there. A
crash with one of the host's cars and an explosion happen in the host's game too, and count there. One the host says is a
wreck blows up at the guest's as well: as soon as the host tells of its explosion, once, and it hurts who stands beside it
unless the players leave each other alone
(`crates/leonida-coop/leonida_deeds.rs`). Said to be a wreck and no more it is left whole: its explosion has to be told, or that
it burns. Somebody who falls at a guest's alone - off a pier, or where that game has no ground
yet - is made anew where the host has them, and not left to die under the street; so is one who is hurt there by nobody's doing and
whom the title does not mend (`crates/leonida-coop/leonida_fell.rs`). Whom the guest shot, ran over or knocked down is theirs for
ten seconds more after each loss: whoever bleeds, or comes down again farther on, dies of that.

**Explosions and fire** are made in each game, at the same place and at the same moment: every one a player causes is told
once, however close they come, and the log says of each that it was told, or made here, and its kind. Until 24 December only
those were that the title gives a time to last (steam, smoke, jets of flame): of a grenade's, a bottle's, a rocket's or a
tank's nobody else heard. Those that one of the host's passers-by makes in a guest's game by themselves are told to nobody:
the host's game has that passer-by. A friend's are made within 250 m of you, and in the host's game within 500 m, since the
host's cars are harmed there alone and a guest may be 235 m away. What nobody did, a pump or a script, the host alone tells
of: each game has those by itself. The "Explosion" of the F1 menu is its player's. A car of a street that is not shared
blows up untold. One that is no weapon's own - a pump beside which a grenade burst - waits a quarter of a second in the
others' games for theirs to blow up by itself, and is made only where it did not.
Where the players may shoot each other, each is hurt by them on their own PC, by what
burns there and where they stand, and not on the PC of who threw it: nobody burns in a fire they do not see
(`crates/leonida-coop/leonida_blasts.rs`; `LEONIDA_ONLINE_BLASTS=0`: as before). A round is still found by who fires it.
A friend whose version is older than this one hurts you with theirs once too, and is not hurt by yours. A rocket or a
grenade is seen leaving the hands of the character that stands for a friend, and is taken out of the air 0.4 s later, before
it can hit something their player may have missed: only the explosion they tell of bursts. A bottle or a smoke grenade of the
character's own goes at once.

**What flies and what lies there** - a bottle, a grenade, a charge on a wall, a rocket - is shown to the others where it is
at who threw it: their game says where each is and how fast it goes, thirty times a second while one flies, and in the
others' games an object of the same model goes that way, from the hand of the character on. Who draws back the arm is said to
aim, and to fire when they let the trigger go, if the thing is drawn back still: the title says neither of who throws. The character turns to where they throw
and does the throw itself, as the title has one do that is told to shoot with such a thing in its hand. Half a second after its last
one it is given another, as long as their player says they hold one (`crates/leonida-coop/leonida_another.rs`). It hits nothing and never bursts by itself: what it does at its end
is told as an explosion, and it goes at that moment. A charge stays until it is set off, also for who joins later. 12 a
player and 24 in all at most, eight new ones of a player's a second, within 200 m (`crates/leonida-coop/leonida_thrown.rs`; `LEONIDA_ONLINE_THROWN=0`: only what the
character of a friend throws by itself is seen, for 0.4 s).

**The flames on the ground** are those of who threw the bottle: their game says which burn, where, how they spread and when
they go out, and the others' games light one at each place at once and put it out with theirs, though not before it burned
for a second: of a bottle's dozen most are over sooner, and two or three go on for ten seconds. What the bottle's own burst
lights in the others' games stays as long as anything of theirs burns within 6 m of it. Who joins later, or comes nearer than
90 m, sees those that still burn. Where the players leave each other alone, a friend's flames do nothing to you nor to the
vehicle you drive. 48 a player at most, in one packet of 738 bytes, said once a second and at each change (`crates/leonida-coop/leonida_flames.rs`;
`LEONIDA_ONLINE_FLAMES=0`: each game has its own).

**A player who burns** is seen burning by the others, until they do not: each says whether there is a fire on their own
character, and in the others' games one is lit on the character that stands for them, which loses nothing by it. To the
title who burned dies of it, so what it does in the flames ends with them, and one that lies there all the same while its
player is on their feet is made anew
(`crates/leonida-coop/leonida_alight.rs`; `LEONIDA_ONLINE_ALIGHT=0`: not said and not shown). So are the cars and the people of
the host's streets, by its word: 48 at most. What was said last stands while nothing is heard: a host whose game stands
still for some seconds has nothing go out in the others' games and be lit again.

**Smoke and gas** a player threw hang in the others' games too, where theirs do and for as long, 8 a player at most: the
title keeps a cloud as an explosion that lasts, and one is made for it in the name of the character that stands for them.
Who joins later sees what is left of it; who chokes in it is found on their own PC, as for fire. The steam and the smoke of
the streets are each game's own (`crates/leonida-coop/leonida_smoke.rs`; `LEONIDA_ONLINE_SMOKE=0`: not said and not made).

Seen of a friend besides: the indicators of the vehicle they drive, and the weapon they carry and do not hold
(`crates/leonida-mp/src/looks.rs`).

**The doors** of houses, shops, gates and garages, in free roam (`crates/leonida-mp/src/doors.rs`). The PC of whoever moves a
door says how far it stands open, twelve times a second while it moves and once more, the sure way, where it came to rest; the
others' doors follow, to the same side. What follows is not said back, and of two who move one door at once the nearer has it.
A door waits to close on a player who stands in it; one that is held open by somebody, and trembles against them, is said to
be where it is and no more. Many a door opens away from the game's own player whatever side it is asked for: it goes to the
side the friend had it open to. Who joins later is told how the doors were left, and a door out of sight
is as it was last said once it is there (the last 128). **No lock is touched**: a door that is locked in your game stays so and
is not moved, whatever a friend does to it in theirs, and so does one whose lock cannot be read for sure. In a story the
doors are the host's (above). The game's objects are not all gone through at each update: a sixtieth of them is, only
those within 60 m are asked whether they are doors, and those that are, 64 at most, are read fifteen times a second.
`LEONIDA_ONLINE_DOORS=0`: your doors are your own. An earlier version leaves the doors out and goes on as before. To try
them with no hand on the game: the test command `online share:door` pushes the free door nearest to the player as if they
had, the pretend player of `--scenario portes` moves it back four seconds later, and the log says where each one was to be
and is.

**A vehicle belongs to who drives it, and after that to who left it.** What it suffers - a door, a tyre, fire, that it blows
up - is found in their game alone and told to the others, whose games show it and find nothing of their own
(`crates/leonida-coop/leonida_owner.rs`):

- What stands for a friend's vehicle takes no harm by itself: not from a wall it is put back through, a fall, water or fire,
  whether the players shoot each other or not. The two functions of the title by which a vehicle, or its tank, blows up are
  kept from it until its owner says that it has; then each game blows up the one it has, once. A fire or a missing door
  their vehicle has not is taken off again within a quarter of a second.
- That it is a wreck is read from the title's own mark that it blew up (`has_blown_up`). Another mark was read for it until
  2.2.0, which says that the ignition is on: every car whose engine ran was a wreck for the others. So that a game of
  before does no such harm, a wreck with somebody alive at its wheel is not believed; who blows up with theirs is dead some
  updates later, and it blows up in your game then. Whom nothing can hurt sits in it unharmed: if they get out and it is a
  wreck still a second later, it blows up in your game too, late and once. The log says of each that blows up by whose word it does.
- Its explosion is told to nobody. Before, a friend's car could burn and blow up in your game alone, and that explosion was
  told to them as one beside them: they died in a car that had nothing.
- What you truly do to it counts, at theirs: your rounds and rockets are fired there too (with *Shoot each other* on), and
  your car there runs into their true one. A touch slower than 4 m/s is no crash. With the option off your explosions do
  not hurt them, nor their car, for as long as they burn.
- How worn its engine, tank and body are is told as well, a byte each (`crates/leonida-mp/src/lives.rs`), and what stands here
  is given the same: a friend's engine smokes in your game while it does in theirs, and not only once it burns. An engine or
  a tank is never given less than 6 of 100: the fire is their game's to say (`crates/leonida-coop/leonida_lives.rs`;
  `LEONIDA_ONLINE_LIVES=0`: as before).
- A wreck that is whole again - a garage, a trainer, another car of the same model - is whole in your game too: that is said
  a few times, and of the new vehicle as well, for it was said once and only of the same one. What burned out here is
  repaired, and besides gives way to a new one of its model between two pictures, as nobody can say that the repair takes the
  burnt look away (`crates/leonida-coop/leonida_anew.rs`; `LEONIDA_ONLINE_ANEW=0`: repaired and no more). A burst tyre has
  always been told, and one that was put right.
- It is put where they have it, and something may stand there in your game alone: until its place is free, and for a second
  at least, it runs into nothing. The same for one that is brought back from more than 2.5 m off, for a friend's aircraft
  in flight that you ride in, and for one more than 60 m from you unless you may shoot at each other
  (`crates/leonida-coop/leonida_through.rs`).

The wheel, the pedals and the handbrake of that vehicle are written at each update as their player has them
(`crates/leonida-coop/leonida_controls.rs`). They were *added* to what there was: a light foot was full throttle soon after,
and stayed so once they had let go. Brake and throttle together, the wheels turning on the spot, are both seen: the state
packet has room for one of the two, and the throttle goes with the indicators (`crates/leonida-mp/src/looks.rs`).

**A car that slides** - a half turn on the handbrake - asks for more than the rest, for it turns by 200 degrees a second and
goes another way than its nose does:

- The place an update reads is the one the title made for the picture before, and it was said with the time of the update: up
  to a picture off, now more, now less. At 100 km/h that is half a metre, and the car shivered by as much as those times
  differ. Now a place has the time it was made for. Which of the title's moments that is, the player's own way says: what
  they went between two updates, by their speed, is a time, and the clock that shows the same time is the one. Only pictures
  of uneven length tell; until there are some it is the one before, as it was in every session looked at, and a moment that
  was taken wrongly is left again
  (`crates/leonida-coop/leonida_moment.rs`; `LEONIDA_ONLINE_MOMENT=0`: as before). The host's traffic - cars, aircraft,
  boats, people - is said with it as well, and tells it while the host is on foot.
- How fast it turns is read from the title, and how that changes is foreseen, up to where the turn ends. What a packet says
  otherwise is made good as a door with a damper closes, and not at once (`crates/leonida-mp/src/course.rs`).
- What stands here for it turns as fast as theirs, and a quarter of what is missing by the next picture besides, at a stand as
  well. It was brought round by a spring: 28 to 52 degrees behind in a half turn, and a car that turned on the spot stayed
  as it stood (`crates/leonida-coop/leonida_turns.rs`; `LEONIDA_ONLINE_TURNS=0`: as before).

The numbers: `cargo test -p leonida-coop --lib -- --ignored --nocapture duo_the_slides`.

`LEONIDA_ONLINE_AHEAD=0` draws the others late, as before, to compare. The numbers behind it come from two engines face to
face through a network made for the test: `cargo test -p leonida-coop --lib -- --ignored --nocapture duo_the_table`; with hard
braking, corners, lights, an aircraft and the hitches of a game: `duo_the_ways`.

## The relay in this repository

`crates/leonida-mp-relay` is the relay of a room, for tests and for the game's own use on this PC or a home network. It
must not be put on the Internet as it is: it writes down who enters, opens a room and sends its lists without first having
the address they come from proven, so that a forged address costs others traffic. Entering, opening and listing have to ask
for a round trip first. The game uses Menyoo's public relays.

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
- **Logs.** The default log has what a session comes to (below, `leonida_coop::meter`) and the engine's warnings; it has no
  chat, no player's name, no address of a player and nothing of the invite. Only a diagnostics build
  asked for the engine's debug lines (`LEONIDA_LOG=info,leonida_coop=debug`) has the names. For a player's
  character or vehicle that blinks or goes, `LEONIDA_LOG=info,leonida_coop::proxy=debug` in the same build says each
  time one is made, taken away, put back in place or shown again, and why, with no name and no address. It also says
  when a character stays more than 1.5 m over or under where its player is for half a second, and why as far as known.
  The default log counts the rounds fired, this player's and the others', once a minute, with the times the trigger was
  pulled and no gun was in the hand, and says how the players got into each vehicle: by the door, or put in the seat.
- **What a session comes to.** Every 10 s of a session with somebody in it the log has one line, « online, the last 10 s »:
  how long a word takes there and back, the places lost, and for each other player (a number, no name) how far they are, how
  many places a second came, the longest wait for one, how late they are shown and how far from the last place they gave (no
  fault: who drives is past it by the time it is there); *in truth*, how far their body was drawn from where they were at that
  same moment, as they said later: as a rule, one time in twenty and at the most, how long behind them, how far beside their
  way, and how often it was jolted; the same of the host's cars, and of its aircraft, against where they were on their true
  way by the time that is shown, and how late that is; the host's
  cars and people that are here, were made and went, and why, and how many came back within 5 s; and what of a guest's
  own streets was asked away or is kept out of sight; how often a part of the game waited for the session, and in vain
  (that should be 0). Another line, « online, how far each is and how often they are told », has for each player how many
  places a second went to them, and how long a word takes to them and back. After « we did not see the same thing », send the
  logs of both.
  With `LEONIDA_ONLINE_CENSUS=1` another line, « online, what is alive around », counts every half a minute what the title
  has around this player, by sort and by how far it is, and the room its tables have
  (`crates/leonida-coop/leonida_census.rs`): what a host's game could show a guest, and what a guest's could take.
- **What a session asks of the title.** A script's handle of an entity is one of a few hundred the title has; one it
  cannot give stops the game. The speeds of the cars and people of the streets are read without one, and no more are asked
  for once three quarters are taken; the log says so, once (`crates/leonida-coop/leonida_handles.rs`).
- **Same game for all.** Only build 1.0.2.1 is accepted; any other is refused with a message.

## Your save

Nothing in a session writes a save by itself, but the game goes on saving as usual, and what happened stays: joining
moves you next to the host, and what you spend, lose or do counts. So before each session the saves are copied to
`online\saves-<date>` beside `settings.ini`, unless they are byte for byte those of the newest copy. The first copy of
each of the last seven days with one is kept, the save from before that day's sessions, the last one of each, which stands
for the next day when nothing was saved in between, and the five newest: eighteen at the most, each as large as the `saves`
folder (about 0.3 MB for one autosave). If the copy fails, the session does not start; an antivirus that looks at it is
waited for, for 8 seconds. If there is no save to copy yet, the session starts and F1 says that there is no copy.

To go back, close the game. The launcher does the rest: *PC Setup*, *Import saves*, where these copies are listed as « Before
an online game » with their date; the saves there are kept aside. By hand: put the content of that folder in place of the
`saves` folder beside `settings.ini`. A folder whose name ends in `.new` is a copy being made or taken away, and is not to be
used.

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
setting your money, placing vehicles by command, fading your screen, locking or unlocking doors, and its story mode, which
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

## What the secret protects

**The door** (`crates/leonida-invite`, `crates/leonida-coop/leonida_door.rs`). Whatever the way in - a direct session, a
relay's room, the local network - a packet of somebody who has not shown the secret goes no further than the door, and
nothing of the session goes to them: no name, no place, no chat. The secret itself is never sent:

1. Who knocks gets a number made for their address, and sends it back; nothing is computed for them before.
2. The guest and the host each draw a key for this one time (X25519). The guest then proves the secret, by a code
   (HMAC-SHA256) over all that was said, both players' numbers, the room and the address's number. Its key comes from the
   exchange and from the secret, put through a slow derivation (PBKDF2, 1,500,000 rounds, a salt for each session).
3. The host looks at the proof once, compares it in constant time, proves the same in turn, and gives the session's own key
   (256 bits), sealed for this guest (ChaCha20-Poly1305).
4. With that key the players show themselves to each other: each to each other one, at each address they speak from, when
   their router gives them another port, when they come back after a cut, and when another player has become the host. A
   player shows it only at an address already known for the one who asks (the relay named it, it is the one joined, or it
   was shown before), never simply where the question came from: somebody in between could pass the question on, and give
   the answer as their own.
5. Every packet of the game is then **sealed** (ChaCha20-Poly1305), by the player who sends it for the one it is for, with a
   number that is taken once. Whoever does not have the session's key reads nothing of them, changes nothing in them, and
   cannot send one again or send one in a player's name - whatever address they have or forge, the relay included. The
   addresses the players give each other, to talk straight, go the same way.
6. The host and each guest it let in seal and show themselves with a key those two alone have, from their exchange. No other
   player is taken for the host, nor for a guest by the host.

A proof overheard is worth nothing: it is for one exchange, one address and one session. Finding the secret later does not
open what was recorded. The parts are those of [`ring`](https://crates.io/crates/ring); none was made here.

Sealing takes 23 bytes a packet, and under a millionth of a second at each end: 0.4 µs for a player's place, 1 µs for the
longest packet, on the PC this was written on. The longest still fit the relays' frame (1,160 bytes): what is in that frame
is theirs to carry, not to read, and the frame is as it was. Packets may be lost, or come up to 1,024 behind the newest, by
two ways at once.

**Guessing it.** The secret has 8 letters out of 32: 2^40, about 1.1 million million.

| Who tries | How many tries | The chance to find it |
| --- | --- | --- |
| One address, for 8 hours (3 tries, then a wait of 1 s to 30 s) | about 960 | 1 in 1,100 million |
| All addresses together, for 8 hours (15 tries a second at most) | about 432,000 | 1 in 2.5 million |
| Somebody who only listens on the way | none: nothing sent can be tried | - |
| Somebody who **answers in the host's place** (the relay itself, or who can change what passes), at home, with one RTX 4090 | about 5,900 a second (estimate from published speeds, not measured here) | 5.9 years for all of them, 1 in 4,300 in 12 hours. With 1,000 such cards: about 2 days for all of them |

The last one is why the derivation is slow: 0.22 s on the PC this was written on, once for each session. The secret is
worth nothing once the session is over, so that is the time there is to find it: enough among friends, for an evening;
not against somebody with a data centre who wants in to this very session. A password exchange of the PAKE kind
would leave nothing to try there either, with a shorter secret; it needs one more library.

Somebody who fails is made to wait, never shut out, and who is in is never counted: while secrets are tried from other
addresses, a friend gets in and stays. Two limits to that: a friend behind the same public address as who tries (one
home, some mobile networks) waits with them, up to half a minute, and then has the next try, before whoever failed more
often than they did (`crates/leonida-invite/src/limits.rs`); and hundreds of addresses at once can fill the queue
of the first tries, so that friends take several attempts to get in.

**What it does not protect:**

- **From each other, two guests are not protected.** Between them it is the session's key, which all the players have: one
  who shares a home, a public address or a virtual network with a guest can pass for them with the other guests, even while
  they play. So it is for everybody with a player who became the host later, but for those that player let in. Invite only
  people you trust.
- **What the relay reads stays readable**: its own frame, who is in the room and from which address, when and how much each
  one says.
- **A dishonest relay**, or somebody behind the same public address as a player of the room (a home, a shared connection:
  the relay goes by it), can cut the session, hold packets back, send a player away, and name another host. The players
  take for their host only one who has shown the invitation: if the relay names a stranger, they go on together without a
  host - the time and the weather are no longer shared, and nobody new gets in - until it names one of them. Who comes with
  the invite meanwhile shows that stranger one proof to try secrets on, as in the last line of the table; who was coming in
  when the host changed shows none: they are told that the session has ended, and may come again. To do without a relay,
  *Host directly*.
- **In a session of an older game**, joined with the short code, nothing is encrypted, as before. When its host leaves and
  the relay names this PC, it leaves too: this version hosts no session without an invite.
- **Who finds the short code** gets nothing of the game, but the relay tells them how many players are in the room, their
  public addresses and their numbers in the room; every player is called « Player » there. The host sends them out of the
  room after 15 seconds. Until then they take a place in it: several who come back again and again can keep it full.
- **A friend who passes the invite on**: it is the same for all, and nobody can be shut out but by a new session.

## What a stranger can do

- **To a direct host.** Anyone may knock at the port. They get a question, no longer than what they sent, a few times,
  and the sentence for an older player; no place in the session, nobody's position.
- **To a player.** Explosions count only within 500 m of the character of the player who sends them, of the kinds a game
  tells of, as strong as the title has them, and sixteen a second at the most (a game tells of eight, each twice). For 3
  seconds after a character jumped further than it could go - on foot, driven, flown, or caught up after a cut - its
  explosions do not count: a player cannot appear beside everyone in turn. Being brought to a friend is such a jump too,
  and changes nothing else.
  Things made to appear: 3 vehicles, 23 objects, 20 people and 6 weapons a player, within 150 m of their character, a few
  new ones at a time, each of a model the game has of that kind. Only somebody who is in the session and seen in it is
  heard, and only for themselves.
- **On your network.** In a session with a code, a private address speaks for a player only when that player is on
  the same network as you. The ranges of virtual networks (25.x and 26.x of Hamachi and Radmin, 100.64.x to 100.127.x of
  Tailscale) are private only when this PC is on one: elsewhere they are the Internet's, or other customers of your
  provider.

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
