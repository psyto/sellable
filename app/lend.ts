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
import { b58encode, key } from "../scripts/solana-lite.mjs";
import { accounts, call, findPools as findPoolsNow, pda, PYTH_SOL, QUOTES, readPools } from "../scripts/pools.mjs";

const DEVNET = process.env.FEED_RPC ?? "https://api.devnet.solana.com";
export const LEND_PROGRAM = "2pDLPAnEJ8bME2j3hT2KanDyNN75qh2Nw6num1woWk7h";
const FEED_PROGRAM = "8FGT4Ae8V1VMjwXYdTpDiGAuqbBJdnxsYZtqC7DU6Yox";
export const FEED_KEEPER = process.env.FEED_KEEPER_PUBKEY ?? "BJkRiJD3B6sZ5P3rLNNNLVDJ75wCNXuDpTUc67qs1TVF";
// Rank at most this many pools.
const CANDIDATES = 10;
export const PUMP_FEE_BPS = 100;
export const BIN = process.env.BORROW_LIMIT_BIN ?? new URL("../lend/target/release/examples/borrow_limit", import.meta.url).pathname;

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

export type LimitResult = Record<string, unknown>;

/** Everything the tool needs, read at one mainnet slot, and its answer. */
export async function borrowLimit(mint: string, collateralUsd: number): Promise<LimitResult> {
  key(mint);
  if (!existsSync(BIN)) throw new Error(`build the tool first: cd lend && cargo build --release --example borrow_limit`);
  const found = await findPools(mint);
  const { slot, got, solUsd, pools } = await readPools(mint, found, { arrays: true });
  if (!got.get(mint)) throw new Error("no such mint on mainnet");
  // One quote: the one with the most on its side, in dollars (SOL at Pyth's price).
  const byQuote = new Map<string, number>();
  for (const p of pools) byQuote.set(p.quote, (byQuote.get(p.quote) ?? 0) + p.quoteUsd);
  const quote = [...byQuote.entries()].sort((a, b) => b[1] - a[1])[0]?.[0];
  const ranked = pools.filter((p: any) => p.quote === quote).slice(0, CANDIDATES);
  const usd = (p: any) => p.quoteUsd;
  const all = { slot };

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
