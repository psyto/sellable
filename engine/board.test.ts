import { test } from "node:test";
import assert from "node:assert/strict";
import { addTrending, type Trending } from "./board.ts";

const SOL = "So11111111111111111111111111111111111111112";
const pool = (name: string, base: string, quote: string, reserve: number, vol: number) => ({
  attributes: { address: `pool-${name}`, name, reserve_in_usd: String(reserve), volume_usd: { h24: String(vol) }, price_change_percentage: { h24: "-12.5" } },
  relationships: { base_token: { data: { id: `solana_${base}` } }, quote_token: { data: { id: `solana_${quote}` } }, dex: { data: { id: "raydium" } } },
});

test("the board takes the non-quote side of each trending pool, once per token", () => {
  const out = new Map<string, Trending>();
  addTrending(out, {
    data: [
      pool("AAA / SOL", "mintA", SOL, 40_000, 2_000_000),
      pool("SOL / BBB", SOL, "mintB", 500_000, 100_000), // the token on the quote side
      pool("AAA / USDC", "mintA", "EPjFWdd5AufqSSqeM2qN1xzybapC8G4wEGGkZwyTDt1v", 9_000, 5_000), // seen already
    ],
  });
  const rows = [...out.values()];
  assert.deepEqual(rows.map((r) => [r.mint, r.symbol, r.poolReserveUsd, r.volume24hUsd]), [
    ["mintA", "AAA", 40_000, 2_000_000],
    ["mintB", "BBB", 500_000, 100_000],
  ]);
  assert.equal(rows[0].priceChange24h, -12.5);
});
