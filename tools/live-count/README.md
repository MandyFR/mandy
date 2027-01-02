# Live count and bug reports

A small relay (a Cloudflare Worker) that counts how many people play Mandy, by version, and writes it in the names of
four locked voice channels of a Discord server:

```text
Playing now: 84
Players today: 612
2.2.0: 71%
Other versions: 29%
```

The names change every ten minutes at most: Discord takes two new names in ten minutes for a channel.

## What the launcher sends

When a game starts, and every hour while it runs, `POST /v1/play` with

```json
{ "v": "2.2.8", "last": "2026-12-21", "for": 60 }
```

- `v`: the version.
- `for`: the minutes until it sends again, for which it is counted as in game. The launchers up to 2.2.7 send every ten
  minutes, and leave it out.
- `last`: the last day this relay counted this launcher under, as it answered then. Left out the first time.

The answer, `{ "day": "2026-12-22", "every": 60 }`, is the day it is counted under now, which the launcher keeps for next time,
and how many minutes it is to wait before that (10 to 120, by tens; 60 when the relay does not say). That
is all: no name, no number for the player or the installation, no hardware. "Now" is the messages that still stand for a
game, by slots of ten seconds; a day's players are the messages whose `last` is another day; all players, since the
day that total began, are those who were never counted before or only before it.

The sender's address reaches Cloudflare as with any web request. The relay holds it in memory (of an IPv6 one, its first
64 bits) to refuse floods, for ten minutes, or an hour for a bug report, and two more at most; it writes it nowhere and
has request logs off.

When the game ends, `POST /v1/stop` with `{ "stop": 1260, "for": 60 }`: its last message was so many seconds ago, and stood for
so many minutes. It is not counted from then on. Nobody says so when a PC is switched off: that game is counted until its
hour is over.

Somebody who wants to can send made-up counts: these are figures to look at, not proof of anything.

### A player who does not want to be counted

Turning the count off, in the launcher's notice or its settings, sends one `POST /v1/refused`:

```json
{ "refused": true }
```

It says that somebody refused, and nothing else: no version (its `User-Agent` leaves it out), no day, no name or number.
After it the launcher tells nothing of this player. One who turns the count on again is told of once too,
`{ "refused": false }`, so that the refusals less those who came back are the ones that stand. Each is sent once in the
life of a launcher, whatever the player does with the switch afterwards; one that did not get through is sent again at
the next start, until the relay answers `{ "counted": true }`. (If that answer alone is lost, the refusal is counted
twice: nothing here could tell.)

The launchers up to 2.2.1 did not say that a refusal is counted, so who refused in one of them is not told of, then or
later: the number is that of the refusals since the version that says it. The relay holds a refusal to the same limits
as a game, counts it under the day in Paris, and keeps the numbers of each day.

## Bug reports

`POST /v1/report`, when a player presses *Send* in the launcher and never otherwise:

```json
{
  "v": "2.2.0",
  "bug": "crash:nvwgf2umx.dll+1a2b",
  "title": "Crash in nvwgf2umx.dll",
  "pc": "RTX 4060, driver 591.10, 16 GB, Windows 11",
  "said": "what the player was doing, if they wrote it",
  "reply": "a Discord name, if they want an answer",
  "log": "the end of the game's log"
}
```

`bug` tells one bug from another: the reports of one make one message of the channel, with their number and versions, and
each of them goes in its thread with its log as a text file. All of it is text, bounded (200 000 characters), shown in
code blocks and mentioning nobody. The launcher takes the user's name and folders out and shows what it sends first. An
address may send four in an hour, everybody together 400 in a day. The answer is `{ "number": 3 }`, or 503 when Discord
did not take it. A report counts once something of it is in the channel; an address may try twelve times in an hour, and
all together three hundred.

A report the player wrote without a crash (`"bug": "manual"`) has a message of its own, named by its first words.

The relay keeps, for a bug, its title, versions and number, and nothing of the reports.

## Reading it

- `GET /v1/now`, open to all: `{ "playing": 31, "today": 185, "everyone": 185, "since": "2026-12-25", "days": [...] }`.
- `GET /v1/followed?n=16,21`, open to all, twenty numbers at most: `{ "reports": [{ "number": 16, "state": "fixed", "version": "2.2.2", "answer": "..." }] }`,
  with `looking`, `dev`, `fixed` or `answered`. The launcher asks it for the reports it sent, and the forum says the same.
