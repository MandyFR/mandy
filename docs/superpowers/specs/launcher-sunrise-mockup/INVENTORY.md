# Mockup inventory: `sunrise-v10.html`

> The mockup page (`sunrise-v10.html`, with its media), the plan, the parity ledger and the copy sheet were kept out of the repository at review. They stay readable at commit `d8301f5fb`: https://clearfieldswimming.com/leonida/mandy/src/commit/d8301f5fb/docs/superpowers

Source: `docs/superpowers/specs/launcher-sunrise-mockup/sunrise-v10.html` (1,427 lines, 143,258 bytes; commit 9e7bf02f3). Read-only inventory, 2026-12-10. Values are copied from the file. Conventions: in French cells `⍽` = U+00A0 (no-break space, `NB` in the file), `‿` = U+202F (narrow no-break space, `NN`); `=` = French identical to English; `{x}` = value filled at run time. "Built" = part of the default look the spec keeps (5.1); "variant" = only reachable through the mockup panel.

## 1. Design tokens

### 1.1 Custom properties

| property | value | where / use |
|---|---|---|
| `--ease-out` | `cubic-bezier(0.23, 1, 0.32, 1)` | `:root`; most UI transitions |
| `--ease-io` | `cubic-bezier(0.77, 0, 0.175, 1)` | `:root`; ring highlight `run` |
| `--s` | `1` | `:root`; mockup frame scale (set by `fit()`), mockup only |
| `--fg` | `#fbf8f4` | `.win`; main text |
| `--mute` | `rgba(251,248,244,.70)` | secondary text |
| `--sub` | `rgba(251,248,244,.46)` | tertiary text, idle dot, section heads |
| `--line` | `rgba(255,255,255,.10)` | hairlines, inset borders |
| `--panel` | `rgba(11, 8, 14, .80)` | `.panel` background (+ `backdrop-filter: blur(12px)`) |
| `--ok` | `#9fe0b5` | ready dot, OK checks, game log source |
| `--warn` | `#ffa77a` | warnings, tab badge bg, error log lines, diag badge |
| `--bad` | `#ff8e8e` | crash notice icon, armed button |
| `--info` | `rgba(251,248,244,.55)` | info/rec check icon |
| `--pink` | `#f9488c` | busy dot, modified-row dot, keycap capture, `.pre .st` dot |
| `--stops` | `#0a6ed7 0%, #3667d2 9%, #615fcc 18%, #8b54ca 27%, #b046c6 36%, #cc3cbc 45%, #e236aa 55%, #ef3d9b 64%, #f9488c 73%, #fa5776 82%, #fc675d 91%, #fc724f 100%` | theme gradient stops (Sunset) |
| `--grad` | `linear-gradient(100deg, var(--stops))` | PLAY fill, tab underline, progress bars |
| `--cream` | `#f1ece6` | primary button, selected segment knob, switch on, active step |
| `--ink` | `#17131a` | text on cream |
| `--p` | `0` (set 0..1 by JS) | `.play`; compile progress for the fill clip |
| `--v` | `50%` default (set by JS) | range input filled part |
| `--lrx --lry --lgx --lgy --lsx --lsy --lgo` | set by `logoTilt()` | Tilt logo variant only |

### 1.2 Themes (Settings > Game & Paths > Appearance > Theme)

Selected by attribute `data-theme` on `.win` (absent = `sunset`); the swatch click sets it and calls `themeStops()`, which rewrites the 7 `<stop>` of the PLAY outline gradient `#pg` (SVG, `gradientUnits="userSpaceOnUse" x1="0" y1="8" x2="320" y2="68"`, offsets 0, .18, .36, .55, .73, .9, 1). Only `--stops` (hence `--grad`) changes with the theme.

| theme (FR) | `--stops` | `#pg` stops (themeStops) | swatch `background` |
|---|---|---|---|
| sunset (Couchant) | as in 1.1 | `#0a6ed7, #615fcc, #b046c6, #e236aa, #f9488c, #fc675d, #fc724f` | `linear-gradient(100deg,#0a6ed7,#b046c6,#f9488c,#fc724f)` |
| ember (Braise) | `#c2341f 0%, #e2552b 30%, #f47b3a 60%, #fbb15b 100%` | `#c2341f, #d9442a, #e2552b, #ec6a33, #f47b3a, #f89a4b, #fbb15b` | `linear-gradient(100deg,#c2341f,#f47b3a,#fbb15b)` |
| ocean (Océan) | `#0a6ed7 0%, #1f8fd8 35%, #22b5c9 70%, #5fe0c0 100%` | `#0a6ed7, #1580d8, #1f8fd8, #21a3d0, #22b5c9, #3fcbc4, #5fe0c0` | `linear-gradient(100deg,#0a6ed7,#22b5c9,#5fe0c0)` |
| mono (Mono) | `#8d8a93 0%, #d9d5dc 50%, #8d8a93 100%` | `#8d8a93, #b3b0b8, #d9d5dc, #eeeaf0, #d9d5dc, #b3b0b8, #8d8a93` | `linear-gradient(100deg,#8d8a93,#d9d5dc,#8d8a93)` |

Not themed (stay Sunset colours in every theme): `--pink`, the logo SVG's own gradient, the glow layer gradients (1.7), PLAY hover shadow `rgba(226,54,170,.32)`, intro glow, swatch ring `0 0 0 2px #0c0a0e, 0 0 0 3.5px var(--cream)`.

### 1.3 Fixed colours outside the tokens
- `.win` `#000`; intro `#0b0809`; mockup page `#0c0a0e` / text `#f4f1ec` (page only).
- Shade on PLAY: `linear-gradient(180deg, rgba(8,6,9,.55) 0%, rgba(8,6,9,0) 16%), linear-gradient(0deg, rgba(8,6,9,.82) 0%, rgba(8,6,9,.32) 30%, rgba(8,6,9,0) 50%), linear-gradient(90deg, rgba(8,6,9,.4) 0%, rgba(8,6,9,0) 44%)`; other pages: `linear-gradient(180deg, rgba(8,6,9,.62), rgba(8,6,9,.38) 30%, rgba(8,6,9,.66))`.
- Surfaces: notice `rgba(20, 10, 12, .82)` + inset `rgba(255,142,142,.28)`; update card `rgba(14,11,17,.97)`; menu `rgba(18,15,21,.98)`; drawer `rgba(12,10,15,.97)`; veil `rgba(6,4,6,.4)`; PLAY core `rgba(12, 9, 15, .34)` + `backdrop-filter: blur(10px) saturate(1.1)`.
- Window close hover `#c42b1c`; tab badge text `#2a1305`; settings nav count bg `rgba(249,72,140,.2)` text `#ffc2d8`; keycap capture text `#ffc2d8`; console `sys` source `#b9a9ff`; log text `rgba(251,248,244,.82)`; focus ring `2px solid rgba(255,255,255,.5)`, offset `2px`.
- Shadows: window `0 0 0 1px rgba(255,255,255,.07), 0 40px 100px -30px rgba(0,0,0,.85)`; panel `inset 0 0 0 1px var(--line), 0 24px 60px -24px rgba(0,0,0,.7)`; menu `inset 0 0 0 1px var(--line), 0 20px 50px -12px rgba(0,0,0,.8)`; update card `inset 0 0 0 1px var(--line), 0 30px 70px -20px rgba(0,0,0,.8)`; drawer `-30px 0 80px -20px rgba(0,0,0,.7), inset 1px 0 0 var(--line)`.

