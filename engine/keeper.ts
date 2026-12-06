// Sellable's keeper: re-measures a token's exit and moves the open-interest cap that Sellable's
// matcher (percolator/matcher) holds the maker to.
//
// A market's liquidation fee was set at listing to cover selling the whole cap through the exit.
// When the exit narrows, the same fee covers a smaller position, so the cap comes down to what the
// fee still covers; when it widens again the cap goes back up, never above the listing cap. If the
// model would not list the token today (a hard stop), the cap goes to 0: nothing may grow. Every
// run also records the full settings the model would give the token now: Percolator (121d73ae) takes
// margins only at InitMarket, so those are logged, not applied.
//
// The matcher refuses fills that grow the position, or flip it to the other side, once the cap is
// older than its lifetime (instruction 8), so a keeper that stops fails closed.
//
// Usage: node --env-file=.env engine/keeper.ts <state dir> <mint to measure> [--every <seconds>]
//   <state dir>: a devnet run of percolator/devnet/sellable_devnet.rs with SELLABLE_MATCHER set
//   (record.json, maker.json, matcher_context.json). Signs as the maker, the matcher's owner.
// Env: SELLABLE_RPC [https://api.devnet.solana.com], SELLABLE_KEEPER_LIFETIME_SLOTS [3 × every in
// slots, at least 150].

import { readFileSync } from "node:fs";
import { createPrivateKey, sign } from "node:crypto";
import { liveInputs } from "./live.ts";
import { exitWidth, perpSettings, DEFAULT_PARAMS, type Stop } from "./model.ts";

const LIQUIDATOR_MARGIN = 0.0025; // the part of the fee that pays liquidators (engine/model.ts)
const ATOMS_PER_USD = 1_000; // collateral of the devnet runs: 1 atom = $0.001

/**
 * The open-interest cap a liquidation fee of `feeBps` still covers through an exit of `exitUsd`
 * (sold for at most `loss` average loss), never above `ceilingUsd`. The fee was set as
 * impact(cap) + liquidator margin with impact(x) = x / (R + x), R = E·(1−L)/L; this solves for x.
 */
export function capForFee(feeBps: number, exitUsd: number, ceilingUsd: number, loss = DEFAULT_PARAMS.loss): number {
  const f = feeBps / 10_000 - LIQUIDATOR_MARGIN;
  if (f <= 0 || exitUsd <= 0) return 0;
  const r = (exitUsd * (1 - loss)) / loss;
  return Math.min(ceilingUsd, Math.floor((f * r) / (1 - f)));
}

/**
 * The cap the keeper writes: what the listing fee still covers, or 0 (nothing may grow) when the
 * model would not list the token today (`stop`, e.g. a live mint authority, the top 10 holding
 * more than half, or less than $10K of exit).
 */
export function keeperCap(feeBps: number, exitUsd: number, ceilingUsd: number, stop: Stop, loss = DEFAULT_PARAMS.loss): number {
  return stop ? 0 : capForFee(feeBps, exitUsd, ceilingUsd, loss);
}

// ---- Solana transactions without dependencies: base58, ed25519, a legacy message ----

const B58 = "123456789ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz";
function b58encode(bytes: Uint8Array): string {
  let n = bytes.reduce((acc, b) => acc * 256n + BigInt(b), 0n);
  let s = "";
  while (n > 0n) {
    s = B58[Number(n % 58n)] + s;
    n /= 58n;
  }
  for (const b of bytes) {
    if (b !== 0) break;
    s = "1" + s;
  }
  return s;
}
function b58decode(s: string): Uint8Array {
  let n = 0n;
  for (const c of s) {
    const i = B58.indexOf(c);
    if (i < 0) throw new Error(`not base58: ${s}`);
    n = n * 58n + BigInt(i);
  }
  const out: number[] = [];
  while (n > 0n) {
    out.unshift(Number(n % 256n));
    n /= 256n;
  }
  for (const c of s) {
    if (c !== "1") break;
    out.unshift(0);
  }
  return Uint8Array.from(out);
}
const shortVec = (n: number) => {
  const out: number[] = [];
  do {
    let b = n & 0x7f;
    n >>= 7;
    if (n) b |= 0x80;
    out.push(b);
  } while (n);
  return out;
};
const u64le = (v: bigint) => {
  const b = Buffer.alloc(8);
  b.writeBigUInt64LE(v);
  return [...b];
};

type Key = { pubkey: Uint8Array; sign: (msg: Uint8Array) => Uint8Array };
function readKey(path: string): Key {
  const bytes = Uint8Array.from(JSON.parse(readFileSync(path, "utf8")));
  // PKCS#8 wrapping of a raw ed25519 seed
  const der = Buffer.concat([Buffer.from("302e020100300506032b657004220420", "hex"), bytes.subarray(0, 32)]);
  const key = createPrivateKey({ key: der, format: "der", type: "pkcs8" });
  return { pubkey: bytes.subarray(32, 64), sign: (m) => new Uint8Array(sign(null, m, key)) };
}

