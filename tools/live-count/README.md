# Live count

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

When a game starts, and every ten minutes while it runs, `POST /v1/play` with

```json
{ "v": "2.2.0", "last": "2026-12-21" }
```

- `v`: the version.
- `last`: the last day this relay counted this launcher under, as it answered then. Left out the first time.

The answer, `{ "day": "2026-12-22" }`, is the day it is counted under now, which the launcher keeps for next time. That
is all: no name, no number for the player or the installation, no hardware. "Now" is the messages of the last ten
minutes; a day's players are the messages whose `last` is another day.

The sender's address reaches Cloudflare as with any web request. The relay holds it in memory for at most ten minutes to
refuse floods, writes it nowhere and has request logs off. A launcher whose player turned the count off sends nothing.

Somebody who wants to can send made-up counts: these are figures to look at, not proof of anything.

## Setting it up

1. In the Discord server, a category with four voice channels that nobody may join.
2. A bot of our own (discord.com/developers, New application, Bot), invited without any permission on the server. In the
   permissions of that category alone, give it View channel, Manage channel and Connect: a token that leaks can then
   touch these four names and nothing else.
3. The channels' ids in `wrangler.toml`.
4. In this folder: `npx wrangler login`, then `npx wrangler deploy`. The address it prints, plus `/v1/play`, is what the
   launcher is built with.
5. `npx wrangler secret put DISCORD_BOT_TOKEN`, and paste the bot's token. It is a secret: it goes there and nowhere
   else, never in the repository or the launcher.

A relay without the secret counts and shows nothing. The Free plan allows 100 000 requests a day: with games of two
hours, about 7 000 players a day. Past it the launcher's messages are refused and the game does not notice.

## Tests

`node --test tools/live-count/test/index.test.mjs`, with Node 22.13 or later. No account and no network.
