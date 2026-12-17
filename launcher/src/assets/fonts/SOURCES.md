# Bundled fonts

Both families are licensed under the SIL Open Font License 1.1 (`OFL.txt` for Archivo, `OFL-JetBrainsMono.txt` for
JetBrains Mono). Nothing is loaded from the network.

| file                          | family and use                                                        | version | SHA-256                                                            |
| ----------------------------- | --------------------------------------------------------------------- | ------- | ------------------------------------------------------------------ |
| `archivo-latin.woff2`         | Archivo, variable (wght 100-900, wdth 62-125), Latin subset, upright  | 2.001   | `e3a28eade21a900c7155a247757f4b2834c07bb7ef07ad7efa55cebaac1e8f5e` |
| `JetBrainsMono-Regular.woff2` | JetBrains Mono 400 (console, paths, key names), full file, not subset | 2.304   | `a9cb1cd82332b23a47e3a1239d25d13c86d16c4220695e34b243effa999f45f2` |
| `JetBrainsMono-Medium.woff2`  | JetBrains Mono 500 (text fields, paths), full file, not subset        | 2.304   | `086c48dfbea9ddaff1320f7e09399b8e2924e88ce67453721255db3bdbb5a353` |

## Where each file came from

- Archivo: copied unchanged from `launcher/legacy-src/fonts/archivo-latin.woff2` (the folder was removed afterwards; read it at commit 9b0656be3; added in commit e72e81056, the Google
  Fonts Latin subset of the upstream project https://github.com/Omnibus-Type/Archivo, copyright 2020 The Archivo
  Project Authors). The original download URL was not recorded in that commit. The italic file of the legacy folder is
  not bundled: the mockup uses no italic.
- JetBrains Mono: `fonts/webfonts/JetBrainsMono-Regular.woff2` and `JetBrainsMono-Medium.woff2` from the release
  archive https://github.com/JetBrains/JetBrainsMono/releases/download/v2.304/JetBrainsMono-2.304.zip (archive SHA-256
  `6f6376c6ed2960ea8a963cd7387ec9d76e3f629125bc33d1fdcd7eb7012f7bbf`), unchanged. `OFL-JetBrainsMono.txt` is the
  `OFL.txt` of that archive.

## Known gaps

Neither family has U+202F (narrow no-break space, used in French before `:` `;` `?` `!`); the browser takes that
glyph from the next font of the stack.

The Archivo subset has no Cyrillic: Russian text takes `system-ui` (Segoe UI on Windows), the next font of the stack, while
digits and Latin names in it stay in Archivo. JetBrains Mono has Cyrillic.
