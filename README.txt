PGO profile for 2.2.6, RTX 3090, native engine
==============================================
3090-native.profdata.xz    1,757,800 bytes   sha256 b22db625d71f039c5cee549e5ca3cf76245f6814a4e3abbe677df2b87066caad
  unpacked                18,010,144 bytes   sha256 60aada99f14504bfcd6426890fa1610567e402668eeaa94854b4b1fda743f384

Commit      e656aef1d5f4a2496e3d9d60db69509e35dbf398, scripts/build_native.ps1 -Train, Rust 1.98.1 (MSVC)
Played      VIrage 1.1.0, fast-drive, both passes complete (150 and 220 km/h, each half noon, half night)
Settings    2560x1440 in a window, DLSS Quality, Series X, ray tracing on, no frame generation, no mods; driver 621.40
Before it   one game to make shaders and pipelines (104,320, with pipeline-recipes.bin); its counts are not in here
Inside      6 of 6 pieces whole, 11,858 of 56,994 functions counted. The start of the game is in it, as this engine counts from its start.
            The benchmark ends the game at once, so at most the last 36 seconds are missing.
Not here    a profile of the usual engine from this card