- `POST /v1/back` with `{ "number": 16, "key": "...", "to": "...", "said": "...", "report": {...} }`: what the player adds to a report
  they sent. `key` came with the report's number (`{ "number": 16, "key": "..." }` answers `/v1/report`): nobody else can write
  under it. `to` is how our last answer begins that they read, empty before there is one. `report` is a new one with the log of their
  last game, as `/v1/report` takes it, and may be left out; with it there need be no words (900 characters at most). Both go into the
  bug's thread and the report's post, and it is `Looking into it` again, unless it is `In dev`. `409` where there is a newer answer, or where it
  is `Fixed` in a later version than the report's; `429` after five without a word of ours.
- `POST /v1/reports` with `{ "ban": 16, "say": "..." }`, with the key that page needs: the player of that report sends nothing more, and their
  launcher shows `say` (300 characters at most), or words of its own if it is empty; `{ "ban": 16, "lift": true }` takes it back. A launcher says the
  numbers of the reports it sent before (`"mine": [16, 21]`, twenty at most) with each new one, and is answered `403` with `{ "said": "..." }`
  where one of them is such a player's. Nothing else tells the player from others: no address is kept, and a launcher before 2.2.8, or one that
  forgot its reports, is not stopped.
- `GET /v1/counts` and `GET /v1/reports?since=<seconds>`, with `Authorization: Bearer <READ_KEY>`: what is behind the
  counts, with the refusals (`"refusals": { "refused": 12, "back": 3, "days": [["2026-12-26", 12, 3]] }`: in all, then
  refused and back for each of the last sixty days that had any), and the last reports read back from Discord.
  `POST /v1/reports` with `{ "done": "<bug>" }` puts a mark on a bug that was looked into; it goes when the bug is
  reported again. With `"say": "<words>"` too (1,500 characters at most) the bot writes them in the bug's thread first.
  Without the secret `READ_KEY` (32 characters or more) nobody reads them.

`CHANNEL_ANSWERS` is a forum every player can read. Each report is a post there, a crash or not: its title is the number its
player was given with their own words, or what happened; then what they wrote, the PC, the log and our answer. The bot sets
the forum's tags of these names, if they are there: `Looking into it`, `In dev` (being corrected), `Fixed` (it is, and comes with
the next update) or `Answered` (there was nothing to correct). `"state": "Fixed", "version": "2.2.2"` in the request says which: without it, an
answer means `Answered`. The title stays: a new one would write a line in the post. An answer to `<bug>#<number>` goes to that report alone, one to `<bug>` to all of the
bug's that wait. The launcher takes the names, the folders and the addresses out before a report leaves; what goes there
is looked through once more for the name of an account. `{ "done": "<bug>", "copy": true }` puts a bug there that came before
the forum did. The bot needs, there: View Channel, Create Posts, Send Messages in Posts, Attach Files and Read Message
History.

## Watching pages

Every two minutes the pages of `WATCH` (`name|address`, with `;` between them) are asked for. One that does not answer
twice in a row is said once in `CHANNEL_ALERTS` (else in the reports' channel), and so is its return.

## Setting it up

1. In the Discord server, a category with four voice channels that nobody may join.
2. A bot of our own (discord.com/developers, New application, Bot), invited without any permission on the server. In the
   permissions of that category alone, give it View channel, Manage channel and Connect: a token that leaks can then
   touch these four names and nothing else.
3. The channels' ids in `wrangler.toml`. For bug reports, a private text channel where the bot has View channel, Send
   messages, Create public threads, Send messages in threads and Attach files.
4. In this folder: `npx wrangler login`, then `npx wrangler deploy`. The address it prints, with a `/` at its end, is
   the `relay` line of the file the launcher is built with ([where-is-mandy.md](../../docs/where-is-mandy.md)).
5. `npx wrangler secret put DISCORD_BOT_TOKEN`, and paste the bot's token. It is a secret: it goes there and nowhere
   else, never in the repository or the launcher.

A relay without the secret counts and shows nothing. The Free plan allows 100 000 requests a day: with games of two
hours, about 25 000 players a day (7 000 with the launchers up to 2.2.7, which send every ten minutes). Past it the launcher's messages are refused and the game does not notice.

## Tests

`node --test tools/live-count/test/index.test.mjs tools/live-count/test/reports.test.mjs`, with Node 22.13 or later. No account and no network.
