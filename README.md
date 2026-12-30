# PGO profiles from an RTX 5090 for 2.2.6

Not to be merged: this branch only carries the files.

| | Native | Stable |
|---|---|---|
| File | `5090-native-7982561620.profdata.xz` | `5090-stable-7982561620.profdata.xz` |
| Source | `7982561620`, `scripts/build_native.ps1 -Train` | `7982561620`, `scripts/build_dist_pgo.ps1 -Phase Instrument` |
| Counted | 56,957 functions, one process | 39,395 functions, one process |
| Average with counters | 44 fps, graphics card 42 % busy, 167 W | 29 fps, graphics card 32 % busy, 131 W |

Both: Rust 1.98.1; VIrage 1.0.0 `fast-drive` (150 km/h, then 220 km/h, each half by day and half by night; 346 s); 2560x1440, DLSS Quality preset K, Series X, rays, no generated frames; Stable with `LEONIDA_MFG_UNLOCKER=0`; RTX 5090, driver 621.47, i9-14900KS, Windows 11.

- A short drive came before each, its counters are not in the files.
- The counters slow the processor down: the averages are not speed measurements.
- VIrage marks the native run as contaminated (other work ran on the machine), the Stable one as complete.
- VIrage ends the game at once, so what ran after the last write is missing: about 15 seconds of the native run, up to 30 of the Stable one.
