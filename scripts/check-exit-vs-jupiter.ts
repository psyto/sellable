// How Sellable's exit width compares with what Jupiter's router would actually sell right now.
//
// Usage: node --env-file=.env scripts/check-exit-vs-jupiter.ts [mint ...]
//
// For each token: the exit width at 5% average loss from reserves, from trading (Amihud) with the
// main pool's volume and with every pool's volume, and Jupiter's: the largest sale into SOL whose
// average price is at most 5% below a small sale's (bisection over quotes). Jupiter routes across
// every Solana venue it knows, so it is the closest public stand-in for "what can be sold now".

import { exitWidthFromReserves, exitWidthFromTrades, SOL, type Bar, type Pool } from "../engine/model.ts";

const CG = "https://pro-api.coingecko.com/api/v3/onchain";
const JUP = "https://lite-api.jup.ag/swap/v1/quote";
const LOSS = 0.05;
const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms));
const cg = async (p: string) => {
  const r = await fetch(CG + p, { headers: { "x-cg-pro-api-key": process.env.COINGECKO_API_KEY! } });
  if (!r.ok) throw new Error(`cg ${r.status} ${p.split("?")[0]}`);
  return r.json();
};
const DEFAULT = {
  WIF: "EKpQGSJtjMFqKZ9KQanSqYXRcF8fBopzLHYxdM65zcjm",
  BONK: "DezXAZ8z7PnrnRJjz3wXBoRgixCa6xjnB7YaB1pPB263",
  POPCAT: "7GCihgDB8fe6KNjn2MYtkzZcRjQy3t9GHdC8uHYmW2hr",
  PENGU: "2zMMhcVQEXDtdE6vsFS7S7D5oUodfJHE8vd1gnBouauv",
  FARTCOIN: "9BB6NFEcjBCtnNLFko2FqVQBq8HHM13kCyYcdQbgpump",
  USELESS: "Dz9mQ9NzkBcCsuGPFJ3r1bS4wgqKMHBPiVuniW8Mbonk",
  MOODENG: "ED5nyyWEzpPPiWimP8vYm7sD7TD3LAt3Q3gRTWHzPJBY",
};

async function bars(pool: string): Promise<Bar[]> {
  const now = Math.floor(Date.now() / 1000);
  const rows = new Map<number, Bar>();
  for (let before = now; before > now - 7 * 86400; before -= 300_000) {
    const d = await cg(`/networks/solana/pools/${pool}/ohlcv/minute?aggregate=5&limit=1000&before_timestamp=${before}&currency=usd&token=base`);
    const list: Bar[] = d.data.attributes.ohlcv_list;
    for (const r of list) if (r[0] > now - 7 * 86400) rows.set(r[0], r);
    if (list.length < 1000) break;
  }
  return [...rows.values()].sort((a, b) => a[0] - b[0]);
}

async function quote(mint: string, atoms: bigint): Promise<number> {
  for (let i = 0; i < 4; i++) {
    const r = await fetch(`${JUP}?inputMint=${mint}&outputMint=${SOL}&amount=${atoms}&slippageBps=50`);
    await sleep(1100);
    if (r.status === 429) { await sleep(5000); continue; }
    const j = await r.json();
    if (!j.outAmount) throw new Error(`jupiter: ${JSON.stringify(j).slice(0, 120)}`);
    return Number(j.outAmount);
  }
  throw new Error("jupiter rate limited");
}

/** Largest USD sale whose average price is within LOSS of a $100 sale's. */
async function jupiterWidth(mint: string, decimals: number, priceUsd: number): Promise<number> {
  const atomsFor = (usd: number) => BigInt(Math.round((usd / priceUsd) * 10 ** decimals));
  const unit = (usd: number) => quote(mint, atomsFor(usd)).then((out) => out / usd);
  const ref = await unit(100);
  const lossAt = async (usd: number) => 1 - (await unit(usd)) / ref;
  let lo = 100, hi = 1_000;
  while ((await lossAt(hi)) < LOSS && hi < 1e9) { lo = hi; hi *= 4; }
  for (let i = 0; i < 7; i++) {
    const mid = Math.sqrt(lo * hi);
    if ((await lossAt(mid)) < LOSS) lo = mid; else hi = mid;
  }
  return lo;
}

const args = process.argv.slice(2);
const list: [string, string][] = args.length ? args.map((m) => [m.slice(0, 6), m]) : Object.entries(DEFAULT);
const fmt = (x: number) => `$${Math.round(x).toLocaleString("en-US")}`;
console.log(["token", "pools>$100K", "reserves", "trades (main pool vol)", "trades (all pools vol)", "Jupiter"].join("\t"));
for (const [name, mint] of list) {
  try {
    const info = (await cg(`/networks/solana/tokens/${mint}/info`)).data.attributes;
    const pj = await cg(`/networks/solana/tokens/${mint}/pools?page=1`);
    const pools: Pool[] = pj.data
      .map((p: any) => ({
        address: p.attributes.address,
        dex: p.relationships.dex.data.id,
        quoteMint: String(p.relationships.quote_token.data.id).replace(/^solana_/, ""),
        reserveUsd: Number(p.attributes.reserve_in_usd),
      }))
      .filter((p: Pool) => p.reserveUsd > 100_000)
      .sort((a: Pool, b: Pool) => b.reserveUsd - a.reserveUsd);
    const series = await Promise.all(pools.map((p) => bars(p.address)));
    const main = series[0];
    const vol = new Map<number, number>();
    for (const s of series) for (const b of s) vol.set(b[0], (vol.get(b[0]) ?? 0) + b[5]);
    const combined: Bar[] = main.map((b) => [b[0], b[1], b[2], b[3], b[4], vol.get(b[0]) ?? b[5]]);
    const price = main.at(-1)![4];
    const jup = await jupiterWidth(mint, info.decimals, price);
    console.log([name, pools.length, fmt(exitWidthFromReserves(pools, LOSS)), fmt(exitWidthFromTrades(main, LOSS)), fmt(exitWidthFromTrades(combined, LOSS)), fmt(jup)].join("\t"));
  } catch (e) {
    console.log(`${name}\terror: ${(e as Error).message}`);
  }
}
