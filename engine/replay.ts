// Replay a real crash: how the exit width and the safe perp settings moved, and what a long
// opened at the peak costs the insurance fund under 20x versus Sellable's settings.
//
// Usage: node engine/replay.ts            (needs: node scripts/fetch-free-data.mjs useless)
//
// Past reserves:
// - Constant-product pools: rebuilt from that pool's trades in the hour before t, the median of
//   four 15-minute samples, assuming Raydium's 0.25% fee
//   (impliedTokenSideUsd; needs node --env-file=.env scripts/fetch-trades.mjs useless).
// - Concentrated pools, and any pool without trade samples: today's reserve scaled by
//   sqrt(price_t / price_now), the value of a constant-product pool whose LPs stayed. Stated in
//   the output.
// - The cohort is the daily bars of other listed tokens, cut at time t (no look-ahead). It holds
//   no dead pools yet; that needs the paid API.

import { existsSync, readFileSync } from "node:fs";
import { readBars, readCohort, readPools, readTradeSamples } from "./data.ts";
import {
  perpSettings,
  exitWidth,
  impliedTokenSideUsd,
  quantile,
  DEFAULT_PARAMS,
  type Bar,
  type Inputs,
  type Pool,
} from "./model.ts";

const DIR = "data/raw/useless";
const PEAK = Date.parse("2026-09-05T17:00:00Z") / 1000;
const NOTIONAL = 100_000; // one long, USD
const OI_CAP = 250_000;

if (!existsSync(`${DIR}/pools.json`)) {
  console.error("Run: node scripts/fetch-free-data.mjs useless");
  process.exit(1);
}

const poolsNow = readPools(`${DIR}/pools.json`).filter((p) => p.reserveUsd > 100_000);
const series = new Map(poolsNow.map((p) => [p.address, readBars(`${DIR}/${p.address}_m5.json`)]));
const main = series.get(poolsNow[0].address)!;

// Combined 5-minute bars: price from the deepest pool, volume summed across pools.
const volAt = new Map<number, number>();
for (const bars of series.values()) for (const b of bars) volAt.set(b[0], (volAt.get(b[0]) ?? 0) + b[5]);
const combined: Bar[] = main.map((b) => [b[0], b[1], b[2], b[3], b[4], volAt.get(b[0]) ?? b[5]]);

// Trade samples per pool, for the depth rebuilt from trades.
const samples = new Map(poolsNow.map((p) => [p.address, readTradeSamples(`${DIR}/${p.address}_trades.json`)]));
const fromTrades = new Set([...samples].filter(([, s]) => s.length).map(([a]) => a));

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

const cohortAll = readCohort("data/raw", ["USELESS"]);
const pNowFromPools = readPoolsPrice();

function readPoolsPrice(): number {
  // Today's price, to scale today's reserves back in time.
  const j = JSON.parse(readFileSync(`${DIR}/pools.json`, "utf8"));
  return Number(j.data[0].attributes.base_token_price_usd);
}

function inputsAt(t: number): Inputs {
  const bars5m = combined.filter((b) => b[0] <= t && b[0] > t - 7 * 86400);
  const p = bars5m.at(-1)![4];
  const pools: Pool[] = poolsNow.map((pool) => ({
    ...pool,
    reserveUsd: reserveFromTrades(pool.address, t) || pool.reserveUsd * Math.sqrt(p / pNowFromPools),
  }));
  const cohort = [...cohortAll.values()].map((bars) => bars.filter((b) => b[0] < t));
  return { pools, bars5m, cohort, mintAuthority: false, freezeAuthority: false, top10Share: 0.3 };
}

const fmt$ = (x: number) => `$${Math.round(x).toLocaleString("en-US")}`;
const fmtT = (t: number) => new Date(t * 1000).toISOString().slice(5, 16).replace("T", " ");

console.log("USELESS, 5-minute bars from the free GeckoTerminal API");
console.log(`pools: ${poolsNow.map((p) => `${p.dex} ${fmt$(p.reserveUsd)}`).join(", ")} (today)`);
console.log(
  `past reserves: ${poolsNow
    .map((p) => `${p.dex} ${fromTrades.has(p.address) ? "rebuilt from trades" : "today's, scaled by sqrt(price)"}`)
    .join(", ")}`
);
console.log(`cohort: ${cohortAll.size} other tokens, daily bars, cut at each time (no dead pools yet)\n`);

