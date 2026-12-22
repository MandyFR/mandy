# A message to every player

The launcher can show every player a short text from the team, without an update. It reads one file when it opens, then
every six hours while it stays open:

`https://raw.githubusercontent.com/MandyFR/mandy/news/launcher-message.json`

The file is on a branch of its own, `news`, so a message is not a commit of the code. While the branch or the file is
not there, the launcher shows nothing. Each player sees a message once (its `id` is kept in their configuration), in a
small window with "Got it" and, if the message has one, a button that opens a page.

[launcher-message.example.json](launcher-message.example.json) is a whole one to start from.

## The fields

| Field | | What it is |
|---|---|---|
| `id` | needed | a name never used before: `a-z`, `0-9` and `-`, 64 characters at most. Correcting a text under the same `id` does not show it again to those who closed it; a new `id` does |
| `title` | needed | by language: `en` (needed), `fr`, `de`, `es`, `pt`, `ru`; 80 characters at most each. A language left out shows the English |
| `text` | needed | the same way, 700 characters at most each. `\n` starts a new paragraph |
| `button` | | `label` (by language, 32 characters at most) and `url` |
| `start`, `end` | | when it is shown: `2026-12-22` (a whole day, UTC) or `2026-12-22T18:30Z`. The window shows the day of `start` |
| `minVersion`, `maxVersion` | | the first and the last launcher version it is for, both included: `2.2.0` |

What the file cannot do: it is plain text (no HTML, no Markdown), and the button opens only `https://discord.gg/<invite>`
or a page under `https://github.com/MandyFR/`, whose address is shown to the player. **A file with anything else in it, a
misspelt field included, is ignored whole**, so check it first.

## Publishing one

1. Copy the example, change it, and check it with the launcher's own code, from `launcher/src-tauri`:

   ```powershell
   $env:MANDY_MESSAGE = 'C:\path\launcher-message.json'
   cargo test --offline message_file -- --ignored --nocapture
   ```

   `ok: <id>` means the launcher takes it.
2. The first time, make the branch, empty but for this file:

   ```powershell
   git switch --orphan news
   Copy-Item C:\path\launcher-message.json .
   git add launcher-message.json
   git commit -m "news: <id>"
   git push origin news
   git switch main
   ```

   After that, the file can be edited on GitHub's website, on the branch `news`.
3. GitHub serves the new file within about five minutes. A launcher that is open sees it within six hours, the others
   when they open.

To take a message back, delete the file or give it an `end` that has passed. Whoever can push to `news` can write to
every player: protect the branch as `main` is.

## En français, en bref

- Copie l'exemple, change l'`id` (jamais deux fois le même), les textes et les dates, puis vérifie le fichier avec la
  commande de l'étape 1.
- Mets-le sur la branche `news` du dépôt GitHub : tout le monde le voit à la prochaine ouverture du launcher, une seule
  fois chacun.
- Texte simple seulement, et le bouton n'ouvre que notre Discord ou notre GitHub. Une faute dans un nom de champ et
  rien ne s'affiche.
- Pour le retirer : supprime le fichier, ou mets une date de fin passée.
