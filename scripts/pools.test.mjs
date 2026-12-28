// Spot prices from pool accounts (scripts/pools.mjs), on CLAUDIA's pools as read at one slot
// (lend/tests/fixtures/claudia_all), and one run of the price recorder (scripts/price-sample.mjs)
// on stubbed reads.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { spotUsd, PUMP, DLMM, CLMM } from "./pools.mjs";
import { sample } from "./price-sample.mjs";

const SOL = "So11111111111111111111111111111111111111112";
const dir = new URL("../lend/tests/fixtures/claudia_all/", import.meta.url).pathname;
const got = new Map();
const load = (k, owner) => got.set(k, { owner, data: readFileSync(`${dir}${k}.bin`) });
const pump = { kind: "pump", address: "Fe7bpDYCs74GqiCUF14HwgUMToPKV1d9mDYVX5BTohFr", quote: SOL, accounts: ["Fe7bpDYCs74GqiCUF14HwgUMToPKV1d9mDYVX5BTohFr", "BrJJqWdyXtHHocPZuVwRdNSwJraNEc3VmGjguTpSGy5A", "9z96dHZQS2UYNxfdFTfcgL9C5K33JSPB7F8VYAgqeiTN"] };
const dlmm = { kind: "dlmm", address: "4XtavTkbwQpoTiQWswbyvBF3z4Cj5CjjfGGiDMZFk116", quote: SOL, accounts: ["4XtavTkbwQpoTiQWswbyvBF3z4Cj5CjjfGGiDMZFk116"] };
const clmm = { kind: "clmm", address: "Cn3A8CjrTqbAZ9drYkE2KBkCdnorSNdCg4rrmjtWqF4j", quote: SOL, accounts: ["Cn3A8CjrTqbAZ9drYkE2KBkCdnorSNdCg4rrmjtWqF4j"] };
pump.accounts.forEach((k, i) => load(k, [PUMP, "x", "y"][i]));
load(dlmm.address, DLMM);
load(clmm.address, CLMM);

test("spot prices: the pump AMM pool's y/x, a DLMM pair's active bin and a CLMM pool's sqrt price", () => {
  // At SOL $69.26 the pump AMM pool is worth $0.0095947 (its vaults and virtual quote, by hand),
  // which is also the price the lending program's check reads (lend/tests/borrow_limit.test.mjs).
  const p = spotUsd(pump, got, 6, 69.26);
  assert.ok(Math.abs(p / 0.0095947 - 1) < 1e-4, `pump ${p}`);
  // The DLMM pair's active bin within 2% of it (its small sale after its 0.75% fee is 0.5-1.5% under,
  // lend/tests/fixtures/README.md); the CLMM pool's price 3-7% under (4.8% after its 1% fee there).
  const d = spotUsd(dlmm, got, 6, 69.26);
  const c = spotUsd(clmm, got, 6, 69.26);
  assert.ok(Math.abs(d / p - 1) < 0.02, `dlmm ${d / p}`);
  assert.ok(c / p > 0.93 && c / p < 0.97, `clmm ${c / p}`);
});

test("the recorder follows listed tokens, looks pools up two at a time and forgets after 7 days", async () => {
  const state = { OLD: { symbol: "OLD", seenAt: 1_000, foundAt: 1_000, found: { pump: [], dlmm: [], clmm: [] } } };
  const listed = new Map(Array.from({ length: 6 }, (_, i) => [`M${i}`, `T${i}`]));
  const finds = [];
  const deps = {
    now: 1_000 + 8 * 86400,
    listed: async () => listed,
    find: async (m) => (finds.push(m), { pump: [pump.address], dlmm: [], clmm: [] }),
    read: async (list) => ({ slot: 1, got: new Map([...got, ["M0", { owner: "t", data: Buffer.alloc(82, 6) }], ["M1", { owner: "t", data: Buffer.alloc(82, 6) }], ["M2", { owner: "t", data: Buffer.alloc(82, 6) }], ["M3", { owner: "t", data: Buffer.alloc(82, 6) }]]), solUsd: 69.26, pools: new Map(list.map(({ mint }) => [mint, [{ ...pump, quoteUsd: 200_000 }]])) }),
  };
  const rows = await sample(state, deps);
  assert.equal(state.OLD, undefined);
  assert.equal(finds.length, 2);
  assert.deepEqual(rows.map((r) => r.mint), ["M0", "M1"]);
  assert.ok(Math.abs(rows[0].usd / 0.0095947 - 1) < 1e-4);
  assert.equal(rows[0].kind, "pump");
});