async function rpc(url: string, method: string, params: unknown[]) {
  const r = await fetch(url, {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({ jsonrpc: "2.0", id: 1, method, params }),
  }).then((x) => x.json());
  if (r.error) throw new Error(`${method}: ${JSON.stringify(r.error).slice(0, 300)}`);
  return r.result;
}

/** One instruction to the matcher, signed and paid by its owner: [owner (signer), ctx (writable)]. */
async function sendOwnerIx(url: string, owner: Key, program: Uint8Array, ctx: Uint8Array, data: number[]): Promise<string> {
  // A public RPC node can be a moment behind; try a fresh blockhash up to three times.
  for (let attempt = 1; ; attempt++) {
    try {
      return await sendOwnerIxOnce(url, owner, program, ctx, data);
    } catch (e) {
      if (attempt >= 3) throw e;
      await new Promise((r) => setTimeout(r, 1500));
    }
  }
}

async function sendOwnerIxOnce(url: string, owner: Key, program: Uint8Array, ctx: Uint8Array, data: number[]): Promise<string> {
  const { value } = await rpc(url, "getLatestBlockhash", [{ commitment: "confirmed" }]);
  // accounts: owner (writable signer, fee payer), ctx (writable), program (read-only)
  const message = Uint8Array.from([
    1, 0, 1,
    ...shortVec(3), ...owner.pubkey, ...ctx, ...program,
    ...b58decode(value.blockhash),
    ...shortVec(1), 2, ...shortVec(2), 0, 1, ...shortVec(data.length), ...data,
  ]);
  const tx = Uint8Array.from([...shortVec(1), ...owner.sign(message), ...message]);
  const sig = await rpc(url, "sendTransaction", [Buffer.from(tx).toString("base64"), { encoding: "base64" }]);
  for (let i = 0; i < 60; i++) {
    const st = (await rpc(url, "getSignatureStatuses", [[sig]])).value[0];
    if (st?.err) throw new Error(`transaction failed: ${JSON.stringify(st.err)} ${sig}`);
    if (st?.confirmationStatus === "confirmed" || st?.confirmationStatus === "finalized") return sig;
    await new Promise((r) => setTimeout(r, 1000));
  }
  throw new Error(`not confirmed: ${sig}`);
}

// ---- the keeper ----

if (process.argv[1]?.endsWith("keeper.ts")) main().catch((e) => {
  // one line, so that a caller reading the end of stderr sees why
  console.error(`keeper: ${(e as Error).message.replace(/\s+/g, " ").slice(0, 400)}`);
  process.exit(1);
});

async function main() {
  const [dir, mint] = process.argv.slice(2);
  if (!dir || !mint) throw new Error("usage: node --env-file=.env engine/keeper.ts <state dir> <mint> [--every <seconds>]");
  const everyArg = process.argv.indexOf("--every");
  const every = everyArg > 0 ? Number(process.argv[everyArg + 1]) : 0;
  const url = process.env.SELLABLE_RPC ?? "https://api.devnet.solana.com";
  const rec = JSON.parse(readFileSync(`${dir}/record.json`, "utf8"));
  if (!rec.matcher?.program) throw new Error(`${dir}/record.json has no matcher: run the devnet example with SELLABLE_MATCHER`);
  const owner = readKey(`${dir}/maker.json`);
  const ctx = readKey(`${dir}/matcher_context.json`).pubkey;
  const program = b58decode(rec.matcher.program);
  const ceiling: number = rec.matcher.cap_usd;
  const feeBps: number = rec.liq_fee_bps;
  const lifetime = Number(process.env.SELLABLE_KEEPER_LIFETIME_SLOTS ?? Math.max(150, Math.ceil((every * 3) / 0.4)));

  const tx8 = await sendOwnerIx(url, owner, program, ctx, [8, ...u64le(BigInt(lifetime))]);
  console.log(`cap lifetime ${lifetime} slots  https://explorer.solana.com/tx/${tx8}?cluster=devnet`);
  for (;;) {
    const { meta, inputs } = await liveInputs(mint);
    const exit = exitWidth(inputs, DEFAULT_PARAMS).width;
    const now = perpSettings(inputs, ceiling);
    const cap = keeperCap(feeBps, exit, ceiling, now.stop);
    const sig = await sendOwnerIx(url, owner, program, ctx, [7, ...u64le(BigInt(cap) * BigInt(ATOMS_PER_USD))]);
    console.log(
      JSON.stringify({
        at: new Date().toISOString(),
        token: meta.symbol,
        exit_usd: Math.round(exit),
        fee_bps: feeBps,
        cap_usd: cap,
        ...(now.stop ? { cap_zero_because: now.stop } : {}),
        listing_cap_usd: ceiling,
        tx: `https://explorer.solana.com/tx/${sig}?cluster=devnet`,
        // What the market would move to if Percolator took margin updates (not applied).
        would_set: now.stop
          ? { no_market_because: now.stop }
          : { maintenance_margin_bps: now.maintenanceMarginBps, initial_margin_bps: now.initialMarginBps, liquidation_fee_bps: now.liquidationFeeBps, max_leverage: Math.round(now.maxLeverage * 100) / 100 },
      })
    );
    if (!every) break;
    await new Promise((r) => setTimeout(r, every * 1000));
  }
}
