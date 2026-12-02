// Day-1 check: can we rebuild a pool's past liquidity from CoinGecko?
// The demo's key scene ("the exit narrows as the price falls") needs reserve history,
// and the free API only returns today's reserve_in_usd.
//
// Usage: COINGECKO_API_KEY=... node scripts/check-liquidity-history.mjs [pool ...]
// Default pools: USELESS on Raydium, Orca, Meteora (crash 2026-09-05 17:00 → 09-06 09:00 UTC).

const BASE = "https://pro-api.coingecko.com/api/v3";
const KEY = process.env.COINGECKO_API_KEY;
if (!KEY) {
  console.error("Set COINGECKO_API_KEY (see .env.example).");
  process.exit(1);
}

const pools = process.argv.slice(2).length
  ? process.argv.slice(2)
  : [
      "Q2sPHPdUWFMg7M7wwrQKLrn619cAucfRsmhVJffodSp", // Raydium
      "HsQGWEh3ib6w59rBh5n1jXmi8VXFBqKEjxozL6PGfcgb", // Orca
      "8ztFxjFPfVUtEf4SLSapcFj8GW2dxyUA9no2bLPq7H7V", // Meteora
    ];

const CRASH_START = Date.parse("2026-09-05T17:00:00Z") / 1000;
const CRASH_END = Date.parse("2026-09-06T09:00:00Z") / 1000;

async function get(path) {
  const res = await fetch(BASE + path, { headers: { "x-cg-pro-api-key": KEY } });
  const text = await res.text();
  let body;
  try {
    body = JSON.parse(text);
  } catch {
    body = text.slice(0, 300);
  }
  return { status: res.status, body };
}

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

for (const pool of pools) {
  console.log(`\n=== ${pool}`);
  const info = await get(`/onchain/networks/solana/pools/${pool}`);
  const a = info.body?.data?.attributes ?? {};
  console.log("pool:", info.status, a.name, "reserve_in_usd now:", a.reserve_in_usd);

  // Endpoint listed as Analyst+ in the endpoint overview; parameters not yet confirmed.
  const ev = await get(`/onchain/networks/solana/pools/${pool}/liquidity_events`);
  console.log("liquidity_events:", ev.status);
  const rows = Array.isArray(ev.body?.data) ? ev.body.data : [];
  if (rows.length) {
    console.log("  rows:", rows.length, "first keys:", Object.keys(rows[0].attributes ?? rows[0]));
    const ts = rows
      .map((r) => r.attributes?.block_timestamp ?? r.attributes?.timestamp)
      .filter(Boolean)
      .map((t) => Date.parse(t) / 1000);
    if (ts.length) {
      console.log(
        "  range:",
        new Date(Math.min(...ts) * 1000).toISOString(),
        "→",
        new Date(Math.max(...ts) * 1000).toISOString(),
        "| covers crash window:",
        Math.min(...ts) <= CRASH_START && Math.max(...ts) >= CRASH_END ? "yes (in this page)" : "not in this page"
      );
    }
  } else {
    console.log("  body:", JSON.stringify(ev.body).slice(0, 300));
  }

  // Fallback signal: trades over the crash window (Analyst+ range endpoint).
  const tr = await get(
    `/onchain/networks/solana/pools/${pool}/trades/range?from=${CRASH_START}&to=${CRASH_END}`
  );
  const trows = Array.isArray(tr.body?.data) ? tr.body.data : [];
  console.log("trades/range:", tr.status, "rows:", trows.length, trows.length ? "" : JSON.stringify(tr.body).slice(0, 200));
  await sleep(500);
}
