// Fetch replay data from the free GeckoTerminal API (CoinGecko's onchain data, no key).
// The free API serves only the past 180 days, so run this before a case ages out.
//
// Usage: node [--env-file=.env] scripts/fetch-free-data.mjs [case]   (default: useless)
// Writes data/raw/<case>/{pools.json, <pool>_m5.json, <pool>_h1.json} (git-ignored).

import { mkdir, writeFile } from "node:fs/promises";

// With COINGECKO_API_KEY set (node --env-file=.env ...), the same onchain endpoints come from
// CoinGecko's paid API, whose rate limit lets this finish in a minute or two instead of 40.
const KEY = process.env.COINGECKO_API_KEY;
const BASE = KEY ? "https://pro-api.coingecko.com/api/v3/onchain" : "https://api.geckoterminal.com/api/v2";
const HEADERS = KEY ? { "x-cg-pro-api-key": KEY } : { Accept: "application/json;version=20230302" };
const GAP = KEY ? 150 : 2500; // ms between calls: the free API allows 30 calls a minute
const CASES = {
  useless: {
    token: "Dz9mQ9NzkBcCsuGPFJ3r1bS4wgqKMHBPiVuniW8Mbonk",
    from: "2026-08-29T00:00:00Z",
    to: "2026-09-09T00:00:00Z",
  },
  vine: {
    token: "6AJcP7wuLwmRYLBNbi825wgguaPsWzPBEHcHndpRpump",
    from: "2026-11-07T00:00:00Z",
    to: "2026-11-19T00:00:00Z",
  },
};

const name = process.argv[2] ?? "useless";
const c = CASES[name];
if (!c) throw new Error(`unknown case ${name}; known: ${Object.keys(CASES).join(", ")}`);

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
async function get(path) {
  for (let attempt = 0; attempt < 6; attempt++) {
    let res;
    try {
      res = await fetch(BASE + path, { headers: HEADERS, signal: AbortSignal.timeout(30_000) });
    } catch (e) {
      // a dropped connection or a timeout: wait and try again instead of losing the run
      console.error(`\n${e.cause?.code ?? e.name} on ${path.slice(0, 60)}; retrying`);
      await sleep(5000 * (attempt + 1));
      continue;
    }
    await sleep(GAP);
    if (res.status === 429 || res.status >= 500) {
      await sleep(30000);
      continue;
    }
    if (!res.ok) throw new Error(`${res.status} ${path}: ${(await res.text()).slice(0, 200)}`);
    try {
      return await res.json();
    } catch (e) {
      console.error(`\n${e.cause?.code ?? e.name} reading ${path.slice(0, 60)}; retrying`);
      await sleep(5000 * (attempt + 1));
    }
  }
  throw new Error(`gave up after 6 tries: ${path}`);
}

const dir = `data/raw/${name}`;
await mkdir(dir, { recursive: true });

const pools = await get(`/networks/solana/tokens/${c.token}/pools?page=1`);
await writeFile(`${dir}/pools.json`, JSON.stringify(pools));
const top = pools.data
  .filter((p) => Number(p.attributes.reserve_in_usd) > 100_000)
  .map((p) => p.attributes.address);
console.log("pools over $100K:", top.length);

const from = Date.parse(c.from) / 1000;
const to = Date.parse(c.to) / 1000;

async function series(pool, timeframe, aggregate, step) {
  const rows = new Map();
  for (let before = to; before > from; before -= step * 1000) {
    const d = await get(
      `/networks/solana/pools/${pool}/ohlcv/${timeframe}?aggregate=${aggregate}&limit=1000&before_timestamp=${before}&currency=usd&token=base`
    );
    for (const r of d.data.attributes.ohlcv_list) if (r[0] >= from && r[0] < to) rows.set(r[0], r);
  }
  return [...rows.values()].sort((a, b) => a[0] - b[0]);
}

for (const pool of top) {
  const m5 = await series(pool, "minute", 5, 300);
  const h1 = await series(pool, "hour", 1, 3600);
  await writeFile(`${dir}/${pool}_m5.json`, JSON.stringify(m5));
  await writeFile(`${dir}/${pool}_h1.json`, JSON.stringify(h1));
  console.log(pool, "m5", m5.length, "h1", h1.length);
}
