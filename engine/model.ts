// Sellable's shared model: exit width, crash base rate, and the limits they imply.
// Pure functions, no I/O. Used for both the lending LTV and perp market settings.
// Definitions and known weaknesses: docs/ltv-model.md.

/** [unix seconds, open, high, low, close, volume USD], ascending by time. */
export type Bar = [number, number, number, number, number, number];

export type Pool = {
  address: string;
  dex: string; // GeckoTerminal dex id, e.g. "raydium", "orca", "meteora", "raydium-clmm"
  quoteMint: string;
  reserveUsd: number;
};

export const SOL = "So11111111111111111111111111111111111111112";
export const USDC = "EPjFWdd5AufqSSqeM2qN1xzybapC8G4wEGGkZwyTDt1v";
export const USDT = "Es9vMFrzaCERmJfrF4H2FYD4KCoNkY11McCe8BenwNYB";
const DEEP_QUOTES = new Set([SOL, USDC, USDT]);

/** Pools whose depth near the price is not constant product. */
export function isConcentrated(dex: string): boolean {
  return /clmm|whirlpool|dlmm|^orca$|^meteora$/.test(dex);
}

/**
 * Exit width from reserves: USD sellable while losing at most `loss` (fraction) to price impact.
 * Constant product: the average impact of selling x into a pool holding R (USD, token side) is
 * x / (R + x), so x = R * loss / (1 - loss). Concentrated pools get the haircut `h`.
 * Only pools quoted in SOL, USDC or USDT count: a token-to-token pool falls with the token.
 */
export function exitWidthFromReserves(pools: Pool[], loss: number, h = 0.5): number {
  let sum = 0;
  for (const p of pools) {
    if (!DEEP_QUOTES.has(p.quoteMint)) continue;
    const tokenSide = p.reserveUsd / 2;
    sum += (isConcentrated(p.dex) ? h : 1) * ((tokenSide * loss) / (1 - loss));
  }
  return sum;
}

/**
 * Exit width from trading (Amihud): lambda = median of |log return| / volume per bar, the price
 * impact per USD traded. Selling x costs about lambda * x, so loss L allows x = L / lambda.
 */
export function exitWidthFromTrades(bars: Bar[], loss: number): number {
  const lambdas: number[] = [];
  for (let i = 1; i < bars.length; i++) {
    const v = bars[i][5];
    const r = Math.abs(Math.log(bars[i][4] / bars[i - 1][4]));
    if (v > 0 && Number.isFinite(r) && r > 0) lambdas.push(r / v);
  }
  if (lambdas.length < 10) return 0;
  return loss / quantile(lambdas, 0.5);
}

/**
 * One trade in one pool: [unix seconds, tokens added to the pool (a sell is positive, a buy
 * negative), average price in the quote token, price in USD]. Consecutive trades, oldest first.
 */
export type Trade = [number, number, number, number];

/**
 * A constant-product pool's token side in USD, rebuilt from its trades. Adding dx tokens to a pool
 * holding B moves the log price by about -2·dx/B, and a trade's average price (before the fee) is
 * the geometric mean of the prices before and after it. So between two consecutive trades
 *   log(avg_{i+1} / avg_i) = -(dx_i + dx_{i+1}) / B,
 * and each pair gives one estimate of B.
 * - The fee is taken out of each price first (a buy pays it on top, a sell receives less).
 * - Only pairs in the same direction are used: a buy followed by a sell (a sandwich, an arbitrage
 *   round trip) nets out to almost no flow, so any leftover price noise turns into a tiny B.
 * - The median keeps out pairs broken by a missing trade or the order inside a block.
 * Returns 0 with fewer than `minPairs` usable pairs. Concentrated pools give their depth near the
 * price instead, which is not their reserve.
 */
