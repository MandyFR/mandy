# DOT tracker: port versions

Standalone contribution for Mandy task [#3838](https://clearfieldswimming.com/leonida/mandy/issues/3838), work for the DOT team.
It reads a maintainer-supplied list of ports and their public repositories, then writes the latest version and its date into a review data file.
This directory is original work. It contains no game material, hosting configuration, or third-party dependencies.

**The real port list and preview data are not public.** This tool is input-driven: it does not contain a production port list, port names, or expected versions.
Everything in [ports.example.json](ports.example.json) is a synthetic fixture using placeholder names and example hosts; it is not a claim about any real port.

## Run

From the repository root, with Python 3.10 or newer (standard library only):

```powershell
# Preview against the synthetic list. The data path is not created or changed.
python -I tools/dot-tracker-versions/port_versions.py --ports tools/dot-tracker-versions/ports.example.json --data versions.review.json --dry-run
# Write only after every repository was read successfully.
python -I tools/dot-tracker-versions/port_versions.py --ports ports.json --data versions.review.json
# A second run against unchanged repositories reports "No changes" and does not rewrite the file.
python -I tools/dot-tracker-versions/port_versions.py --ports ports.json --data versions.review.json
```

The example list is for the offline test fixtures, not a list of live repositories. Point `--ports` at your own file to read live public repositories.
The data path is chosen by the maintainer; it can be anywhere, but its parent directory must already exist. Run the tool from a checkout; `python -I` also works with an absolute script path.
`--timeout SECONDS` (default 10) applies to each HTTP request; `--retries N` (default 2, maximum 5) bounds transient retries per request.
Exit status is 0 for a successful read (including no changes or a dry run), 1 if a repository could not be read, and 2 for invalid input or an output error.

## Input

A UTF-8 JSON object with exactly one key, `ports`, containing a non-empty array. Each entry has:

| Field | Required | Meaning |
| --- | --- | --- |
| `name` | yes | Unique, case-insensitively, among ports; up to 100 printable characters, surrounding whitespace ignored. |
| `repository` | yes | `https://` URL of the repository root on its forge, without credentials, a port, query, or fragment. A trailing `/` or `.git` is accepted and removed. |
| `forge` | only for self-hosted forges | `github`, `forgejo`, or its alias `gitea`. `github.com` is detected; `codeberg.org` is detected as Forgejo. Any other host must name `forgejo` or `gitea`. |

Each repository may be listed once (case-insensitive). Invalid entries, unknown fields, and duplicate names or repositories stop the run before any request is made.
Only repository roots are accepted. The tool never opens the repository's web page or a release asset; it only sends GET requests to the public forge API described below.
No credentials are read or sent, so private repositories and private mirrors are out of scope. Only the standard HTTPS proxies from the environment are honoured for real requests.

## What "latest" means

1. **Published release.** The tool asks the forge's `releases/latest` endpoint for the most recent non-draft, non-prerelease release.
   It records the release's `tag_name` as `version`, with `version_kind: "release"`.
   The date is `published_at` when the forge supplies it, otherwise `created_at` (Forgejo releases without a publish time); `date_from` names the field.
   Timestamps with an offset are converted to UTC and formatted `YYYY-MM-DDTHH:MM:SSZ`.
2. **First listed tag, only when `releases/latest` is 404.** No release list or tag-name sorting is attempted. The tool takes the first item from the forge's tag endpoint (`per_page=1` for GitHub, `limit=1` for Forgejo/Gitea), in the forge's own order, and records its `name` with `version_kind: "tag"`.
   - GitHub: the tag's commit SHA is resolved through the commit API and dated with `commit.committer.date`.
   - Forgejo/Gitea: the tag's `commit.created` timestamp is used.
   This is the forge's first listed tag, not a computed highest semantic version. The tool does not assume tags are semver and does not sort by name, date, or version. If the forge's order is not the desired policy, publish releases or change the list policy explicitly; do not silently reinterpret the result.
3. **Neither.** A 404 from the tag endpoint is reported as repository not found or not public. An empty tag list, malformed payload, missing timestamp, or draft/prerelease returned by `releases/latest` is an error for that port, not a version.

If a tag is a lightweight tag, GitHub's commit date is the target commit's committer date. If it is an annotated tag, it is also the commit it points to, not the tag object's tagger date. This is a commit timestamp, not a claim about when the tag was pushed. Forgejo's `commit.created` is likewise the commit's creation timestamp.
`version` is the forge's tag string, preserved as text (including any leading `v`). The tool does not normalize versions or compare them to choose a winner.

## Output and change handling

The review file is UTF-8 JSON with LF line endings and a trailing newline, sorted by port name (case-insensitive, then exact name for ties).
It contains `schema: 1` and `ports`, each record having `name`, `repository`, `forge`, `version`, `version_kind`, `date`, `date_from`, and `source` (the canonical public API URL that supplied the version or tag).
No fetch time, random value, or absolute local path is recorded, so identical inputs and upstream responses produce identical bytes.

Each port's line on stdout shows its name, version, kind, date, and one of `added`, `updated`, or `unchanged`. Removed ports are listed separately.
With `--dry-run`, the complete proposed listing is printed, including on a missing data file, and **nothing is created, written, or renamed**. No cache, lock, or state file is used.
Without `--dry-run`, the data file is written only if every listed port succeeded and the rendered bytes differ from the existing file. It is written to a temporary sibling and atomically replaces the target.
An existing data file must have schema 1 and unique string port names; anything else is an input error, left untouched. Reordering the input alone does not change the sorted output. If the content is semantically the same but whitespace or ordering in the existing file differs, a real run normalizes the layout; a dry run only reports that.

**Failures are all-or-nothing.** Every listed port is attempted. Each failure is reported on stderr and the exit status is 1; the existing data file is left byte-for-byte untouched (no partial data, no silent stale entries). In particular, a repository without a release or tag is an error, not "no version". Removed ports disappear from the new file only after a fully successful run.

## HTTP behavior and limits

- Public, unauthenticated JSON GETs only. GitHub uses `https://api.github.com/repos/{owner}/{repo}/...`; Forgejo/Gitea uses `https://{host}/api/v1/repos/{owner}/{repo}/...`. GitHub requests send a User-Agent, the GitHub JSON media type, and API version `2022-11-28`.
- HTTPS only, no userinfo, no non-default port, and only ASCII owner/repository names on a DNS hostname. Local, loopback, and `.home.arpa` hostnames are rejected, as are IP literals. `.invalid`, `.test`, and `.example` names are accepted only for fixtures; they do not resolve on the public Internet.
- At most three logical requests per port: `releases/latest`, then `tags` only on a 404, then for GitHub a commit lookup when a tag exists. Forgejo tags already carry their commit date. No release body, asset, archive, repository clone, or non-API page is downloaded.
- Each request has a socket timeout and a 4 MiB response limit. Redirects are not followed; any 3xx is an error. Only HTTP 200 is accepted.
- HTTP 408, 429, 500, 502, 503, and 504, plus network errors and timeouts, are retried up to `--retries` times (default 2, maximum 5). A secondary rate-limit 403 carrying `Retry-After` is also retried, unless GitHub reports `X-RateLimit-Remaining: 0`. A numeric `Retry-After` or HTTP date is honoured, capped by the internal 10-second wait ceiling; without it the wait is 0.5 s, then 1 s, and so on. Other 4xx responses, including an exhausted GitHub primary rate limit, are not retried. Error messages include the HTTP status and, for a rate limit, the reset time when available.
- A 404 from `releases/latest` means "look at tags", even if the repository itself is missing; a missing repository then fails on the tags request. A 404 from the commit lookup fails that port. Transient errors on a later request are retried only for that request.
- Retrying a failed request is bounded per request; there is no global retry loop or background work. Ports are fetched sequentially.

## Limits

The selection policy is deliberately simple and does not infer the highest semantic version, backfill from later tag pages, inspect release lists for prerelease-only projects, check repository visibility separately, or verify tag signatures or that a release matches its tag.
If an upstream changes between two requests or the forge returns an unexpected ordering, the result reflects what that API returned. Date fields describe the forge's publication or commit metadata, not the time of this run.
Forge APIs differ: this was implemented against the documented GitHub REST and Gitea/Forgejo v1 shapes, with synthetic offline fixtures for both. A custom forge that does not implement `releases/latest` still falls back to its first tag when its tag shape matches. Other forges (including GitLab) are not supported.

## Tests

```powershell
python -I -m unittest discover -s tools/dot-tracker-versions/tests -p "test_*.py"
```

Tests use only `unittest`, an in-process fake transport, and a loopback HTTP server on `127.0.0.1` with an ephemeral port; no external network is used.
They cover both forge shapes, releases and tags-only projects, tag-date lookup, validation, retries and bounds, timeouts, redirects, rate limits, malformed responses, atomic/all-or-nothing writes, byte-identical reruns, dry-run writes, and the command-line entry point.

## Maintainer handoff

This checkout does not include the private production port list or preview data and was not run against them. Real repository readings have not been added to the fixtures. Suggested contribution metadata for the lead to use when submitting:

- **Task:** #3838, tracker: read each listed port's latest version from its public repository. Label: `dot` (DOT team).
- **Scope:** new `tools/dot-tracker-versions/` directory only; no existing repository files changed.
- **Testing:** offline unit and loopback integration tests; no GPU or in-game testing applies. AI-assisted work; list the model(s) used when opening the PR.
- **Deliberately not included:** the private port list, real preview data, deployment, domains, or hosting.
