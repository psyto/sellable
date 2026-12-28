// The long-tail board: the tokens trending on Solana right now (CoinGecko's trending pools), each
// with how much of it can actually be sold and the leverage and loan-to-value that survive it.
// Trading volume is not exit: a pool can trade $2M a day and hold $30K.

import { get, geckoGone } from "./live.ts";
import { chainTrending } from "./chain-live.ts";
import { SOL, USDC, USDT } from "./model.ts";

// Quote tokens: a pool's other side, never the token on the board.
const QUOTES = new Set([SOL, USDC, USDT]);

export type Trending = {
  mint: string;
  symbol: string; // as the pool's name gives it
  pool: string;
  poolName: string;
  dex: string;
  poolReserveUsd: number; // the trending pool's own reserve, both sides
  volume24hUsd: number; // traded through that pool in 24 h
  priceChange24h: number | null; // percent
};

/** The tokens of Solana's trending pools, most trending first, one entry per token. Without
 * CoinGecko: exit data's Solana list, read from the chain (engine/chain-live.ts). */
export async function trendingSolanaTokens(pages = 2): Promise<Trending[]> {
  const out = new Map<string, Trending>();
  try {
    for (let page = 1; page <= pages; page++) addTrending(out, await get(`/networks/solana/trending_pools?page=${page}&duration=24h`));
  } catch (e) {
    if (geckoGone(e)) return chainTrending();
    throw e;
  }
  return [...out.values()];
}

/** Adds one page of CoinGecko's trending pools: the non-quote side of each pool, first seen first. */
export function addTrending(out: Map<string, Trending>, j: any): void {
  for (const p of j.data ?? []) {
    const base = String(p.relationships.base_token.data.id).replace(/^solana_/, "");
    const quote = String(p.relationships.quote_token.data.id).replace(/^solana_/, "");
    const mint = QUOTES.has(base) ? quote : base;
    if (QUOTES.has(mint) || out.has(mint)) continue;
    const a = p.attributes;
    const names = String(a.name).split(" / ");
    out.set(mint, {
      mint,
      symbol: (mint === base ? names[0] : names[1] ?? names[0]).trim(),
      pool: a.address,
      poolName: a.name,
      dex: p.relationships.dex.data.id,
      poolReserveUsd: Number(a.reserve_in_usd),
      volume24hUsd: Number(a.volume_usd?.h24 ?? 0),
      priceChange24h: a.price_change_percentage?.h24 != null ? Number(a.price_change_percentage.h24) : null,
    });
  }
}