export function impliedTokenSideUsd(trades: Trade[], fee = 0.0025, minPairs = 20): number {
  const mid = (t: Trade) => t[2] / (t[1] < 0 ? 1 + fee : 1 - fee);
  const est: number[] = [];
  for (let i = 1; i < trades.length; i++) {
    const a = trades[i - 1];
    const b = trades[i];
    if (Math.sign(a[1]) !== Math.sign(b[1])) continue;
    const dl = Math.log(mid(b) / mid(a));
    const added = a[1] + b[1];
    if (!Number.isFinite(dl) || Math.abs(dl) < 1e-7 || Math.sign(dl) !== -Math.sign(added)) continue;
    est.push((-added / dl) * b[3]);
  }
  return est.length >= minPairs ? quantile(est, 0.5) : 0;
}

/** Daily volatility from bars of `barSeconds` (log returns of closes). */
export function dailyVol(bars: Bar[], barSeconds: number): number {
  const r: number[] = [];
  for (let i = 1; i < bars.length; i++) {
    const x = Math.log(bars[i][4] / bars[i - 1][4]);
    if (Number.isFinite(x)) r.push(x);
  }
  if (r.length < 2) return 0;
  const m = r.reduce((a, b) => a + b, 0) / r.length;
  const v = r.reduce((a, b) => a + (b - m) ** 2, 0) / (r.length - 1);
  return Math.sqrt(v * (86400 / barSeconds));
}

/** Linear-interpolated quantile, q in [0, 1]. */
export function quantile(xs: number[], q: number): number {
  if (!xs.length) return NaN;
  const s = [...xs].sort((a, b) => a - b);
  const pos = (s.length - 1) * q;
  const lo = Math.floor(pos);
  const hi = Math.ceil(pos);
  return s[lo] + (s[hi] - s[lo]) * (pos - lo);
}

/**
 * Max drawdowns over windows of `days` daily bars, from each day's close to the lowest low in the
 * window. One sample per start day per token.
 */
export function drawdowns(dailyBarsByToken: Bar[][], days: number): number[] {
  const out: number[] = [];
  const n = Math.max(1, Math.round(days));
  for (const bars of dailyBarsByToken) {
    for (let i = 0; i + n < bars.length; i++) {
      let low = Infinity;
      for (let j = i + 1; j <= i + n; j++) low = Math.min(low, bars[j][3]);
      out.push(Math.max(0, 1 - low / bars[i][4]));
    }
  }
  return out;
}

/**
 * Crash base rate: the drawdown over `days` that a share `alpha` of the cohort exceeded.
 * Between whole days it interpolates; under one day it scales the one-day value by sqrt(days),
 * a stand-in until intraday cohort data is in. Capped at 1.
 */
export function crashQuantile(cohort: Bar[][], days: number, alpha: number): number {
  const at = (n: number) => {
    const dd = drawdowns(cohort, n);
    return dd.length ? quantile(dd, 1 - alpha) : NaN;
  };
  // Daily bars only give whole days; interpolate between them.
  const lo = Math.floor(days);
  const hi = Math.ceil(days);
  const q = days < 1 ? at(1) * Math.sqrt(Math.max(days, 0)) : lo === hi ? at(lo) : at(lo) + (at(hi) - at(lo)) * (days - lo);
  // No sample that long (or no cohort): assume the worst, also under a day, rather than scale it.
  return Number.isFinite(q) ? Math.min(1, q) : 1;
}

export type Inputs = {
  pools: Pool[];
  bars5m: Bar[]; // trailing window for volatility and the Amihud bound
  cohort: Bar[][]; // daily bars of comparable tokens
  mintAuthority: boolean;
  freezeAuthority: boolean;
  top10Share: number; // excluding pools and locks
  /**
   * USD a router sells now at the same average loss, measured by quoting it (engine/jupiter.ts).
   * When set it is the exit width: the two estimates above are only for times a router cannot be
   * asked about (a replay). Checked on 7 tokens on 4 Dec 2026, the trading estimate was 3 to 10
   * times below the router and the reserve estimate up to 24 times below where a token's depth is
   * spread over many venues (scripts/check-exit-vs-jupiter.ts).
   */
  routerExitUsd?: number;
};

