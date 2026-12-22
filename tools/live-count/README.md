# Live count

A small relay (a Cloudflare Worker) that counts how many people play Mandy, by version, and keeps one message of a
Discord channel up to date:

```text
Mandy en direct
En jeu maintenant : 84
Joueurs aujourd'hui : 612

2.2.0 : 434 (71 %)
2.2.1 : 178 (29 %)
```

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

1. In the Discord channel: Edit channel, Integrations, Webhooks, New webhook. Copy its address. It is a secret: whoever
   has it can write in the channel. It goes in step 3 and nowhere else, never in the repository or the launcher.
2. In this folder: `npx wrangler login`, then `npx wrangler deploy`. The address it prints, plus `/v1/play`, is what the
   launcher is built with.
3. `npx wrangler secret put DISCORD_WEBHOOK`, and paste the webhook's address.

A relay without the secret counts and shows nothing. The Free plan allows 100 000 requests a day: with games of two
hours, about 7 000 players a day. Past it the launcher's messages are refused and the game does not notice.

## Tests

`node --test tools/live-count/test/index.test.mjs`, with Node 22.13 or later. No account and no network.
