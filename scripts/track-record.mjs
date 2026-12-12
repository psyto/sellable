// The board's track record: what happened to each token after the board first judged it.
//
// Reads the hourly boards kept on the board-log branch (boards/<UTC day>.jsonl, one board a line),
// takes each token at its first appearance, and from the hourly bars of its trending pool
// (CoinGecko's onchain API) measures its deepest fall over the next 24 h and 72 h. Writes the
// result as JSON: tokens given no market against tokens given one, and, for the latter, how many
// fell further than a loan at the max loan-to-value could stand.
//
// Usage: node [--env-file=.env] scripts/track-record.mjs <boards dir> <out.json> [previous.json]
// With a previous result, a token whose windows have all closed is taken from it, not fetched again.
// Without COINGECKO_API_KEY it uses the free API (about 2.5 s a token).

import { existsSync, readdirSync, readFileSync, writeFileSync, renameSync } from "node:fs";
import { join } from "node:path";

const KEY = process.env.COINGECKO_API_KEY;
const BASE = KEY ? "https://pro-api.coingecko.com/api/v3/onchain" : "https://api.geckoterminal.com/api/v2";
const HEADERS = KEY ? { "x-cg-pro-api-key": KEY } : { Accept: "application/json;version=20230302" };
const GAP = KEY ? 150 : 2500;
const HOURS = [24, 72];
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

async function get(path) {
  for (let attempt = 0; attempt < 6; attempt++) {
    await sleep(GAP);
    let res;
    try {
      res = await fetch(BASE + path, { headers: HEADERS, signal: AbortSignal.timeout(30_000) });
    } catch (e) {
      console.error(`  ${e.cause?.code ?? e.name}; retrying`);
      await sleep(5000 * (attempt + 1));
      continue;
    }
    if (res.status === 429 || res.status >= 500) {
      await sleep(5000 * (attempt + 1));
      continue;
    }
    if (!res.ok) throw new Error(`HTTP ${res.status} for ${path}`);
    try {
      return await res.json();
    } catch {
      await sleep(5000 * (attempt + 1));
    }
  }
  throw new Error(`gave up after 6 tries: ${path}`);
}

const [dir, out, previousPath] = process.argv.slice(2);
if (!dir || !out) throw new Error("usage: track-record.mjs <boards dir> <out.json>");

// Each token at its first appearance, with the verdict it got then: "market", the reason it got
// none, or "unmeasured" (the lookup failed), which is left out of the comparison.
const boards = readdirSync(dir)
  .filter((f) => f.endsWith(".jsonl"))
  .sort()
  .flatMap((f) => readFileSync(join(dir, f), "utf8").split("\n").filter(Boolean).map((l) => JSON.parse(l)))
  .sort((a, b) => Date.parse(a.as_of_utc) - Date.parse(b.as_of_utc));
const first = new Map();
for (const b of boards) {
  const t0 = Date.parse(b.as_of_utc) / 1000;
  for (const r of b.rows) {
    if (first.has(r.mint)) continue;
    const verdict = r.error ? "unmeasured" : r.stop ?? (r.maxLeverage != null ? "market" : "unmeasured");
    // What the board saw then: the day's trading, the pool's reserves and what could be sold.
    first.set(r.mint, { mint: r.mint, symbol: r.symbol, pool: r.pool, t0, verdict, maxLeverage: r.maxLeverage, ltv: r.ltv,
      volume24hUsd: r.volume24hUsd ?? null, poolReserveUsd: r.poolReserveUsd ?? null, exitUsd: r.exitUsd ?? null });
  }
}

