# Where Mandy is: the address book

Names, servers and accounts are lost one day. The launchers out there still have to find Mandy then, and not somebody who
took a lost name. So no address of Mandy is written in the launcher's source. A launcher goes by two files:

- **the list of places**, given when it is built: where to look first;
- **the address book**, `where-is-mandy.json`, the same at each of these places: the latest version, where to download it,
  where to look next, and what is no longer Mandy's.

The game never waits for any of this.

**The addresses are absent from the source; they are not secret.** Anybody can read them in the exe, or see them on the
network. The launcher's logs and its bug reports leave out those of the places that publish no release.

## The list of places

`MANDY_BOOK_PLACES` names the file when the launcher is built (`launcher/src-tauri/build.rs`). It stays outside the
repository. One place a line:

```
# the folder                                     who speaks there   the repository whose releases are Mandy's
https://git.forge.example/team/mandy/raw/branch/news/        voice=forge   releases=https://git.forge.example/team/mandy
https://raw.githubusercontent.com/team/mandy/news/           voice=forge   releases=https://github.com/team/mandy
https://one.example/notes/       book=palms-41.txt   message=palms-42.txt
https://two.example/             book=tide.dat

# Mandy's other pages, that a message of the team may open
link https://mandy.example/

# where the games are counted and the bug reports go
relay https://relay.example/

# the public half of the key that signs the book, and that of the spare one
key 8a88e3dd7409f195fd52db2d3cba5d72ca6709bf1d94121bf3748801b40f6f5c
```

- A folder is over https and ends with `/`. The launcher reads `<folder>where-is-mandy.json` and
  `<folder>launcher-message.json` there. The place gives the file itself, without a redirect to another host.