export type Params = {
  loss: number; // price-impact budget for a liquidation (fraction)
  alpha: number; // tail probability for the crash quantile
  c: number; // SmartLTV confidence factor
  h: number; // haircut for concentrated pools
  maxTop10: number;
  minExitUsd: number; // below this, no limit at all
};

export const DEFAULT_PARAMS: Params = {
  loss: 0.05,
  alpha: 0.01,
  c: 2,
  h: 0.5,
  maxTop10: 0.5,
  minExitUsd: 10_000,
};

export type Exit = { reserves: number; trades: number; router: number | null; width: number };

export function exitWidth(inp: Inputs, p: Params): Exit {
  const reserves = exitWidthFromReserves(inp.pools, p.loss, p.h);
  const trades = exitWidthFromTrades(inp.bars5m, p.loss);
  const router = inp.routerExitUsd ?? null;
  const estimate = trades > 0 ? Math.min(reserves, trades) : reserves;
  return { reserves, trades, router, width: router ?? estimate };
}

export type Stop = "mint-authority" | "freeze-authority" | "holders" | "thin" | null;

export function hardStop(inp: Inputs, exit: Exit, p: Params): Stop {
  if (inp.mintAuthority) return "mint-authority";
  if (inp.freezeAuthority) return "freeze-authority";
  if (inp.top10Share > p.maxTop10) return "holders";
  if (exit.width < p.minExitUsd) return "thin";
  return null;
}

/** Days to sell `sizeUsd` through an exit of `widthUsd`, assuming pools refill once a day. */
export function daysToSell(sizeUsd: number, widthUsd: number): number {
  return widthUsd > 0 ? sizeUsd / widthUsd : Infinity;
}

export type Lending = {
  stop: Stop;
  exit: Exit;
  sigmaDaily: number;
  days: number;
  crash: number;
  ltvVol: number;
  ltvCrash: number;
  ltv: number;
};

/** Loan-to-value for a lending market that will accept up to `capUsd` of this collateral. */
export function lendingLtv(inp: Inputs, capUsd: number, p: Params = DEFAULT_PARAMS): Lending {
  const exit = exitWidth(inp, p);
  const stop = hardStop(inp, exit, p);
  const sigmaDaily = dailyVol(inp.bars5m, 300);
  const days = daysToSell(capUsd, exit.width);
  const crash = Number.isFinite(days) ? crashQuantile(inp.cohort, days, p.alpha) : 1;
  const ltvVol = Math.exp(-p.c * sigmaDaily * Math.sqrt(days)) - p.loss;
  const ltvCrash = 1 - crash - p.loss;
  const ltv = stop ? 0 : Math.max(0, Math.min(ltvVol, ltvCrash));
  return { stop, exit, sigmaDaily, days, crash, ltvVol, ltvCrash, ltv };
}

/**
 * Exit shares the LTV is also given at, in bps of the exit: a lending program that measures the
 * exit itself (lend/: the pools counted in the borrow) looks up the LTV at the share it finds,
 * taking the largest listed share at or below it, and 0 under the last.
 */
export const LTV_EXIT_SHARES_BPS = [9500, 9000, 8500, 8000, 7000, 6000, 5000, 4000, 3000, 2000] as const;

/**
 * The max LTV if the exit were only each share of what was measured: the same model with a
 * thinner exit (more days to sell the cap, so a deeper crash and a wider volatility bound). Never
 * rising as the share falls, never above the LTV at the full exit.
 */
export function ltvByExitShare(inp: Inputs, capUsd: number, p: Params = DEFAULT_PARAMS): number[] {
  const full = lendingLtv(inp, capUsd, p);
  let prev = full.ltv;
  return LTV_EXIT_SHARES_BPS.map((bps) => {
    const ltv = full.stop ? 0 : lendingLtv({ ...inp, routerExitUsd: (full.exit.width * bps) / 10_000 }, capUsd, p).ltv;
    prev = Math.min(prev, ltv);
    return prev;
  });
}