// Entry: the close of the hour the board was published in (its lookups ran in that hour). The
// window: the h whole hours after it, so nothing before the verdict counts. An hour with no
// trades has no bar and the price carries forward; a window with no trades at all is not counted.
const now = Date.now() / 1000;
const tokens = [];
// A token measured over every window last time (or found unmeasurable once all were due) keeps
// that result: its bars do not change after the fact.
const previous = new Map();
if (previousPath && existsSync(previousPath)) {
  try {
    for (const t of JSON.parse(readFileSync(previousPath, "utf8")).tokens ?? []) {
      const closed = now >= Math.floor(Date.parse(t.t0) / 1000 / 3600) * 3600 + (HOURS.at(-1) + 1) * 3600;
      if (closed && (HOURS.every((h) => t[`fall${h}h`] != null || t[`none${h}h`]) || t.unavailable)) previous.set(t.mint, t);
    }
  } catch {}
}
let reused = 0;
for (const t of first.values()) {
  if (t.verdict === "unmeasured") continue;
  const hour0 = Math.floor(t.t0 / 3600) * 3600;
  const prev = previous.get(t.mint);
  if (prev && Date.parse(prev.t0) / 1000 === t.t0 && prev.verdict === t.verdict) {
    tokens.push({ ...prev, t0: t.t0, pool: t.pool, volume24hUsd: t.volume24hUsd, poolReserveUsd: t.poolReserveUsd, exitUsd: t.exitUsd });
    reused++;
    continue;
  }
  const row = { ...t, unavailable: null };
  tokens.push(row);
  const due = HOURS.filter((h) => now >= hour0 + (h + 1) * 3600);
  if (!due.length) continue; // too recent to say anything yet
  const before = Math.min(Math.floor(now / 3600) * 3600, hour0 + (HOURS.at(-1) + 1) * 3600);
  let bars;
  try {
    const j = await get(`/networks/solana/pools/${t.pool}/ohlcv/hour?aggregate=1&limit=${HOURS.at(-1) + 3}&currency=usd&token=${t.mint}&before_timestamp=${before}`);
    bars = (j.data?.attributes?.ohlcv_list ?? []).map(([ts, o, h, l, c]) => ({ ts, l, c })).sort((a, b) => a.ts - b.ts);
  } catch (e) {
    row.unavailable = `fetch failed: ${e.message.slice(0, 80)}`;
    console.error(`${t.symbol}: ${row.unavailable}`);
    continue;
  }
  const entryBar = bars.find((b) => b.ts === hour0);
  if (!entryBar || !(entryBar.c > 0)) {
    row.unavailable = "no trades in the board's hour";
    console.error(`${t.symbol}: ${row.unavailable}`);
    continue;
  }
  row.entry = entryBar.c;
  for (const h of due) {
    const win = bars.filter((b) => b.ts > hour0 && b.ts <= hour0 + h * 3600);
    if (!win.length) {
      row[`none${h}h`] = "no trades in the window";
      continue;
    }
    row[`fall${h}h`] = Math.min(0, Math.min(...win.map((b) => b.l)) / entryBar.c - 1);
    // Where it ended, so that one wick in a thin pool is not the whole story.
    row[`end${h}h`] = win.at(-1).c / entryBar.c - 1;
  }
  console.log(`${t.symbol.padEnd(12)} ${t.verdict.padEnd(15)} ${HOURS.map((h) => (row[`fall${h}h`] == null ? "  -" : `${(row[`fall${h}h`] * 100).toFixed(0)}%`).padStart(5)).join(" ")}`);
}

const median = (xs) => {
  if (!xs.length) return null;
  const s = [...xs].sort((a, b) => a - b);
  const m = Math.floor(s.length / 2);
  return s.length % 2 ? s[m] : (s[m - 1] + s[m]) / 2;
};
// Coverage first: how many the board judged, how many are old enough, how many were measured.
function group(rows, h) {
  const due = rows.filter((r) => now >= Math.floor(r.t0 / 3600) * 3600 + (h + 1) * 3600);
  const measured = due.filter((r) => r[`fall${h}h`] != null);
  const unavailable = {};
  for (const r of due) {
    const why = r[`fall${h}h`] != null ? null : r.unavailable ?? r[`none${h}h`];
    if (why) unavailable[why] = (unavailable[why] ?? 0) + 1;
  }
  const falls = measured.map((r) => r[`fall${h}h`]);
  const ends = measured.map((r) => r[`end${h}h`]);
  return {
    judged: rows.length,
    due: due.length,
    measured: measured.length,
    unavailable,
    medianFall: median(falls),
    fellHalf: falls.filter((x) => x <= -0.5).length,
    medianEnd: median(ends),
    endedDownHalf: ends.filter((x) => x <= -0.5).length,
  };
}
const market = tokens.filter((t) => t.verdict === "market");
const noMarket = tokens.filter((t) => t.verdict !== "market");
const reasons = [...new Set(noMarket.map((t) => t.verdict))];
const result = {
  generated_utc: new Date().toISOString(),
  boards: boards.length,
  first_board_utc: boards[0]?.as_of_utc ?? null,
  last_board_utc: boards.at(-1)?.as_of_utc ?? null,
  unmeasured: [...first.values()].filter((t) => t.verdict === "unmeasured").length,
  rule: "each token at its first appearance on the board; entry = the close of the hour the board was published in; fall = the lowest hourly low over the next 24 or 72 whole hours against the entry; end = the last close in that window against the entry (hours without trades carry the price forward); in USD, from the token's trending pool on CoinGecko",
  horizons: Object.fromEntries(
    HOURS.map((h) => [
      `${h}h`,
      {
        market: group(market, h),
        noMarket: group(noMarket, h),
        byReason: Object.fromEntries(reasons.map((r) => [r, group(noMarket.filter((t) => t.verdict === r), h)])),
        // A loan at the max loan-to-value is underwater once the price falls more than 1 − LTV.
        loansUnderwater: market.filter((t) => t[`fall${h}h`] != null && t.ltv > 0 && t[`fall${h}h`] < -(1 - t.ltv)).length,
        loansMeasured: market.filter((t) => t[`fall${h}h`] != null && t.ltv > 0).length,
      },
    ]),
  ),
  tokens: tokens.map(({ pool, ...t }) => ({ ...t, t0: new Date(t.t0 * 1000).toISOString() })),
};
writeFileSync(`${out}.tmp`, JSON.stringify(result, null, 1));
renameSync(`${out}.tmp`, out);
console.log(`${tokens.length} tokens, ${reused} from the previous result`);
console.log(JSON.stringify(result.horizons["24h"], null, 1));
