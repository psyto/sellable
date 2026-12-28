// Today's inputs for any Solana token, from CoinGecko's onchain API (needs COINGECKO_API_KEY).
//
// - pools: every pool of the token over $100K, as CoinGecko lists them now;
// - 5-minute bars: the deepest pool, last 7 days (two or three calls);
// - name, symbol, decimals, mint and freeze authority: from the mint on mainnet (engine/chain-token.ts);
// - top-10 holders' share: from mainnet when the RPC answers getTokenLargestAccounts (the public
//   one refuses it), else CoinGecko's token info. Both count pools and locks as holders, so either
//   can overstate concentration; the model's limit (50%) is applied to it as is.
// - cohort: the daily bars saved under data/raw (git-ignored), except the token itself.
// - exit width: measured on Jupiter's router (engine/jupiter.ts); the pool and trading estimates
//   are still computed and shown beside it.

import { readCohort } from "./data.ts";
import { routerExitUsd } from "./jupiter.ts";
import { chainToken } from "./chain-token.ts";
import { chainInputs } from "./chain-live.ts";
import type { Bar, Inputs, Pool } from "./model.ts";

const BASE = "https://pro-api.coingecko.com/api/v3/onchain";

/** CoinGecko is not there to ask: no key, or the key refused (the paid plan ends 2026-12-31). */
export function geckoGone(e: unknown): boolean {
  return /COINGECKO_API_KEY is not set|CoinGecko 40[13] /.test(String((e as Error)?.message ?? e));
}

export async function get(path: string, signal?: AbortSignal): Promise<any> {
  const key = process.env.COINGECKO_API_KEY;
  if (!key) throw new Error("COINGECKO_API_KEY is not set (node --env-file=.env ...)");
  const timeout = AbortSignal.timeout(20_000);
  const res = await fetch(BASE + path, { headers: { "x-cg-pro-api-key": key }, signal: signal ? AbortSignal.any([signal, timeout]) : timeout });
  if (!res.ok) throw new Error(`CoinGecko ${res.status} on ${path.split("?")[0]}`);
  return res.json();
}

export type TokenMeta = {
  address: string;
  name: string;
  symbol: string;
  imageUrl: string | null;
  priceUsd: number;
  holders: number | null;
  top10Share: number | null;
  mainPool: string;
};

/** `signal` cancels the lookup: every request after it is aborted. Without CoinGecko (no key or
 * the key refused), the inputs come from the chain alone (engine/chain-live.ts). */
export async function liveInputs(address: string, signal?: AbortSignal): Promise<{ meta: TokenMeta; inputs: Inputs }> {
  try {
    return await geckoInputs(address, signal);
  } catch (e) {
    if (geckoGone(e)) return chainInputs(address);
    throw e;
  }
}

async function geckoInputs(address: string, signal?: AbortSignal): Promise<{ meta: TokenMeta; inputs: Inputs }> {
  const [info, poolsJson, chain] = await Promise.all([
    get(`/networks/solana/tokens/${address}/info`, signal),
    get(`/networks/solana/tokens/${address}/pools?page=1`, signal),
    chainToken(address),
  ]);
  const a = info.data.attributes;
  const pools: Pool[] = poolsJson.data
    .map((p: any) => ({
      address: p.attributes.address,
      dex: p.relationships.dex.data.id,
      // The token on the other side of the pool, whichever side the requested token is on.
      quoteMint: String(
        (p.relationships.base_token.data.id === `solana_${address}` ? p.relationships.quote_token : p.relationships.base_token).data.id
      ).replace(/^solana_/, ""),
      reserveUsd: Number(p.attributes.reserve_in_usd),
    }))
    .filter((p: Pool) => p.reserveUsd > 100_000)
    .sort((x: Pool, y: Pool) => y.reserveUsd - x.reserveUsd);
  if (!pools.length) throw new Error("no pool over $100K");
  const main = pools[0].address;
  // The token may be either side of its deepest pool; ask for that side's price.
  const mainRaw = poolsJson.data.find((p: any) => p.attributes.address === main);
  const side = mainRaw.relationships.base_token.data.id === `solana_${address}` ? "base" : "quote";

  const now = Math.floor(Date.now() / 1000);
  const from = now - 7 * 86400;
  const rows = new Map<number, Bar>();
  for (let before = now; before > from; before -= 1000 * 300) {
    const d = await get(
      `/networks/solana/pools/${main}/ohlcv/minute?aggregate=5&limit=1000&before_timestamp=${before}&currency=usd&token=${side}`
    , signal);
    const list: Bar[] = d.data.attributes.ohlcv_list;
    for (const r of list) if (r[0] > from) rows.set(r[0], r);
    if (list.length < 1000) break;
  }
  const bars5m = [...rows.values()].sort((x, y) => x[0] - y[0]);
  if (bars5m.length < 12) throw new Error("fewer than an hour of 5-minute bars");

  const routerExit = await routerExitUsd(address, chain.decimals, bars5m.at(-1)![4], 0.05, 5, signal);
  const symbol = chain.symbol ?? String(a.symbol).replace(/^\$/, "").toUpperCase();
  const cohort = [...readCohort("data/raw", [symbol]).values()];
  const top10 = a.holders?.distribution_percentage?.top_10;
  const top10Share = chain.top10Share ?? (top10 != null ? Number(top10) / 100 : null);
  return {
    meta: {
      address,
      name: chain.name ?? a.name,
      symbol,
      imageUrl: a.image_url ?? null,
      priceUsd: bars5m.at(-1)![4],
      holders: a.holders?.count ?? null,
      top10Share,
      mainPool: main,
    },
    inputs: {
      pools,
      bars5m,
      cohort,
      mintAuthority: chain.mintAuthority,
      freezeAuthority: chain.freezeAuthority,
      // No holder data counts as concentrated: the holder stop applies (the screen says why).
      top10Share: top10Share ?? 1,
      routerExitUsd: routerExit,
    },
  };
}
