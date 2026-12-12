# Launcher "Sunrise": design

> The mockup page (`sunrise-v10.html`, with its media), the plan, the parity ledger and the copy sheet were kept out of the repository at review. They stay readable at commit `d8301f5fb`: https://clearfieldswimming.com/leonida/mandy/src/commit/d8301f5fb/docs/superpowers

Date: 2026-12-10. Status: approved.
Visual reference: `docs/superpowers/specs/launcher-sunrise-mockup/sunrise-v10.html` (open it through a local web
server, not `file://`: the logo glow uses CSS masks, which Chromium blocks on `file://`).

## 1. Intent

The group's launcher (`launcher/`, Tauri 2, owner Oreo) works, but it reads like a tool: a side rail, cards, seven
themes, copy that sometimes sounds machine-written. This is a new version of the launcher that the group can try and
then adopt or reject. The aim: "unslopified, correctly translated with no AI sentences, and truly mind-blowing with
animations, that would feel pro level".

The proposal is a **complete, installable launcher**, not a demo: same backend, same features, same game contract, a
new front end built to production standards. Oreo and the group decide whether it replaces the current front end.

## 2. Goals, non-goals, anti-goals

Goals
- The look, layout, motion and copy of the v10 mockup, on every page and state it shows.
- Feature parity with the current launcher at the branch point (section 9): nothing a player or tester uses today goes
  away without being listed and agreed.
- Production-grade front-end code: small typed modules, components with one job, state in stores, the backend behind
  one typed layer, tests for every piece of logic, strict type checking, no dead code.
- Motion that costs nothing when it should not run (section 7).
- English and French copy that a native reader would write; no filler sentences, no "AI voice".

Non-goals
- No rewrite of the Rust backend (`launcher/src-tauri`). Small additive commands are allowed where the front end needs
  facts the backend cannot give today (section 6.1), each tested, in its own commit, reviewed by Oreo (decided
  2026-12-10 20:05Z).
- No change to the game (`apps/leonida`), to the launcher/game contract (`apps/leonida/src/launcher_contract.rs`) or
  to the release packaging.
- The mockup's own controls (the left "states" panel, the PLAY shape / Logo / Headline / Video switches, "Replay intro")
  are review tools, not features.

Anti-goals (it fails even if it works)
- A launcher that spins the GPU or CPU while the game runs, while it is minimised, or while nobody touches it.
- Copy that reads as translated or generated: vague verbs, apologetic tone, marketing filler, English word order in
  French.
- One big file again, or a framework port that keeps the old `main.ts` structure under new syntax.
- Losing a feature silently.

## 3. Constraints

- Zero extra dependency to launch, native on Windows (Oreo, 2026-12-10): the launcher stays one native Tauri exe that
  uses WebView2, which the current launcher already needs and Windows 10/11 ship. Svelte compiles at build time into
  plain JavaScript inside the exe; no Node, no runtime download, no new installer step. npm packages are build-time only.
- Platform: Tauri 2 on Windows, WebView2 (Chromium). Offline: every asset (fonts, video, images) ships in the bundle; no
  CDN (the mockup loads Archivo and JetBrains Mono from Google Fonts: the build bundles them, both are OFL).
- Same backend commands and events as today: 25 `invoke` commands (28 before the three bindings commands went with the
  Keybinds tab, see 9), plus `fg_tools` and `recommend` from #3719 (merging 2026-12-10; the branch takes it before
  coding starts) (`bootstrap`, `start_process`, `stop_process`, `pc_checks`, `pc_fix`, `load_settings`, `save_settings`,
  `save_config`, `check_path`, `check_update`, `install_update`, `check_game_files`, `cancel_game_files_check`,
  `hardware_info`, `launcher_stats`, `runtime_status`, `install_runtimes`, `import_runtime`, `find_saves`,
  `import_saves`, `clear_shader_cache`, `copy_info`, `save_logs`, `open_logs`, `open_link`) and 6 events
  (`process-status`, `process-log`, `gamefiles-progress`, `runtime-progress`, `update-progress`, `launcher-stats`).
