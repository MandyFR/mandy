// Presses what a release ships with Brotli, which makes half as much of it as a zip's own Deflate. crates/leonida-packed reads it.
//
//   node launcher/scripts/pack.mjs file <file> <out>       one file, under the name it had
//   node launcher/scripts/pack.mjs folder <folder> <out>   a folder of small files, as one
import { readFileSync, readdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { pathToFileURL } from "node:url";
import { brotliCompressSync, brotliDecompressSync, constants } from "node:zlib";

const MAGIC = Buffer.from("MANDYBR1", "latin1");

export function pressed(bytes) {
  const packed = brotliCompressSync(bytes, {
    params: {
      [constants.BROTLI_PARAM_QUALITY]: 11,
      [constants.BROTLI_PARAM_LGWIN]: 24,
      [constants.BROTLI_PARAM_SIZE_HINT]: bytes.length,
    },
  });
  if (!brotliDecompressSync(packed).equals(bytes)) throw new Error("It does not read back as it was");
  return Buffer.concat([MAGIC, packed]);
}

/** The files of `folder`, those of one name beside each other: they are forms of one program, and have much alike. */
export function files(folder) {
  const names = readdirSync(folder, { recursive: true, withFileTypes: true })
    .filter((entry) => entry.isFile() && !entry.name.endsWith(".part"))
    .map((entry) => join(entry.parentPath, entry.name).slice(folder.length).replaceAll("\\", "/").replace(/^\/+/, ""));
  const key = (name) => `${name.split("/").at(-1)}\n${name}`;
  return names.sort((a, b) => (key(a) < key(b) ? -1 : 1));
}

export function archive(folder) {
  return Buffer.concat(
    files(folder).flatMap((name) => {
      const [bytes, lengths] = [readFileSync(join(folder, name)), Buffer.alloc(8)];
      lengths.writeUInt32LE(Buffer.byteLength(name), 0);
      lengths.writeUInt32LE(bytes.length, 4);
      return [lengths, Buffer.from(name), bytes];
    }),
  );
}

if (import.meta.url === pathToFileURL(process.argv[1] ?? "").href) {
  const [what, from, to] = process.argv.slice(2);
  if (!to || !["file", "folder"].includes(what)) {
    console.error("node pack.mjs file|folder <from> <out>");
    process.exit(2);
  }
  const bytes = what === "file" ? readFileSync(from) : archive(from);
  if (bytes.length === 0) throw new Error(`Nothing in ${from}`);
  const out = pressed(bytes);
  writeFileSync(to, out);
  console.log(`${what}: ${bytes.length} bytes, pressed ${out.length}`);
}