const main0 = poolsNow[0];
console.log(`time (UTC)   price    ${main0.dex} pool   exit@5% (reserves / trades)   MM    IM   max lev`);
for (let t = PEAK - 24 * 3600; t <= PEAK + 24 * 3600; t += 4 * 3600) {
  const inp = inputsAt(t);
  const s = perpSettings(inp, OI_CAP);
  const e = s.exit;
  console.log(
    `${fmtT(t)}  ${inp.bars5m.at(-1)![4].toFixed(3)}  ${fmt$(inp.pools[0].reserveUsd).padStart(12)}  ${fmt$(e.width).padStart(9)} (${fmt$(e.reserves)} / ${fmt$(e.trades)})`.padEnd(
      72
    ) + `${(s.maintenanceMarginBps / 100).toFixed(0).padStart(3)}%  ${(s.initialMarginBps / 100).toFixed(0).padStart(3)}%  ${s.maxLeverage.toFixed(1)}x`
  );
}

// Settings as they would have been set at the peak.
const atPeak = perpSettings(inputsAt(PEAK), OI_CAP);
console.log(
  `\nSellable at the peak (OI cap ${fmt$(OI_CAP)}): MM ${atPeak.maintenanceMarginBps} bps, IM ${atPeak.initialMarginBps} bps, ` +
    `liquidation fee ${atPeak.liquidationFeeBps} bps, max move ${atPeak.maxPriceMoveBpsPerSlot} bps/slot, max ${atPeak.maxLeverage.toFixed(1)}x`
);

type Market = { name: string; imBps: number; mmBps: number; feeBps: number };
const markets: Market[] = [
  { name: "20x market", imBps: 500, mmBps: 250, feeBps: 50 },
  {
    name: "Sellable",
    imBps: atPeak.initialMarginBps,
    mmBps: atPeak.maintenanceMarginBps,
    feeBps: atPeak.liquidationFeeBps,
  },
];

console.log(`\nA ${fmt$(NOTIONAL)} long opened at the peak, ${fmtT(PEAK)}:`);
const path = combined.filter((b) => b[0] >= PEAK && b[0] <= PEAK + 48 * 3600);
const p0 = path[0][4];
for (const m of markets) {
  const margin = (NOTIONAL * m.imBps) / 10_000;
  let result = "never liquidated in 48 h";
  for (let i = 0; i < path.length - 1; i++) {
    // Mark on the 5-minute close: single-tick wicks in the free data are not prices a market
    // would liquidate on.
    const mark = path[i][4];
    const value = NOTIONAL * (mark / p0);
    const equity = margin + value - NOTIONAL;
    if (equity >= (value * m.mmBps) / 10_000) continue;
    // Liquidated on the next bar: sell the position through that moment's exit.
    const next = path[i + 1];
    const sellPrice = next[4];
    const sellValue = NOTIONAL * (sellPrice / p0);
    const e = exitWidth(inputsAt(next[0]), DEFAULT_PARAMS).width;
    const rEff = (e * (1 - DEFAULT_PARAMS.loss)) / DEFAULT_PARAMS.loss;
    const impact = sellValue / (rEff + sellValue);
    const after = margin + sellValue * (1 - impact) - NOTIONAL - (sellValue * m.feeBps) / 10_000;
    result =
      `liquidated ${fmtT(next[0])} at ${sellPrice.toFixed(3)} (${((sellPrice / p0 - 1) * 100).toFixed(1)}%), ` +
      `impact ${(impact * 100).toFixed(1)}%, ` +
      (after >= 0 ? `trader keeps ${fmt$(after)}, insurance pays $0` : `shortfall ${fmt$(-after)} paid by the insurance fund`);
    break;
  }
  console.log(`  ${m.name.padEnd(11)} margin ${fmt$(margin).padStart(8)}: ${result}`);
}
