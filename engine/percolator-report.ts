// What a Percolator market's liquidations cost, from the LiteSVM replay results
// (percolator/sellable_replay.rs, run inside percolator-prog; see percolator/README.md).
// The columns are defined in engine/percolator-costs.ts.
//
// Usage: node engine/percolator-report.ts percolator/results/useless_20x.json percolator/results/useless_sellable.json

import { readFileSync } from "node:fs";
import { costs, type Result } from "./percolator-costs.ts";

const fmt$ = (x: number) => `${x < 0 ? "-" : ""}$${Math.abs(Math.round(x)).toLocaleString("en-US")}`;

const rows: string[][] = [
  ["market", "max lev", "longs", "liquidated", "closed", "insurance paid", "lagged closes", "closed on a rise", "DEX impact", "fees", "fees − impact"],
];
for (const path of process.argv.slice(2)) {
  const r: Result = JSON.parse(readFileSync(path, "utf8"));
  const c = costs(r);
  rows.push([
    r.market,
    `${(10_000 / r.im_bps).toFixed(1)}x`,
    String(r.longs_opened),
    String(c.liquidated),
    fmt$(c.closed),
    `${fmt$(c.shortfall)} (${c.bankrupt.size})`,
    `${c.lagged} of ${r.liquidations.length}`,
    fmt$(c.onRise),
    fmt$(c.impact),
    fmt$(c.fees),
    fmt$(c.fees - c.impact),
  ]);
}
const w = rows[0].map((_, i) => Math.max(...rows.map((r) => r[i].length)));
for (const r of rows) console.log(r.map((c, i) => (i === 0 ? c.padEnd(w[i]) : c.padStart(w[i]))).join("  "));
