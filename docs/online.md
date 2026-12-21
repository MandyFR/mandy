# Playing together (F1 > Online)

The Online tab opens or joins a session with other players: they appear in your world with their looks, moves,
weapons and vehicles, and share the host's time, weather and traffic. The engine is Menyoo DX12's
([credits](credits.md)), so its players and ours can meet.

## Starting

Be in the game's world, open F1 and go to Online.

- **Host with a code**: a short code (`K7M-9P2`) is made and copied; friends choose Join and type it.
- **Host directly**: friends join your address. On the same network the one shown is enough; over the internet they
  need your public address and UDP port 7788 open on your router (`port = ...` in `online.ini`, beside
  `settings.ini`, for another).
- **Join**: type or paste (Ctrl+V) a code, `CODE:password`, an address or an invite.
- **Open the port on my router (UPnP)**: off unless you turn it on (`upnp = 1` in `online.ini`). On, hosting with
  a code asks your router to open a UDP port for the session.

Until you are in a session the tab says it plainly: nothing is encrypted, the other players and Menyoo's servers see
your IP address and your name, so play only with people you know.

In a session the tab has the invite to copy, the chat (press Enter, type), the players and Leave.

## In game

- **Names**: each other player's name over their head with a thin bar of health (pink under a quarter), smaller and
  fainter with the distance. Out of view, a mark at the edge of the screen says which way they are and how far; from
  250 m on the mark is used in view too.
- **The card**, top right: how many players, the ping and their names, for 8 seconds when someone joins or leaves, and
  beside F1 while it is open.
- **Messages**, bottom left over the minimap: who joined or left and the chat, 6 seconds each, 5 at most.
- **Y** writes to everyone without opening F1 (`online_chat` in F1 > Keys): Enter sends, Esc cancels, and the game gets
  none of what you type.

The three can be turned off in the tab, under "Shown in game" (`names`, `card` and `messages` in `online.ini`, `0` for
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
  asked for the engine's debug lines (`LEONIDA_LOG=info,leonida_coop=debug`) has the names.
- **Same game for all.** Only build 1.0.2.1 is accepted; any other is refused with a message.

## Your save

Nothing in a session writes a save by itself, but the game goes on saving as usual, and what happened stays: joining
moves you next to the host, and what you spend, lose or do counts. So before each session the saves are copied to
`online\saves-<date>` beside `settings.ini` (the five newest copies are kept). To go back: close the game, and put the
content of that folder in place of the `saves` folder beside `settings.ini`.

What the original engine allows and is refused here (`crates/leonida-coop/src/guard.rs`): a host or server setting
your money or wanted level, giving effects, placing props or vehicles by command, pulling you across the map, and its
story mode, which ends the guests' own missions. Missions are not played together.
