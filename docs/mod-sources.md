# Mod sources

The launcher's own list of mods is checked by the project. Beside it, the player can add sources of their own under
**Mods > Browse > Your sources**, by their address. The launcher comes with none and proposes none, and nothing is asked
of the web before one is added.

Three kinds are read, all over `https://`:

- a catalogue, the format below;
- a GitHub repository (`https://github.com/owner/name`): the newest release with a `.zip`, `.dll`, `.asi` or `.luau`;
- an RSS or Atom feed: each entry is a mod, and a file that hangs on it (an *enclosure*) can be downloaded.

A downloaded file is handled like any mod the player brings: the launcher shows what is in it and that nobody checked
it, and writes to the mods folder only on a yes. Where the source gives a SHA-256, a file with another one is refused.

The launcher calls itself `Mandy-Launcher`, asks one thing after the other, follows the site's `robots.txt` and the
waits it asks for, and never follows an address into the player's own network. A file is at most 512 MiB. A download
that a site gives only to people in a browser is left to them: the mod's page opens there.

## Writing a catalogue

One JSON file on any web server. The format is an open one that other launchers read too; what this launcher does not
use of it (pictures, tags, ratings) is passed over.

```json
{
  "name": "Example catalogue",
  "mods": [
    {
      "id": "beach-camp",
      "title": "Beach camp",
      "author": "Someone",
      "version": "1.1.0",
      "summary": "Put up a tent anywhere on the coast.",
      "homepage": "https://example.com/beach-camp",
      "updated_at": "2026-12-20",
      "download_url": "files/beach-camp-1.1.0.zip",
      "sha256": "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08",
      "size": 18685
    },
    {
      "id": "night-drive",
      "title": "Night drive",
      "homepage": "https://example.com/night-drive"
    }
  ]
}
```

| Field | What it is |
|---|---|
| `id`, `title` | Required. The `id` tells the mod apart and must not change. |
| `author`, `version`, `summary` | Text. Without a `summary`, the start of `description` is shown. |
| `homepage` | The mod's own page. |
| `updated_at` | `2026-12-20`, or with a time. |
| `download_url` | The file: a `.zip`, `.dll`, `.asi` or `.luau`. It may be relative to the catalogue. |
| `sha256` | The file's SHA-256. Please always give it. |
| `file_name`, `size` | The file's name, where the address does not end with it, and its size in bytes. |
| `versions` | A list, the newest first, of `version`, `download_url`, `sha256`, `size` and `updated_at`: the first is used where the mod itself does not say them. |

`next` beside `mods` is the address of the next part of a long catalogue; ten parts are read.