- The game's progress lines (`@progress`, `@pipelines N`, `@shaders N`, `@note <text>`, as `process.rs` turns them into
  `process-status` messages) are a contract pinned by tests on both sides (`launcher_contract.rs`, PR #3699). The new
  front end reads them exactly as `main.ts` does today.
- Repo rules: no game data in the repo or in posts; pushes to a fork only; PR only with tests first, two independent
  reviews and fresh verification output.
- The PC this work is built on also runs measured game and precompile series: builds and test runs of this work
  never overlap a measured run.

## 4. Approaches considered

| | Approach | Trade-off |
|---|---|---|
| A | Reskin in place: keep `main.ts`, its IDs and `t()` keys; new CSS and a motion layer | Fastest, smallest diff for Oreo to read; keeps the 5,000-line file, `innerHTML` rendering and the global state that make the mockup's motion and states hard to do well |
| B | Split `main.ts` into modules first, then restyle | Cleaner, still vanilla DOM; a large refactor whose result still has no reactivity, so every state change stays hand-written DOM patching |
| C | **New front end in Svelte 5 + TypeScript + Vite**, same `src-tauri` backend | Most work; gives components, reactive state, scoped styles and transitions that fit the mockup; on the proposal branch it replaces `launcher/src`, while beta keeps the current front end until the group decides |

**Picked: C** (2026-12-10 13:37Z). A and B keep the structure that causes the problems the mockup solves (state
spread through DOM patches, one file, motion bolted on). C is the only one that meets "production grade" without a
rewrite later.

## 5. What is decided

5.1 Look and copy: the v10 mockup, with its default variants:
- PLAY button shape "Cut"; PLAY-page logo "Glow" (smooth pulse: 1.7 s ease-in-out swell, logo-shaped wave over 3.4 s);
  headline style "(Not) ready"; background video "Gemini" (`05-beach-loop.mp4`, poster `05-beach-poster.jpg`).
- The logo is always shown whole (tight viewBox `mandy-logo-full.svg`, `object-fit: contain`): never cropped.
- Intro: logo reveal of the scene (2.3 s); the top bar, headline and PLAY come in from 1.35 s, during the reveal.
- Pages: PLAY, PC SETUP, SETTINGS, CONSOLE as tabs in the top bar; the big logo morphs into the bar when leaving PLAY.
- States the PLAY page shows (as in the mockup panel): ready; first start (not compiled yet); new driver (to recompile);
  compiling step 1 (translating shaders); compiling step 2 (compiling pipelines); playing; game closed with an error
  (notice on PLAY); launcher update ready; first run (game folder not set).
- English and French copy as written in the mockup (it was reviewed); French follows French typography
  (non-breaking spaces before `:` `?` `!`, typographic apostrophes).

5.2 Architecture (approach C), folder `launcher/src` replaced by the new front end; `launcher/src-tauri` unchanged:

```
launcher/src/
  main.ts                 mounts <App/>; nothing else
  app/App.svelte          window frame, top bar, page outlet, intro, notices
  app/routes.ts           the four pages and their order
  lib/backend/            the only code that calls Tauri
    commands.ts           one typed function per command (arguments and results typed in types.ts)
    events.ts             typed subscriptions to the 6 events, with unsubscribe
    types.ts              TypeScript mirrors of the Rust payloads
  lib/state/              Svelte 5 rune-based stores (.svelte.ts), no DOM
    run.svelte.ts         the PLAY state machine (section 6)
    progress.ts           pure parsing of @progress / @pipelines / @shaders / @note (contract)
    setup.svelte.ts       first-run and PC checks state
    settings.svelte.ts    settings, load/save, dirty tracking
    update.svelte.ts      launcher update state
    console.svelte.ts     log lines (bounded buffer), filters
    motion.svelte.ts      the motion budget (section 7): one place that says whether animation may run
  lib/i18n/               t(), language switch without reload, en/fr (+ de/es/pt, see 11)
  lib/ui/                 reusable components (Button, PlayButton, Segmented, Switch, Select, Drawer, Notice,
                          ProgressRing, Tooltip), each with its own scoped style
  pages/play/             PlayPage.svelte, Headline.svelte, Logo.svelte (glow, morph), QuickSettings.svelte, ...
  pages/setup/            SetupPage.svelte, CheckRow.svelte, ThisPc.svelte, HelpCard.svelte, ...
  pages/settings/         SettingsPage.svelte, one component per tab, ...
  pages/console/          ConsolePage.svelte, LogView.svelte (virtualised), Filters.svelte
  styles/                 tokens.css (colours, type scale, spacing, radii, easing, durations), fonts.css, base.css
  assets/                 fonts (Archivo, JetBrains Mono), video, posters, logo SVGs
```

Rules: a component renders and dispatches; logic lives in `lib/state` or `lib/backend`; no `innerHTML`; no global
mutable state outside stores; strict TypeScript (`strict`, `noUncheckedIndexedAccess`); no `any` at the backend
boundary.

## 6. The PLAY state machine

One explicit machine in `run.svelte.ts`, fed only by backend events and user actions; every screen state of section 5.1
is a state or a derived flag of it:

`needs-setup` → `ready` ⇄ (`preparing{step: shaders|pipelines, done, total, eta}`) → `starting` → `playing` →
`stopping` → `ready`; any step can go to `failed{reason}` (notice on PLAY, "Open the console" / "Export logs"). Update
and first-run states sit beside it (`update.svelte.ts`, `setup.svelte.ts`) and the PLAY button shows the highest-priority
one. Transitions are unit-tested from recorded `process-status` sequences (real ones captured from the current
launcher, stored as fixtures without game data).

6.1 Backend additions (allowed, 20:05Z). Today the backend learns "not compiled yet" and "new driver" only from
lines the game prints once it starts, and a crash reaches the front end as one English sentence. Three small, read-only
additions let PLAY show the right state as soon as the launcher opens:
- `prepare_status(config)`: whether the installed `leonida.exe` has its pipelines prepared for this card and driver;
  values `prepared`, `not_prepared`, `new_driver`, `unknown`. Source, in this order: a read-only query the game already
  offers, if the plan finds one; otherwise a record the launcher keeps itself (when a first start or a PLAY ends with the
  pipelines made: the exe's SHA-256, the card, the driver version), compared with the current ones. Read-only: it never
  starts a compile. When it cannot tell, it says `unknown`: PLAY and PC SETUP show it neutral ("(Maybe) ready", the game
  may compile first), with Compile only and Compile now offered, never a green "Ready".
- A structured crash reason on `process-status` when the run fails: a stable code (`access_violation`, `device_lost`,
  `cpp_exception`, `fail_fast` (0xC0000409, whose cause is left open), `other`) beside the existing English text, plus
  the minutes played; the front end words it in each language.
- Whatever else the plan finds missing goes through the same rule: additive, tested, own commit, reviewed by Oreo. The
  game contract (`launcher_contract.rs`) is not touched.

## 7. Motion and its budget

- Page changes: View Transitions API (logo morph, tabs, page fade/slide as in the mockup), durations from tokens.
- Intro on start (skippable by click), PLAY-logo glow pulse, background video, progress ring, small hover motion.
- `motion.svelte.ts` stops every continuous animation and pauses the video when: the game runs (`playing`), the window
  is minimised or hidden (`document.visibilityState`), the window is not focused for more than 30 s, or nothing was
  touched for 2 min; and always under `prefers-reduced-motion` (static frame, no intro). Continuous animations use only
  `opacity` and `transform` on composited layers.
- Measured acceptance: with the game running, the launcher process uses under 1 % of one CPU core and no measurable
  GPU time (Task Manager / `GPU Engine` counters over 60 s).

## 8. i18n

- `t(key, values)`; keys are stable identifiers (not English sentences) so copy can change without breaking other
  languages; English is the source; missing keys fail the check.
- Language switch applies live (no reload).
- Five languages, all translated properly (decided 20:05Z): English (source), French, German, Spanish, Portuguese. Every
  new string is written in each language by a translator brief (tone, terms, typography per language, a glossary of the
  game and PC terms), then read by a second reviewer acting as a native editor whose only job is to catch translated or
  generated phrasing. Existing translations are reused only where the English is unchanged and they pass the same read.
  Group members who speak a language are asked to read it before the proposal is posted.
- Text the backend sends (settings labels and descriptions from `settings.rs`, PC check titles and fixes from
  `pcsetup.rs`, crash hints from `process.rs`): the front end shows its own wording per stable ID (setting key, check id,
  crash code) and falls back to the backend's English text when it has none. Hints that name UI that no longer exists
  ("Prepare Shaders", "Prepare the PC", "Built-in MFG-Unlocker") get new wording.
- `check_i18n.py` is extended to `.svelte` and `.svelte.ts` files and to the Rust labels it checks today; one checker.

## 9. Feature parity (from the recon of `origin/beta` at 39a51b776, to refresh at plan time)

PLAY: launch/stop/cancel, precompile progress (translating / pipelines done of total / time left / cancel), quick
settings (console profile, resolution, upscaler, frame generation, FPS cap), MFG banner on RTX 20/30, crash notice.
First run: game folder choice and checks. PC SETUP: checks table with measured/expected/state/fix, Fix all, Recheck,
game files SHA-256 check with progress and cancel, save import, "Asking for help" (copy my info, save logs, diagnostic
mode), runtimes install. SETTINGS: Graphics, Upscaling & Frame Gen, Game & Paths
(language, UI scale, paths, NV profile), Advanced (search, raw options, untested group). CONSOLE: filters, autoscroll,
copy, clear, open logs, jump to latest. Updater: check, banner, update and restart with progress. Window: custom title
bar, maximise state, UI zoom with window size (design size 1040 × 700, 0.85 to 1.5).
From #3719: the "Found beside the game" frame generation line (`fg_tools`) and the recommended-settings card shown once
on a new install (`recommend`, apply / decline). The launcher's MFG Unlocker option is what the game gets (`0` when off);
`applyMfgDefault` turns it on once per PC on RTX 20/30 and off on other cards (Oreo, 5852): kept as is.
- Themes: the mockup's four themes (Sunset, Ember, Ocean, Mono). The seven current presets and Palette Studio are
  removed, and the proposal says so (decided 20:05Z). `LEONIDA_OVERLAY_THEME` is still sent with the chosen theme's id;
  nothing reads it today.
- Settings: `settings.rs` decides which settings and choices exist, so nothing the mockup leaves out disappears
  (DittoSR, MVFG and the layer's own frame generator stay). The front end owns the wording (label and short hint) per
  setting key, as in the mockup, with the backend text as fallback.
- Runtimes: no page of its own; the runtime row in PC SETUP carries install and the manual `import_runtime` fix.
- Keybinds (changed after review, 2026-12-12): the tab is gone, with its mouse rows, the bindings file path and the
  bindings store. The keys are set in the game's own menu (F1), which keeps them in controls.ini; the game no longer
  reads bindings.ini. The backend's three bindings commands, the bindings.ini PLAY made and named
  (`LEONIDA_MNK_BINDINGS`) and the config's bindings path go too.
- Parity is measured against beta `b6d314c2d` plus #3719. Launcher commits that reach beta later are ported to the
  branch until the proposal is posted.

## 10. Quality gates

- Tests first (red, then green) for every store, parser and backend wrapper: Vitest; components with
  `@testing-library/svelte` where they hold behaviour (PLAY button, segmented controls).
- `svelte-check` and `tsc --noEmit` clean; ESLint (typescript-eslint, eslint-plugin-svelte) and Prettier clean.
- `check_i18n.py` clean; the existing Rust tests unchanged and green.
- Visual check against the mockup: screenshots of each page and state at 1040 × 700, side by side with the mockup.
- Two independent reviews (code reviewer + a second angle) and fresh verification output before any PR.

## 11. Answered questions and calls

2026-12-10 20:05Z: small backend additions allowed (6.1); de/es/pt kept and translated properly (8); the mockup's
four themes only (9); the launcher comes before tonight's perf queue.

Calls made in this document:
- Settings wording from the front end per setting key, choices from `settings.rs` (9).
- Backend English text overridden per stable ID in the front end rather than rewritten in Rust (8).
- On the branch, `launcher/src` is replaced; one i18n checker; parity frozen at `b6d314c2d` + #3719, later beta launcher
  commits ported (9).
- Copy the mockup does not cover (errors, empty states, PC checks, crash hints) is written under the same rules and goes
  for review as one EN/FR copy sheet before the PR; de/es/pt follow section 8.
- Assets: the background video and stills were made for this launcher from text prompts (each ending "not in the
  style of any video game's official artwork"); the video from those images. No game capture is used. They go in
  `launcher/src/assets`.
- Deliverable: branch `feat/launcher-sunrise` on a fork, the built launcher exe for testers, and a PR
  to beta once the gates of section 10 pass; Oreo and the group decide.

## 12. Left to the builder

Component boundaries inside a page, file names below the folders of 5.2, the exact token values (taken from the
mockup's CSS), test file layout, the log view's virtualisation method, and how fixtures are recorded.
