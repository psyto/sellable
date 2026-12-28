// The borrow limit Sellable lend gives a token now, for /lend and /api/lend: the lend and feed
// programs as deployed on devnet, run (lend/examples/borrow_limit.rs, in LiteSVM) over the
// token's mainnet pools read here at one slot and its entry in Sellable's feed on devnet. This
// file only finds and reads accounts; every limit is the program's own cutoff in that run.
//
// Pools: pump AMM pools (the token as base), Meteora DLMM pairs (the token as x) and Raydium CLMM
// pools of the mint, quoted in SOL, USDC or USDT, found with getProgramAccounts. The quote with
// the most on its side is taken (the program takes one quote), and its pools are ranked by that
// amount; the tool keeps the first six the program accepts.

import { spawn } from "node:child_process";
import { existsSync, writeFileSync, mkdirSync } from "node:fs";
import { tmpdir } from "node:os";
import { b58encode, findProgramAddress, key } from "../scripts/solana-lite.mjs";

const MAINNET = process.env.MAINNET_RPC ?? "https://api.mainnet-beta.solana.com";
const DEVNET = process.env.FEED_RPC ?? "https://api.devnet.solana.com";
export const LEND_PROGRAM = "2pDLPAnEJ8bME2j3hT2KanDyNN75qh2Nw6num1woWk7h";
const FEED_PROGRAM = "8FGT4Ae8V1VMjwXYdTpDiGAuqbBJdnxsYZtqC7DU6Yox";
export const FEED_KEEPER = process.env.FEED_KEEPER_PUBKEY ?? "BJkRiJD3B6sZ5P3rLNNNLVDJ75wCNXuDpTUc67qs1TVF";
const PUMP = "pAMMBay6oceH9fJKBRHGP5D4bD4sWpmSwMn52FMfXEA";
const DLMM = "LBUZKhRxPF3XUpBCjp4YzTKgLccjZhTSDM9YuVaPwxo";
const CLMM = "CAMMCzo5YL8w4VFF8KVHrK22GGUsp5VTaW7grrKgrWqK";
const PYTH_SOL = "7UVimffxr9ow1uXYxsr4LHAcV58mLzhmwaeKvJ1pjLiE";
const QUOTES: Record<string, { symbol: string; decimals: number }> = {
  So11111111111111111111111111111111111111112: { symbol: "SOL", decimals: 9 },
  EPjFWdd5AufqSSqeM2qJxyxjKEgsTEwJAgvq1AZ7Wsgf: { symbol: "USDC", decimals: 6 },
  Es9vMFrzaCERmJfrF4H2FYD4KCoNkY11McCe8BenwNYB: { symbol: "USDT", decimals: 6 },
};
// Read at most this many of each pair's bin arrays and each pool's tick arrays (the program's
// MAX_BIN_ARRAYS and MAX_TICK_ARRAYS), and rank at most this many pools.
const ARRAYS = 8;
const CANDIDATES = 10;
export const PUMP_FEE_BPS = 100;
export const BIN = process.env.BORROW_LIMIT_BIN ?? new URL("../lend/target/release/examples/borrow_limit", import.meta.url).pathname;

type Acc = { owner: string; data: Buffer };

async function call(url: string, method: string, params: unknown[]): Promise<any> {
  // The public RPCs refuse bursts (getProgramAccounts above all): wait and try again.
  for (let i = 0; ; i++) {
    try {
      return await call1(url, method, params);
    } catch (e) {
      // A node behind the same address may lag the one that answered first: ask again shortly.
      const lag = /Minimum context slot/i.test((e as Error).message);
      if (i === (lag ? 4 : 2) || !(lag || /429|Too many requests/i.test((e as Error).message))) throw e;
      await new Promise((r) => setTimeout(r, lag ? 400 : 2000 * 2 ** i));
    }
  }
}

