# DOT tracker view: grouped measurements

A small, original, dependency-free browser view for DOT task #3836. It shows each measurement
run only beside runs from the same machine, scene and settings. Each table has its own sort;
there is no overall ranking.

This is a standalone contribution in its own directory. It is not wired to the tracker's
production data, storage, build, or sibling schema work, and adds nothing to shared repository
files. A maintainer can serve it on its own or copy the directory into the tracker.

## Run it

From this directory, with Python and a current browser:

```sh
python -I -m http.server --bind 127.0.0.1 8765
```

Open `http://127.0.0.1:8765/`. Opening `index.html` directly from disk does not work because
browsers block local ES modules. No installation, build step, network API, analytics, or
external asset is involved. The page's content security policy allows only its own script,
stylesheet and image sources. Uploaded files are read in the page and never sent anywhere.

With no file loaded the page shows **synthetic sample data**: six invented runs with fictional
hardware, settings, scenes and timings. They exist only to demonstrate grouping, sorting, a
crashed run and an unknown crash flag. They are not benchmark results or hardware claims, and
are labelled as a sample both on the page and in the source. Reset always restores this sample.

## Loading and merging

Use the file picker to load one or several UTF-8 JSON files. A file is either an array of run
objects or an object with a `records` array. The first successful upload replaces the sample.
Each later upload appends its records to the library; the files are not required to be sorted.
Loading more than one file at once processes them in picker order. A rejected file changes
nothing. Invalid records inside an otherwise valid file are skipped and reported.

Targets desktop browsers with native ES modules and standard `File.text()`/`input.files`
APIs (current Chrome, Edge, Firefox and Safari). Checked in headless Chrome only; other
browsers were not tested. No polyfills or packages are bundled.

## Run contract

Only the fields below are read. Extra fields are ignored. Names, versions and values are
plain strings unless noted.

| Field | Type | Meaning |
|---|---|---|
| `port` | text | Port name shown in the first column and used for the default order |
| `version` | text | Software version shown in the table |
| `machine.gpu` | text | Full GPU identity |
| `machine.cpu` | text | Full CPU identity |
| `machine.ram` | text | RAM description; `32 GB`, `16 GB` and `64 GB` are different values |
| `machine.driver` | text | Driver identity as reported |
| `setting.output` | text | Output resolution or display setting |
| `setting.upscaler` | text | Upscaler |
| `setting.mode` | text | Upscaler/scaler mode |
| `setting.rt` | text | Ray-tracing setting |
| `setting.frameGeneration` | text | Frame-generation setting |
| `scene` | text | Scene or workload |
| `runLengthSeconds` | number | Measured run length in seconds; finite and non-negative; fractions are kept |
| `crashed` | boolean | `true` if the run was cut short by a crash, `false` if not |
| `source` | text | Optional provenance label; shown but not used for grouping |
| `date` | text | Optional date; shown as supplied, never parsed or used for grouping |

The top-level shape is deliberately the shared measurement vocabulary from the task, not a
tracker-specific database format. **There is no separate status field**: status is derived
from `crashed`. `true` shows **Crashed — run cut short**, `false` shows **Completed**, and a
missing or non-boolean value shows **Unknown — crash flag not reported**. Unknown is never
treated as completed. The crashed row has a red tint and left stripe, a warning icon and
explicit words, so the state does not depend on colour. The table count also calls out crashed
runs. The page does not infer a crash, truncation or completed status from a short run length.

Example (invented):

```json
{
  "port": "acacia-02",
  "version": "3.0.0-test",
  "machine": {
    "gpu": "Fixture GPU One", "cpu": "Fixture CPU One",
    "ram": "32 GB fixture", "driver": "100.1-fixture"
  },
  "setting": {
    "output": "1440p fixture", "upscaler": "Fixture Upscale",
    "mode": "Quality fixture", "rt": "off fixture", "frameGeneration": "off fixture"
  },
  "scene": "Fixture Cafe",
  "runLengthSeconds": 45.5,
  "crashed": true,
  "source": "browser fixture",
  "date": "2030-03-02"
}
```

### Equality and unknowns

The grouping criteria are all four `machine` fields, all five `setting` fields and `scene`.
Text values are trimmed only at their outer edges; otherwise spelling, case, spacing inside
a value, and meaning are preserved. Numbers, text and booleans are type-tagged and do not
collide. Missing, blank, non-finite or wrongly typed criteria are shown as `Unknown`.
An incomplete run gets **its own table**, labelled as having incomplete criteria; two runs
with unknown or blank values are never assumed to be on the same machine, in the same scene
or using the same settings. A `false` driver value is known text for identity purposes, not
the same as Unknown.

The internal grouping key is a JSON-encoded array of type-tagged tokens in fixed field order,
not joined display strings, so separators or quotes inside values cannot forge another key.
It is deliberately not a short hash, which would add collision risk for no UI benefit.
Readable criteria are always shown above each table. Group ids (`group-0`, …) are local view
positions assigned in first-seen order, not persistent ids or ranks; incomplete runs therefore
also never share a sort because each has a distinct row id and table.

### Order and per-table sorting

* Default order in every table is alphabetical by `port` (English collation, case/accent
  insensitive for the primary comparison, with an exact token comparison to keep ordering
  deterministic when names differ only in case or accents).
* Secondary default tie-breakers are alphabetical `version`, then the order the run was
  loaded. These tie-breakers always ascend, including when the chosen column is descending.
* Click a sortable heading to sort **that table only**. The first click on a new heading
  ascends; clicking the active heading toggles ascending/descending. Other tables keep both
  their order and their own heading state. Loading more runs retains existing tables' sorts.
* Sortable columns are Port, Version, Run length and Run status. Source and Date are display
  only. Run length sorts numerically; Status groups Completed, then Crashed (descending puts
  Crashed first); missing lengths and unknown status always go last.
* No row has a global rank, score, medal or position across tables. Tables are not ordered by
  speed. A row's `data-row-id` is simply its load-order identity for diagnostics.
* Run length is displayed in seconds with its unit as supplied, without rounding or converting
  fractions. This is a length-of-run column, not a frame-rate result or a performance score.

Imports show notes for missing inputs and skipped non-object records. Only the first eight
notes are expanded; the remainder is counted. No deduplication is performed: importing the
same file again adds its runs again, so the user should reset or reload if they need a clean
library. Reset clears all imported data and notes in this tab. Nothing is persisted.

## Tests

Requires Node.js 24 and nothing else. From this directory:

```sh
node --check app.js
node --test
```

`package.json` only marks the files as ES modules and offers the same checks as `npm test`
(no dependencies, lockfile or install needed). The pure model and HTML renderer in `app.js`
run without a DOM. Tests use invented fixtures and cover each grouping criterion independently,
two machines/scenes, deterministic default order, numeric and status sorts, independence of
per-table sorting, escaped malicious strings, status and length rendering, parser rejection,
replacement of the sample followed by merging, skipped records and unknown criteria.

No browser test dependency is declared. Loading the served page and uploading a file are
checked in a browser; `node --test` covers the model and generated markup without a DOM.

## Scope and ownership

DOT team · Mandy DOT task #3836. Original layout, copy, code and fixtures by this
contribution; no other tracker's code or layout was copied. Contains no game captures,
shaders, addresses, files or download links, no hosting or domains, no secrets or binaries,
and no real measurements. Feedback and changes belong in the Mandy contribution workflow;
nothing here publishes or uploads data.
