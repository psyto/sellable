// The price recorder: every 5 minutes, each followed token's price from its deepest pool on
// mainnet (scripts/pools.mjs: pump AMM, Meteora DLMM and Raydium CLMM against SOL, USDC or USDT),
// so that Sellable's volatility can come from the chain instead of CoinGecko's 5-minute bars.
// Run by the recorder on AWS (recorder/lambda.mjs, job "prices"), which keeps the state and the
// rows in S3.
//
// Followed: the tokens on Sellable's board and on exit data's Solana list (both public), kept for
// 7 days after either last listed them. A token's pools are looked up again every 6 hours, at most
// two tokens a run (getProgramAccounts is limited on the public RPC); every token's accounts are
// read each run in a few batched calls. A token with no such pool is followed but gets no price.
//
// Usage by hand: node scripts/price-sample.mjs [state.json]   (prints the rows, updates the file)

import { readFileSync, writeFileSync, existsSync } from "node:fs";
import { findPools, readPoolsMany, spotUsd } from "./pools.mjs";

const SITE = process.env.SELLABLE_SITE ?? "https://sellable-perps.fly.dev";
const EXIT_DATA = process.env.EXIT_DATA ?? "https://exit.fabrknt.com";
const KEEP_SECONDS = 7 * 86400;
const LOOKUP_EVERY = 6 * 3600;
const LOOKUPS_PER_RUN = 2;

async function json(url) {
  const r = await fetch(url, { signal: AbortSignal.timeout(30_000) });
  if (!r.ok) throw new Error(`${url}: HTTP ${r.status}`);
  return r.json();
}

/** The mints listed now: Sellable's board and exit data's Solana list. A list that fails is skipped. */
export async function listedMints() {
  const out = new Map();
  const [board, exit] = await Promise.allSettled([json(`${SITE}/api/board`), json(`${EXIT_DATA}/api/v1/solana/sells`)]);
  if (board.status === "fulfilled") for (const r of board.value.rows ?? []) out.set(r.mint, r.symbol ?? null);
  if (exit.status === "fulfilled") for (const t of exit.value.tokens ?? []) if (!out.get(t.mint)) out.set(t.mint, t.symbol ?? null);
  return out;
}

/**
 * One run: `state` (mint -> { symbol, seenAt, foundAt, found }) is updated in place; returns the
 * rows { t, mint, symbol, usd, pool, kind, quote_usd } of the tokens priced.
 * `deps` for tests: { listed, find, read, now }.
 */
export async function sample(state, deps = {}) {
  const now = deps.now ?? Math.floor(Date.now() / 1000);
  const listed = await (deps.listed ?? listedMints)();
  for (const [mint, symbol] of listed) state[mint] = { ...state[mint], symbol: symbol ?? state[mint]?.symbol ?? null, seenAt: now };
  for (const [mint, s] of Object.entries(state)) if (now - s.seenAt > KEEP_SECONDS) delete state[mint];

  // Pools looked up again, the oldest first.
  const due = Object.entries(state).filter(([, s]) => !s.found || now - s.foundAt > LOOKUP_EVERY).sort(([, a], [, b]) => (a.foundAt ?? 0) - (b.foundAt ?? 0));
  for (const [mint, s] of due.slice(0, LOOKUPS_PER_RUN)) {
    try {
      s.found = await (deps.find ?? findPools)(mint);
      s.foundAt = now;
    } catch (e) {
      s.error = String(e.message).slice(0, 120);
    }
  }

  const rows = [];
  const priced = Object.entries(state).filter(([, s]) => s.found && s.found.pump.length + s.found.dlmm.length + s.found.clmm.length);
  if (!priced.length) return rows;
  const r = await (deps.read ?? readPoolsMany)(priced.map(([mint, s]) => ({ mint, found: s.found })));
  for (const [mint, s] of priced) {
    const decimals = r.got.get(mint)?.data[44];
    const deepest = r.pools.get(mint)?.[0];
    if (decimals == null || !deepest) continue;
    const usd = spotUsd(deepest, r.got, decimals, r.solUsd);
    if (usd == null) continue;
    rows.push({ t: now, mint, symbol: s.symbol, usd: Number(usd.toPrecision(8)), pool: deepest.address, kind: deepest.kind, quote_usd: Math.round(deepest.quoteUsd), slot: r.slot });
  }
  return rows;
}

if (import.meta.url === `file://${process.argv[1]}`) {
  const file = process.argv[2] ?? "price-state.json";
  const state = existsSync(file) ? JSON.parse(readFileSync(file, "utf8")) : {};
  const rows = await sample(state);
  writeFileSync(file, JSON.stringify(state));
  for (const r of rows) console.log(JSON.stringify(r));
  console.error(`${rows.length} priced of ${Object.keys(state).length} followed`);
}