- `book=` and `message=` are the names these two files have at that place, when they are others
  ([below](#a-name-of-its-own-at-each-place)). The old name is still asked for where the new file is not there.
- `voice=` is for places that one hand can write to: they count once. **The first line of a voice is the one that writes to
  the others**: a forge whose mirror writes to GitHub, say. Without it a place is a voice of its own, by its site. GitHub, its
  files, `github.io` and jsDelivr are one site.
- `releases=` is for the two places at most that publish releases: one forge (Forgejo), one GitHub repository.
- `relay` is the address of [the team's relay](../tools/live-count/README.md), one at most: the launcher writes to `v1/play`,
  `v1/refused` and `v1/report` there. Without it no game is counted, the switch is not shown, and a bug report can only be
  saved as a file.
- `key` is the public half of a key that signs the book, two at most ([below](#the-signature)). Without one, a launcher takes
  a book that two voices agree on, signed or not.
- What follows a `#` is a note.

The build stops on a bad line and names its number, never what is in it. A release build without the file, or with fewer
than three voices, says so in a warning; so does `make-release.ps1` (`-About` for that alone). **Without the file the
launcher works**: it asks nothing of anybody, offers no update, and says so in its settings.

## The book

[where-is-mandy.example.json](where-is-mandy.example.json) is one to start from.

| Field | What it is |
|---|---|
| `seq` | a number that only grows: one more for each new book |
| `version` | the latest version, `2.2.1` |
| `size`, `sha256` | of its `mandy-win64.zip`, in bytes, and as in `SHA256SUMS.txt` |
| `hosts` | the full address of that zip at each host, in the order to try them, eight at most. They end with `.zip` |
| `books` | more folders to read this file from, eight at most: the places renew themselves. They end with `/` |
| `files` | the same, each the whole address of the file, whatever its name. The launchers up to 2.2.0 leave it aside |
| `gone` | the hosts that are no longer Mandy's, sixteen at most: `forge.example` (and all under it), `github.com` (Mandy's page there, and what copies it) |
| `gone_links` | the same for the launchers from 2.2.8 on, which go by it instead of `gone` where it is there: besides a host, it can have the address of one account or repository, `https://hub.example/team`, and the rest of that site stays. The launchers before leave it aside, and would refuse the whole book for an address in `gone` |
| `message` | the SHA-256 of the team's message of now, if there is one |
| `signed`, `signature` | the whole book once more, as a text, and its signature |

An address is plain: https, a host name in small letters (no number, no port, no user), no `?`, no `%`. **What is written in
the book can be read by everyone.**

## A name of its own at each place

Under one name everywhere, a search finds every place at once: the spare ones are then known before they are needed. From
2.2.1 on, a launcher can read at each place a file

- under **a name of its own there**: `book=` and `message=` in the list, `files` in the book. The build refuses a name with
  `mandy` in it, or the same one at two places, but for those of one voice, where one writes to the other;
- **scrambled**: nothing of what it says is in it, and two of them have nothing alike. `launcher/scripts/scramble.py`
  writes one for each place, `--read` gives the text of one back:

  ```powershell
  python -I launcher/scripts/scramble.py where-is-mandy.json <folder> palms-41.txt tide.dat
  python -I launcher/scripts/scramble.py --read <folder>\tide.dat
  ```

A plain file and a scrambled one that say the same agree with each other. **The launchers up to 2.2.0 read only the plain
file under its old name**, so it stays up to date where it is for as long as they are played, and a new spare place starts
without it: a name that was once in a repository stays in its history.

This is against a search, not against somebody who reads the source or looks at the network. What guards the book is that
two voices agree.

## The signature

Agreement guards against one place that is lost, not against two: whoever holds two accounts could announce a version of their
own. So a launcher whose list has a `key` listens to what is signed with it, and to nothing else (`src-tauri/src/seal.rs`):

- **one place is enough** for a signed book, and every place together is not for one that is unsigned. Of several signed ones,
  the highest `seq` is taken, never a lower one than that of the last book kept;
- **a new book needs a higher `seq`**: one that says something else under the number of the book kept is not taken
  (`launcher.log` says so), and without a kept book the first place of the list that answers wins. `sign_book.py` does not
  sign such a book over the one signed before in the same file; it signs the same one again;
- it reads the text in `signed`, never the fields beside it. Those are for the launchers without a key;
- **what the forge and GitHub announce by themselves is not offered**: the book decides, they are only where its file is;
- the team's message is shown when the book names its SHA-256, so a new message needs a new book.

`sign_book.py` makes the key and signs, with `openssl`:

```powershell
python -I launcher/scripts/sign_book.py --new-key <key.pem>
python -I launcher/scripts/sign_book.py where-is-mandy.json <key.pem> --message launcher-message.json
```

The `.pem` file is the secret half. It is never at a place, in a repository or on a server. Whoever has it can speak for
Mandy; without it, no launcher out there takes a new book again. Hence two keys: the second one, whose file is kept away from
this PC, counts as much as the first. When the first is lost, or read by somebody else, sign with the spare one and build the
next launcher without the lost key.

## How it is agreed on

(For a launcher without a key.)

At its start the launcher reads the book at every place it knows, all at once, eight seconds at most each. It groups the
answers by what they say (`version`, `size`, `sha256`, `hosts`, `gone`) and counts the voices of each group:

- two voices or more: the book is taken, and kept in the launcher's folder;
- fewer: the last book kept stays. One place alone is never enough, whatever it says;
- a book whose `seq` is lower than the kept one's is not taken. `seq` is one that two voices reach, so that one place alone
  cannot raise it either.

Two numbers are in `launcher/src-tauri/src/address_book.rs`: `VOICES` (2), and `NEW_HOST_WAITS`, how long a site that no book
named before waits before a zip is downloaded from it (0 today).

## Which version is offered

(With a key, the book alone: [the signature](#the-signature).)

1. **The book decides**, when two voices agree on one now: its version, its SHA-256, its hosts, whatever the places of
   releases answer.
2. **A book older than what is published** was forgotten at a release, most likely. The newer version is taken only when
   **both** places of releases have it with the same file. One alone never goes over a book: a single name that was lost and
   registered again by somebody else would be enough.
3. **No agreement now**: the places of releases decide, as before the book. Each one that answers must have the version, with
   the same file. The last book kept still holds for a version they do not go beyond.
4. **Nobody answers**: the last book kept, if it is newer than the launcher. Else nothing, and the player is told that the
   game works as usual.

Never an older version than the player's. To take a release back, publish a later book with the version before: it is no
longer offered, and those who have it keep it. `launcher.log` says which way was taken.

## A place that is no longer ours

A dead place does no harm: it says nothing. One that somebody else has taken over does, so say it at once:

1. Put its host in `gone`: `"gone": ["forge.example"]`. The forge gone does not mean GitHub gone: each is named.
2. Take its address out of `hosts` and `books`, add one to `seq`, and put the file at the places that are left.
3. Two voices must say it (a signed book needs one), that host and, for the first of a voice, what it writes to not counting. From then on, and from
   the first moment of every later start, the launchers do not read it, ask it, download from it or link to it.
   **An account lost is not the site**: put the site in `gone`, for the launchers up to 2.2.7, which know no better, and the
   account's address alone in `gone_links`, for the later ones. `"gone_links": []` bans nothing for these.
4. A book that would leave fewer than two voices able to agree is refused: open another place first, and name it in `books`.
5. To take a host back, publish a later book without it in `gone`.

Take it out of the list of places too, for the launchers built from then on.

## At each release

1. Publish the release on the forge and on GitHub as usual.
2. Change `seq`, `version`, `size`, `sha256` and `hosts`, and check the file with the launcher's own code, from
   `launcher/src-tauri`:

   ```powershell
   $env:MANDY_BOOK = 'C:\path\where-is-mandy.json'
   $env:MANDY_BOOK_KEY = '<the public half, to check its signature too>'
   cargo test --offline book_file -- --ignored --nocapture
   ```

3. Put **the same file** at every place: on the forge in the branch `news` (GitHub's follows), and at the others, scrambled
   under its name there where it has one.

Until two voices have it, the launchers go by the book before, or by both places of releases together (rule 2).

## What it does not protect from

With a key in the launcher:

- Somebody who has the secret half of a key, or the PC where it is.
- Somebody who holds places back: a launcher is then told nothing new, and never anything false.
- A `Mandy.exe` that is not ours: it has the key of whoever built it.

Without one:

- Somebody who speaks with two voices. Two passwords of one person, or one mailbox that resets them both, are one place.
- Somebody who holds both places of releases while no book is agreed on, or one of them while the other is silent too.
- All the places lost at once: then a player can still be given the zip by hand (dropped on the launcher's window), which
  says whether it is the official file when it can.
- A first install: `Mandy.exe` itself has to be found somewhere. Once found, two of the other places are enough for it, the
  forge and GitHub being both dead.
