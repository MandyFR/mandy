# DOT tracker: submitting a port or a benchmark

This page describes the written process for sending a port or a benchmark run to the DOT tracker. It is original documentation for task #3837. There is no web form and no account to create: a submission is an issue on the tracker's forge, using the `Port or benchmark submission` issue form.

This process is proposed alongside the measurement schema in #3835. It is not a claim that a tracker site or production data file is already deployed. Until maintainers publish the list and review file, this page and the issue form are the written procedure they can adopt or adapt.

## What to send

A submission must contain all of the following.

- **Public repository and licence.** The repository URL for the port, publicly readable without an account or a personal token, and the licence it is distributed under. Private repositories are not accepted. Say which source revision the run used.
- **Version.** The port's version or build tag, as shown by that repository. If the run used a revision that is not a release tag, say so explicitly.
- **The complete measurement.** Every field below is required. The names are the property names of the measurement schema; the form asks for each one in the same terms. All text values are plain strings. Extra notes can go after the required fields, but they do not replace a field.

| Field | What to send |
| --- | --- |
| `port` | The port or target build that was measured. A port name is not a GPU name or a game version. |
| `version` | The port's version or build identifier used for the run. |
| `machine.gpu` | The graphics card model that rendered the run, not only the vendor. |
| `machine.cpu` | The processor model, specific enough to tell classes or revisions apart. |
| `machine.ram` | Installed system memory as a number of GB (1 to 4096 inclusive; fractions allowed for reported capacities). |
| `machine.driver` | Graphics driver used, including its version and vendor or branch when there is one. |
| `setting.output` | Output resolution or the port's own output label. |
| `setting.upscaler` | Upscaling implementation in use, or the port's explicit disabled value. |
| `setting.upscaler_mode` | Mode or quality preset selected for the upscaler. Record the explicit not-applicable value even when the upscaler is off. |
| `setting.rt` | Ray-tracing setting as configured (off, on, or a named mode). |
| `setting.frame_generation` | Frame-generation setting as configured (off, on, 2x, or a named mode). Generated frames change what a frame rate means, so this cannot be left implicit. |
| `scene` | The repeated scene, area, route or workload label, specific enough to reproduce the run. |
| `run_length` | Measured duration in seconds as a number greater than 0 and no more than 86400 (24 hours); fractions allowed. |
| `source` | Where the run can be checked: an absolute public `http(s)` link, or a chat-bridge message reference `bridge:` followed by the positive decimal message number, for example `bridge:123456`. A private link or a bare "trust me" is not a source. |
| `date` | Calendar date the measurement was taken, written `YYYY-MM-DD`. |

Text fields are nonblank and at most 160 characters. Extra fields such as the optional crash hint used by the grouped table view are allowed but are not a substitute for the required measurement fields. A benchmark is a run of a port; the issue form asks for the same fields whether the submission is a new port, a new benchmark of an existing port, or both.

## What is refused

The tracker handles metadata and public provenance only. Do not attach or link to any of the following, in the issue, a repository, a gist, a screenshot or a log:

- **Game files or derived game content**: archives, executables, carved files, shaders in any form (DXBC, DXIL, FSSM, disassembly, SPIR-V, compiled pipelines), textures, models, audio, video, saves, screenshots, or logs and reports that quote them. A synthetic test fixture you wrote yourself is fine when it contains no game content.
- **Executables and binaries**: `.exe`, `.dll`, `.pdb`, archives and similar files. Link to the public repository or release page instead of uploading a binary.
- **Keys, decryption or protection workarounds**, and links to where to obtain them or to repacked builds.
- **Anyone's personal data**: real names, email addresses, account identifiers, private chat content, addresses, payment details, or other personal information. A public project's licence and maintainer identity may be named as attribution, not as a source of personal data. Do not paste a private message; use a public link or a bridge reference the maintainers can check.
- **Private repositories or private links** as the only provenance. A public repository and a public link or checkable bridge reference are required.
- **Undisclosed benchmarks or invented numbers**: label clearly anything that is an estimate or synthetic demonstration, and do not present it as a measured run.

If a format turns out to be encrypted or to require a protection workaround, do not work around it: record the limitation and stop there. Offline, public evidence is the only material the tracker accepts.

## How to submit

1. Open an issue on the tracker's forge using the `Port or benchmark submission` form. The form asks for the public repository, licence, port, version, machine, settings, scene, run length, source and date listed above.
2. Complete every required field with the values from your run. Use a synthetic or clearly marked example only when the form itself asks for a demonstration; a real submission should contain the actual measured values.
3. Tick the declarations that the repository is public, that you have the right to share the information, that the values are accurate, and that the submission contains no game files, binaries, captures, keys or personal data.
4. Submit the issue. Do not open a pull request that edits the tracker's data file directly; maintainers review submissions before any record enters the published data.

A maintainer may ask follow-up questions in the issue. Keep the discussion in that issue and avoid editing the submission to remove a required field; if a value was wrong, say what changed and why.

## How a maintainer checks a figure before it goes in

A maintainer reviews each submission in this order. The checks are deliberately more than a spell-check of the issue.

1. **Repository and licence.** Open the public repository URL, confirm it is publicly readable without credentials, and record the repository's stated licence. Confirm the reported version or commit exists in that repository. A missing repository, a private repository or a licence that does not permit the use claimed is a reason to ask for correction or to refuse the submission.
2. **Schema and completeness.** Put the submitted fields into the measurement JSON form and run the standard-library validator:

   ```powershell
   python -I tools/dot-tracker/validate_measurements.py submission.json
   ```

   The record must pass with exit 0. The validator checks every required top-level, machine and setting property, the numeric ranges, the source form and the calendar date. If the schema work in #3835 has not landed in the checkout yet, use the version from that pull request; do not weaken the fields in the meantime.
3. **Source and provenance.** Open the public link, or look up the named bridge message. Check that the source actually shows the run and its date, version and conditions. A link to a repository that does not mention the run, a private link, or a bridge number that does not exist is not evidence. A public link is checked for syntax by the validator; a maintainer checks that it is reachable and relevant. A figure that cannot be traced is not entered.
4. **Machine, settings and scene.** Compare the reported GPU, CPU, RAM, driver, output, upscaler and mode, ray tracing, frame generation and scene with what the source says. Do not infer a missing setting from the port's defaults. If the source only gives a range or a preset name, ask for the exact value or leave the record out.
5. **Run length and consistency.** Check that the run length is positive and at most 86400 seconds, and that it is consistent with the source's timestamps or run description. A crashed run is still a valid measurement when the source says it was cut short; mark it as the view's optional crash hint rather than presenting it as a completed run.
6. **Nothing from the game.** Check every attachment, link and quoted excerpt for game files, executables, captures, shaders, keys or personal data. If any are present, do not copy them into tracker data or into a public review comment; ask for a clean submission and follow the forge's abuse process if needed. A clean metadata-only submission can proceed.
7. **Record the decision.** A maintainer accepts the record into the reviewed data only after the above checks pass, and records the public source and date alongside it. If a figure is refused or held, state which check failed in the issue without reposting sensitive material. The submitter may correct a metadata mistake and resubmit; a changed measurement is a new run, not an edit to the old one.

## Limits

This page is a process proposal, not an automated admission system. It does not create an account, a web form, a hosting service or a domain. The validator checks form and ranges, not whether a run really happened; a maintainer's source check is what makes a figure reviewable. The private tracker preview and its data file are not in this repository, so this page makes no claim that any particular production record already passes or has been admitted.
