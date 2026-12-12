# Mandy (`leonida`)

**Mandy** runs the Xbox Series build of the game natively on Windows (Direct3D 12) from a copy the player
supplies. `leonida.exe` is the compatibility layer; the launcher starts it.

**This repository contains no game files, code or assets.** You need your own copy of the game. It is not
affiliated with or endorsed by the game's publisher or by Microsoft.

## State of this branch

`beta` is a new base (2026-12-09): the whole project below is another port's source, renamed. Mandy's own pieces (launcher, shipped
pipeline list, precompile before the game, AMD support, the in-game menu) are put back on top of it, one at a
time. The previous runtime is on `main` and under the tag `avant-fork-0912`.

## Build

From the repository root, with the toolchain of `rust-toolchain.toml`:

```powershell
cargo build --release --locked
```

The configuration, folders and switches are described under [`docs/`](docs/).

## Credits

- **[larpcity/larp](https://github.com/larpcity/larp)** (formerly `gamingwithhomie/larp`, GPL-3.0-or-later), by
  gamingwithhomie and the people its own credits name, itself based on CNF's original source (commit
  `1c2a608`) and on [VIctory](https://github.com/Marvisak/VIctory): the whole layer of this branch comes from
  its `v1.3.0` release (`f2d29fe`), renamed. Used with its maintainer's written agreement.
- **[skuza-oss/vodka](https://github.com/skuza-oss/vodka)** (GPL-3.0), by skuza: the desktop launcher in
  `launcher/` comes from its `v0.4.13` launcher, renamed and put in Mandy's look. Its fonts (Archivo) are under
  the SIL Open Font License, kept beside them (`launcher/src/assets/fonts/OFL.txt`). The launcher's monospace font,
  JetBrains Mono, is under the same license (`launcher/src/assets/fonts/OFL-JetBrainsMono.txt`). Its `v0.6.1`
  (`a3afc7a`, itself adapting work by iPixzl, `ba78cbc` and `a0267cf`) is the source of four switches, adapted,
  off by default: the narrowed heap search and the allocation-info cache of the placed textures' allocator
  (`LEONIDA_TEXHEAP_NARROW_SEARCH`, `LEONIDA_TEXHEAP_INFO_CACHE`), the asynchronous residency of read-only textures
  (`LEONIDA_ASYNC_RESIDENT`, `crates/leonida-gpu/src/pagein.rs`) and the kept mip read buffers with their storage
  queue change (`LEONIDA_MIPS_READ_POOL`). Its `v0.6.2` (`bc10254`, GPL-3.0-or-later, itself adapting work by
  s3lverd and qwe4559999) is the source of three more, off by default: the longer logs of ended views and copy
  changes (`LEONIDA_STREAM_HISTORY`), the small host copies placed in shared heaps (`LEONIDA_SHADOW_SLABS`,
  `crates/leonida-gpu/src/ownedslab.rs`) and the descriptor readers' 4,096 stripes with parking
  (`LEONIDA_DESCRIPTOR_READ_PARK`). Taken nearly as written there: the logs' index window (`history_window`), the
  bounded look back of one view (`met_in_long`, its `met_in`), the stripe constants and hashing, the last writer's
  wake (`Writing::drop`), `wait_for_writer` and most of these switches' tests. Written here: the switch gate of
  each, the three sets of shared heaps (one per kind of copy, with their bounds and residency priority) and the
  CPU-time line (`crates/leonida-gpu/src/stallcost.rs`).
- **[Darner](https://git.gtahub.st/TrustNo1/Darner)** (GPL-3.0-or-later), by TrustNo1 and its contributors, another
  port of the same title on the same base: from its `v2026.12.12.01` release (`09894c2`), the tile figures over the
  whole console wave in the two local-light shadow tracers (`shaders/replace/`) and the world LOD hold matched
  to the renamed object detail distance (`crates/leonida-hle/src/settings.rs`); from its `v2026.12.11.02` release,
  the title's frame-stall break stepped over (`crates/leonida-loader/src/crash.rs`); and the DLSS feature given up
  before a new one is made, with the settling of in-play mode changes and its tests, by Jesper-Andersson
  (`crates/leonida-gpu/src/dlss.rs`, `LEONIDA_DLSS_REMAKE_SETTLE_MS`).
- **[GTA VI NativeDB from ScriptHook VI](https://github.com/modpapi/scripthook-vi)**
  ([CC BY 4.0](https://creativecommons.org/licenses/by/4.0/)), by modpapi: the vehicle names, models and keys of
  the F4 menu (`crates/leonida-menu/src/vehicles.rs`), from its `vehicles.tsv` for build 1.0.2.1, converted to a
  table; the weather names of the F4 menu come from its lists, and the natives it calls follow the forms its
  trainer uses.
- The third-party notices inside the files (forks, ports and authors they name) are kept, with that port's own
  name replaced by this one's throughout the code.

## License

GPL-3.0-or-later, as the source it is based on: see [LICENSE](LICENSE).
