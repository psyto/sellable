// What a Percolator market's liquidations cost, from one LiteSVM replay result
// (percolator/sellable_replay.rs; see percolator/README.md). Shared by the printed report
// (engine/percolator-report.ts) and the screen's crash replay (engine/export-replay.ts).
//
// Over every long the replay opened:
// - shortfall: what liquidated longs lost at the oracle prices they were closed at, beyond their
//   margin. Percolator's insurance fund pays it (checked on the 20x entries run alone: the fund fell
//   by exactly this amount and the maker was paid in full).
// - lagged closes: closes at a market price different from the oracle.
// - closed on a rise: notional closed while the price was above the long's entry.
// - DEX impact: the maker unwinds its hedge through the DEX exit as the longs are closed. Closes in
//   the same 5-minute bar are sold together: impact = x · x / (R + x), x = closed notional,
//   R = E·(1−L)/L, E the exit width at that time.
// - fees: liquidation fees the market collected. They go to the insurance fund, so the fund's net
//   change is fees − shortfall; the replay records the net, and fees = net + shortfall.

import { exitWidth, DEFAULT_PARAMS } from "./model.ts";
import { inputsAt } from "./useless-case.ts";

export const POS_SCALE = 1e6;
export const ATOMS_PER_USD = 1_000;
const NOTIONAL_USD = 100_000;
const L = DEFAULT_PARAMS.loss;

export type Event = {
  entry_index: number;
  entry_ts: number;
  ts: number;
  entry_price_e6: number;
  closed_q: string;
  left_q: string;
  market_price_e6: number;
  oracle_price_e6: number;
};
export type Result = {
  market: string;
  mm_bps: number;
  im_bps: number;
  liq_fee_bps: number;
  max_move_bps_per_slot: number;
  longs_opened: number;
  insurance_end: string;
  liquidations: Event[];
  // Each long's own market before and after it (the runs from fd8c0c8 on record them).
  ledgers?: { entry_index: number; before: { maker_q: string; price: number; insurance: string }; after: { insurance: string } }[];
};

/**
 * One 5-minute bar with closes in it. Fees: each long's are what its own market's insurance fund
 * gained plus the long's shortfall (a bankrupt long pays none), spread over that long's closes by
 * notional. Runs without ledgers spread the total over all closes by notional instead.
 */
export type BarCost = { ts: number; closed: number; impact: number; fees: number; shortfall: number };

// The exit the impact is priced with: the model's (the smaller of the pool and trading
// estimates), or with SELLABLE_EXIT=reserves the pool estimate alone, for a case whose settings
// were computed that way.
const RESERVES_ONLY = process.env.SELLABLE_EXIT === "reserves";
const exitAt = new Map<number, number>();
const exit = (ts: number) => {
  if (!exitAt.has(ts)) {
    const e = exitWidth(inputsAt(ts), DEFAULT_PARAMS);
    exitAt.set(ts, RESERVES_ONLY ? e.reserves : e.width);
  }
  return exitAt.get(ts)!;
};

export function costs(r: Result) {
  let closed = 0;
  let lagged = 0;
  let onRise = 0;
  const lossByLong = new Map<number, number>();
  const closedByLong = new Map<number, number>();
  const lastTs = new Map<number, number>();
  const byBar = new Map<number, BarCost>();
  const bar = (ts: number) => {
    if (!byBar.has(ts)) byBar.set(ts, { ts, closed: 0, impact: 0, fees: 0, shortfall: 0 });
    return byBar.get(ts)!;
  };
  for (const e of r.liquidations) {
    const units = Number(e.closed_q) / POS_SCALE;
    const x = (units * e.oracle_price_e6) / ATOMS_PER_USD;
    closed += x;
    if (e.market_price_e6 !== e.oracle_price_e6) lagged++;
    if (e.oracle_price_e6 > e.entry_price_e6) onRise += x;
    const loss = (units * (e.entry_price_e6 - e.oracle_price_e6)) / ATOMS_PER_USD;
    lossByLong.set(e.entry_index, (lossByLong.get(e.entry_index) ?? 0) + loss);
    closedByLong.set(e.entry_index, (closedByLong.get(e.entry_index) ?? 0) + x);
    lastTs.set(e.entry_index, e.ts);
    bar(e.ts).closed += x;
  }
  // Margin as the replay posted it: initial margin plus 1% slack.
  const margin = (NOTIONAL_USD * r.im_bps) / 10_000 + NOTIONAL_USD / 100;
  let shortfall = 0;
  const bankrupt = new Set<number>();
  const shortByLong = new Map<number, number>();
  for (const [i, loss] of lossByLong) {
    if (loss > margin) {
      shortfall += loss - margin;
      bankrupt.add(i);
      shortByLong.set(i, loss - margin);
      bar(lastTs.get(i)!).shortfall += loss - margin;
    }
  }
  let impact = 0;
  for (const b of byBar.values()) {
    const rEff = (exit(b.ts) * (1 - L)) / L;
    b.impact = (b.closed * b.closed) / (rEff + b.closed);
    impact += b.impact;
  }
  const fees = Number(r.insurance_end) / ATOMS_PER_USD + shortfall;
  if (r.ledgers) {
    const feesByLong = new Map(
      r.ledgers.map((l) => [l.entry_index, (Number(l.after.insurance) - Number(l.before.insurance)) / ATOMS_PER_USD + (shortByLong.get(l.entry_index) ?? 0)])
    );
    for (const e of r.liquidations) {
      const x = ((Number(e.closed_q) / POS_SCALE) * e.oracle_price_e6) / ATOMS_PER_USD;
      bar(e.ts).fees += ((feesByLong.get(e.entry_index) ?? 0) * x) / closedByLong.get(e.entry_index)!;
    }
  } else {
    for (const b of byBar.values()) b.fees = closed ? (fees * b.closed) / closed : 0;
  }
  return {
    closed,
    lagged,
    onRise,
    shortfall,
    bankrupt,
    liquidated: lossByLong.size,
    impact,
    fees,
    bars: [...byBar.values()].sort((a, b) => a.ts - b.ts),
  };
}