async function call1(url: string, method: string, params: unknown[]): Promise<any> {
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

/** Accounts at one slot (batches of 100, each at least as new as the first). */
async function accounts(url: string, keys: string[]): Promise<{ slot: number; got: Map<string, Acc> }> {
  const got = new Map<string, Acc>();
  let slot = 0;
  const uniq = [...new Set(keys)];
  for (let i = 0; i < uniq.length; i += 100) {
    const r = await call(url, "getMultipleAccounts", [uniq.slice(i, i + 100), { encoding: "base64", commitment: "confirmed", ...(slot ? { minContextSlot: slot } : {}) }]);
    slot ||= r.context.slot;
    r.value.forEach((a: any, j: number) => {
      if (a) got.set(uniq[i + j], { owner: a.owner, data: Buffer.from(a.data[0], "base64") });
    });
  }
  return { slot, got };
}

const pk = (d: Buffer, o: number) => b58encode(d.subarray(o, o + 32));
const pda = (seeds: (Buffer | Uint8Array)[], program: string) => b58encode(findProgramAddress(seeds, key(program))[0]);
const tokenAmount = (a: Acc | undefined) => (a && a.data.length >= 72 ? a.data.readBigUInt64LE(64) : 0n);

/** A program's bytes as deployed (upgradeable loader: its programdata after the 45-byte header). */
async function programBytes(program: string): Promise<string> {
  const dir = `${tmpdir()}/sellable-lend`;
  mkdirSync(dir, { recursive: true });
  const r = await call(DEVNET, "getAccountInfo", [program, { encoding: "base64" }]);
  const pd = b58encode(Buffer.from(r.value.data[0], "base64").subarray(4, 36));
  const meta = await call(DEVNET, "getAccountInfo", [pd, { encoding: "base64", dataSlice: { offset: 0, length: 13 } }]);
  const deployed = Buffer.from(meta.value.data[0], "base64").readBigUInt64LE(4); // the slot it was last deployed at
  const path = `${dir}/${program}-${deployed}.so`;
  if (!existsSync(path)) {
    const full = await call(DEVNET, "getAccountInfo", [pd, { encoding: "base64" }]);
    writeFileSync(path, Buffer.from(full.value.data[0], "base64").subarray(45));
  }
  return path;
}

type Pool = { kind: "pump" | "dlmm" | "clmm"; address: string; quote: string; quoteAtoms: bigint; accounts: string[] };

// A mint's pools change rarely: their list is kept 15 minutes (their accounts are read each time).
const poolLists = new Map<string, { at: number; found: { pump: string[]; dlmm: string[]; clmm: string[] } }>();
async function findPools(mint: string) {
  const hit = poolLists.get(mint);
  if (hit && Date.now() - hit.at < 15 * 60_000) return hit.found;
  const found = await findPoolsNow(mint);
  poolLists.delete(mint);
  poolLists.set(mint, { at: Date.now(), found });
  if (poolLists.size > 500) poolLists.delete(poolLists.keys().next().value!);
  return found;
}

async function findPoolsNow(mint: string) {
  const gpa = (program: string, filters: unknown[]) => call(MAINNET, "getProgramAccounts", [program, { encoding: "base64", dataSlice: { offset: 0, length: 0 }, filters }]).then((r: any[]) => r.map((a) => a.pubkey as string));
  // One after another: the public RPC limits these per caller.
  const pump = await gpa(PUMP, [{ memcmp: { offset: 43, bytes: mint } }]);
  const dlmm = await gpa(DLMM, [{ dataSize: 904 }, { memcmp: { offset: 88, bytes: mint } }]);
  const clmm0 = await gpa(CLMM, [{ dataSize: 1544 }, { memcmp: { offset: 73, bytes: mint } }]);
  const clmm1 = await gpa(CLMM, [{ dataSize: 1544 }, { memcmp: { offset: 105, bytes: mint } }]);
  return { pump, dlmm, clmm: [...clmm0, ...clmm1] };
}

export type LimitResult = Record<string, unknown>;

/** Everything the tool needs, read at one mainnet slot, and its answer. */
export async function borrowLimit(mint: string, collateralUsd: number): Promise<LimitResult> {
  key(mint);
  if (!existsSync(BIN)) throw new Error(`build the tool first: cd lend && cargo build --release --example borrow_limit`);
  const found = await findPools(mint);
  const first = await accounts(MAINNET, [mint, PYTH_SOL, ...found.pump, ...found.dlmm, ...found.clmm]);
  const mintAcc = first.got.get(mint);
  if (!mintAcc) throw new Error("no such mint on mainnet");

  // Each pool's own accounts, and what its quote side holds.
  const pools: Pool[] = [];
  const second: string[] = [];
  const clmmArrays = new Map<string, string[]>();
  for (const p of found.pump) {
    const d = first.got.get(p)?.data;
    if (!d || d.length < 211) continue;
    const q = pk(d, 75);
    if (!QUOTES[q]) continue;
    pools.push({ kind: "pump", address: p, quote: q, quoteAtoms: 0n, accounts: [p, pk(d, 139), pk(d, 171)] });
    second.push(pk(d, 139), pk(d, 171));
  }
  for (const p of found.dlmm) {
    const d = first.got.get(p)?.data;
    if (!d) continue;
    const q = pk(d, 120);
    if (!QUOTES[q]) continue;
    const first0 = Math.floor(d.readInt32LE(76) / 70);
    const arrays = Array.from({ length: ARRAYS }, (_, i) => {
      const idx = Buffer.alloc(8);
      idx.writeBigInt64LE(BigInt(first0 - i));
      return pda([Buffer.from("bin_array"), key(p), idx], DLMM);
    });
    pools.push({ kind: "dlmm", address: p, quote: q, quoteAtoms: 0n, accounts: [p, pk(d, 152), pk(d, 184), ...arrays] });
    second.push(pk(d, 152), pk(d, 184), ...arrays);
  }
  for (const p of found.clmm) {
    const d = first.got.get(p)?.data;
    if (!d) continue;
    const up = pk(d, 105) === mint; // the token is token1: a sale moves the price up
    const q = up ? pk(d, 73) : pk(d, 105);
    if (!QUOTES[q]) continue;
    const span = 60 * d.readUInt16LE(235);
    const bitmap = d.subarray(904, 1032);
    const set = (idx: number) => idx >= -512 && idx < 512 && ((bitmap[(idx + 512) >> 3] >> ((idx + 512) & 7)) & 1) === 1;
    const arrays: string[] = [];
    for (let idx = Math.floor(d.readInt32LE(269) / span); idx >= -512 && idx < 512 && arrays.length < ARRAYS; idx += up ? 1 : -1) {
      if (!set(idx)) continue;
      const start = Buffer.alloc(4);
      start.writeInt32BE(idx * span);
      arrays.push(pda([Buffer.from("tick_array"), key(p), start], CLMM));
    }
    clmmArrays.set(p, arrays);
    pools.push({ kind: "clmm", address: p, quote: q, quoteAtoms: 0n, accounts: [p, pk(d, 9), pk(d, 137), pk(d, 169), ...arrays] });
    second.push(pk(d, 9), pk(d, 137), pk(d, 169), ...arrays);
  }
  const all = await accounts(MAINNET, [...first.got.keys(), ...second]);
  const got = all.got;

  // Bin arrays and tick arrays: only those that exist, in order (a DLMM pair's stop at the first gap).
  for (const p of pools) {
    if (p.kind === "dlmm") {
      const arrays = p.accounts.slice(3);
      const n = arrays.findIndex((a) => !got.has(a));
      p.accounts = p.accounts.slice(0, 3 + (n < 0 ? arrays.length : n));
      p.quoteAtoms = tokenAmount(got.get(p.accounts[2]));
    } else if (p.kind === "clmm") {
      p.accounts = p.accounts.slice(0, 4).concat(p.accounts.slice(4).filter((a) => got.has(a)));
      const d = got.get(p.address)!.data;
      p.quoteAtoms = tokenAmount(got.get(pk(d, 105) === mint ? p.accounts[2] : p.accounts[3]));
    } else {
      p.quoteAtoms = tokenAmount(got.get(p.accounts[2]));
    }
  }
  // One quote: the one with the most on its side, in dollars (SOL at Pyth's price).
  const pyth = got.get(PYTH_SOL);
  const solUsd = pyth ? Number(pyth.data.readBigInt64LE(73)) * 10 ** pyth.data.readInt32LE(89) : 0;
  const usd = (p: Pool) => (Number(p.quoteAtoms) / 10 ** QUOTES[p.quote].decimals) * (QUOTES[p.quote].symbol === "SOL" ? solUsd : 1);
  const byQuote = new Map<string, number>();
  for (const p of pools) byQuote.set(p.quote, (byQuote.get(p.quote) ?? 0) + usd(p));
  const quote = [...byQuote.entries()].sort((a, b) => b[1] - a[1])[0]?.[0];
  const ranked = pools.filter((p) => p.quote === quote).sort((a, b) => usd(b) - usd(a)).slice(0, CANDIDATES);

  // The token's entry in the feed, and the programs, from devnet.
  const feed = pda([Buffer.from("feed"), key(FEED_KEEPER), key(mint)], FEED_PROGRAM);
  const [lendSo, feedSo, feedAcc, devSlot] = await Promise.all([
    programBytes(LEND_PROGRAM),
    programBytes(FEED_PROGRAM),
    accounts(DEVNET, [feed]),
    call(DEVNET, "getSlot", []),
  ]);
  const feedRead = feedAcc.got.get(feed);
  const base = {
    mint,
    read_unix: Math.floor(Date.now() / 1000),
    mainnet_slot: all.slot,
    devnet_slot: devSlot,
    lend_program: LEND_PROGRAM,
    feed_program: FEED_PROGRAM,
    feed_keeper: FEED_KEEPER,
    feed_entry: feed,
    feed_updated_unix: feedRead && feedRead.data.length >= 96 ? Number(feedRead.data.readBigInt64LE(88)) : null,
    collateral_usd: collateralUsd,
    sol_usd: solUsd,
    quote: quote ? QUOTES[quote].symbol : null,
    pools_found: { pump: found.pump.length, dlmm: found.dlmm.length, clmm: found.clmm.length },
    candidates: ranked.map((p) => ({ kind: p.kind, address: p.address, quote_usd: Math.round(usd(p)), accounts: p.accounts.length })),
  };
  if (!ranked.length) return { ...base, verdict: "no-pools", note: "No pump AMM, Meteora DLMM or Raydium CLMM pool of this token against SOL, USDC or USDT." };

  const input = {
    now: base.read_unix,
    slot: all.slot,
    lend_so: lendSo,
    feed_so: feedSo,
    keeper: FEED_KEEPER,
    mint,
    pyth: QUOTES[quote!].symbol === "SOL" ? PYTH_SOL : null,
    collateral_usd_e6: Math.round(collateralUsd * 1e6),
    pump_fee_bps: PUMP_FEE_BPS,
    accounts: Object.fromEntries(
      [mint, feed, PYTH_SOL, ...ranked.flatMap((p) => p.accounts)]
        .map((k) => [k, k === feed ? (feedRead?.owner === FEED_PROGRAM ? feedRead : undefined) : got.get(k)] as const)
        .filter(([, a]) => a)
        .map(([k, a]) => [k, { owner: a!.owner, data: a!.data.toString("base64") }]),
    ),
    pools: ranked.map((p) => p.accounts),
  };
  if (process.env.BORROW_LIMIT_INPUT_OUT) writeFileSync(process.env.BORROW_LIMIT_INPUT_OUT, JSON.stringify(input)); // for checks by hand
  const out = await run(JSON.stringify(input));
  const byAddress = new Map(ranked.map((p) => [p.address, p]));
  if (Array.isArray(out.pools)) out.pools = (out.pools as any[]).map((r) => ({ kind: byAddress.get(r.pool)?.kind, quote_usd: Math.round(usd(byAddress.get(r.pool)!)), ...r }));
  const { candidates, ...rest } = base;
  return { ...rest, ...out };
}

function run(input: string): Promise<Record<string, unknown>> {
  return new Promise((resolve, reject) => {
    const child = spawn(BIN, [], { stdio: ["pipe", "pipe", "pipe"] });
    let out = "";
    let err = "";
    const timer = setTimeout(() => child.kill("SIGKILL"), 60_000);
    child.stdout.on("data", (d) => (out += d));
    child.stderr.on("data", (d) => (err += d));
    child.on("close", (code) => {
      clearTimeout(timer);
      try {
        const j = JSON.parse(out.trim().split("\n").pop() ?? "");
        if (j.error && code !== 0) return reject(new Error(`borrow_limit: ${j.error}`));
        resolve(j);
      } catch {
        reject(new Error(`borrow_limit exited ${code}: ${err.slice(-300)}`));
      }
    });
    child.stdin.end(input);
  });
}

// Run on its own: node app/lend.ts <mint> [collateral USD, 20000]
if (import.meta.url === `file://${process.argv[1]}`) {
  const [mint, coll] = process.argv.slice(2);
  console.log(JSON.stringify(await borrowLimit(mint, Number(coll ?? 20_000)), null, 1));
}
