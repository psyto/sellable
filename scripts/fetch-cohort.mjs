// Fetch the comparison cohort's daily bars from the free GeckoTerminal API (no key): for each
// token, its deepest pool's daily closes. The crash quantiles (engine/model.ts crashQuantile)
// read them; the replay cuts them at its own time, so nothing later leaks in.
//
// Usage: node [--env-file=.env] scripts/fetch-cohort.mjs   -> data/raw/d_<SYMBOL>.json (git-ignored)
//
// The free API serves the last 180 days only, so a fetch on another day gives another window and
// slightly different quantiles. The numbers in the docs use the bars fetched on 3 Dec 2026. Each
// token's deepest pool can also change over time.

import { mkdir, writeFile } from "node:fs/promises";

// With COINGECKO_API_KEY set (node --env-file=.env ...), the same onchain endpoints come from
// CoinGecko's paid API, whose rate limit lets this finish in a minute or two instead of 40.
const KEY = process.env.COINGECKO_API_KEY;
const BASE = KEY ? "https://pro-api.coingecko.com/api/v3/onchain" : "https://api.geckoterminal.com/api/v2";
const HEADERS = KEY ? { "x-cg-pro-api-key": KEY } : { Accept: "application/json;version=20230302" };
const GAP = KEY ? 150 : 2500; // ms between calls: the free API allows 30 calls a minute
// Listed Solana tokens with pools over $100K on 3 Dec 2026. No dead pools yet (that needs the
// paid API's pool search by creation time).
const COHORT = [
  ["ACT", "GJAFwWjJ3vnTsrQVabjBVK2TYB1YtRCQXRDfDgUnpump"],
  ["AI16Z", "HeLp6NuQkmYB4pYWo2zYs22mESHXPQYzXbB8n4V98jwC"],
  ["ALCH", "HNg5PYJmtqcmzXrv6S9zP1CDKk5BgDuyFBxbvNApump"],
  ["ARC", "61V8vBaqAGMpgDQi4JcAwo1dmBGHsyhzodcPqnEVpump"],
  ["BOME", "ukHH6c7mMyiWCf1b9pnWe25TSpkDDt3H5pQZgZ74J82"],
  ["CHILLGUY", "Df6yfrKC8kZE3KNkrHERKzAetSxbrWeniQfyJY4Jpump"],
  ["CLOUD", "CLoUDKc4Ane7HeQcPpE3YHnznRxhMimJ4MyaUqyHFzAu"],
  ["DRIFT", "DriFtupJYLTosbwoN8koMbEYSx54aFAVLddWsbksjwg7"],
  ["FARTCOIN", "9BB6NFEcjBCtnNLFko2FqVQBq8HHM13kCyYcdQbgpump"],
  ["FWOG", "A8C3xuqscfmyLrte3VmTqrAq8kgMASius9AFNANwpump"],
  ["GOAT", "CzLSujWBLFsSjncfkh59rUFqvafWcY5tzedWJSuypump"],
  ["GRASS", "Grass7B4RdKfBCjTKgSqnXkqjwiGvQyFbuSCUJr3XXjs"],
  ["GRIFFAIN", "KENJSUYLASHUMfHyy5o4Hp2FdNqZg1AsUPhfH2kYvEP"],
  ["HOUSE", "4UMZhe2DXEtp2Ak6aFcR3niddx2A2N1zATQEoQ36N6Vc"],
  ["JELLYJELLY", "FeR8VBqNRSUD5NtXAj2n3j1dAHkZHfyDktKuLXD4pump"],
  ["KMNO", "KMNo3nJsBXfcpJTVhZcXLW7RmTwTt4GVFE7suUBo9sS"],
  ["KORI", "2Juy2VpY8kiGzaAF5NL77sGh9fVQbDmAJEwknYaUHqv2"],
  ["LAUNCHCOIN", "Ey59PH7Z4BFU4HjyKnyMdWt5GGN76KazTAwQihoUXRnk"],
  ["MELANIA", "FUAfBo2jgks6gB4Z4LfZkqSZgzNucisEHqnNebaRxM1P"],
  ["MEW", "MEW1gQWJ3nEXg2qgERiKu7FAFj79PHvQVREQUzScPP5"],
  ["MICHI", "AywAYdNJnSLSXwKWYxDciPjqGRnwp4iZdQptuuQTpump"],
  ["MOODENG", "ED5nyyWEzpPPiWimP8vYm7sD7TD3LAt3Q3gRTWHzPJBY"],
  ["PENGU", "2zMMhcVQEXDtdE6vsFS7S7D5oUodfJHE8vd1gnBouauv"],
  ["PIPPIN", "Dfh5DzRgSvvCFDoYc2ciTkMrbDfRKybA4SoFbPmApump"],
  ["PNUT", "2qEHjDLDLbuBgRYvsxhc5D6uDWAivNFZGan56P1tpump"],
  ["POPCAT", "7GCihgDB8fe6KNjn2MYtkzZcRjQy3t9GHdC8uHYmW2hr"],
  ["PUMP", "pumpCmXqMfrsAkQ5r49WcJnRayYRqmXz6ae8H7H9Dfn"],
  ["RAY", "4k3Dyjzvzp8eMZWUXbBCjEvwSkkk59S5iCNLY3QrkX6R"],
  ["SPX", "J3NKxxXZcnNiMjKw9hYb2K4LUxgwB6t1FtPtQVsv3KFr"],
  ["SWARMS", "74SBV4zDXxTRgv1pEMoECskKBkZHc2yGPnc7GYVepump"],
  ["TNSR", "TNSRxcUxoT9xBG3de7PiJyTDYu7kskLqcpddxnEJAS6"],
  ["TROLL", "5UUH9RTDiSpq6HKS6bp4NdU9PNJpXRXuiw6ShBTBhgH2"],
  ["TRUMP", "6p6xgHyF7AeE6TZkSmFsko444wqoP15icUSqi2jfGiPN"],
  ["USELESS", "Dz9mQ9NzkBcCsuGPFJ3r1bS4wgqKMHBPiVuniW8Mbonk"],
  ["VINE", "6AJcP7wuLwmRYLBNbi825wgguaPsWzPBEHcHndpRpump"],
  ["WIF", "EKpQGSJtjMFqKZ9KQanSqYXRcF8fBopzLHYxdM65zcjm"],
  ["ZBCN", "ZBCNpuD7YMXzTHB2fhGkGi78MNsHGLRXUhRewNRm9RU"],
  ["ZEREBRO", "8x5VqbHA8D7NkD52uNuS5nnt3PwA8pLD34ymskeSo2Wn"],
];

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

await mkdir("data/raw", { recursive: true });
for (const [symbol, mint] of COHORT) {
  const pools = await get(`/networks/solana/tokens/${mint}/pools?page=1`);
  const deepest = pools.data.sort((a, b) => Number(b.attributes.reserve_in_usd) - Number(a.attributes.reserve_in_usd))[0];
  if (!deepest) { console.log(symbol, "no pool"); continue; }
  // The token may be either side of the pool; ask for its own price.
  const side = deepest.relationships.base_token.data.id === `solana_${mint}` ? "base" : "quote";
  // With a key: the paid API goes further back, so keep what the free API serves, the latest 183
  // daily bars (today's open bar included); checked on 6 Dec 2026, the same days and closes.
  const bars = await get(`/networks/solana/pools/${deepest.attributes.address}/ohlcv/day?limit=1000&currency=usd&token=${side}`);
  if (KEY) bars.data.attributes.ohlcv_list = bars.data.attributes.ohlcv_list.sort((a, b) => b[0] - a[0]).slice(0, 183);
  await writeFile(`data/raw/d_${symbol}.json`, JSON.stringify(bars));
  console.log(symbol, bars.data.attributes.ohlcv_list.length, "days");
}
