// Name and symbol from a Token-2022 mint's metadata extension: CLAUDIA's mint as read on mainnet
// (lend/tests/fixtures/claudia_mint.bin).
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { t22Metadata, metaplexMetadata } from "./chain-token.ts";

test("a Token-2022 mint's TokenMetadata gives its name and symbol", () => {
  const d = readFileSync(new URL("../lend/tests/fixtures/claudia_mint.bin", import.meta.url));
  assert.deepEqual(t22Metadata(d), { name: "Claudia", symbol: "CLAUDIA" });
  assert.equal(d.readUInt32LE(0), 0); // no mint authority
  assert.equal(d.readUInt32LE(46), 0); // no freeze authority
});

test("a Metaplex metadata account's name and symbol, padding stripped", () => {
  const d = Buffer.alloc(200);
  d[0] = 4;
  d.writeUInt32LE(32, 65);
  d.write("Bonk", 69);
  d.writeUInt32LE(10, 101);
  d.write("Bonk", 105);
  assert.deepEqual(metaplexMetadata(d), { name: "Bonk", symbol: "Bonk" });
});
