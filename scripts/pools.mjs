// A Solana token's pools, read from mainnet: pump AMM pools (the token as base), Meteora DLMM
// pairs (the token as x) and Raydium CLMM pools (either side), quoted in SOL, USDC or USDT: the
// pool types Sellable's lending program reads (lend/src/lib.rs, whose offsets these are). Used by
// /lend (app/lend.ts) and by the price recorder (scripts/price-sample.mjs).
//
// Found with getProgramAccounts on the public RPC, one call after another (it limits them per
// caller); read with getMultipleAccounts at one slot. SOL in USD from Pyth's SOL/USD account.

import { b58encode, findProgramAddress, key } from "./solana-lite.mjs";

export const MAINNET = process.env.MAINNET_RPC ?? "https://api.mainnet-beta.solana.com";
export const PUMP = "pAMMBay6oceH9fJKBRHGP5D4bD4sWpmSwMn52FMfXEA";
export const DLMM = "LBUZKhRxPF3XUpBCjp4YzTKgLccjZhTSDM9YuVaPwxo";
export const CLMM = "CAMMCzo5YL8w4VFF8KVHrK22GGUsp5VTaW7grrKgrWqK";
export const PYTH_SOL = "7UVimffxr9ow1uXYxsr4LHAcV58mLzhmwaeKvJ1pjLiE";
export const QUOTES = {
  So11111111111111111111111111111111111111112: { symbol: "SOL", decimals: 9 },
  EPjFWdd5AufqSSqeM2qJxyxjKEgsTEwJAgvq1AZ7Wsgf: { symbol: "USDC", decimals: 6 },
  Es9vMFrzaCERmJfrF4H2FYD4KCoNkY11McCe8BenwNYB: { symbol: "USDT", decimals: 6 },
};
/** At most this many of each pair's bin arrays and each pool's tick arrays (the program's MAX_BIN_ARRAYS, MAX_TICK_ARRAYS). */
export const ARRAYS = 8;

export async function call(url, method, params) {
  // The public RPCs refuse bursts (getProgramAccounts above all): wait and try again. A node
  // behind the same address may lag the one that answered first: ask again shortly.
  for (let i = 0; ; i++) {
    try {
      return await call1(url, method, params);
    } catch (e) {
      const lag = /Minimum context slot/i.test(e.message);
      if (i === (lag ? 4 : 3) || !(lag || /429|Too many requests|rate limit/i.test(e.message))) throw e;
      await new Promise((r) => setTimeout(r, lag ? 400 : 2000 * 2 ** i));
    }
  }
}

let last = 0;
async function call1(url, method, params) {
  // At most about 5 calls a second from one caller.
  const wait = last + 200 - Date.now();
  last = Math.max(Date.now(), last + 200);
  if (wait > 0) await new Promise((r) => setTimeout(r, wait));
  const r = await fetch(url, {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({ jsonrpc: "2.0", id: 1, method, params }),
    signal: AbortSignal.timeout(20_000),
  });
  const j = await r.json().catch(() => ({}));
  if (!r.ok || j.error) throw new Error(`${method}: ${j.error?.message ?? `HTTP ${r.status}`}`);
  return j.result;
}

/** Accounts at one slot (batches of 100, each at least as new as the first): { slot, got: Map(key -> { owner, data }) }. */
export async function accounts(url, keys) {
  const got = new Map();
  let slot = 0;
  const uniq = [...new Set(keys)];
  for (let i = 0; i < uniq.length; i += 100) {
    const r = await call(url, "getMultipleAccounts", [uniq.slice(i, i + 100), { encoding: "base64", commitment: "confirmed", ...(slot ? { minContextSlot: slot } : {}) }]);
    slot ||= r.context.slot;
    r.value.forEach((a, j) => {
      if (a) got.set(uniq[i + j], { owner: a.owner, data: Buffer.from(a.data[0], "base64") });
    });
  }
  return { slot, got };
}

