// Checks the pool depth Sellable rebuilds from trades (engine/model.ts, impliedTokenSideUsd) against
// the reserve CoinGecko publishes for the same pool right now.
//
// Usage: node --env-file=.env scripts/check-depth-from-trades.ts [pool] [token]
//   default: USELESS's main Raydium pool (constant product)

import { impliedTokenSideUsd, type Trade } from "../engine/model.ts";

const BASE = "https://pro-api.coingecko.com/api/v3";
const KEY = process.env.COINGECKO_API_KEY;
if (!KEY) throw new Error("Set COINGECKO_API_KEY (see .env.example), e.g. node --env-file=.env ...");
const pool = process.argv[2] ?? "Q2sPHPdUWFMg7M7wwrQKLrn619cAucfRsmhVJffodSp";
const token = process.argv[3] ?? "Dz9mQ9NzkBcCsuGPFJ3r1bS4wgqKMHBPiVuniW8Mbonk";

async function get(path: string) {
  const r = await fetch(BASE + path, { headers: { "x-cg-pro-api-key": KEY! }, signal: AbortSignal.timeout(20_000) });
  if (!r.ok) throw new Error(`${path}: HTTP ${r.status}`);
  return r.json();
}

const info = (await get(`/onchain/networks/solana/pools/${pool}`)).data.attributes;
const rows = (await get(`/onchain/networks/solana/pools/${pool}/trades`)).data.map((d: { attributes: Record<string, string> }) => d.attributes);
// Newest first from the API; oldest first here, as in scripts/fetch-trades.mjs.
const trades: Trade[] = rows
  .reverse()
  .filter((r: Record<string, unknown>) => !r.is_anomalous)
  .map((r: Record<string, string>) => {
    const buy = r.to_token_address === token;
    return [
      Date.parse(r.block_timestamp) / 1000,
      buy ? -Number(r.to_token_amount) : Number(r.from_token_amount),
      Number(buy ? r.price_to_in_currency_token : r.price_from_in_currency_token),
      Number(buy ? r.price_to_in_usd : r.price_from_in_usd),
    ] as Trade;
  });

const rebuilt = 2 * impliedTokenSideUsd(trades);
const published = Number(info.reserve_in_usd);
const span = trades.length ? (trades.at(-1)![0] - trades[0][0]) / 60 : 0;
console.log(`pool       ${info.name} (${pool.slice(0, 6)}…)`);
console.log(`trades     ${trades.length} over ${span.toFixed(0)} min`);
console.log(`rebuilt    $${(rebuilt / 1e6).toFixed(3)}M  (2 × token side from consecutive same-direction trades)`);
console.log(`published  $${(published / 1e6).toFixed(3)}M  (CoinGecko reserve_in_usd)`);
console.log(`difference ${(((rebuilt - published) / published) * 100).toFixed(1)}%`);
