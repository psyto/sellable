// A recorded crash: data loading shared by the replays. USELESS (5 Sep 2026) by default;
// SELLABLE_CASE=vine for VINE (15 Nov 2026). Each case needs node scripts/fetch-free-data.mjs <case>
// and, for the past pool depth, node --env-file=.env scripts/fetch-trades.mjs <case>.
//
// Past reserves:
// - Constant-product pools: rebuilt from that pool's trades in the hour before t, the median of
//   four 15-minute samples, assuming Raydium's 0.25% fee
//   (impliedTokenSideUsd; needs node --env-file=.env scripts/fetch-trades.mjs useless).
// - Concentrated pools, and any pool without trade samples: today's reserve scaled by
//   sqrt(price_t / price_now), the value of a constant-product pool whose LPs stayed.
// - The cohort is the daily bars of other listed tokens, cut at time t (no look-ahead). It holds
//   no dead pools yet; that needs the paid API.

import { existsSync, readFileSync } from "node:fs";
import { readBars, readCohort, readPools, readTradeSamples } from "./data.ts";
import { impliedTokenSideUsd, quantile, type Bar, type Inputs, type Pool } from "./model.ts";

const CASES: Record<string, { symbol: string; peak: string; marks: [string, string] }> = {
  // the peak the settings are computed at, and the window of oracle marks for the Percolator replay
  useless: { symbol: "USELESS", peak: "2026-09-05T17:00:00Z", marks: ["2026-09-04T17:00:00Z", "2026-09-07T17:00:00Z"] },
  vine: { symbol: "VINE", peak: "2026-11-15T22:00:00Z", marks: ["2026-11-14T22:00:00Z", "2026-11-17T22:00:00Z"] },
};
export const CASE = process.env.SELLABLE_CASE ?? "useless";
const c = CASES[CASE];
if (!c) throw new Error(`unknown case ${CASE}; known: ${Object.keys(CASES).join(", ")}`);
export const SYMBOL = c.symbol;
export const DIR = `data/raw/${CASE}`;
export const PEAK = Date.parse(c.peak) / 1000;
export const MARKS = c.marks.map((s) => Date.parse(s) / 1000);

if (!existsSync(`${DIR}/pools.json`)) {
  console.error(`Run: node scripts/fetch-free-data.mjs ${CASE}`);
  process.exit(1);
}

export const poolsNow = readPools(`${DIR}/pools.json`).filter((p) => p.reserveUsd > 100_000);
const series = new Map(poolsNow.map((p) => [p.address, readBars(`${DIR}/${p.address}_m5.json`)]));
const main = series.get(poolsNow[0].address)!;

// Combined 5-minute bars: price from the deepest pool, volume summed across pools.
const volAt = new Map<number, number>();
for (const bars of series.values()) for (const b of bars) volAt.set(b[0], (volAt.get(b[0]) ?? 0) + b[5]);
export const combined: Bar[] = main.map((b) => [b[0], b[1], b[2], b[3], b[4], volAt.get(b[0]) ?? b[5]]);

// Trade samples per pool, for the depth rebuilt from trades.
const samples = new Map(poolsNow.map((p) => [p.address, readTradeSamples(`${DIR}/${p.address}_trades.json`)]));
export const fromTrades = new Set([...samples].filter(([, s]) => s.length).map(([a]) => a));

/**
 * Reserve (USD, both sides) rebuilt from the trade samples that ended in the hour up to t: the
 * median over those 15-minute samples. 0 if there are none.
 */
function reserveFromTrades(address: string, t: number): number {
  const sides = (samples.get(address) ?? [])
    .filter((s) => s.to <= t && s.to > t - 3600)
    .map((s) => impliedTokenSideUsd(s.trades))
    .filter((x) => x > 0);
  return sides.length ? 2 * quantile(sides, 0.5) : 0;
}

export const cohortAll = readCohort("data/raw", [SYMBOL]);
const pNowFromPools = readPoolsPrice();

function readPoolsPrice(): number {
  // Today's price, to scale today's reserves back in time.
  const j = JSON.parse(readFileSync(`${DIR}/pools.json`, "utf8"));
  return Number(j.data[0].attributes.base_token_price_usd);
}

export function inputsAt(t: number): Inputs {
  // Only bars that had closed by t: a bar is stamped with its opening time.
  const bars5m = combined.filter((b) => b[0] + 300 <= t && b[0] > t - 7 * 86400);
  const p = bars5m.at(-1)![4];
  const pools: Pool[] = poolsNow.map((pool) => ({
    ...pool,
    reserveUsd: reserveFromTrades(pool.address, t) || pool.reserveUsd * Math.sqrt(p / pNowFromPools),
  }));
  const cohort = [...cohortAll.values()].map((bars) => bars.filter((b) => b[0] + 86400 <= t));
  return { pools, bars5m, cohort, mintAuthority: false, freezeAuthority: false, top10Share: 0.3 };
}

