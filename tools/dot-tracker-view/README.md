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

Use the file picker to load one or several UTF-8 JSON files. A file is a JSON array of
measurement objects or an object with a `measurements` array, matching the DOT measurement
format. The first successful upload replaces the sample. Each later upload appends its
measurements; file order and picker order do not matter. A file with the wrong syntax or
no usable records is rejected without changing the library.

This viewer is defensive: it displays a reportable measurement with missing or invalid
data in a separate incomplete table with **Unknown** values and import notes, rather than
dropping it or guessing a value. **That does not make the input valid under the DOT schema.**
Only canonical, valid records belong in a submitted measurement file; check them with the
tracker's validator. The picker does not implement the complete schema validation (for
example, it does not check URL syntax, bridge-number syntax, date calendar validity or
text-length limits).

Targets desktop browsers with native ES modules and standard `File.text()`/`input.files`
APIs (current Chrome, Edge, Firefox and Safari). Checked in headless Chrome only; other
browsers were not tested. No polyfills or packages are bundled.

## Run contract

The input vocabulary is the canonical DOT measurement format, not an earlier viewer draft.
Only the fields below are read; extra properties are ignored. The viewer retains input names
in its normalized records, except that it exposes a derived display `status`.

| Field | Canonical type | Meaning |
|---|---|---|
| `port` | nonblank text | Port name shown in the first column and used for the default order |
| `version` | nonblank text | Software version shown in the table |
| `machine.gpu` | nonblank text | GPU model identity |
| `machine.cpu` | nonblank text | CPU model identity |
| `machine.ram` | JSON number, 1 to 4096 | Installed RAM in GB; shown with the unit, e.g. `32 GB` |
| `machine.driver` | nonblank text | Driver identity and version |
| `setting.output` | nonblank text | Output setting |
| `setting.upscaler` | nonblank text | Upscaler |
| `setting.upscaler_mode` | nonblank text | Upscaler mode |
| `setting.rt` | nonblank text | Ray-tracing setting |
| `setting.frame_generation` | nonblank text | Frame-generation setting |
| `scene` | nonblank text | Scene or workload label |
| `run_length` | JSON number, > 0 and <= 86400 | Run length in seconds; fractions are allowed |
| `source` | canonical source string | Where the run can be checked; display only, not parsed by this viewer |
| `date` | canonical YYYY-MM-DD date | Date supplied; display only, not checked for calendar validity here |
| `crashed` | optional JSON boolean | **Viewer extension, not part of the canonical schema** |

All fields except `crashed` belong to the DOT measurement format. The canonical schema leaves
extra properties unvalidated, and **does not define `crashed`**. It is this view's own
optional display hint: setting `crashed: true` visibly marks a run as cut short by a crash;
`crashed: false` shows Completed. If the hint is missing or not a boolean, the status is
**Unknown — crash flag not reported**, never Completed. This is not a canonical status field.
The crashed row has a red tint and left stripe, a warning icon and explicit words, so the
state does not depend on colour; the table count also calls out crashed runs. The viewer
does not infer a crash, truncation or completed status from a short run length.

Example (invented; both the link and bridge reference are fictional):

```json
[
  {
    "port": "acacia-02",
    "version": "3.0.0-test",
    "machine": {
      "gpu": "Fixture GPU One", "cpu": "Fixture CPU One",
      "ram": 32, "driver": "100.1-fixture"
    },
    "setting": {
      "output": "1440p fixture", "upscaler": "Fixture Upscale",
      "upscaler_mode": "Quality fixture", "rt": "off fixture",
      "frame_generation": "off fixture"
    },
    "scene": "Fixture Cafe",
    "run_length": 45.5,
    "crashed": true,
    "source": "https://example.invalid/dot/fixture/acacia.json",
    "date": "2030-03-02"
  }
]
```

`SYNTHETIC_RECORDS` in `app.js` is a JSON-serializable array in this canonical shape, with
numeric RAM and run lengths and clearly fictional names. Its sources use the reserved
`.invalid` domain or invented `bridge:` identifiers; they are not real links or bridge
messages. For alignment checking, export that array as JSON and pass the file to the sibling
`tools/dot-tracker/validate_measurements.py` validator. The sample was checked that way
(`ok`, exit 0), not against any real run.

### Equality and unknowns

The grouping criteria are all four `machine` fields, all five `setting` fields and `scene`.
Text criteria accept **only nonblank strings**: they are trimmed only at their outer edges,
while spelling, case, inner spacing and meaning are preserved. Numbers and booleans in a
text criterion are rejected to `Unknown`, never converted to text. RAM must be a JSON number
in GB in the inclusive range 1 to 4096; it is keyed as a numeric value (16 and 16.0 match,
16 and 32 do not) and displayed with `GB`. A string such as `"16"` or `"16 GB"` is not a
valid RAM value and becomes `Unknown`. `run_length` must be a finite number strictly greater
than zero and at most 86400, otherwise it is `Unknown` with a note; a fractional value is
neither rounded nor coerced from text.

An incomplete run gets **its own table**, labelled as having incomplete criteria; runs with
unknown, blank or wrongly typed values are never assumed to share a machine, scene or
settings with each other. The grouping key is a JSON-encoded array of fixed-position,
type-tagged tokens rather than joined display strings, so separators inside values cannot
forge another key. It is not a short hash: readable criteria appear above every table.
Group ids (`group-0`, …) are local view positions in first-seen order, not persistent ids or
ranks. Each isolated run also has its own sort state.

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
  only. The internal sort API key for Run length stays `runLength`. Run length sorts
  numerically; Status groups Completed, then Crashed (descending puts Crashed first);
  missing lengths and unknown status always go last.
* No row has a global rank, score, medal or position across tables. Tables are not ordered by
  speed. A row's `data-row-id` is simply its load-order identity for diagnostics.
* Run length is displayed in numeric seconds with its unit, without rounding or converting
  fractions. It is the length of the run, not a frame-rate result or performance score.

Imports show notes for missing/invalid inputs and skipped non-object records. Only the first
eight notes are expanded; the remainder is counted. No deduplication is performed: importing
the same file again adds its runs again, so reset or reload for a clean library. Reset clears
all imported data and notes in this tab. Nothing is persisted.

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
replacement of the sample followed by merging, skipped records, unknown criteria, rejection
of wrongly typed text/RAM and out-of-range lengths, and numeric RAM boundaries.

No browser test dependency is declared. Loading the served page and uploading a file are
checked in a browser; `node --test` covers the model and generated markup without a DOM.

## Scope and ownership

DOT team · Mandy DOT task #3836. Original layout, copy, code and fixtures by this
contribution; no other tracker's code or layout was copied. Contains no game captures,
shaders, addresses, files or download links, no hosting or domains, no secrets or binaries,
and no real measurements. Feedback and changes belong in the Mandy contribution workflow;
nothing here publishes or uploads data.
