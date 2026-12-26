import { test } from "node:test";
import assert from "node:assert/strict";
import {
  exitWidthFromReserves,
  exitWidthFromTrades,
  quantile,
  impliedTokenSideUsd,
  type Trade,
  drawdowns,
  crashQuantile,
  lendingLtv,
  ltvByExitShare,
  LTV_EXIT_SHARES_BPS,
  perpSettings,
  DEFAULT_PARAMS,
  SOL,
  USDC,
  type Bar,
  type Inputs,
} from "./model.ts";

const day = 86400;
const bar = (t: number, c: number, low = c, v = 1000): Bar => [t, c, c, low, c, v];

test("constant-product exit: selling x into reserve R loses x/(R+x) on average", () => {
  // $200K pool = $100K token side; at 10% loss, x = 100K * 0.1 / 0.9.
  const x = exitWidthFromReserves([{ address: "a", dex: "raydium", quoteMint: SOL, reserveUsd: 200_000 }], 0.1);
  assert.ok(Math.abs(x - 11_111.11) < 0.01);
  // Check against the definition: average impact of selling x is x/(R+x) = 0.1.
  assert.ok(Math.abs(x / (100_000 + x) - 0.1) < 1e-9);
});

test("exit counts only SOL/USDC/USDT pools and haircuts concentrated ones", () => {
  const pools = [
    { address: "a", dex: "raydium", quoteMint: SOL, reserveUsd: 200_000 },
    { address: "b", dex: "orca", quoteMint: USDC, reserveUsd: 200_000 },
    { address: "c", dex: "raydium", quoteMint: "SomeOtherToken111111111111111111111111111111", reserveUsd: 9e9 },
  ];
  const one = exitWidthFromReserves([pools[0]], 0.1);
  assert.ok(Math.abs(exitWidthFromReserves(pools, 0.1, 0.5) - one * 1.5) < 1e-6);
});

test("Amihud exit falls when the same volume moves the price more", () => {
  const calm: Bar[] = Array.from({ length: 50 }, (_, i) => bar(i * 300, 1 + (i % 2) * 0.001, 1, 10_000));
  const wild: Bar[] = Array.from({ length: 50 }, (_, i) => bar(i * 300, 1 + (i % 2) * 0.01, 1, 10_000));
  assert.ok(exitWidthFromTrades(calm, 0.05) > exitWidthFromTrades(wild, 0.05) * 5);
  assert.equal(exitWidthFromTrades(calm.slice(0, 5), 0.05), 0); // too few bars
});

test("pool depth is rebuilt from trades in a constant-product pool", () => {
  // Pool: 1M tokens against 10K SOL, SOL at $200, so the token side is worth $2M. Fee 0.25%.
  const fee = 0.0025;
  let tokens = 1_000_000;
  let quote = 10_000;
  const k = tokens * quote;
  let seed = 7;
  const rand = () => ((seed = (seed * 16807) % 2147483647) / 2147483647);
  const trades: Trade[] = [];
  for (let i = 0; i < 200; i++) {
    const dx = (rand() - 0.5) * 4000; // sell (+) or buy (-) up to 2,000 tokens
    const q = quote - k / (tokens + dx); // quote out for a sell, negative (quote in) for a buy
    tokens += dx;
    quote = k / tokens;
    // The trader pays the fee on top of a buy and receives less on a sell.
    const avg = (q / dx) * (dx < 0 ? 1 + fee : 1 - fee);
    trades.push([i, dx, avg, avg * 200]);
  }
  const usd = impliedTokenSideUsd(trades, fee);
  const truth = quote * 200; // token side = quote side in a constant-product pool
  assert.ok(Math.abs(usd / truth - 1) < 0.03, `${usd} vs ${truth}`);
  assert.equal(impliedTokenSideUsd(trades.slice(0, 5), fee), 0); // too few pairs
});

test("quantile interpolates", () => {
  assert.equal(quantile([0, 10], 0.5), 5);
  assert.equal(quantile([3, 1, 2], 1), 3);
});

test("drawdown runs from a day's close to the lowest low after it", () => {
  const bars: Bar[] = [bar(0, 100), bar(day, 90, 60), bar(2 * day, 95, 80), bar(3 * day, 99)];
  const dd1 = drawdowns([bars], 1);
  assert.deepEqual(dd1.map((x) => +x.toFixed(2)), [0.4, 0.11, 0]);
  assert.equal(+drawdowns([bars], 2)[0].toFixed(2), 0.4);
});

test("crash quantile interpolates between days and scales under a day", () => {
  const bars: Bar[] = Array.from({ length: 40 }, (_, i) => bar(i * day, 100, i % 3 === 0 ? 70 : 95));
  const q1 = crashQuantile([bars], 1, 0.01);
  const q2 = crashQuantile([bars], 2, 0.01);
  const q15 = crashQuantile([bars], 1.5, 0.01);
  assert.ok(q15 >= Math.min(q1, q2) && q15 <= Math.max(q1, q2));
  assert.ok(Math.abs(crashQuantile([bars], 0.25, 0.01) - q1 * 0.5) < 1e-12);
});

