// Today's inputs for a Solana token without CoinGecko or Jupiter (used when COINGECKO_API_KEY is
// not set; the paid key ends on 2026-12-31 and is not renewed):
//
// - the token list, its pools and the exit width: exit data's hourly Solana reading
//   (https://exit.fabrknt.com/api/v1/solana/sells, computed from the chain: PumpSwap, Meteora DLMM
//   and DLMM Pro, Raydium AMM v4, CPMM and CLMM, Orca Whirlpool). The exit width is what it sells
//   within 5% loss split across up to 3 pools, where Jupiter's router was asked before. A pool's
//   reserve is twice its quote side. Only the tokens on that list can be measured.
// - 5-minute bars: the recorder's prices (scripts/price-sample.mjs, s3 prices/<day>.jsonl), the
//   last 7 days of them, close only (no volume, so no trades estimate). Kept since
//   2026-12-28 05:40 UTC.
// - name, symbol, decimals, mint and freeze authority, top-10 share: the mint on mainnet
//   (engine/chain-token.ts). The top-10 share needs an RPC set in HOLDERS_RPC; without one it is
//   unknown, and the holder stop applies.

import { existsSync, readFileSync } from "node:fs";
import { readCohort } from "./data.ts";
import { chainToken } from "./chain-token.ts";
import type { Bar, Inputs, Pool } from "./model.ts";
import type { TokenMeta } from "./live.ts";
import type { Trending } from "./board.ts";

const EXIT_DATA = process.env.EXIT_DATA ?? "https://exit.fabrknt.com";
const PRICES = process.env.PRICES_URL ?? "https://sellable-board-log-abd4e6.s3.ap-northeast-1.amazonaws.com/prices";
const DEX: Record<string, string> = { pump: "pumpswap", dlmm: "meteora", dpro: "meteora", whirl: "orca", clmm: "raydium-clmm", v4: "raydium", cpmm: "raydium" };

type ExitRow = { mint: string; symbol: string; priceUsd: number; sellableWithin5PctUsd: number; walletsInLastHourSample?: number; pools: { kind: string; pool: string; quote: string; quoteUsd: number }[] };
let exitCache: { at: number; body: { readAt: string; tokens: ExitRow[] } } | null = null;

async function getJson(url: string): Promise<any> {
  const r = await fetch(url, { signal: AbortSignal.timeout(30_000) });
  if (!r.ok) throw new Error(`${url.split("?")[0]}: HTTP ${r.status}`);
  return r.json();
}

/** exit data's latest Solana reading, kept 10 minutes. */
export async function exitReading(): Promise<{ readAt: string; tokens: ExitRow[] }> {
  if (exitCache && Date.now() - exitCache.at < 10 * 60_000) return exitCache.body;
  const body = await getJson(`${EXIT_DATA}/api/v1/solana/sells`);
  exitCache = { at: Date.now(), body };
  return body;
}

// Past days' price files do not change: kept once read. Today's is read again after 4 minutes.
const days = new Map<string, { at: number; rows: { t: number; mint: string; usd: number }[] }>();
async function dayRows(day: string, today: boolean) {
  const hit = days.get(day);
  if (hit && (!today || Date.now() - hit.at < 4 * 60_000)) return hit.rows;
  // PRICES_URL may also be a directory holding a copy (aws s3 sync s3://…/prices <dir>).
  let text = "";
  if (PRICES.startsWith("/")) text = existsSync(`${PRICES}/${day}.jsonl`) ? readFileSync(`${PRICES}/${day}.jsonl`, "utf8") : "";
  else {
    const r = await fetch(`${PRICES}/${day}.jsonl`, { signal: AbortSignal.timeout(30_000) });
    text = r.ok ? await r.text() : "";
  }
  const rows = text.split("\n").filter(Boolean).map((l) => JSON.parse(l));
  days.set(day, { at: Date.now(), rows });
  return rows;
}

/** The recorder's 5-minute prices of `mint` over the last `n` days, as bars (open = high = low = close, no volume). */
export async function recordedBars(mint: string, n = 7): Promise<Bar[]> {
  const now = Date.now();
  const out: Bar[] = [];
  for (let i = n; i >= 0; i--) {
    const day = new Date(now - i * 86400_000).toISOString().slice(0, 10);
    for (const r of await dayRows(day, i === 0)) {
      if (r.mint === mint && r.t * 1000 > now - n * 86400_000) out.push([r.t, r.usd, r.usd, r.usd, r.usd, 0]);
    }
  }
  return out.sort((a, b) => a[0] - b[0]);
}

/** The board's tokens without CoinGecko: exit data's list, in its order (wallets trading in the last hour). */
export async function chainTrending(): Promise<Trending[]> {
  const { tokens } = await exitReading();
  return tokens.map((t) => {
    const deepest = [...t.pools].sort((a, b) => b.quoteUsd - a.quoteUsd)[0];
    return {
      mint: t.mint,
      symbol: t.symbol,
      pool: deepest?.pool ?? "",
      poolName: `${t.symbol} / ${deepest?.quote ?? "?"}`,
      dex: DEX[deepest?.kind] ?? deepest?.kind ?? "",
      poolReserveUsd: Math.round((deepest?.quoteUsd ?? 0) * 2),
      volume24hUsd: 0, // not read from the chain
      priceChange24h: null,
    };
  });
}

export async function chainInputs(address: string): Promise<{ meta: TokenMeta; inputs: Inputs }> {
  const { tokens } = await exitReading();
  const row = tokens.find((t) => t.mint === address);
  if (!row) throw new Error("not in exit data's latest hourly reading: only those tokens can be measured without CoinGecko");
  const pools: Pool[] = row.pools
    .map((p) => ({ address: p.pool, dex: DEX[p.kind] ?? p.kind, quoteMint: p.quote, reserveUsd: p.quoteUsd * 2 }))
    .filter((p) => p.reserveUsd > 100_000)
    .sort((x, y) => y.reserveUsd - x.reserveUsd);
  if (!pools.length) throw new Error("no pool over $100K");
  const [chain, bars5m] = await Promise.all([chainToken(address), recordedBars(address)]);
  if (bars5m.length < 12) throw new Error("fewer than an hour of recorded 5-minute prices");
  const symbol = chain.symbol ?? row.symbol;
  const cohort = [...readCohort("data/raw", [symbol]).values()];
  return {
    meta: {
      address,
      name: chain.name ?? row.symbol,
      symbol,
      imageUrl: null,
      priceUsd: bars5m.at(-1)![4],
      holders: null,
      top10Share: chain.top10Share,
      mainPool: pools[0].address,
    },
    inputs: {
      pools,
      bars5m,
      cohort,
      mintAuthority: chain.mintAuthority,
      freezeAuthority: chain.freezeAuthority,
      // No holder data counts as concentrated: the holder stop applies (the screen says why).
      top10Share: chain.top10Share ?? 1,
      routerExitUsd: row.sellableWithin5PctUsd,
    },
  };
}