export const pk = (d, o) => b58encode(d.subarray(o, o + 32));
export const pda = (seeds, program) => b58encode(findProgramAddress(seeds, key(program))[0]);
const tokenAmount = (a) => (a && a.data.length >= 72 ? a.data.readBigUInt64LE(64) : 0n);

/** The mint's pools by type: { pump, dlmm, clmm } addresses. */
export async function findPools(mint) {
  const gpa = (program, filters) => call(MAINNET, "getProgramAccounts", [program, { encoding: "base64", dataSlice: { offset: 0, length: 0 }, filters }]).then((r) => r.map((a) => a.pubkey));
  const pump = await gpa(PUMP, [{ memcmp: { offset: 43, bytes: mint } }]);
  const dlmm = await gpa(DLMM, [{ dataSize: 904 }, { memcmp: { offset: 88, bytes: mint } }]);
  const clmm0 = await gpa(CLMM, [{ dataSize: 1544 }, { memcmp: { offset: 73, bytes: mint } }]);
  const clmm1 = await gpa(CLMM, [{ dataSize: 1544 }, { memcmp: { offset: 105, bytes: mint } }]);
  return { pump, dlmm, clmm: [...clmm0, ...clmm1] };
}

/**
 * The pools' accounts at one slot, each with what its quote side holds in USD.
 * `arrays`: also the DLMM bin arrays and CLMM tick arrays a sale of the token walks (for the
 * lending program); without them, only the pool and its two vaults or reserves.
 * Returns { slot, got, solUsd, pools: [{ kind, address, quote, quoteUsd, accounts }] }, deepest first.
 */
export async function readPools(mint, found, opts = {}) {
  const r = await readPoolsMany([{ mint, found }], opts);
  return { slot: r.slot, got: r.got, solUsd: r.solUsd, pools: r.pools.get(mint) };
}