function inputs(over: Partial<Inputs> = {}): Inputs {
  const bars5m: Bar[] = Array.from({ length: 300 }, (_, i) => bar(i * 300, 1 + 0.01 * Math.sin(i), 1, 50_000));
  const cohort: Bar[][] = [Array.from({ length: 60 }, (_, i) => bar(i * day, 100, i % 5 === 0 ? 50 : 90))];
  return {
    pools: [{ address: "a", dex: "raydium", quoteMint: SOL, reserveUsd: 2_000_000 }],
    bars5m,
    cohort,
    mintAuthority: false,
    freezeAuthority: false,
    top10Share: 0.2,
    ...over,
  };
}

test("hard stops give no loan and no leverage", () => {
  for (const over of [{ mintAuthority: true }, { freezeAuthority: true }, { top10Share: 0.9 }, { pools: [] }]) {
    assert.equal(lendingLtv(inputs(over), 50_000).ltv, 0);
    assert.equal(perpSettings(inputs(over), 50_000).maxLeverage, 1);
  }
});

test("LTV is the smaller limit and never negative", () => {
  const r = lendingLtv(inputs(), 50_000);
  assert.equal(r.stop, null);
  assert.equal(r.ltv, Math.max(0, Math.min(r.ltvVol, r.ltvCrash)));
  assert.ok(r.ltv >= 0 && r.ltv < 1);
});

test("a thinner exit never gets a higher LTV, and a share of it gets what that exit would", () => {
  const full = lendingLtv(inputs(), 50_000);
  const t = ltvByExitShare(inputs(), 50_000);
  assert.equal(t.length, LTV_EXIT_SHARES_BPS.length);
  let prev = full.ltv;
  for (const v of t) {
    assert.ok(v <= prev && v >= 0);
    prev = v;
  }
  const half = LTV_EXIT_SHARES_BPS.indexOf(5000);
  assert.ok(t[half] <= lendingLtv(inputs({ routerExitUsd: full.exit.width / 2 }), 50_000).ltv + 1e-12);
  assert.ok(t[half] < full.ltv);
  assert.deepEqual(ltvByExitShare(inputs({ mintAuthority: true }), 50_000), LTV_EXIT_SHARES_BPS.map(() => 0));
});

test("a bigger position gets a lower LTV and less leverage", () => {
  const small = lendingLtv(inputs(), 10_000);
  const big = lendingLtv(inputs(), 5_000_000);
  assert.ok(big.ltv <= small.ltv);
  assert.ok(perpSettings(inputs(), 5_000_000).maxLeverage <= perpSettings(inputs(), 10_000).maxLeverage);
});

test("perp: initial margin sits above maintenance, fee covers the exit's impact", () => {
  const s = perpSettings(inputs(), 250_000);
  assert.ok(s.initialMarginBps > s.maintenanceMarginBps);
  assert.ok(s.liquidationFeeBps >= s.liquidationImpact * 10_000);
  assert.ok(s.maintenanceMarginBps >= s.liquidationFeeBps);
  assert.ok(s.maxPriceMoveBpsPerSlot >= 1);
});

test("perp: a slower venue needs more maintenance margin, a bigger OI cap a bigger fee", () => {
  const fast = perpSettings(inputs(), 250_000, { liquidationHours: 1 });
  const slow = perpSettings(inputs(), 250_000, { liquidationHours: 24 });
  assert.ok(slow.maintenanceMarginBps > fast.maintenanceMarginBps);
  assert.equal(slow.liquidationFeeBps, fast.liquidationFeeBps);
  const big = perpSettings(inputs(), 5_000_000);
  assert.ok(big.liquidationFeeBps > perpSettings(inputs(), 50_000).liquidationFeeBps);
});

test("no cohort sample long enough means assume a total loss", () => {
  assert.equal(crashQuantile([], 1, 0.01), 1);
  // also under a day: the total loss is not scaled down by sqrt(time)
  assert.equal(crashQuantile([], 0.5, 0.01), 1);
  assert.equal(crashQuantile([], 1 / 24, 0.01), 1);
  assert.equal(lendingLtv(inputs({ cohort: [] }), 50_000).ltv, 0);
});

test("a measured router exit replaces the estimates", () => {
  const est = perpSettings(inputs(), 250_000);
  const deeper = perpSettings(inputs({ routerExitUsd: est.exit.width * 4 }), 250_000);
  assert.equal(deeper.exit.width, est.exit.width * 4);
  assert.equal(deeper.exit.reserves, est.exit.reserves); // still reported
  assert.ok(deeper.liquidationFeeBps < est.liquidationFeeBps);
  assert.ok(deeper.maxLeverage >= est.maxLeverage);
});
