// Replay a real crash: how the exit width and the safe perp settings moved, and what a long
// opened at the peak costs the insurance fund under 20x versus Sellable's settings.
//
// Usage: node engine/replay.ts            (needs: node scripts/fetch-free-data.mjs useless)
// Data and its approximations: engine/useless-case.ts.

import { perpSettings, exitWidth, DEFAULT_PARAMS } from "./model.ts";
import { PEAK, poolsNow, combined, fromTrades, cohortAll, inputsAt } from "./useless-case.ts";

const NOTIONAL = 100_000; // one long, USD
const OI_CAP = 250_000;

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