/** The same for many tokens at once, in as few calls as fit: { slot, got, solUsd, pools: Map(mint -> pools) }. */
export async function readPoolsMany(list, { arrays = false, extra = [] } = {}) {
  const first = await accounts(MAINNET, [PYTH_SOL, ...extra, ...list.flatMap(({ mint, found }) => [mint, ...found.pump, ...found.dlmm, ...found.clmm])]);
  const byMint = new Map();
  const second = [];
  for (const { mint, found } of list) {
    const pools = [];
    byMint.set(mint, pools);
    for (const p of found.pump) {
      const d = first.got.get(p)?.data;
      if (!d || d.length < 211) continue;
      const q = pk(d, 75);
      if (!QUOTES[q]) continue;
      pools.push({ kind: "pump", address: p, quote: q, accounts: [p, pk(d, 139), pk(d, 171)] });
      second.push(pk(d, 139), pk(d, 171));
    }
    for (const p of found.dlmm) {
      const d = first.got.get(p)?.data;
      if (!d) continue;
      const q = pk(d, 120);
      if (!QUOTES[q]) continue;
      const first0 = Math.floor(d.readInt32LE(76) / 70);
      const bins = arrays
        ? Array.from({ length: ARRAYS }, (_, i) => {
            const idx = Buffer.alloc(8);
            idx.writeBigInt64LE(BigInt(first0 - i));
            return pda([Buffer.from("bin_array"), key(p), idx], DLMM);
          })
        : [];
      pools.push({ kind: "dlmm", address: p, quote: q, accounts: [p, pk(d, 152), pk(d, 184), ...bins] });
      second.push(pk(d, 152), pk(d, 184), ...bins);
    }
    for (const p of found.clmm) {
      const d = first.got.get(p)?.data;
      if (!d) continue;
      const up = pk(d, 105) === mint; // the token is token1: a sale moves the price up
      const q = up ? pk(d, 73) : pk(d, 105);
      if (!QUOTES[q]) continue;
      const ticks = [];
      if (arrays) {
        const span = 60 * d.readUInt16LE(235);
        const bitmap = d.subarray(904, 1032);
        const set = (idx) => idx >= -512 && idx < 512 && ((bitmap[(idx + 512) >> 3] >> ((idx + 512) & 7)) & 1) === 1;
        for (let idx = Math.floor(d.readInt32LE(269) / span); idx >= -512 && idx < 512 && ticks.length < ARRAYS; idx += up ? 1 : -1) {
          if (!set(idx)) continue;
          const start = Buffer.alloc(4);
          start.writeInt32BE(idx * span);
          ticks.push(pda([Buffer.from("tick_array"), key(p), start], CLMM));
        }
      }
      pools.push({ kind: "clmm", address: p, quote: q, up, accounts: [p, pk(d, 9), pk(d, 137), pk(d, 169), ...ticks] });
      second.push(pk(d, 9), pk(d, 137), pk(d, 169), ...ticks);
    }
  }
  const more = await accounts(MAINNET, second.filter((k) => !first.got.has(k)));
  const got = new Map([...first.got, ...more.got]);
  const pyth = got.get(PYTH_SOL);
  const solUsd = pyth ? Number(pyth.data.readBigInt64LE(73)) * 10 ** pyth.data.readInt32LE(89) : 0;
  const toUsd = (q, atoms) => (Number(atoms) / 10 ** QUOTES[q].decimals) * (QUOTES[q].symbol === "SOL" ? solUsd : 1);
  for (const pools of byMint.values()) {
    for (const p of pools) {
      if (p.kind === "dlmm") {
        // Bin arrays: only those that exist, from the active bin's down, stopping at the first gap.
        const bins = p.accounts.slice(3);
        const n = bins.findIndex((a) => !got.has(a));
        p.accounts = p.accounts.slice(0, 3 + (n < 0 ? bins.length : n));
        p.quoteUsd = toUsd(p.quote, tokenAmount(got.get(p.accounts[2])));
      } else if (p.kind === "clmm") {
        p.accounts = p.accounts.slice(0, 4).concat(p.accounts.slice(4).filter((a) => got.has(a)));
        p.quoteUsd = toUsd(p.quote, tokenAmount(got.get(p.up ? p.accounts[2] : p.accounts[3])));
        delete p.up;
      } else {
        p.quoteUsd = toUsd(p.quote, tokenAmount(got.get(p.accounts[2])));
      }
    }
    pools.sort((a, b) => b.quoteUsd - a.quoteUsd);
  }
  return { slot: first.slot, got, solUsd, pools: byMint };
}

/**
 * A pool's spot price, USD per whole token, from the accounts read: a pump AMM pool's quote vault
 * plus its virtual quote reserves over its token vault; a DLMM pair's active bin,
 * (1 + bin step)^id; a CLMM pool's sqrt price. `decimals`: the token's.
 */
export function spotUsd(pool, got, decimals, solUsd) {
  const q = QUOTES[pool.quote];
  const quoteUsd = q.symbol === "SOL" ? solUsd : 1;
  const d = got.get(pool.address)?.data;
  if (!d || !quoteUsd) return null;
  let perAtom; // quote atoms per token atom
  if (pool.kind === "pump") {
    const x = tokenAmount(got.get(pool.accounts[1]));
    const y = tokenAmount(got.get(pool.accounts[2]));
    const v = d.length >= 261 ? d.readBigUInt64LE(245) + (d.readBigInt64LE(253) << 64n) : 0n; // i128
    if (x === 0n) return null;
    perAtom = Number(y + v) / Number(x);
  } else if (pool.kind === "dlmm") {
    perAtom = (1 + d.readUInt16LE(80) / 10_000) ** d.readInt32LE(76);
  } else {
    const s = Number(d.readBigUInt64LE(253) + (d.readBigUInt64LE(261) << 64n)) / 2 ** 64;
    const oneOver0 = s * s; // token1 atoms per token0 atom
    perAtom = pk(d, 105) === pool.quote ? oneOver0 : 1 / oneOver0;
  }
  if (!(perAtom > 0) || !Number.isFinite(perAtom)) return null;
  return perAtom * 10 ** (decimals - q.decimals) * quoteUsd;
}
