// Readers for GeckoTerminal-shaped JSON saved under data/raw (git-ignored).
import { readFileSync, readdirSync, existsSync } from "node:fs";
import type { Bar, Pool, Trade } from "./model.ts";

export function readBars(path: string): Bar[] {
  const j = JSON.parse(readFileSync(path, "utf8"));
  const rows: Bar[] = Array.isArray(j) ? j : (j?.data?.attributes?.ohlcv_list ?? []);
  return [...rows].sort((a, b) => a[0] - b[0]);
}

export function readPools(path: string): Pool[] {
  const j = JSON.parse(readFileSync(path, "utf8"));
  return j.data.map((p: any) => ({
    address: p.attributes.address,
    dex: p.relationships.dex.data.id,
    quoteMint: String(p.relationships.quote_token.data.id).replace(/^solana_/, ""),
    reserveUsd: Number(p.attributes.reserve_in_usd),
  }));
}

/** Daily bars for every `d_<SYMBOL>.json` in `dir`, except the symbols in `exclude`. */
export function readCohort(dir: string, exclude: string[] = []): Map<string, Bar[]> {
  const out = new Map<string, Bar[]>();
  if (!existsSync(dir)) return out;
  for (const f of readdirSync(dir)) {
    const m = /^d_(.+)\.json$/.exec(f);
    if (!m || exclude.includes(m[1])) continue;
    const bars = readBars(`${dir}/${f}`);
    if (bars.length > 30) out.set(m[1], bars);
  }
  return out;
}

export type TradeSample = { from: number; to: number; trades: Trade[] };

/** Trade samples written by scripts/fetch-trades.mjs, oldest first; [] if the file is missing. */
export function readTradeSamples(path: string): TradeSample[] {
  if (!existsSync(path)) return [];
  const j: TradeSample[] = JSON.parse(readFileSync(path, "utf8"));
  return [...j].sort((a, b) => a.from - b.from);
}
