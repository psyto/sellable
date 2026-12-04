// What a Percolator market's liquidations cost, from the LiteSVM replay results
// (percolator/sellable_replay.rs, run inside percolator-prog; see percolator/README.md).
//
// Usage: node engine/percolator-report.ts percolator/results/useless_20x.json percolator/results/useless_sellable.json
//
// Per market, over every long the replay opened:
// - shortfall: what liquidated longs lost at the oracle prices they were closed at, beyond their
//   margin. Percolator's insurance fund pays it (checked on two 20x entries: the fund fell by
//   exactly this amount and the maker was paid in full).
// - lagged closes: closes at a market price different from the oracle (Percolator's price lagging
//   behind a fast move). In these runs there were none: the program closed only after the market
//   price had caught up.
// - closed on a rise: notional closed while the price was above the long's entry. Percolator
//   counts open profit as margin only as far as the losing side posted backing (none here).
// - DEX impact: the maker (the LP short against the longs) unwinds its hedge through the DEX exit
//   as the longs are closed. Closes in the same 5-minute bar are sold together:
//   impact = x · x / (R + x), x = closed notional, R = E·(1−L)/L, E the exit width at that time.
// - fees: liquidation fees the market collected. They go to the insurance fund, so the fund's net
//   change is fees − shortfall; the replay records the net, and fees = net + shortfall.

import { readFileSync } from "node:fs";
import { exitWidth, DEFAULT_PARAMS } from "./model.ts";
import { inputsAt } from "./useless-case.ts";

const POS_SCALE = 1e6;
const ATOMS_PER_USD = 1_000;
const NOTIONAL_USD = 100_000;
const L = DEFAULT_PARAMS.loss;
const fmt$ = (x: number) => `${x < 0 ? "-" : ""}$${Math.abs(Math.round(x)).toLocaleString("en-US")}`;

type Event = {
  entry_index: number;
  ts: number;
  entry_price_e6: number;
  closed_q: string;
  market_price_e6: number;
  oracle_price_e6: number;
};
type Result = {
  market: string;
  im_bps: number;
  liq_fee_bps: number;
  max_move_bps_per_slot: number;
  longs_opened: number;
  insurance_end: string;
  liquidations: Event[];
};

const exitAt = new Map<number, number>();
const exit = (ts: number) => {
  if (!exitAt.has(ts)) exitAt.set(ts, exitWidth(inputsAt(ts), DEFAULT_PARAMS).width);
  return exitAt.get(ts)!;
};

const rows: string[][] = [
  ["market", "max lev", "longs", "liquidated", "closed", "insurance paid", "lagged closes", "closed on a rise", "DEX impact", "fees", "fees − impact"],
];
for (const path of process.argv.slice(2)) {
  const r: Result = JSON.parse(readFileSync(path, "utf8"));
  let closed = 0;
  let lagged = 0;
  let onRise = 0;
  const lossByLong = new Map<number, number>();
  const byBar = new Map<number, number>();
  for (const e of r.liquidations) {
    const units = Number(e.closed_q) / POS_SCALE;
    const x = (units * e.oracle_price_e6) / ATOMS_PER_USD;
    closed += x;
    if (e.market_price_e6 !== e.oracle_price_e6) lagged++;
    if (e.oracle_price_e6 > e.entry_price_e6) onRise += x;
    const loss = (units * (e.entry_price_e6 - e.oracle_price_e6)) / ATOMS_PER_USD;
    lossByLong.set(e.entry_index, (lossByLong.get(e.entry_index) ?? 0) + loss);
    byBar.set(e.ts, (byBar.get(e.ts) ?? 0) + x);
  }
  // Margin as the replay posted it: initial margin plus 1% slack.
  const margin = (NOTIONAL_USD * r.im_bps) / 10_000 + NOTIONAL_USD / 100;
  let shortfall = 0;
  let short = 0;
  for (const loss of lossByLong.values()) {
    if (loss > margin) {
      shortfall += loss - margin;
      short++;
    }
  }
  let impact = 0;
  for (const [ts, x] of byBar) {
    const rEff = (exit(ts) * (1 - L)) / L;
    impact += (x * x) / (rEff + x);
  }
  const fees = Number(r.insurance_end) / ATOMS_PER_USD + shortfall;
  rows.push([
    r.market,
    `${(10_000 / r.im_bps).toFixed(1)}x`,
    String(r.longs_opened),
    String(lossByLong.size),
    fmt$(closed),
    `${fmt$(shortfall)} (${short})`,
    `${lagged} of ${r.liquidations.length}`,
    fmt$(onRise),
    fmt$(impact),
    fmt$(fees),
    fmt$(fees - impact),
  ]);
}
const w = rows[0].map((_, i) => Math.max(...rows.map((r) => r[i].length)));
for (const r of rows) console.log(r.map((c, i) => (i === 0 ? c.padEnd(w[i]) : c.padStart(w[i]))).join("  "));
