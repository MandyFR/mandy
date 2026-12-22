# DOT tracker measurement schema

Implements DOT task #3835: one JSON Schema and a dependency-free validator for measurement records submitted to the tracker. Original files; no tracker layout, sample records, hosting or game content are included here.

## Contract

A measurement file is a non-empty JSON array. Every record must have these eight required properties:

| Property | Accepted value |
|---|---|
| `port` | Nonblank string naming the port or target build, up to 160 characters |
| `version` | Nonblank string: build, version or commit tag, up to 160 characters |
| `machine` | Object requiring `gpu` and `cpu` (nonblank strings), `ram` (number of GB, 1–4096 inclusive), and `driver` (nonblank string) |
| `setting` | Object requiring nonblank strings `output`, `upscaler`, `upscaler_mode`, `rt`, and `frame_generation`; mode is required even when the upscaler is off |
| `scene` | Nonblank string identifying the repeated scene, area, route or workload |
| `run_length` | Positive numeric run duration in seconds, at most 86,400 (24 hours); fractions allowed |
| `source` | Public absolute http(s) link or `bridge:` followed by a positive decimal message number without leading zeros (for example `bridge:123456`) |
| `date` | Actual proleptic Gregorian calendar date written `YYYY-MM-DD` (four-digit year, including `0000`, per RFC 3339) |

`measurement.schema.json` is the authoritative definition; its descriptions state why each property is needed. Text limits apply to those text fields. Extra properties, including UI display hints such as `crashed`, are allowed and are not validated by this schema.

## Use

Run from the repository root with Python 3 and no third-party packages:

```powershell
python -I tools/dot-tracker/validate_measurements.py path\to\measurements.json
python -I tools/dot-tracker/tests/test_validate_measurements.py
python -I -m unittest discover -s tools/dot-tracker/tests -p "test_*.py"
```

The validator reads the schema next to it, checks that the schema only uses supported keywords, and validates every record. It never changes input files and makes no network requests.

- Exit `0`: every file is valid; prints one `ok` line per file.
- Exit `1`: readable JSON, but a schema violation; prints the record path, property and reason (for example `$[2].machine.ram: must be >= 1`).
- Exit `2`: usage, unreadable file or invalid JSON. Blank input is not valid JSON; strict parsing also refuses `NaN`, `Infinity`, and `-Infinity`.

## How validation works

The validator implements the JSON Schema 2020-12 subset used by this schema: `$ref` within `$defs`, `type`, `properties`, `required`, `additionalProperties`, `items`, `minItems`, `minLength`, `maxLength`, `pattern`, `minimum`, `maximum`, `exclusiveMinimum`, `format: date`, `oneOf` and `anyOf`. A schema using a keyword the evaluator lacks is rejected, rather than silently ignored. `date` is actively checked as a real calendar date. The bundled `\S` pattern follows ECMAScript whitespace semantics (U+FEFF is whitespace; U+0085 is not). JSON integers are compared exactly, including values too large for a float; out-of-range values are reported as validation issues. Source-link validation is syntactic: the validator does not fetch links, judge whether a host is publicly reachable or authenticate a bridge message. Schema validation alone is not proof that a run happened; a maintainer still reviews provenance.

## Tests and current-data limitation

The tests use invented fixtures only and cover every required top-level and nested property, one-field removals, types, boundaries, Unicode whitespace, huge JSON integers, bad dates and sources, arbitrary extra properties, strict JSON, CLI exit states and schema/evaluator agreement. All 27 tests pass under `python -I`.

The tracker preview's current `donnees.json` was not publicly available in the Mandy repository when this was prepared, so passing real tracker data has not been claimed or checked here. The schema is an explicit original contract inferred from #3835; maintainers should run the validator on their actual data and reconcile any genuine field differences before adopting it.