### 1.4 Fonts
- Loaded from Google Fonts (network): `https://fonts.googleapis.com/css2?family=Archivo:wdth,wght@62..125,400..900&family=JetBrains+Mono:wght@400;500&display=swap`.
- Base: `font: 14px/1.45 "Archivo", system-ui, sans-serif`. Mono: `"JetBrains Mono", ui-monospace, monospace`.
- Weights used: 500, 600, 650, 700, 750, 800. Widths (`font-stretch`): 100%, 112%, 125% (needs Archivo's `wdth` axis).

### 1.5 Type scale

| role | selector | size / line-height | weight | stretch | tracking | case |
|---|---|---|---|---|---|---|
| PLAY headline | `h2` | 60px / .95 (JS `fitH()` shrinks to `60*max/w*.97`) | 800 | 125% | -.012em | upper |
| page headline | `.pg h2` | 44px | 800 | 125% | -.012em | upper |
| drawer title | `.drawer h3` | 24px | 800 | 125% | -.01em | upper |
| PLAY label | `.play .t` | 20px (prep/start: 15px) | 800 | 125% | .3em (.2em) | upper text |
| tabs | `.tabs button` | 12px | 650 | 112% | .14em | upper |
| section heads | `.sec h3`, `.side h3` | 11px | 650 | 112% | .14em | upper |
| compile steps | `.steps` | 11.5px | 650 | | .1em | upper |
| diag badge | `.diag` | 11px | 650 | | .08em | upper |
| update card title | `.updcard b` | 15px | 750 | | | |
| notice title / first-run title | `.notice b` / `.firstrun .tt` | 14px | 700 / 650 | | | |
| row label, check title, settings nav | `.row .l b`, `.chk .tt`, `.snav button` | 13.5px | 650 / 650 / 600 | | | |
| head summary | `.head .sum` | 13.5px | | | | |
| button | `.btn` (`.small`) | 13px (12px) | 700 | | .01em | |
| controls, chip, notice text, callout | `.opts i`, `.sel`, `.num`, `.menu button`, `.pills button`, `.chip` | 12.5px | 600 (chip, sel, pills) | | | |
| hints, details, `.pre`, version | `.row .l span`, `.chk .dd`, `.pre`, `.ver` | 12px | | | | |
| small | num unit, theme names / pill counts / badges, flags, step numbers | 11.5px / 11px / 10.5px | | | | |
| mono | `.log` / `.txt` / `.path code` | 12px/1.65 / 12.5px/34px / 12px | 400 / 500 / 500 | | | |
| console source | `.lr .src` | 10px/19px Archivo | 650 | | .1em | upper |

`font-variant-numeric: tabular-nums` on: chip, `.under`, `.head .sum`, `.chk .dd`, `.pc dd`, range output, number inputs, pill counts, `.pct`.

### 1.6 Spacing, sizes, radii
- Page frame: side margins 50px; page head `top: 86px`; content `top: 196px; bottom: 34px` (checks, side, snav, spanel); console toolbar `top: 186px`, log `top: 234px`.
- PLAY: `.copy` left 50 bottom 56 width 560 (480 in first run); `.cta` right 50 bottom 50 width 320 gap 12; `.notice` right 50 top 78 width 470; `.firstrun` right 50 bottom 50 width 420 padding 20.
- PC SETUP: checks width 616; side width 262 gap 12, card padding 16. SETTINGS: nav width 200; panel left 270 right 50, padding `4px 24px 20px`. Drawer width 392, padding `70px 28px 28px`. Update card top 52 right 150 width 330 padding 18.
- Sizes: top bar 58; PLAY 320 × 76; `.btn` 36 (`.small` 28), padding `0 15px` (`0 11px`); `.sel` 30 high, min-width 150; `.num` 30 (input 92 wide); `.txt` 34; search 220 × 36; switch 40 × 22 (knob 16, travel 18px); keycap min 34 × 28; add-key 28 × 28; settings row min-height 50 (drawer 52), keybind row 48; window buttons 46 × 34; range 170 × 4, thumb 16.
- Radii: 12 window; 10 panel, notice, update card; 9 tab badge; 8 callout, fold, drawer MFG card, menu; 7 pill group; 6 segmented group, select, number, text, search, settings nav item, swatch; 5 button, keycap, pill, menu item, diag badge; 4 segmented knob, bars, flags; 11 switch; 13 update pill; 50% dots.

### 1.7 Motion

Named curves: `--ease-out` (= JS `O`), `--ease-io` (= JS `E`), plus `cubic-bezier(.37,0,.63,1)` (glow swell), `cubic-bezier(.22,.61,.36,1)` (wave grow), `cubic-bezier(.4,0,.2,1)` (dolly out), `cubic-bezier(.2,.8,.2,1)` (tilt).

| keyframes | used by | duration · easing · iteration | animates | built? |
|---|---|---|---|---|
| `lgSwell` | `.fx .g-soft` | 1.7s · `cubic-bezier(.37,0,.63,1)` · infinite alternate | opacity .48→.76, transform scale(1)→scale(1.025) | yes (Glow) |
| `lgEdge` | `.fx .g-tight` | 1.7s · `cubic-bezier(.37,0,.63,1)` · infinite alternate | opacity .32→.56 | yes |
| `lgWaveGrow` | `.fx .g-wave` | 3.4s · `cubic-bezier(.22,.61,.36,1)` · infinite | transform scale(1.005)→scale(1.11) | yes |
| `lgWaveFade` | `.fx .g-wave` | 3.4s · `cubic-bezier(.37,0,.63,1)` · infinite | opacity 0 → .24 (32%) → 0 | yes |
| `run` | `.play .ring .run` (ready, enabled, not `.still`) | 8s · `var(--ease-io)` · infinite, delay 2s | stroke-dashoffset 100→0 (dasharray 7 93), opacity | yes |
| `blink` | `.tabs .live` 1.4s; busy `.chip .dot` 1.1s; `.kc.cap` 1.1s | ease-in-out · infinite | opacity → .35 at 50% | yes |
| `breathe` | `.play .fill` in start | 1.2s · ease-in-out · infinite | opacity .55 → .3 | yes |
| `lin` | new console line `.lr.new` | 420ms · `var(--ease-out)` · once | opacity, translateY(4px) | yes |
| `vtOut` / `vtIn` | VT shade (420ms ease); halo/sheen/lfx/lglare (old 160ms ease, new 520ms ease, delay 620ms) | once | opacity | yes |
| `dollyOut` | `::view-transition-old(scene)` | 460ms · `cubic-bezier(.4,0,.2,1)` · both | transform scale(1.16), opacity 0, filter blur(12px) brightness(1.15) | yes |
| `dollyIn` | `::view-transition-new(scene)` | 680ms · `cubic-bezier(.23,1,.32,1)` · delay 90ms | from scale(1.1), opacity 0, blur(14px) | yes |
| `pageOut` | `::view-transition-old(page)` | 180ms · ease-in · both | opacity 0, translateY(-6px), blur(3px) | yes |
| `pageIn` | `::view-transition-new(page)` | 480ms · `cubic-bezier(.23,1,.32,1)` · delay 240ms | from opacity 0, translateY(12px), blur(4px) | yes |

Variant-only keyframes (not built): `lgOn` (Neon `.n-wide`/`.n-tight`, 1.5s linear 1 both, opacity flicker) · `lgHum` (Neon, 2.7s ease-in-out, delay 1.5s, infinite, opacity) · `lgBody` (Neon `.mark`, 1.5s linear 1 both, filter) · `lgOrbit` (Sun `.b-back`, `.b-rim` reverse, 11s ease-in-out infinite, transform) · `lgSun` (Sun `.sun`, 11s ease-in-out infinite, transform + opacity) · `lgIdle` (Tilt, 7s ease-in-out infinite, transform) · `halo` (v6, 7s ease-in-out infinite, opacity + transform) · `sheen` (v6, 8s `cubic-bezier(.77,0,.175,1)` infinite, delay 1.6s, background-position).

Glow layers (built): each `.gw > i` is masked by `files/mandy-logo-full.svg` (`center / contain no-repeat`) and filled with a gradient; the `.gw` carries a static blur. `g-wave`: `blur(14px)`, `linear-gradient(180deg, #6aa0ff, #ff5fa2 52%, #ff9a55)`; `g-soft`: `blur(22px)`, `linear-gradient(180deg, #4f86ff, #f9488c 52%, #ff8a4a)`, `scale(1.07)`; `g-tight`: `blur(6px)`, `linear-gradient(180deg, #8cc0ff, #ff7ab8 52%, #ffb070)`, `scale(1.015)`. `will-change: opacity, transform` (g-tight: opacity). Shown only when `data-page="play"` and not `.introing` (and during `.uiin`). Pause: `.win.still` sets `animation-play-state: paused` on halo, sheen, `.fx *`, glare, `.mark`; `gate()` sets `.still` unless (motion allowed, document visible, page PLAY, run ≠ play). `@media (prefers-reduced-motion: reduce)` sets `animation: none` on ring run, chip dot, tabs live, `.kc.cap`, halo, sheen, `.fx *`, glare, `.mark`.

Transitions: tab underline transform 420ms `--ease-out`, tab colour 180ms, live dot opacity 300ms · segmented knob transform + width 380ms `--ease-out` · switch bg 200ms, knob transform 260ms `--ease-out` · PLAY transform 170ms `--ease-out` (`:active` scale(.975)), filter 320ms, opacity 300ms; fill clip-path 460ms `--ease-out` (prep: 120ms linear); arrow 260ms `--ease-out` (hover translateX(5px)) · `.btn` bg/colour/shadow 160ms, transform 140ms `--ease-out` (`:active` scale(.97)) · drawer transform 460ms `--ease-out` (from translateX(105%)), veil 300ms · menu opacity 160ms, transform 220ms `--ease-out` (from translateY(-4px) scale(.98)) · update card opacity 200ms, transform 300ms (from translateY(-6px) scale(.98)) · fold rows `grid-template-rows` 380ms `--ease-out`, chevron 300ms · jump button 200/300ms · video filter 900ms ease · steps colour 240ms · chip dot colour 300ms · `(Not)` word opacity 400ms. JS (Web Animations): headline words rise translateY(110%)→none 860ms, delay 60 + i×80ms, `cubic-bezier(.23,1,.32,1)` · `(Not)` collapse (max-width→0, opacity→0, margin-right→-.28em, translateY(-30%)) 820ms `cubic-bezier(.77,0,.175,1)` · `soft()` text swap out 140ms (opacity 0, translateY(-4px)), in 420ms from translateY(6px) · settings sections 380ms, delay min(i,6)×45ms, from translateY(8px) · PC SETUP rows 420ms, delay 300 + i×35ms, from translateX(-8px) · Check again: checks opacity .4→1 500ms · Saved: opacity .3→1 500ms ease-out.

## 2. Layout

### 2.1 Window and layers
- Window 1040 × 700, radius 12, `overflow: hidden`, `isolation: isolate`. The mockup scales it with `--s` (mockup only).
- Stack: `.world` (`#scene`: `video#bgv` + three `.still-img`; `.shade`) → `.page` z5 → `header.top` z6 → `#veil` z7 → `#drawer` z8 → `#updCard` z9 → `#intro` z20 (`.world` z21, top/page z22 during `.uiin`) → `#menu` z30.
- Background per page: PLAY video (`object-position: 58% 50%`); PC SETUP `nb-everglades.jpg`; SETTINGS `nb-causeway.jpg`; CONSOLE `nb-night-avenue.jpg` with `filter: brightness(.55) saturate(.8)`; stills `transform: scale(1.04)`.
- State attributes on `.win`: `data-run` (ready|prep|start|play), `data-page`, `data-shape`, `data-upd`, `data-logo`, `data-chip`, `data-theme`; classes `err`, `fr`, `diag-on`, `still`, `introing`, `uiin`, `lidle`, `nomo`.

### 2.2 Top bar (`header.top`, 58px, padding-left 22px)
Left to right: logo `img.mark` (absolute) with glow layers `.mfx.fx` behind it; `nav.tabs#tabs`: Play, PC Setup + badge `.n#setupN` (count of checks to fix, `2`), Settings, Console + `.live` dot (blinks while run is prep/start/play), underline `#ul` (2px, bottom 12px, `--grad`, `translateX(offsetLeft+14) scaleX(w/10)`); `.right` (gap 14): `.diag` "Diagnostic mode" (only with `.diag-on`), `.chip` (dot + `#chip` text), `.ver` "v1.9.0", `button.upd#updPill` "Update 1.9.1" (replaces `.ver` when `data-upd` ≠ none), `.wc` window buttons minimise / maximise / close (`<i>` with SVG, no handlers, no drag region). Chip dot: `data-chip=""` green `--ok`; `busy` `--pink` + blink 1.1s; `warn` `--warn`; `idle` `--sub`.

### 2.3 Logo morph PLAY ⇄ bar (View Transitions API)
- One element: `img.mark` (`files/mandy-logo-full.svg`, `object-fit: contain`, `view-transition-name: logo`). In the bar: `left: 22px; top: 10px; width: 54px; height: 38px`. On PLAY: `left: 40px; top: 234px; width: 330px; height: 232px; filter: drop-shadow(0 12px 40px rgba(10,4,8,.5))`. Tabs: `margin-left: 78px` off PLAY, `0` on PLAY (`view-transition-name: tabs`).
- `goPage(page)` → `document.startViewTransition(go)` when supported, motion allowed and not instant; else `go()`. `go()` = `showPage()` + `gate()` + page work (headline rise for page h2, `showSet`, `renderChecks` + row stagger, `renderLog(true)`, `fitH`). Refused during the intro.
- VT names: `scene`, `shade`, `topbar`, `logo`, `tabs`, `page`, `halo`, `sheen`, `lfx`, `lglare`. `::view-transition-group(logo)` and `(tabs)`: 760ms `cubic-bezier(.77,0,.175,1)` (logo `z-index: 50`; old/new logo images 760ms, `height: 100%`). Groups `scene`, `page`, `topbar`, `shade`: `animation: none` (scene and shade clipped to radius 12). Old `topbar` hidden, new `topbar` not animated. Scene and page use the dolly/page keyframes of 1.7.

### 2.4 Intro (on start; skipped under reduced motion; pointerdown on the window skips it)

| t (ms) | element | what happens |
|---|---|---|
| 0 | `.win.introing` | `#intro` overlay shown; `.world` masked by `url(files/mandy-logo.svg) center / 360px`; `.top`, `.page` opacity 0 |
| 0–2200 | `.intro .glow` (`radial-gradient(circle at 50% 56%, rgba(249,72,140,.42), rgba(139,84,202,.2) 32%, rgba(10,110,215,.06) 48%, transparent 62%)`) | opacity 0 → 1 (30%) → .6, linear |
| 0–1300 | `.intro .logo` (`img` `mandy-logo.svg`, 360 × 360, centred) | opacity 0, scale(.9), blur(6px) → 1, scale(1), blur(0) at 35%, hold to 60% → opacity 0, scale(1.06); `cubic-bezier(.23,1,.32,1)` |
| 0–2300 | `.world` mask-size | 360px held to 28% → 9000px; `cubic-bezier(.77,0,.175,1)`; when done → `endIntro()` |
| 0–2400 | `#scene` | scale(1.45) held to 27% → scale(1); `cubic-bezier(.23,1,.32,1)` |
| 1350 | `.uiin` | top bar and PLAY page opacity 1 (z22); glow `.mfx.fx` shown |
| 1350–1950 | `.top` | opacity 0, translateY(-14px) → none, 600ms, `cubic-bezier(.23,1,.32,1)` |
| 1350+ | headline | word rise (860ms, delay 60 + i×80) |
| 1470–2120 | `.cta` (or `.firstrun`) | opacity 0, translateY(18px) → none, 650ms, delay 120 |
| 2300 | `endIntro()` | classes removed, mask and scene transform cleared, underline placed |

## 3. Pages

### 3.1 PLAY (`section.page[data-for="play"]`)

| block | shows | controls | ids / classes |
|---|---|---|---|
| background | looping video, poster first; paused + dimmed while playing | – | `video#bgv.bgv` (muted loop playsinline preload=auto), `.shade` |
| logo | big logo at 40,234 (330 × 232) with Glow pulse | – | `img.mark`, `.mfx.fx > .gw.g-wave/.g-soft/.g-tight > i` |
| crash notice | top right, only when `.win.err` | "Open the console" (`data-go="console"`), "Export logs" (no handler), dismiss ✕ | `#notice`, `.ic`, `#noticeX` |
| headline | state word(s), words wrapped `.w > span`; a word starting with `(` gets `.w.not` (outlined: `color: transparent; -webkit-text-stroke: 1.4px var(--fg)`) | – | `.copy > h2#h` |
| status line | `.pre`: pink-dot reason + link, or compile steps `.steps` | "Compile only" (`data-prep`) | `#pre` |
| PLAY button | glass core, gradient fill (hover wipe / progress), outline ring + travelling highlight, label + arrow | click: play / compile+play / cancel / stop | `button#play.play`, `#pcore`, `#pfill > .fill`, `svg.ring` (`#pg`, `#pedge`, `#prun` pathLength 100), `#t`, `#arrow` |
| under line | quick-settings summary, progress count, session time | "Change" / "Settings for next start" (`data-open`), "Cancel" (`#cancel`) | `#under` |
| first-run panel | replaces CTA when `.win.fr`; 2 numbered steps | "Choose folder"/"Change" (`#frPick`), "Continue" (`#frDone`, disabled until step 2 ok) | `#firstrun`, `#fr1`/`#fr1d`, `#fr2`/`#fr2d` |
| quick settings drawer | right drawer over a veil (3.5) | rows, MFG switch, "All settings", close | `#drawer`, `#veil`, `#quick` |

PLAY shape "Cut" (built): `shapePath('cut', i)`, `c = 16 - i*(2-√2)`: path `M x0+c,y0 H x1 V y1-c L x1-c,y1 H x0 V y0+c Z` (top-left and bottom-right corners cut by 16px). Ring outline = inset .75 (`stroke-width: 1.5`, `stroke: url(#pg)`), core `clip-path` inset 1.5, fill `clip-path` inset 0; paths are px for 320 × 76. Label padding `0 30px 0 34px`. Hover in ready: fill `clip-path: inset(0 0 0 0)` + `drop-shadow(0 12px 26px rgba(226,54,170,.32))`. Prep: fill `clip-path: inset(0 calc((1 - var(--p)) * 100%) 0 0)`. Disabled: opacity .45.

### 3.2 PC SETUP (`section.page.pg[data-for="setup"]`)

| block | shows | controls | ids |
|---|---|---|---|
| head | h2 "PC Setup", summary `{ok} of {n} OK · {bad} to fix` / `All {n} OK` (green) | "Check again" (only flashes), "Fix all (2)" / "Nothing to fix" (disabled) | `#setupSum`, `#recheck`, `#fixAll` |
| checks | 10 rows `.chk.{ok\|warn\|rec\|busy}`: icon, title, detail (`b`, `em` for the requirement), right side | per-row fix / compile buttons | `#checks` (`.panel.checks.scroll`), `data-fix`, `data-prep` |
| This PC card | `dl.pc`: Card RTX 3060 · Video memory 12 GB · Driver 581.80 · Preset Series X | – | `#pcDrv` |
| Something wrong? card | 3 full-width ghost buttons | "Copy my PC info ⧉", "Export logs ↓" (no handlers), "Run in diagnostic mode" + switch (toggles `.diag-on`) | `#diagBtn`, `#diagS` |
| Game files card | bar + text + link | "Check all files" (6 s fake scan, progress text) | `#gf`, `#gfBar`, `#gfText`, `#gfGo` |

Check rows (proposed ids `setup.check.<id>.title|detail|fix|fixed`; FR after " / "):

| # | id | title (`.tt`) | state | detail (`.dd`) | right side (`.rt`) |
|---|---|---|---|---|---|
| 1 | `gpu` | Graphics card / Carte graphique | ok ✓ | `RTX 3060 · 12 GB` / `RTX 3060 · 12⍽Go` | OK |
| 2 | `driver` | NVIDIA driver / Pilote NVIDIA | ok | `{driver} · needs 572.16 or newer` / `{driver} · 572.16 ou plus récent requis` | OK |
| 3 | `vram_settings` | Settings for your video memory / Réglages adaptés à votre mémoire vidéo | ok | `Series X, full textures` / `Series X, textures complètes` | OK |
| 4 | `pagefile` | Windows pagefile / Fichier d’échange de Windows | warn ! | `4 GB · needs System managed or 28 GB` / `4⍽Go · géré par Windows ou 28 Go requis`; fixed: `System managed · restart Windows to apply` / `Géré par Windows · redémarrez pour appliquer` | flags Admin, Restart (Admin, Redémarrage) + primary "Set to System managed" / "Laisser Windows gérer" (`data-fix="pagefile"`); fixed: Done / Fait |
| 5 | `nv_cache` | NVIDIA shader cache / Cache de shaders NVIDIA | warn ! | `512 MB · needs 10 GB` / `512⍽Mo · 10⍽Go requis`; fixed: `10 GB` | flag Admin + "Set to 10 GB" / "Passer à 10⍽Go" (`data-fix="heap"`); fixed: Done |
| 6 | `hags` | Hardware-accelerated GPU scheduling / Planification GPU à accélération matérielle | ok | `Turned on` / `Activée` | OK |
| 7 | `shaders` | Shaders / = | ok / rec `i` / busy `↻` | `All 94,112 pipelines compiled` / `Les 94⍽112 pipelines sont compilés` · `Not compiled yet` / `Pas encore compilés` · `New driver, recompile` / `Nouveau pilote, à recompiler` · `Cache cleared` / `Cache vidé` · busy `Translating · {done} / {total}` / `Traduction · …` or `Compiling pipelines · {done} / {total}` / `Compilation des pipelines · …` | OK · "Compile now" / "Compiler" (`data-prep`) · bar `.pbar` 110 × 4 |
| 8 | `game_files` | Game files / Fichiers du jeu | ok | `1,284 of 1,284 files` / `1⍽284 sur 1⍽284 fichiers` | OK |
| 9 | `remappers` | Controller remappers / Remappage de manette | ok | `None running` / `Aucun en cours` | OK |
| 10 | `memory_disk` | Memory and disk / Mémoire et disque | ok | `32 GB · 500 GB free · needs 16 GB and 20 GB free` / `32 Go · 500 Go libres · 16 Go et 20 Go libres requis` | OK |

### 3.3 SETTINGS (`section.page.pg[data-for="settings"]`)

> Not kept from the mockup: the `keys` tab (its mouse section and key groups below, and its `settings.keys.*` texts in
> 5.5). The launcher has four tabs; keys are set in the game's own menu (F1), which keeps them in controls.ini.

| block | shows | controls | ids |
|---|---|---|---|
| head | h2 "Settings", summary "Applies at next start" or `{n} changed from default · applies at next start` | "✓ Saved" (flashes on every change), "Reset tab", search input | `#setSum`, `#saved`, `#resetTab`, `#sfind` |
| nav | 5 tabs, each with a pink count of values changed from default | click switches tab (stagger) | `#snav`, `button[data-s]` = `graphics`, `upscaling`, `keys`, `paths`, `advanced`, `.c` |
| panel | sections `.sec` (h3) of rows `.row` (label `b`, hint `span`, control), callouts, folds | see tables | `#spanel` (`.panel.spanel.scroll`) |

Row behaviour: changed from default → `.row.mod` (6px pink dot after the label); dependency off → `.row.dim` (opacity .42, no pointer events) and the hint is replaced by the "off" text; search filters `.row`/`.kb` of the current tab by text and opens every fold; "Reset tab" deletes the tab's values. Controls: segmented `.opts` (sliding cream knob `.k`), switch `.tog`, select `button.sel` → popover `#menu`, slider `.rng` (input + `output`), number `.num` (input + unit), path `.path` (status dot, mono `code`, "Change"/"Browse", optional "Clear"), button, text `.txt` (mono), theme swatches `.themes`, keycaps `.kc` + add `.kadd` ("+", title "Add a key"; click a keycap → "Press a key…", Esc restores). Clear shader cache is armed: 1st click "Click again to clear" (red, resets after 5 s), 2nd click "Cleared" (disabled) and PLAY goes to the cache-cleared not-ready state. Upscaling callout "Apply" sets upscaler DLSS, mode Quality, FG 2×, generator DLSS, MFG on, Reflex On. Initial values in the mockup: `console` Series X, `resolution` 2560 × 1440, `upscaler` DLSS, `upscaler_mode` Quality, `frame_generation` 2×, `useMfgUnlocker` on (so 6 rows show as changed). Labels are `l`, hints `h`, dimmed text `off` in the data (`DEFS`, `MOUSE`, `KEYGROUPS`, `UNTESTED`); proposed ids: `settings.<tab>.<key>.label|hint|off`, sections `settings.<tab>.section.<slug>`, untested `settings.untested.<key>`. Slider readouts: gamma `0` → "Auto", else `(1.8 + v * .04).toFixed(2)`; motion blur strength `v.toFixed(2) + '×'`; sharpening `toFixed(1)`; 1:1 aim `toFixed(4)`; stick `toFixed(3)`; others raw. Tables below are in the order graphics, upscaling, paths, advanced, keys; the nav order is graphics, upscaling, keys, paths, advanced.

#### tab `graphics`

| key | label EN / FR | hint EN / FR | control: options | default | dimmed when → hint EN / FR |
|---|---|---|---|---|---|
| **§ Display / Affichage** |  | | | | |
| `console` | Graphics preset / Préréglage graphique | Series S needs less video memory / Series S demande moins de mémoire vidéo | segmented: Series S; Series X | Series S |  |
| `resolution` | Resolution / Résolution |  | select: Auto (desktop); 3840 × 2160; 5120 × 1440; 3440 × 1440; 2560 × 1440; 1920 × 1080; 1664 × 936; 1280 × 720 | Auto (desktop) |  |
| `ultrawide` | Ultrawide / Ultra-large |  | switch:  | off |  |
| `frame_rate` | Frame-rate cap / Limite d’images par seconde |  | segmented: Auto; 30; 40; 60 | Auto |  |
| **§ Image / =** |  | | | | |
| `texture_detail` | Texture detail / Détail des textures | Lower saves video memory on 8 GB cards / Plus bas, il économise la mémoire des cartes de 8⍽Go | segmented: Full; −1 level; −2 levels | Full |  |
| `gamma` | Gamma / = | Auto matches the console (2.40) / Auto reprend la valeur de la console (2,40) | slider: 0..30 step 1 (shown: Auto at default) | 0 |  |
| **§ Post-processing / Post-traitement** |  | | | | |
| `motion_blur` | Motion blur / Flou de mouvement |  | segmented: Auto; Off; On | Auto |  |
| `motion_blur_limit` | Motion blur limit / Limite du flou de mouvement |  | slider: 4..32 step 1 | 16 | `motion_blur === 'Off'` → Only when motion blur is on / Seulement avec le flou de mouvement |
| `motion_blur_scale` | Motion blur strength / Intensité du flou de mouvement |  | slider: 0.25..2 step 0.25 (shown: 1.00× at default) | 1 | `motion_blur === 'Off'` → Only when motion blur is on / Seulement avec le flou de mouvement |

#### tab `upscaling`

| key | label EN / FR | hint EN / FR | control: options | default | dimmed when → hint EN / FR |
|---|---|---|---|---|---|
| **§ Upscaling / =** | callout (first part bold): "Best setup for your RTX 3060: DLSS Quality with DLSS frame generation 2×." / "Meilleur réglage pour votre RTX 3060⍽: DLSS Qualité avec la génération d’images DLSS 2×." + primary button "Apply" / "Appliquer" (`data-apply`) | | | | |
| `upscaler` | Upscaler / = | DLSS on NVIDIA RTX cards, FSR on every card / DLSS sur les cartes NVIDIA RTX, FSR sur toutes les cartes | segmented: Auto; Off; DLSS; FSR | Auto |  |
| `upscaler_mode` | Mode / = |  | select: Auto (Performance); Native; Ultra quality; Quality; Balanced; Performance; Ultra performance | Auto (Performance) | `upscaler === 'Off'` → Only when an upscaler is on / Seulement avec un upscaler |
| `upscaler_sharpening` | Sharpening / Netteté |  | slider: 0..1 step 0.1 (shown: 0.2 at default) | 0.2 | `upscaler === 'Off'` → Only when an upscaler is on / Seulement avec un upscaler |
| `dlssPreset` | DLSS render preset / Preset de rendu DLSS |  | select: Default (K); M; L; K; J; E; D; C; B; A | Default (K) | `['Off', 'FSR'].includes(upscaler)` → Only with DLSS / Seulement avec DLSS |
| `dlssInt8` | DLSS INT8 acceleration / Accélération INT8 du DLSS | RTX 20 and 30 series / Séries RTX 20 et 30 | select: Off (FP16); Auto · precision; Auto · performance; Preset M · precision; Preset M · performance; Preset L · precision; Preset L · performance | Off (FP16) | `['Off', 'FSR'].includes(upscaler)` → Only with DLSS / Seulement avec DLSS |
| **§ Frame generation / Génération d’images** |  | | | | |
| `frame_generation` | Frame generation / Génération d’images | Extra frames between rendered ones / Images générées entre les images rendues | segmented: Off; 2×; 3×; 4× | Off |  |
| `frame_generator` | Generator / Générateur | DLSS looks best, FSR works on every card / DLSS donne la meilleure image, FSR marche sur toutes les cartes | segmented: Auto; DLSS; FSR | Auto | `frame_generation === 'Off'` → Turn on frame generation to choose / Activez la génération d’images pour choisir |
| `useMfgUnlocker` | MFG Unlocker / = | DLSS frame generation on RTX 20 and 30 / Génération d’images DLSS sur RTX 20 et 30 | switch:  | off | `frame_generation === 'Off' \|\| frame_generator === 'FSR'` → Only with DLSS frame generation / Seulement avec la génération d’images DLSS |
| `reflex` | NVIDIA Reflex / = | Less input delay, most useful with frame generation / Moins de latence, surtout utile avec la génération d’images | segmented: Auto; Off; On; Boost | On |  |

#### tab `paths`

| key | label EN / FR | hint EN / FR | control: options | default | dimmed when → hint EN / FR |
|---|---|---|---|---|---|
| **§ Language / Langue** |  | | | | |
| `language` | Language / Langue |  | select: Auto (English); English; Français; Español; Português; Deutsch | Auto (English) |  |
| `skipIntro` | Skip intro movies / Passer les vidéos d’intro |  | switch:  | on |  |
| **§ Appearance / Apparence** |  | | | | |
| `uiSize` | Interface size / Taille de l’interface |  | segmented: Auto; 90%; 100%; 115%; 130% | Auto |  |
| `theme` | Theme / Thème | Colours of the PLAY button and highlights / Couleurs du bouton JOUER et des accents | theme swatches: Sunset · Ember · Ocean · Mono | sunset |  |
| **§ Folders / Dossiers** |  | | | | |
| `gameDir` | Game folder / Dossier du jeu |  | path: Browse/Change | D:\Games\Leonida |  |
| `coreDir` | Mandy core / Cœur de Mandy | leonida.exe / = | path: Browse/Change | D:\Games\Leonida\mandy\leonida.exe |  |
| `dataDir` | Data folder / Dossier des données |  | path: Browse/Change | D:\Games\Leonida\mandy\data |  |
| `cacheDir` | Shader cache folder / Dossier du cache de shaders |  | path: Browse/Change | D:\Games\Leonida\mandy\pipeline_cache.d |  |
| `bindings` (not kept, see 3.3) | Mouse and keyboard bindings / Touches clavier et souris | Optional / Facultatif | path: Browse/Change + Clear | (empty) |  |
| **§ Driver and cache / Pilote et cache** |  | | | | |
| `nvProfile` | NVIDIA driver profile / Profil du pilote NVIDIA | Shader cache size and threading for the game / Taille du cache de shaders et threads pour le jeu | button: "Apply" | (empty) |  |
| `clearCache` | Clear shader cache / Vider le cache de shaders | The shaders are compiled again at the next start / Les shaders seront recompilés au prochain lancement | button: "Clear" (arm: click twice) | (empty) |  |

#### tab `advanced`

| key | label EN / FR | hint EN / FR | control: options | default | dimmed when → hint EN / FR |
|---|---|---|---|---|---|
| **§ Engine and performance / Moteur et performances** |  | | | | |
| `rt` | Ray tracing / = |  | segmented: Hardware; Off | Hardware |  |
| `lazy` | Lazy pipeline compilation / Compilation des pipelines à la demande | Compiles pipelines during play instead of before / Compile les pipelines pendant le jeu plutôt qu’avant | switch:  | off |  |
| `workers` | Subrender workers / Threads de sous-rendu |  | select: 1; 2; 3; 4; 5; 6; 7; 8; 9; 10; 11; 12; 13; 14; 15; 16 | 8 |  |
| `taa` | Temporal anti-aliasing / Anticrénelage temporel |  | segmented: Auto; Off; 1; 2 | Auto |  |
| `sync_interval` | V-Sync interval / Intervalle V-Sync | Screen refreshes per frame when there is no frame-rate cap: 1 = 60 fps at 60 Hz, 2 = 30 fps / Rafraîchissements d’écran par image, sans limite d’images par seconde⍽: 1 = 60⍽i/s à 60⍽Hz, 2 = 30⍽i/s | segmented: 1; 2; 3; 4 | 1 |  |
| `renderScale` | Render scale / Échelle de rendu |  | select: 1/1; 29/30; 14/15; 9/10; 5/6; 4/5; 3/4; 2/3 | 1/1 |  |
| `mipBias` | Texture mip bias / Biais des mips de texture |  | number: unit "levels", placeholder "0" | (empty) |  |
| `streamBudget` | Stream budget / Budget de streaming |  | number: unit "MB", placeholder "Auto" | (empty) |  |
| `vramBudget` | Video memory budget / Budget de mémoire vidéo |  | number: unit "MB", placeholder "Auto" | (empty) |  |
| `dsCache` | DirectStorage cache cap / Taille max. du cache DirectStorage |  | number: unit "GB", placeholder "256" | (empty) |  |
| **§ Editions and overrides / Éditions et remplacements** |  | | | | |
| `ultimate` | Ultimate Edition / = |  | switch:  | off |  |
| `vicecity` | Vice City Pack / = |  | switch:  | off |  |
| `mfgDll` | Custom MFG Unlocker DLL / DLL MFG Unlocker personnalisée |  | path: Browse/Change + Clear | (empty) |  |
| `replDir` | Shader replacements folder / Dossier des shaders de remplacement |  | path: Browse/Change + Clear | (empty) |  |
| **§ Launch options / Options de lancement** |  | | | | |
| `raw` | Options passed to the game / Options transmises au jeu | NAME=value, separated by semicolons. Names start with LEONIDA_. / NOM=valeur, séparés par des points-virgules. Les noms commencent par LEONIDA_. | text: placeholder "LEONIDA_NAME=value; …" | (empty) |  |

#### tab `keys` (not kept): section "Mouse, aim and sprint" / "Souris, visée et sprint" (MOUSE)

| key | label EN / FR | hint EN / FR | control: options | default | dimmed when → hint EN / FR |
|---|---|---|---|---|---|
| `aim11` | Native 1:1 mouse aim / Visée souris native 1:1 |  | switch:  | on |  |
| `aimSens` | 1:1 aim sensitivity / Sensibilité de visée 1:1 |  | slider: 0.0005..0.004 step 0.0001 (shown: 0.0015 at default) | 0.0015 | `!aim11` → Only with native 1:1 mouse aim / Seulement avec la visée souris native 1:1 |
| `stickSens` | Stick look sensitivity / Sensibilité du stick de caméra |  | slider: 0.05..0.3 step 0.005 (shown: 0.135 at default) | 0.135 |  |
| `invertY` | Invert Y axis / Inverser l’axe Y |  | switch:  | off |  |
| `menuCursor` | Mouse cursor in menus and map / Curseur de souris dans les menus et la carte |  | switch:  | on |  |
| `prompts` | On-screen button prompts / Indications de boutons à l’écran |  | segmented: Auto; Keyboard; Xbox; PlayStation | Auto |  |
| `pcActions` | Native PC actions / Actions PC natives | Headlights, quick throw, shoulder swap on their own keys / Phares, lancer rapide et changement d’épaule sur leurs propres touches | switch:  | on |  |
| `wheel` | Scroll wheel switches weapon / La molette change d’arme |  | switch:  | on |  |
| `seat` | Keyboard driving and flying per seat / Conduite et pilotage au clavier selon la place |  | switch:  | on |  |
| `autoCenter` | Vehicle camera re-centres / Recentrage de la caméra du véhicule |  | segmented: After 1.5 s; Off; Game default | After 1.5 s |  |
| `sprint` | Sprint / = |  | segmented: Tap; Hold; Click stick; Hold stick | Tap |  |

#### tab `keys` (not kept): key groups (KEYGROUPS; each action = keycaps + "+" add key; one row per group, actions separated by " · ")

| group EN / FR | actions: EN → FR `default keys` |
|---|---|
| Native PC actions / Actions PC natives | Headlights → Phares `H` · Quick throw / detonate → Lancer rapide / faire exploser `G` · Swap camera shoulder → Changer d’épaule `X` · Dive underwater → Plonger `Ctrl` · Drive-by aim → Visée depuis un véhicule `Right mouse` · Focus / special ability → Concentration / capacité spéciale `Caps Lock` `Mouse 4` |
| Vehicles and aircraft / Véhicules et aéronefs | Handbrake → Frein à main `Space` · Aircraft yaw left → Lacet à gauche (aéronef) `Q` · Aircraft yaw right → Lacet à droite (aéronef) `E` |
| Movement and sprint / Déplacement et sprint | Forward / accelerate → Avancer / accélérer `W` · Backward / brake → Reculer / freiner `S` · Left / steer left → Gauche / tourner à gauche `A` · Right / steer right → Droite / tourner à droite `D` · Auto-sprint (optional) → Sprint automatique (facultatif) (no key) |
| Combat and actions / Combat et actions | Fire / attack → Tirer / attaquer `Left mouse` · Aim → Viser `Right mouse` · Run / sprint / confirm → Courir / sprinter / valider `Shift` `Enter` · Reload / cancel / melee → Recharger / annuler / corps à corps `R` · Jump / climb → Sauter / grimper `Space` · Enter / exit vehicle → Monter / descendre du véhicule `F` · Weapon wheel → Roue des armes `Tab` · Cover / car fire → Couverture / tir en voiture `Q` · Crouch / horn / gear → S’accroupir / klaxon / train d’atterrissage `Ctrl` · Look behind → Regarder derrière `C` `Middle mouse` |
| Menus and D-pad / Menus et croix directionnelle | Pause menu → Menu pause `Esc` · Change camera → Changer de caméra `V` · Phone → Téléphone `Up` · Character wheel / radar zoom → Roue des personnages / zoom du radar `Down` · Radio → = `Left` · Interact → Interagir `E` `Right` |
| Minigame right stick / Stick droit des mini-jeux (fold, closed) | Hold for mouse right stick → Maintenir pour le stick droit à la souris `Alt` · Right stick up → Stick droit vers le haut `I` · Right stick down → Stick droit vers le bas `K` · Right stick left → Stick droit vers la gauche `J` · Right stick right → Stick droit vers la droite `L` |

#### Untested engine settings (`UDEFS`, 81 rows in a closed fold at the end of Advanced; id `u_<key>`; every control starts with Auto, the default)

Legend: [Q] = select Auto; Low; Medium; High; Ultra · [S] = segmented Auto; Off; On · [a; b] = select Auto then these values. Order and grouping as rendered.

- **World, vehicles and people / Monde, véhicules et personnages** (23): `desired_fps` Desired frame rate / Fréquence d’images souhaitée [30; 40; 60] · `graphics_quality_preset` Graphics quality preset / Préréglage de qualité graphique [0; 1; 2; 3] · `particle_quality` Particle quality / Qualité des particules [Q] · `tessellation` Tessellation / = [Q] · `async_compute_enabled` Asynchronous compute / Calcul asynchrone [S] · `damage_models_enabled` Damage models / Modèles de dégâts [S] · `decal_quality` Decal quality / Qualité des décalques [Q] · `deepsurface_quality` Deep surface quality / Qualité des surfaces déformables [Q] · `fur_display_quality` Fur quality / Qualité de la fourrure [Q] · `hair_gpu_memory_budget` Hair memory budget / Budget mémoire des cheveux [Q] · `hair_simulation_quality` Hair simulation quality / Qualité de simulation des cheveux [Q] · `object_detail_distance` Object detail distance / Distance de détail des objets [0.25; 0.5; 0.75; 1; 1.5; 2; 4] · `pom_quality` Parallax occlusion quality / Qualité de l’occlusion parallaxe [Q] · `sharpen_intensity` Sharpening strength (engine) / Intensité de netteté (moteur) [0; 0.25; 0.5; 0.75; 1] · `transfer_queues_enabled` Transfer queues / Files de transfert [S] · `tree_quality` Tree quality / Qualité des arbres [Q] · `tree_tessellation_enabled` Tree tessellation / Tessellation des arbres [S] · `vehicle_lod_bias` Vehicle detail bias / Biais de détail des véhicules [-1; -0.5; 0; 0.5; 1] · `vehicle_texture_limit` Vehicle texture limit / Limite des textures des véhicules [Q] · `vehicle_hd_count` High-detail vehicles / Véhicules très détaillés [0; 1; 2; 3; 4; 6; 8] · `weapon_texture_limit` Weapon texture limit / Limite des textures des armes [Q] · `map_msaa` Map multisampling / Multiéchantillonnage de la carte [S] · `vrs_enabled` Variable-rate shading / = [S]
- **Shadows and ray tracing / Ombres et ray tracing** (15): `directional_shadow_quality` Sun shadow quality / Qualité des ombres du soleil [Q] · `local_shadow_quality` Local shadow quality / Qualité des ombres locales [Q] · `bvh_quality` Ray-tracing structure quality / Qualité des structures de ray tracing [Q] · `directional_screen_space_shadow_quality` Sun screen-space shadows / Ombres du soleil en espace écran [0; 1; 2; 3] · `rt_directional_shadows` Ray-traced sun shadows / Ombres du soleil en ray tracing [Q] · `rt_local_shadows` Ray-traced local shadows / Ombres locales en ray tracing [Q] · `rt_lod_light_shadows` Ray-traced distant lights / Lumières lointaines en ray tracing [S] · `rt_dynamic_shadows` Ray-traced moving shadows / Ombres mobiles en ray tracing [S] · `shadow_alpha_shadow_quality` See-through shadow quality / Qualité des ombres translucides [Q] · `shadow_alpha_tinted_shadows` Tinted see-through shadows / Ombres translucides teintées [S] · `shadow_grass_shadows` Grass shadows / Ombres de l’herbe [Q] · `shadow_long_shadows` Long shadows / Ombres longues [S] · `shadow_particle_shadows` Particle shadows / Ombres des particules [S] · `shadow_soft_shadows` Soft shadows / Ombres douces [Q] · `world_height_shadow_quality` Terrain shadow quality / Qualité des ombres du terrain [0; 1; 2; 3]
- **Lighting / Éclairage** (9): `global_illumination_quality` Global illumination quality / Qualité de l’illumination globale [Q] · `lighting_quality` Lighting quality / Qualité de l’éclairage [Q] · `subsurface_scatter_quality` Subsurface scattering / Diffusion sous-surfacique [Q] · `volumetrics_quality` Volumetrics quality / Qualité des effets volumétriques [Q] · `alpha_transmission` Light through thin surfaces / Lumière à travers les surfaces fines [Q] · `lens_flares_screen_res_div_exponent` Lens flare resolution / Résolution des reflets d’objectif [0; 1; 2; 3] · `volumetrics_lighting_quality` Volumetric lighting quality / Qualité de l’éclairage volumétrique [Q] · `volumetrics_raymarch_resolution_unclamped` Volumetrics at full resolution / Effets volumétriques en pleine résolution [S] · `timecycle_quality` Time-of-day quality / Qualité du cycle jour-nuit [Q]
- **Water and reflections / Eau et reflets** (11): `mirror_quality` Mirror quality / Qualité des miroirs [Q] · `reflection_quality` Reflection quality / Qualité des reflets [Q] · `water_quality` Water quality / Qualité de l’eau [Q] · `ssro_sample_count` Screen-space samples / Échantillons en espace écran [1; 2; 4; 8] · `water_lighting_quality` Water lighting quality / Qualité de l’éclairage de l’eau [Q] · `water_reflection_res_x` Water reflection width / Largeur des reflets de l’eau [256; 512; 1024; 2048] · `water_reflection_res_y` Water reflection height / Hauteur des reflets de l’eau [128; 256; 512; 1024] · `water_reflection_ssr` Water screen-space reflection / Reflets de l’eau en espace écran [S] · `water_simulation_quality` Water simulation quality / Qualité de simulation de l’eau [Q] · `water_surface_wave_sim_quality` Water wave simulation / Simulation des vagues [Q] · `water_tessellation_quality` Water tessellation / Tessellation de l’eau [Q]
- **Detail and streaming / Détails et streaming** (23): `texture_quality` Texture quality / Qualité des textures [Q] · `decoration_texture_shift` Decoration texture shift / Réduction des textures de décor [0; 1; 2; 3] · `grass_lod` Grass detail distance / Distance de détail de l’herbe [0.25; 0.5; 0.75; 1; 1.5; 2; 4] · `texture_distance_all` Texture distance, all / Distance des textures, toutes [0.25; 0.5; 0.75; 1; 1.5; 2; 4] · `texture_distance_high_mat` Texture distance, high-detail materials / Distance des textures, matériaux très détaillés [0.0625; 0.125; 0.25; 0.5; 1] · `texture_distance_medium_mat` Texture distance, medium-detail materials / Distance des textures, matériaux moyennement détaillés [0.125; 0.25; 0.5; 1] · `texture_distance_low_mat` Texture distance, low-detail materials / Distance des textures, matériaux peu détaillés [0.25; 0.5; 1; 2] · `texture_distance_buildings` Texture distance, buildings / Distance des textures, bâtiments [0.25; 0.5; 1; 2; 4] · `texture_distance_objects` Texture distance, objects / Distance des textures, objets [0.25; 0.5; 1; 2; 4] · `texture_distance_hd_models` Texture distance, high-detail models / Distance des textures, modèles très détaillés [0.25; 0.5; 1; 2; 4] · `texture_distance_lone_hd` Texture distance, single high-detail models / Distance des textures, modèles détaillés isolés [0.25; 0.5; 1; 2] · `texture_distance_distant` Texture distance, distant models / Distance des textures, modèles lointains [0.5; 1; 2; 4; 8] · `texture_distance_far_1` Texture distance, far 1 / Distance des textures, lointain 1 [1; 2; 4; 8; 16] · `texture_distance_far_2` Texture distance, far 2 / Distance des textures, lointain 2 [2; 4; 8; 16; 32] · `texture_distance_far_3` Texture distance, far 3 / Distance des textures, lointain 3 [4; 8; 16; 32] · `texture_distance_far_4` Texture distance, far 4 / Distance des textures, lointain 4 [8; 16; 32; 64] · `small_cull_threshold` Small object cull size / Taille sous laquelle les petits objets disparaissent [0; 0.5; 1; 2; 4] · `texture_upgrades_a_frame` Texture upgrades per frame / Améliorations de textures par image [1; 2; 5; 10; 20; 40] · `texture_streaming_quality` Texture streaming quality / Qualité du streaming des textures [Q] · `people_texture_limit` People texture limit / Limite des textures des personnages [Q] · `people_props_texture_limit` People props texture limit / Limite des textures des accessoires [Q] · `imposter_quality` Distant stand-in quality / Qualité des substituts lointains [Q] · `texture_level_bias` Texture level bias / Biais de niveau des textures [-2; -1; -0.5; 0; 0.5; 1]


### 3.4 CONSOLE (`section.page.pg[data-for="console"]`)

| block | shows | controls | ids |
|---|---|---|---|
| head | h2 "Console", summary `{n} lines` | "Copy" (→ "Copied" for 1.4 s, copies nothing), "Clear" (empties buffer), "Open logs folder" (no id, no handler) | `#conSum`, `#conCopy`, `#conClear` |
| toolbar | filter pills with counts; follow switch | pills `data-f` = `all`, `game`, `shaders`, `err`; "Follow new lines" switch (on) | `#pills`, `#cAll`, `#cGame`, `#cSh`, `#cErr`, `#autoL`, `#auto` |
| log | rows `.lr.{sys\|game\|err}` grid `74px 58px 1fr`: time `HH:MM:SS`, source (Mandy / Game / Error), text; new rows animate `lin`; empty state text | scroll | `#log` (`.panel.log.scroll`) |
| jump button | "Jump to latest ↓", shown when more than 30px from the bottom | smooth scroll to end | `#jump` |

Filters: `game` = kind game; `shaders` = text matches `/shader|pipeline|translat/i`; `err` = kind err. Buffer capped at 8,000 lines (oldest dropped). Seed lines at load: `Mandy 1.9.0 started`, `Game folder D:\Games\Leonida · 1,284 files`, `RTX 3060 · 12 GB · driver 581.80`, `Settings read from settings.ini`.

### 3.5 Overlays
- Quick settings drawer `#drawer` (+ `#veil`, close `#close`): title "Quick settings", "Applies at next start", rows for `QUICK` = `console`, `resolution`, `upscaler`, `upscaler_mode`, `frame_generation`, `frame_generator`, `frame_rate` (hints hidden unless dimmed, no modified dots), MFG card `.mfg` ("DLSS frame generation on RTX 30" / "Runs through MFG Unlocker" + switch `data-id="useMfgUnlocker"`), "All settings" (`data-go="settings"`). Opened by any `[data-open]`.
- Update card `#updCard` under the pill: "Mandy 1.9.1", `#updText` "38 MB · checked with SHA-256", "Later" (`#updLater`), "Update and restart" (`#updGo` → bar `#updBar` 3.2 s, "Downloading · {n} of 38 MB", "Restarting…", then version becomes v1.9.1). Closes on pointerdown outside card and pill.
- Select popover `#menu`: options of the clicked `.sel`, ✓ after the current one, placed under the button (above when less than 140px below), `max-height` 140..260px, min-width = button width.

## 4. PLAY states (mockup panel `#scenList`, `data-sc`)

Headline modes: short (default, built) / long (variant). `(Not)` is drawn outlined. Button label FR: PLAY → JOUER, COMPILING → COMPILATION, STARTING → DÉMARRAGE, STOP → ARRÊTER.

| `data-sc` · panel label / sub | headline short (long) EN / FR | `#pre` | PLAY button | `#under` | chip | other changes |
|---|---|---|---|---|---|---|
| `ready` · Ready / Shaders already compiled | Ready (Ready to play) / Prêt (Prêt à jouer) | empty (hidden) | "PLAY" + arrow; hover gradient wipe + pink shadow; ring highlight every 8 s after 2 s | `Series X · 2560p · DLSS Quality · FG 2×` + "Change" | Ready, green | video plays |
| `first` · First start / Shaders not compiled yet | (Not) ready ((Not) ready to play) / (Pas) prêt ((Pas) prêt à jouer) | pink dot "Shaders not compiled" + "Compile only" | "PLAY" + arrow; click = compile (2 steps) then launch 1.1 s later | summary + Change | Not ready, grey | PC SETUP Shaders row "Not compiled yet" + "Compile now" |
| `driver` · New driver / Shaders to recompile | as `first` | "New driver: shaders to recompile" + "Compile only" | as `first`, but compile = 1 step (pipelines) | summary + Change | Not ready, grey | driver 581.95 in This PC and the driver check; Shaders row "New driver, recompile" |
| `prep1` · Compiling · step 1 / Translating shaders | as `first`; `(Not)` opacity `1 - .6*(step+p)/steps` (.862 at 46 %) | steps `(1) Shaders` on, `(2) Pipelines` | "COMPILING 46%" (15px), no arrow; fill grows with p; click = cancel | **12,191** / 26,503 shaders translated + "Cancel" | Compiling shaders · 46%, pink blink | Console live dot blinks; Shaders row busy with bar; a Game log line every 25 % |
| `prep2` · Compiling · step 2 / Compiling pipelines | as `first`; `(Not)` at .571 | step 1 ✓ (green), step 2 on | "COMPILING 43%" | **40,468** / 94,112 pipelines compiled + "Cancel" | Compiling pipelines · 43% | at 100 %: `(Not)` collapses (820ms) into "Ready", launch after 1.1 s |
| (start, 1.8 s, not in panel) | Launching (Launching the game) / Lancement (Lancement du jeu) | empty | "STARTING", no arrow, fill full at .55 breathing; click = stop | "Opening the game window" | Starting, pink blink | live dot |
| `playing` · Playing / Game running | Playing / En jeu | empty | "STOP", no arrow, ring edge opacity .45 | "Session **12:34**" (ticks every second) + "Settings for next start" | Playing · 12:34, green | video paused, `brightness(.45) saturate(.6)`; logo glow paused (`.still`) |
| `crash` · Game closed with an error / Notice on Play | Ready / Prêt | empty | "PLAY" | summary + Change | Last run failed, orange | notice shown (`.win.err`): "The game closed unexpectedly" / "Memory access error (0xC0000005) after 14 min of play."; Error line in console |
| `update` · Launcher update / New version ready | Ready / Prêt | empty | "PLAY" | summary + Change | Ready | `.ver` hidden, pill "Update 1.9.1"; card opens after 350 ms |
| `setup` · First run / Game folder not set | Welcome (Set up Mandy) / Bienvenue (Configurer Mandy) | (CTA hidden) | disabled, hidden with CTA | (hidden) | Setup needed, grey | `.win.fr`: first-run panel; copy width 480; after "Continue" → `first` state |

Sunrise differs (T21y, motion acceptance): the session time ticks only while the launcher is seen (shown, not minimised, focused); otherwise `#under` has no time and the chip says "Playing", its width kept.

Also reachable: cache cleared (Settings > Clear shader cache): as `first` with pre "Shader cache cleared" and Shaders row "Cache cleared". Update flow and first-run flow are in 3.5 and 3.1.

## 5. Copy (EN / FR)

How the mockup switches language: `setLang(l)` from the panel's Language switch or from Settings > Game & Paths > Language (`setVal('language')`: only "Français" gives `fr`, every other choice gives `en`). The DOM holds English; French comes from a lookup table `FR` (409 entries) plus `FRP` (35 regex patterns), applied by walking text nodes and by a `MutationObserver` (childList + characterData) on `.win`; skipped: `h2` (headlines go through `t()`), `code`, `.ts`, `.scen`, and game log text. `tr()` then turns `1,234` into `1⍽234`, `12%` into `12‿%`, `N GB` / `N MB` into `N⍽Go` / `N⍽Mo`; slider `<output>` values get a decimal comma. `<html lang>` is updated; no reload. Not translated: `aria-label` "Dismiss" and "Close", `title` "Add a key", `alt` "Mandy", placeholders other than "Search settings".

### 5.1 Top bar and status chip

| id | EN | FR |
|---|---|---|
| `nav.play` / `nav.setup` / `nav.settings` / `nav.console` | Play / PC Setup / Settings / Console | Jouer / Configuration PC / Réglages / Console |
| `top.diagnostic` | Diagnostic mode | Mode diagnostic |
| `top.version` | v{version} | = |
| `top.update_pill` | Update {version} | Mise à jour {version} |
| `chip.ready` | Ready | Prêt |
| `chip.not_ready` | Not ready | Pas prêt |
| `chip.compiling` | Compiling shaders · {pct}% | Compilation des shaders · {pct}‿% |
| `chip.starting` | Starting | Démarrage |
| `chip.playing` | Playing · {time} | En jeu · {time} |
| `chip.last_failed` | Last run failed | Échec au dernier lancement |
| `chip.setup_needed` | Setup needed | Configuration requise |

### 5.2 PLAY, notice, first run, drawer

| id | EN | FR |
|---|---|---|
| `play.headline.ready` / `.long` | Ready / Ready to play | Prêt / Prêt à jouer |
| `play.headline.not_ready` / `.long` | (Not) ready / (Not) ready to play | (Pas) prêt / (Pas) prêt à jouer |
| `play.headline.launching` / `.long` | Launching / Launching the game | Lancement / Lancement du jeu |
| `play.headline.playing` | Playing | En jeu |
| `play.headline.welcome` / `.long` | Welcome / Set up Mandy | Bienvenue / Configurer Mandy |
| `play.headline.preparing` / `.long` (defined, unused) | Preparing / Preparing shaders | Préparation / Préparation des shaders |
| `play.button.play` | PLAY | JOUER |
| `play.button.compiling` | COMPILING {pct}% | COMPILATION {pct}‿% |
| `play.button.starting` | STARTING | DÉMARRAGE |
| `play.button.stop` | STOP | ARRÊTER |
| `play.pre.not_compiled` | Shaders not compiled | Shaders non compilés |
| `play.pre.new_driver` | New driver: shaders to recompile | Nouveau pilote⍽: à recompiler |
| `play.pre.cache_cleared` | Shader cache cleared | Cache de shaders vidé |
| `play.pre.compile_only` | Compile only | Compiler sans jouer |
| `play.steps.shaders` / `.pipelines` | Shaders / Pipelines | = / = |
| `play.under.summary` | {preset} · {resolution} · {upscaler} {mode}[ · FG {fg}] ("Native" when upscaler Off; "Auto (Performance)" shown as "Auto") | same, modes translated (Qualité, Équilibré, Natif, Ultra qualité) |
| `play.under.change` | Change | Modifier |
| `play.under.shaders_progress` | {done} / {total} shaders translated | {done} / {total} shaders traduits |
| `play.under.pipelines_progress` | {done} / {total} pipelines compiled | {done} / {total} pipelines compilés |
| `play.under.cancel` | Cancel | Annuler |
| `play.under.opening` | Opening the game window | Ouverture de la fenêtre du jeu |
| `play.under.session` | Session {time} | Session {time} |
| `play.under.next_start` | Settings for next start | Réglages du prochain lancement |
| `play.notice.crash.title` | The game closed unexpectedly | Le jeu s’est fermé de façon inattendue |
| `play.notice.crash.body` | Memory access error ({code}) after {minutes} min of play. | Erreur d’accès mémoire ({code}) après {minutes}⍽min de jeu. |
| `play.notice.open_console` | Open the console | Ouvrir la console |
| `play.notice.export_logs` | Export logs | Exporter les logs |
| `firstrun.folder.title` | Game folder | Dossier du jeu |
| `firstrun.folder.empty` | Not chosen yet | Pas encore choisi |
| `firstrun.folder.choose` / `.change` | Choose folder / Change | Choisir le dossier / Modifier |
| `firstrun.folder.found` | {path} · {count} files | {path} · {count} fichiers |
| `firstrun.files.title` | Mandy files | Fichiers de Mandy |
| `firstrun.files.pending` | Checked after the game folder | Vérifiés après le dossier du jeu |
| `firstrun.files.checking` | Checking… | Vérification… |
| `firstrun.files.found` | Found, version {version} | Trouvés, version {version} |
| `firstrun.continue` | Continue | Continuer |
| `drawer.title` | Quick settings | Réglages rapides |
| `drawer.applies` | Applies at next start | S’applique au prochain lancement |
| `drawer.mfg.title` / `.body` | DLSS frame generation on RTX 30 / Runs through MFG Unlocker | Génération d’images DLSS sur RTX 30 / Via MFG Unlocker |
| `drawer.all_settings` | All settings | Tous les réglages |

### 5.3 Launcher update

| id | EN | FR |
|---|---|---|
| `update.title` | Mandy {version} | = |
| `update.size` | {size} MB · checked with SHA-256 | {size} Mo · vérifiée par SHA-256 |
| `update.later` / `update.go` | Later / Update and restart | Plus tard / Mettre à jour et redémarrer |
| `update.downloading` | Downloading · {done} of {size} MB | Téléchargement · {done} sur {size} Mo |
| `update.restarting` | Restarting… | Redémarrage… |

### 5.4 PC SETUP (check rows with EN / FR: table in 3.2)

| id | EN | FR |
|---|---|---|
| `setup.title` | PC Setup | Configuration PC |
| `setup.summary.partial` / `setup.summary.to_fix` | {ok} of {total} OK / {bad} to fix | {ok} sur {total} OK / {bad} à corriger |
| `setup.summary.all_ok` | All {total} OK | Les {total} points sont OK |
| `setup.recheck` | Check again | Revérifier |
| `setup.fix_all` / `setup.nothing_to_fix` | Fix all ({n}) / Nothing to fix | Tout corriger ({n}) / Rien à corriger |
| `setup.status.ok` / `.done` | OK / Done | OK / Fait |
| `setup.flag.admin` / `.restart` | Admin / Restart | Admin / Redémarrage |
| `setup.pc.title` | This PC | Ce PC |
| `setup.pc.card` / `.vram` / `.driver` / `.preset` | Card / Video memory / Driver / Preset | Carte / Mémoire vidéo / Pilote / Préréglage |
| `setup.help.title` | Something wrong? | Un problème‿? |
| `setup.help.copy_info` / `.export_logs` / `.diagnostic` | Copy my PC info / Export logs / Run in diagnostic mode | Copier les infos du PC / Exporter les logs / Lancer en mode diagnostic |
| `setup.files.title` | Game files | Fichiers du jeu |
| `setup.files.ok_today` / `.ok_now` | All {n} files match · checked today / All {n} files match · checked just now | Les {n} fichiers sont intacts · vérifiés aujourd’hui / … vérifiés à l’instant |
| `setup.files.progress` | {done} / {total} files · {gb} of {totalGb} GB | {done} / {total} fichiers · {gb} sur {totalGb} Go |
| `setup.files.check_all` | Check all files | Vérifier tous les fichiers |

### 5.5 SETTINGS (labels, hints, "off" texts and section names are in the tables of 3.3)

The mockup's Keybinds texts (`settings.tab.keys`, `settings.keys.*`) are not kept (see 3.3).

| id | EN | FR |
|---|---|---|
| `settings.title` | Settings | Réglages |
| `settings.summary.none` | Applies at next start | S’applique au prochain lancement |
| `settings.summary.changed.one` | 1 changed from default · applies at next start | 1 réglage modifié · s’applique au prochain lancement |
| `settings.summary.changed.other` | {n} changed from default · applies at next start | {n} réglages modifiés · s’appliquent au prochain lancement |
| `settings.saved` / `settings.reset_tab` | Saved / Reset tab | Enregistré / Réinitialiser l’onglet |
| `settings.search.placeholder` | Search settings | Rechercher un réglage |
| `settings.tab.graphics` / `.upscaling` / `.paths` / `.advanced` | Graphics / Upscaling & Frame Gen / Game & Paths / Advanced | Graphismes / Upscaling et génération d’images / Jeu et dossiers / Avancé |
| `settings.upscaling.callout.lead` / `.body` | Best setup for your RTX 3060: / DLSS Quality with DLSS frame generation 2×. | Meilleur réglage pour votre RTX 3060⍽: / DLSS Qualité avec la génération d’images DLSS 2×. |
| `settings.apply` | Apply | Appliquer |
| `settings.untested.title` / `.hint` | Untested engine settings / {n} values the game reads directly. Their effect has not been checked yet. | Réglages moteur non testés / {n} valeurs lues directement par le jeu. Leur effet n’a pas encore été vérifié. |
| `settings.path.not_set` / `.change` / `.browse` / `.clear` | Not set / Change / Browse / Clear | Non défini / Modifier / Parcourir / Effacer |
| `settings.clear_cache.confirm` / `.done` | Click again to clear / Cleared | Cliquez à nouveau pour vider / Vidé |
| `settings.theme.sunset` / `.ember` / `.ocean` / `.mono` | Sunset / Ember / Ocean / Mono | Couchant / Braise / Océan / Mono |
| `settings.number.placeholder` | Auto | = |

#### Option values that change in French

Auto (desktop) → Auto (bureau); Full → Complet; −1 level → −1 niveau; −2 levels → −2 niveaux; Off → Non; On → Oui; Native → Natif; Ultra quality → Ultra qualité; Quality → Qualité; Balanced → Équilibré; Default (K) → Par défaut (K); Off (FP16) → Non (FP16); Auto · precision → Auto · précision; Preset M · precision → Preset M · précision; Preset L · precision → Preset L · précision; Auto (English) → Auto (anglais); 90% → 90‿%; 100% → 100‿%; 115% → 115‿%; 130% → 130‿%; Hardware → Matériel; Keyboard → Clavier; After 1.5 s → Après 1,5⍽s; Game default → Comme le jeu; Tap → Appui; Hold → Maintien; Click stick → Clic du stick; Hold stick → Stick maintenu; Low → Bas; Medium → Moyen; High → Élevé

Option values left as is in French: Series S; Series X; 3840 × 2160; 5120 × 1440; 3440 × 1440; 2560 × 1440; 1920 × 1080; 1664 × 936; 1280 × 720; Auto; 30; 40; 60; DLSS; FSR; Auto (Performance); Performance; Ultra performance; M; L; K; J; E; D; C; B; A; Auto · performance; Preset M · performance; Preset L · performance; 2×; 3×; 4×; Boost; English; Français; Español; Português; Deutsch; 1; 2; 3; 4; 5; 6; 7; 8; 9; 10; 11; 12; 13; 14; 15; 16; 1/1; 29/30; 14/15; 9/10; 5/6; 4/5; 3/4; 2/3; Xbox; PlayStation; Ultra

#### Key cap names that change in French

Right mouse → Clic droit · Caps Lock → Verr. Maj · Mouse 4 → Souris 4 · Space → Espace · Left mouse → Clic gauche · Shift → Maj · Enter → Entrée · Middle mouse → Clic molette · Esc → Échap · Up → Haut · Down → Bas · Left → Gauche · Right → Droite. Unchanged: H · G · X · Ctrl · Q · E · W · S · A · D · R · F · Tab · C · V · Alt · I · K · J · L


### 5.6 CONSOLE and launcher log lines

| id | EN | FR |
|---|---|---|
| `console.title` | Console | = |
| `console.summary` | {n} lines | {n} lignes |
| `console.copy` / `.copied` / `.clear` / `.open_logs` | Copy / Copied / Clear / Open logs folder | Copier / Copié / Effacer / Ouvrir le dossier des logs |
| `console.filter.all` / `.game` / `.shaders` / `.errors` | All / Game / Shaders / Errors | Tout / Jeu / Shaders / Erreurs |
| `console.follow` | Follow new lines | Suivre les nouvelles lignes |
| `console.jump` | Jump to latest ↓ | Aller à la fin ↓ |
| `console.empty` | Nothing here yet. Start the game or compile the shaders to see their output. | Rien pour l’instant. Lancez le jeu ou compilez les shaders pour voir leur sortie ici. |
| `console.source.launcher` / `.game` / `.error` | Mandy / Game / Error | Mandy / Jeu / Erreur |
| `log.started` | Mandy {version} started | Mandy {version} démarré |
| `log.game_folder` | Game folder {path} · {n} files | Dossier du jeu {path} · {n} fichiers |
| `log.gpu` | {gpu} · {vram} GB · driver {driver} | the FR pattern is hard-coded: `RTX 3060 · 12 Go · pilote $1` |
| `log.settings_read` | Settings read from settings.ini | Réglages lus dans settings.ini |
| `log.compile_start` | Compiling shaders: {shaders} to translate, then {pipelines} pipelines | Compilation des shaders⍽: {shaders} à traduire, puis {pipelines} pipelines |
| `log.driver_changed` | Driver changed ({old} → {new}): the pipelines are compiled again | Pilote changé ({old} → {new})⍽: les pipelines sont recompilés |
| `log.compile_stopped` | Compiling stopped: the next start goes on from here | Compilation arrêtée⍽: le prochain lancement reprendra ici |
| `log.starting` | Starting the game | Démarrage du jeu |
| `log.stopped` | Game stopped after {time} | Jeu arrêté après {time} |
| `log.crash` | The game closed: memory access error (0xC0000005) | Le jeu s’est fermé⍽: erreur d’accès mémoire (0xC0000005) |

Game lines (source Game, never translated, simulated): `Translated {n} of {total} shaders`, `Built {n} of {total} pipelines`, `{total} shaders translated`, `{total} pipelines made in {s} s`, `The pipeline list is made: later starts only make what is missing`, `Window {resolution} · {upscaler} {mode} · frame generation {fg}`, `World loaded in 38 s`.

Same text in French by choice (FR entry equal to EN): Upscaler, Mode, Gamma, Image, Upscaling, Ray tracing, Tessellation, Variable-rate shading, Radio, Sprint, Console, Shaders, Pipelines, Admin, Mono, Session. No FR entry at all: Ultimate Edition, Vice City Pack, MFG Unlocker, NVIDIA Reflex, OK, `Mandy {version}`, the options listed as unchanged in 5.5.

## 6. Mockup-only review tools (do not build)

| tool | ids / selectors | what it does |
|---|---|---|
| states panel | `aside.scen#scen`, `.tag` "Mockup v10 · states", `#scenList button[data-sc]` (9 states of section 4) | `scenario(k)` → `resetAll()` then sets the state |
| PLAY shape | `.seg2[data-set="shape"]` buttons `data-v` = `cut` (default), `slant`, `sharp`, `pill` | `win.dataset.shape` + `shape()` |
| Logo | `.seg2[data-set="logo"]`: `glow` (default), `neon`, `backlight` ("Sun"), `tilt`, `v6` | `win.dataset.logo`, `.lidle` for tilt |
| Language | `.seg2[data-set="lang"]`: `en`, `fr` | `setLang()`; the real switch is the Language setting |
| Headline | `.seg2[data-set="head"]`: `short` "(Not) ready" (default), `long` "(Not) ready to play" | `hmode` |
| Replay intro | `button#replay` | `intro()` |
| frame scaling, still mode | `.stage`, `.frame#frame`, `--s`, `fit()`; URL hash `#still&sc=&pg=&shape=&tab=&head=&lang=&logo=&drawer&fold`, class `.nomo` | screenshot mode, no motion (useful for the visual check of spec 10) |
| variant-only DOM/CSS | `.mfx.halo`, `.mfx.sheen`, `.mfx.glare`, `.gw.n-wide`, `.gw.n-tight`, `.sun`, `.gw.b-back`, `.gw.b-rim`, `[data-shape="slant"]` padding, `logoTilt()` | not part of the default look |

## 7. Assets (folder `launcher-sunrise-mockup/files/`)

| path | used by | bytes |
|---|---|---|
| `files/05-beach-loop.mp4` | PLAY background video, default ("Gemini"); fetched as Blob → object URL | 2,473,845 |
| `files/05-beach-poster.jpg` | `poster` of `#bgv` (default) | 82,058 |
| `files/mandy-logo-full.svg` | `img.mark` (PLAY and bar), mask of glow `<i>`, glare, sheen; root `width="1040" height="737" viewBox="-8 145 1040 737"` | 140,585 |
| `files/mandy-logo.svg` | intro logo `img` and intro `.world` mask; root `width="1024" height="1024" viewBox="0 0 1024 1024"` | 140,584 |
| `files/nb-everglades.jpg` | PC SETUP background | 213,790 |
| `files/nb-causeway.jpg` | SETTINGS background | 166,540 |
| `files/nb-night-avenue.jpg` | CONSOLE background (dimmed) | 259,310 |
| Google Fonts (remote) | Archivo (wdth 62..125, wght 400..900), JetBrains Mono 400/500 | – |

Both logo SVGs differ only in the root element (size/viewBox); each holds 13 `<path>`, an `feGaussianBlur` filter (`stdDeviation="1.3"`) and a Sunset gradient `#gv` starting `#0a6ed7`, `#3667d2`.

## 8. Surprises and JS

### 8.1 Hard-coded numbers that look like real data
- `SHADERS = 26503`, `PIPES = 94112` (26,503 is the shader count the current build checks for); compile timings fake (`PREP1_MS = 6000`, `PREP2_MS = 14000`, log says "made in {ms/1000*110} s").
- The machine: RTX 3060 · 12 GB, driver 581.80 (new driver 581.95), minimum driver 572.16, 32 GB RAM, 500 GB free, "needs 16 GB and 20 GB free", pagefile 4 GB vs "System managed or 28 GB", NVIDIA shader cache 512 MB vs 10 GB, preset Series X, callout "Best setup for your RTX 3060". The FR regexes even hard-code `RTX 3060 · 12 GB · driver`, `38 MB` and `211 GB`.
- Game: 1,284 files, 211 GB, paths `D:\Games\Leonida`, `...\mandy\leonida.exe`, `...\mandy\data`, `...\mandy\pipeline_cache.d`; versions v1.9.0 → 1.9.1, update 38 MB; crash `0xC0000005` after 14 min; "World loaded in 38 s"; session 754 s (12:34); initial settings Series X / 2560 × 1440 / DLSS Quality / FG 2× / MFG on; Gamma Auto = 2.40; subrender workers default 8; DirectStorage cap placeholder 256 GB; "81 raw engine values from settings.rs".

### 8.2 Behaviour that the rebuild should not copy as is
- Resolution in the PLAY summary uses the width: `replace(' × 1440', 'p')` turns 2560 × 1440 into "2560p" (also "3840p (4K)", "1920p", "5120p", "3440p"); it should read 1440p / 2160p.
- Motion budget (spec 7): the ring highlight animates `stroke-dashoffset` (paint, not composited); the glow layers carry static `blur(6–22px)` filters and SVG masks; page transitions and intro animate `filter: blur` and `mask-size`; the Console `.live` dot keeps blinking while the game runs (`data-run="play"`); `gate()` has no "unfocused 30 s" or "idle 2 min" rule.
- The intro uses the square `mandy-logo.svg`, while spec 5.1 says the logo is always the tight `mandy-logo-full.svg`.
- Headline in the start state says "Launching" while the button and chip say "STARTING" / "Starting".
- Search filters only the current settings tab. Untested groups come from a regex (`ugroup()`): `people_*` land in "Detail and streaming", `weapon_texture_limit` and `particle_quality` in "World, vehicles and people"; its `ped_` test never matches.
- Language select: Español, Português, Deutsch fall back to English (only EN/FR exist). 15 FR keys (plus the 2 of the unused `HEADS.prep`) and 5 FR patterns are leftovers of an earlier "prepare" wording: "Not ready to play", "PREPARING", "Shaders not prepared", "New driver: shaders to prepare", "Prepare only", "In order", "Not prepared yet", "New driver, prepare again", "Prepare now", "Building pipelines ·", "The shaders are prepared again at the next start", "Builds pipelines in the game instead of before it", "Nothing here yet. … prepare the shaders …", "Preparing stopped: …", "Profile"; patterns `Preparing shaders · N%`, `/ N pipelines built`, `All N pipelines prepared`, `Preparing shaders: …`, `Driver changed (…): the pipelines are made again`.
- Some FR outputs put a plain space before a unit (`{ram} Go · {free} Go libres`, `… sur 38 Mo`, `… sur 211 Go`, `16 Go et 20 Go libres requis`, `38 Mo · vérifiée`) while `tr()` puts U+00A0 elsewhere.
- Drawer MFG card says "on RTX 30"; the Settings hint says "RTX 20 and 30".
- Visual only (no handler): window buttons, "Export logs" (notice and PC SETUP), "Copy my PC info", "Open logs folder", path "Change"/"Browse"/"Clear", NVIDIA profile "Apply", bindings "Open"/"Reload".

### 8.3 Shown in the mockup but not in the spec 9 parity list
Top bar status chip, diagnostic-mode badge, version label and update pill/card, PC SETUP tab badge, Console live dot; two-step compile progress on PLAY with "(Not)" fading; "Compile only"; session timer; per-tab changed counts, modified dots, "Saved" flash, "Reset tab"; dimmed rows with "Only when …" hints; Theme row, Skip intro movies, Interface size; Ultimate Edition / Vice City Pack switches, Custom MFG Unlocker DLL, Shader replacements folder; keybind "+" per action and the folded "Minigame right stick" group; Bindings file Open/Reload; clear-cache arm; console filter counts. In spec 9 but absent from the mockup: save import, runtimes row (install / `import_runtime`), `fg_tools` "Found beside the game" line, recommended-settings card with apply / decline (`recommend`; the mockup only has an "Apply" callout in Upscaling), cancel of the game-files check, MFG banner on PLAY (only a drawer card), keybind global capture and reset, UI zoom with window size, maximise state, updater check, DittoSR / MVFG / layer frame generator.

### 8.4 JS functions (grouped by area; one phrase per function)

| area | function: what it does |
|---|---|
| video | `useClip(k)` fetch clip as Blob, set `src`/poster · `gate()` set `.still`, dim video while playing, play/pause video; also on `visibilitychange` |
| PLAY shape | `shapePath(kind, i)` SVG path for cut/slant/sharp/pill at inset i · `shape(kind)` apply to ring, core clip, fill clip |
| headline | `head(k)` pick short/long text · `wordsHtml()` wrap words, `(`-words get `.not` · `fitH()` shrink 60px to fit 560px · `headline(el, txt, anim)` swap with word rise, or collapse "(Not)" when going to Ready · `soft(el, html)` fade-swap text · `mmss(s)` m:ss |
| settings data | `val(d)` current value or default · `control(d)` control HTML per type · `row(d)` row HTML (+ `.mod`) · `ugroup(key)` group untested keys by regex · `rowFor(d)` row with theme swatches and dim text |
| settings view | `renderTab(k)` build a tab (keys tab: mouse rows, key groups, folds; advanced: untested fold) · `showSet(k, anim)` render, stagger, keep scroll, filter, counts · `counts()` per-tab changed counts and summary · `filter(q)` hide rows not matching, open folds · `flashSaved()` · `setVal(id, v)` store, counts, language switch, `.mod`, dims, PLAY summary · `updateDims()` dim rows whose dependency is off |
| controls | `placeK(g)` move segmented knob · `wire(root)` attach segmented/switch/slider/number/text handlers · `openMenu(btn)` / `closeMenu()` select popover · `capture(chip)` keycap capture; window `keydown` (capture phase) writes the key, Esc cancels · delegated `click`: selects, menu close, keycaps, add key, folds, theme, clear-cache arm, callout Apply, `[data-open]`, `[data-go]`, `[data-prep]` · `themeStops()` recolour `#pg` |
| drawer | `renderQuick()` QUICK rows · `openDrawer(o)` open/close drawer and veil |
| navigation | `placeUl()` size/move tab underline · `showPage(page)` switch page attributes · `goPage(page, instant)` page change through `startViewTransition` |
| PC SETUP | `shaderCheck()` Shaders row from run state · `checkList()` the 10 rows · `renderChecks()` rows, summary, Fix all, tab badge · `[data-fix]` click marks fixed · `#fixAll`, `#recheck` (flash), `#diagBtn` (diag badge), `#gfGo` (6 s fake file scan) |
| console | `now()` time · `pass(l)` filter test · `log(src, text, kind)` push line (8,000 cap), append if visible · `lines()` · `renderLog(full, append)` render/append, autoscroll, jump button · `counters()` pill counts and summary · scroll, jump, pills, follow, clear, copy handlers |
| PLAY run | `renderPlayInfo()` summary line · `chip(text, kind)` · `render()` apply state to headline, pre, button, under, chip, notice, first run, tab badge · `startPrep(launch)` start compile (1 or 2 phases) · `runPhase()` rAF progress, log lines, next phase, then ready (+launch) · `cancelPrep()` · `launch()` start → play after 1.8 s, session timer · `stopGame()` · `#play` click dispatch · `#noticeX` dismiss |
| first run, update | `#frPick` fake folder pick and 900 ms check · `#frDone` leave first run · `#updPill` / `#updLater` / `#updGo` (3.2 s fake download, restart) · outside pointerdown closes card |
| mockup | `resetAll()`, `scenario(k)`, panel switch handlers, `fit()`, `logoTilt()`, hash still mode |
| intro | `intro()` run the intro (2.4) · `endIntro()` cancel animations, clear classes · `skip` on pointerdown |
| i18n | `tr(str)` FR lookup/patterns + typography · `t(s)` translate when FR · `skipNode(n)` · `trNode(n)` translate/restore one text node · `walk(root)` · `MutationObserver` translate new text · `setLang(l)` switch, re-render headlines, settings, drawer |
