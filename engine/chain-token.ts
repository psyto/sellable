// A Solana token's facts from mainnet itself, in place of CoinGecko's token info: its name and
// symbol (Token-2022's metadata extension, or the Metaplex metadata account), decimals, supply,
// mint and freeze authority, and the share its ten largest accounts hold.
//
// The top-10 share leaves out the token's own pools' vaults when the caller passes them (pump AMM,
// DLMM and CLMM, scripts/pools.mjs); other pools and locks still count as holders, as they did in
// CoinGecko's number, so it can overstate concentration. null when the RPC will not say: the
// public mainnet RPC refuses getTokenLargestAccounts, so it is asked only of an RPC set in
// HOLDERS_RPC (or MAINNET_RPC). HOLDERS_RPC is for this one call alone: a keyed RPC such as
// Helius refuses the large unpaged getProgramAccounts the pool search makes, which the public RPC
// answers.

import { accounts, call, MAINNET, pda } from "../scripts/pools.mjs";
import { key } from "../scripts/solana-lite.mjs";

const TOKEN_2022 = "TokenzQdBNbLqP5VEhdkAS6EPFLC1PHnBqCXEpPxuEb";
const METAPLEX = "metaqbxxUerdq28cj1RbAWkYQm3ybzjb6a8bt518x1s";
const HOLDERS_RPC = process.env.HOLDERS_RPC || (process.env.MAINNET_RPC ? MAINNET : null);

export type ChainToken = {
  name: string | null;
  symbol: string | null;
  decimals: number;
  supply: bigint;
  mintAuthority: boolean;
  freezeAuthority: boolean;
  top10Share: number | null;
};

function str(d: Buffer, o: number): [string, number] {
  const n = d.readUInt32LE(o);
  return [d.subarray(o + 4, o + 4 + n).toString("utf8").replace(/\0+$/, "").trim(), o + 4 + n];
}

/** Name and symbol from a Token-2022 mint's TokenMetadata extension (type 19), if it has one. */
export function t22Metadata(d: Buffer): { name: string; symbol: string } | null {
  if (d.length <= 166 || d[165] !== 1) return null; // account type 1: a mint
  for (let o = 166; o + 4 <= d.length; ) {
    const type = d.readUInt16LE(o);
    const len = d.readUInt16LE(o + 2);
    if (type === 19) {
      const [name, at] = str(d, o + 4 + 64); // after the update authority and the mint
      const [symbol] = str(d, at);
      return { name, symbol };
    }
    if (type === 0) break;
    o += 4 + len;
  }
  return null;
}

/** Name and symbol from a Metaplex metadata account. */
export function metaplexMetadata(d: Buffer): { name: string; symbol: string } | null {
  if (d.length < 70 || d[0] !== 4) return null; // key 4: MetadataV1
  const [name, at] = str(d, 65);
  const [symbol] = str(d, at);
  return { name, symbol };
}

/** `poolVaults`: token accounts of the token's own pools, left out of the top 10. */
export async function chainToken(mint: string, poolVaults: string[] = []): Promise<ChainToken> {
  const meta = pda([Buffer.from("metadata"), key(METAPLEX), key(mint)], METAPLEX);
  const { got } = await accounts(MAINNET, [mint, meta]);
  const m = got.get(mint);
  if (!m || m.data.length < 82) throw new Error("no such mint on mainnet");
  const d = m.data;
  const names = (m.owner === TOKEN_2022 ? t22Metadata(d) : null) ?? (got.get(meta) ? metaplexMetadata(got.get(meta)!.data) : null);
  const supply = d.readBigUInt64LE(36);
  let top10Share: number | null = null;
  // The public RPC refuses getTokenLargestAccounts every time: asked only of one set in HOLDERS_RPC.
  if (HOLDERS_RPC) try {
    const r = await call(HOLDERS_RPC, "getTokenLargestAccounts", [mint, { commitment: "confirmed" }]);
    const skip = new Set(poolVaults);
    const top = r.value.filter((a: any) => !skip.has(a.address)).slice(0, 10);
    const held = top.reduce((s: bigint, a: any) => s + BigInt(a.amount), 0n);
    if (supply > 0n) top10Share = Number((held * 1_000_000n) / supply) / 1_000_000;
  } catch {
    // Some tokens have too many accounts for the public RPC to answer: no number, not a guess.
  }
  return {
    name: names?.name || null,
    symbol: names?.symbol ? names.symbol.replace(/^\$/, "").toUpperCase() : null,
    decimals: d[44],
    supply,
    mintAuthority: d.readUInt32LE(0) === 1,
    freezeAuthority: d.readUInt32LE(46) === 1,
    top10Share,
  };
}
