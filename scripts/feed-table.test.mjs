import { test } from "node:test";
import assert from "node:assert/strict";
import { ltvTable, SHARES_BPS } from "./feed-table.mjs";

const rows = (ltvs) => ({ max_ltv_when_exit_is: SHARES_BPS.map((bps, i) => ({ exit_share: bps / 10_000, max_ltv: ltvs[i] })) });

test("the table is in bps, rounded down, never rising and never above the max LTV", () => {
  const t = ltvTable(rows([0.6, 0.5384, 0.5299, 0.531, 0.4891, 0.4631, 0.4314, 0.3916, 0.3392, 0.2648]), 5464);
  assert.deepEqual(t, [5464, 5384, 5299, 5299, 4891, 4631, 4314, 3916, 3392, 2648]);
});

test("no table, a short one or other shares: an error, so the keeper skips the write and keeps the stored table", () => {
  assert.throws(() => ltvTable(null, 5000));
  assert.throws(() => ltvTable({}, 5000));
  assert.throws(() => ltvTable({ max_ltv_when_exit_is: rows([0.5, 0.4]).max_ltv_when_exit_is.slice(0, 2) }, 5000));
  const shifted = rows(Array(10).fill(0.3));
  shifted.max_ltv_when_exit_is[4].exit_share = 0.75;
  assert.throws(() => ltvTable(shifted, 5000));
  const nan = rows(Array(10).fill(0.3));
  nan.max_ltv_when_exit_is[2].max_ltv = null;
  assert.throws(() => ltvTable(nan, 5000));
});
