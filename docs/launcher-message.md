# A message to every player

The launcher can show every player a short text from the team, without an update. It reads one file when it opens, then
every six hours while it stays open: the first of these addresses that gives it.

1. `https://git.getmandy.ch/Mandy/Mandy/raw/branch/news/launcher-message.json`
2. `https://raw.githubusercontent.com/MandyFR/mandy/news/launcher-message.json`
3. the other places of the address book, if there are any ([where-is-mandy.md](where-is-mandy.md))

From 2.2.1 on it can have a name of its own at each place, and be scrambled
([where-is-mandy.md](where-is-mandy.md#a-name-of-its-own-at-each-place)); where there is none, the launcher asks for this one.

The file is on a branch of its own, `news`, so a message is not a commit of the code. **The branch lives on the forge**
(`git.getmandy.ch`), whose mirror copies it to GitHub, where the launcher looks when the forge does not answer or has no
file. The mirror deletes every branch of GitHub that the forge does not have, so a `news` made or changed on GitHub alone
is lost at the next copy.

**A launcher that has the key of the address book shows the message that book names, and no other**: after each change of
this file, sign a new book with `--message` ([where-is-mandy.md](where-is-mandy.md#the-signature)).

While the branch or the file is not there, the launcher shows nothing, and no error either. Each player sees a message once (its `id` is kept in their configuration), in a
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

What the file cannot do: it is plain text (no HTML, no Markdown), and the button opens only `https://discord.gg/<invite>`,
`https://getmandy.ch` or a page of it, or a page under `https://git.getmandy.ch/Mandy/` or `https://github.com/MandyFR/`
(a plain address: no `?`, `#` or `/` at the end), and the address is shown to the player. **A file with anything else in
it, a misspelt field included, is ignored whole**, so check it first.

## Publishing one

1. Copy the example, change it, and check it with the launcher's own code, from `launcher/src-tauri`:

   ```powershell
   $env:MANDY_MESSAGE = 'C:\path\launcher-message.json'
   cargo test --offline message_file -- --ignored --nocapture
   ```

   `ok: <id>` means the launcher takes it.
2. The first time, make the branch, empty but for this file, and push it to the forge (`origin` below is the forge's
   remote: `git remote -v` says so):

   ```powershell
   git switch --orphan news
   Copy-Item C:\path\launcher-message.json .
   git add launcher-message.json
   git commit -m "news: <id>"
   git push origin news
   git switch main
   ```

   After that, the file can be edited on the forge's website, on the branch `news`. Never on GitHub's.
3. Open the first address above to see that the new file is there. A launcher that is open sees it within six hours, the
   others when they open. The mirror copies the branch to GitHub at each push, or else every eight hours.

To take a message back, give it an `end` that has passed, on the forge. Deleting the file works too, but the launchers
then find GitHub's copy until the mirror has deleted it. A message that must stop on a given day is safer with its `end`
written from the start. Whoever can push to `news` can write to every player: protect the branch on the forge as `main`
is.

## En français, en bref

- Copie l'exemple, change l'`id` (jamais deux fois le même), les textes et les dates, puis vérifie le fichier avec la
  commande de l'étape 1.
- Mets-le sur la branche `news` **du forge**, jamais directement sur GitHub : le miroir recopie le forge et efface sur
  GitHub toute branche que le forge n'a pas.
- Le launcher lit le forge d'abord, et GitHub si le forge ne donne pas le fichier. Tout le monde voit le message à la
  prochaine ouverture du launcher, une seule fois chacun (dans les 6 h si le launcher est resté ouvert).
- Texte simple seulement, et le bouton n'ouvre que notre Discord, notre site, notre forge ou notre GitHub. Une faute dans
  un nom de champ et rien ne s'affiche.
- Pour le retirer : mets une date de fin passée. Si tu supprimes le fichier, la copie de GitHub reste lue jusqu'au passage
  du miroir. Pas de branche ou pas de fichier : le launcher n'affiche rien, sans erreur.
