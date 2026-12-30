# PGO profiles from an RTX 5090 for 2.2.6

Not to be merged: this branch only carries the files.

| | Native |
|---|---|
| File | `5090-native-7982561620.profdata.xz` |
| Source | `7982561620`, built with `scripts/build_native.ps1 -Train`, Rust 1.98.1 |
| Counted | 56,957 functions, one process |
| Drive | VIrage 1.0.0 `fast-drive`: 150 km/h, then 220 km/h, each half by day and half by night; 346 s |
| Settings | 2560x1440, DLSS Quality preset K, Series X, rays, no generated frames |
| Machine | RTX 5090, driver 621.47, i9-14900KS, Windows 11 |

- A short drive came first, its counters are not in the file.
- The counted build ran at 44 fps on average, with the graphics card 42 % busy: the counters slow the processor down. This is not a speed measurement.
- VIrage marks the run as contaminated (other work ran on the machine).
- VIrage ends the game at once, so what ran after the last write is missing: about 15 seconds.
