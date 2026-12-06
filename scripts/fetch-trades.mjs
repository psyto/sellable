// Fetch trade samples for the replay from CoinGecko's paid onchain API (Analyst plan or above).
// Solana pools have no liquidity-event history in the API, so the replay rebuilds each
// constant-product pool's depth from its trades (engine/model.ts, impliedTokenSideUsd).
//
// Usage: node --env-file=.env scripts/fetch-trades.mjs [case]   (default: useless)
// Needs data/raw/<case>/pools.json from scripts/fetch-free-data.mjs.
// Writes data/raw/<case>/<pool>_trades.json (git-ignored): one sample per 15-minute slice,
// the last ~200 trades of that slice, oldest first.

import { existsSync } from "node:fs";
import { mkdir, readFile, rename, writeFile } from "node:fs/promises";

const BASE = "https://pro-api.coingecko.com/api/v3";
const KEY = process.env.COINGECKO_API_KEY;
if (!KEY) {
  console.error("Set COINGECKO_API_KEY (see .env.example), e.g. node --env-file=.env ...");
  process.exit(1);
}

const CASES = {
  useless: {
    token: "Dz9mQ9NzkBcCsuGPFJ3r1bS4wgqKMHBPiVuniW8Mbonk",
    from: "2026-09-04T16:00:00Z", // 25 h before the 09-05 17:00 peak
    to: "2026-09-07T18:00:00Z", // 49 h after
  },
  vine: {
    token: "6AJcP7wuLwmRYLBNbi825wgguaPsWzPBEHcHndpRpump",
    from: "2026-11-14T21:00:00Z", // 25 h before the 11-15 22:00 peak
    to: "2026-11-17T23:00:00Z", // 49 h after
  },
};
const SLICE = 15 * 60;
const PAGES = 2; // 100 trades per page

const name = process.argv[2] ?? "useless";
const c = CASES[name];
if (!c) throw new Error(`unknown case ${name}; known: ${Object.keys(CASES).join(", ")}`);
const dir = `data/raw/${name}`;
await mkdir(dir, { recursive: true });

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
async function get(path) {
  for (let attempt = 0; attempt < 6; attempt++) {
    let res;
    try {
      res = await fetch(BASE + path, { headers: { "x-cg-pro-api-key": KEY }, signal: AbortSignal.timeout(30_000) });
    } catch (e) {
      // a dropped connection or a timeout: wait and try again instead of losing the run
      console.error(`\n${e.cause?.code ?? e.name} on ${path.slice(0, 60)}; retrying`);
      await sleep(5000 * (attempt + 1));
      continue;
    }
    await sleep(150); // Analyst allows 500 calls/min
    if (res.status === 429 || res.status >= 500) {
      await sleep(15000);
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

// Constant-product pools only: a concentrated pool's trades show depth near the price, not
// its reserve, so the replay keeps those on today's reserve.
const concentrated = /clmm|whirlpool|dlmm|^orca$|^meteora$/;
const pools = JSON.parse(await readFile(`${dir}/pools.json`, "utf8")).data.filter(
  (p) => Number(p.attributes.reserve_in_usd) > 100_000 && !concentrated.test(p.relationships.dex.data.id)
);

const from = Date.parse(c.from) / 1000;
const to = Date.parse(c.to) / 1000;
for (const p of pools) {
  const pool = p.attributes.address;
  const out = `${dir}/${pool}_trades.json`;
  if (existsSync(out)) { console.log(`${pool}: already fetched (${out}); delete it to fetch again`); continue; }
  const samples = [];
  for (let s = from; s < to; s += SLICE) {
    const rows = [];
    let cursor = null;
    for (let page = 0; page < PAGES; page++) {
      const q = `from=${s}&to=${s + SLICE}` + (cursor ? `&cursor=${encodeURIComponent(cursor)}` : "");
      const j = await get(`/onchain/networks/solana/pools/${pool}/trades/range?${q}`);
      rows.push(...(j.data ?? []).map((d) => d.attributes));
      cursor = j.meta?.next_cursor;
      if (!cursor || !j.data?.length) break;
    }
    // The API returns newest first; keep its order (it orders trades inside a block), reversed.
    const trades = rows
      .reverse()
      .filter((r) => !r.is_anomalous)
      .map((r) => {
        const buy = r.to_token_address === c.token;
        return [
          Date.parse(r.block_timestamp) / 1000,
          // tokens added to the pool: a sell adds them, a buy takes them out
          buy ? -Number(r.to_token_amount) : Number(r.from_token_amount),
          Number(buy ? r.price_to_in_currency_token : r.price_from_in_currency_token),
          Number(buy ? r.price_to_in_usd : r.price_from_in_usd),
        ];
      });
    samples.push({ from: s, to: s + SLICE, trades });
    process.stdout.write(`\r${pool.slice(0, 6)} ${new Date(s * 1000).toISOString().slice(5, 16)} ${trades.length} trades   `);
  }
  // written whole, then renamed: an interrupted run never leaves a file the next run would skip
  await writeFile(`${out}.tmp`, JSON.stringify(samples));
  await rename(`${out}.tmp`, out);
  console.log(`\n${pool}: ${samples.length} slices -> ${out}`);
}