export const SLOTS_PER_SECOND = 2.5; // ~400 ms slots

export type Perp = {
  stop: Stop;
  exit: Exit;
  days: number; // time to sell the whole OI cap through the exit (for reference)
  liquidationHours: number;
  liquidationImpact: number; // impact of selling the OI cap through the exit in one go (fraction)
  maintenanceMarginBps: number;
  initialMarginBps: number;
  liquidationFeeBps: number;
  maxPriceMoveBpsPerSlot: number;
  maxLeverage: number;
  oiCapUsd: number;
};

export type PerpOptions = {
  /** How long the venue takes to liquidate a position, start to finish. */
  liquidationHours?: number;
  /** Oracle delay a new position must survive before it can be liquidated at all. */
  delayHours?: number;
  /** Margin for liquidators on top of the price impact. */
  liquidatorMarginBps?: number;
};

/**
 * Perp market settings for a venue that closes liquidated positions at the oracle price
 * (Percolator: the program closes against the opposite side; the maker on that side unwinds its
 * hedge through the DEX exit):
 * - the liquidation fee pays for the exit: the price impact of selling the whole OI cap through
 *   the exit in one go, plus a margin for liquidators. It should go to whoever unwinds;
 * - maintenance margin covers the crash quantile over the venue's liquidation time, plus the fee,
 *   so the trader's equity at the trigger still pays both and the insurance fund pays nothing;
 * - initial margin adds the crash quantile over the oracle delay on top;
 * - the per-slot price clamp must let the price follow the fastest observed 5-minute move.
 * The liquidation time is the venue's, not the time to sell the OI through the DEX: Percolator
 * closes at the oracle price, and the DEX cost is the fee's job (percolator/README.md).
 */
export function perpSettings(
  inp: Inputs,
  oiCapUsd: number,
  opts: PerpOptions = {},
  p: Params = DEFAULT_PARAMS
): Perp {
  const liquidationHours = opts.liquidationHours ?? 12;
  const delayHours = opts.delayHours ?? 1;
  const liquidatorMarginBps = opts.liquidatorMarginBps ?? 25;
  const exit = exitWidth(inp, p);
  const stop = hardStop(inp, exit, p);
  const days = daysToSell(oiCapUsd, exit.width);
  // Selling x into a pool that loses L on E costs x/(R+x) with R = E(1-L)/L (constant product).
  const r = exit.width > 0 ? (exit.width * (1 - p.loss)) / p.loss : 0;
  const liquidationImpact = r > 0 ? oiCapUsd / (r + oiCapUsd) : 1;
  const fee = liquidationImpact + liquidatorMarginBps / 10_000;
  const mm = crashQuantile(inp.cohort, liquidationHours / 24, p.alpha) + fee;
  const im = mm + crashQuantile(inp.cohort, delayHours / 24, p.alpha);
  const moves: number[] = [];
  for (let i = 1; i < inp.bars5m.length; i++) {
    moves.push(Math.abs(inp.bars5m[i][4] / inp.bars5m[i - 1][4] - 1));
  }
  const fastest = moves.length ? quantile(moves, 0.999) : 0;
  const slotsPerBar = 300 * SLOTS_PER_SECOND;
  const bps = (x: number) => Math.min(10_000, Math.ceil(x * 10_000));
  const initialMarginBps = stop ? 10_000 : bps(Math.min(1, im));
  return {
    stop,
    exit,
    days,
    liquidationHours,
    liquidationImpact,
    maintenanceMarginBps: stop ? 10_000 : bps(Math.min(1, mm)),
    initialMarginBps,
    liquidationFeeBps: bps(Math.min(1, fee)),
    maxPriceMoveBpsPerSlot: Math.max(1, Math.ceil(((fastest * 10_000) / slotsPerBar) * 2)),
    maxLeverage: 10_000 / initialMarginBps,
    oiCapUsd,
  };
}
