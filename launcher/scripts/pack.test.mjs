// node --test launcher/scripts/pack.test.mjs
import assert from "node:assert/strict";
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import test from "node:test";
import { brotliDecompressSync } from "node:zlib";
import { archive, files, pressed } from "./pack.mjs";

function sample(run) {
  const folder = mkdtempSync(join(tmpdir(), "mandy-pack-"));
  try {
    mkdirSync(join(folder, "raw"));
    writeFileSync(join(folder, "a.dxil"), "one");
    writeFileSync(join(folder, "raw", "a.dxil"), "one more");
    writeFileSync(join(folder, "raw", "empty"), "");
    writeFileSync(join(folder, "b.part"), "left over");
    run(folder);
  } finally {
    rmSync(folder, { recursive: true });
  }
}

test("the forms of one program are beside each other, and what is half written is left out", () => {
  sample((folder) => assert.deepEqual(files(folder), ["a.dxil", "raw/a.dxil", "raw/empty"]));
});

test("the example the reader's own test unpacks holds what is written today", () => {
  sample((folder) => {
    const example = readFileSync(new URL("./pack.example.bin", import.meta.url));
    assert.equal(example.subarray(0, 8).toString(), "MANDYBR1");
    assert.deepEqual(brotliDecompressSync(example.subarray(8)), archive(folder));
    assert.deepEqual(brotliDecompressSync(pressed(archive(folder)).subarray(8)), archive(folder));
  });
});
