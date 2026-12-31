# Status page

Whether Mandy's site, forge, downloads and player counter work, and how many play. It runs on Cloudflare and not on
Mandy's server, so that it is there when that server is not.

- `public/` is the page; `src/index.js` asks every service once a minute and gives the page its numbers at `/etat/donnees`.
- What only the server knows (its past, its defences, its backups) is taken from it while it answers.
- `pages/` serves the same page under `status.getmandy.ch`.
- No address of a visitor is kept.

```sh
node --test tools/status-page/test/index.test.mjs   # no account, no network
cd tools/status-page && wrangler deploy              # the page and its numbers
cd pages && wrangler pages deploy --branch main      # the same under its own name
```
