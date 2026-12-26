// A run of Sellable lend on devnet where the LTV follows the exit counted in the borrow: a test
// token with a pump AMM (pumpswap, devnet) pool against SOL, a feed entry for it written by this
// run's key as its own keeper (USELESS's entry and LTV table from the feed today, copied, its exit
// scaled to the pool), and a market that registers the pool. The pool holds 1 SOL against tokens
// worth that much at the posted price (lend checks the posted price against the pool's, with Pyth's
// SOL/USD), and the entry's exit is set so the pool takes 45% of it: a borrow is held to the table's
// 40% row, not the entry's LTV. Writes lend/devnet/live_ltv_record.json.
//
// Usage: SELLABLE_KEY="$(cat ~/.config/solana/sellable-devnet.json)" node scripts/lend-live-devnet.mjs
// Env: LEND_PROGRAM [2pDLPA…], SOLANA_RPC [devnet], SELLABLE_SITE [https://sellable-perps.fly.dev].

import { createHash } from "node:crypto";
import { mkdirSync, writeFileSync } from "node:fs";
import { b58encode, findProgramAddress, key, keypair, rpc, sendAndConfirm, transaction } from "./solana-lite.mjs";
import { SHARES_BPS } from "./feed-table.mjs";

const LEND = key(process.env.LEND_PROGRAM ?? "2pDLPAnEJ8bME2j3hT2KanDyNN75qh2Nw6num1woWk7h");
const FEED = key("8FGT4Ae8V1VMjwXYdTpDiGAuqbBJdnxsYZtqC7DU6Yox");
const PUMP = key("pAMMBay6oceH9fJKBRHGP5D4bD4sWpmSwMn52FMfXEA");
const USELESS = "Dz9mQ9NzkBcCsuGPFJ3r1bS4wgqKMHBPiVuniW8Mbonk";
const TOKEN = key("TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA");
const TOKEN22 = key("TokenzQdBNbLqP5VEhdkAS6EPFLC1PHnBqCXEpPxuEb");
const ATA = key("ATokenGPvbdGVxr1b2hvZbsiqW5xWH25efTNsLJA8knL");
const WSOL = key("So11111111111111111111111111111111111111112");
const BUDGET = key("ComputeBudget111111111111111111111111111111");
const SYSTEM = new Uint8Array(32);
const RPC = process.env.SOLANA_RPC ?? "https://api.devnet.solana.com";
const SITE = process.env.SELLABLE_SITE ?? "https://sellable-perps.fly.dev";
const USD = 1_000_000n;
const TOK = 1_000_000n;
const PUMP_FEE_BPS = 100; // registered with the pool: above the devnet pool's fee, so the count errs low
const POOL_SOL = 1_000_000_000n; // 1 SOL of quote
const PYTH_SOL = key("7UVimffxr9ow1uXYxsr4LHAcV58mLzhmwaeKvJ1pjLiE"); // Pyth's sponsored SOL/USD, devnet

if (!process.env.SELLABLE_KEY) throw new Error("SELLABLE_KEY is not set");
const payer = keypair(process.env.SELLABLE_KEY);
const call = rpc(RPC);
const me = payer.publicKey;

const u64 = (n) => { const b = Buffer.alloc(8); b.writeBigUInt64LE(BigInt(n)); return b; };
const u16 = (n) => { const b = Buffer.alloc(2); b.writeUInt16LE(n); return b; };
const meta = (pubkey, isSigner, isWritable) => ({ pubkey, isSigner, isWritable });
const withSeed = (base, seed, owner) => new Uint8Array(createHash("sha256").update(Buffer.concat([base, Buffer.from(seed), owner])).digest());
const ex = (k) => `https://explorer.solana.com/address/${b58encode(k)}?cluster=devnet`;
const txUrl = (s) => `https://explorer.solana.com/tx/${s}?cluster=devnet`;
const ata = (owner, program, mint) => findProgramAddress([owner, program, mint], ATA)[0];
const cu = { programId: BUDGET, keys: [], data: Buffer.concat([Buffer.from([2]), Buffer.from(new Uint32Array([1_400_000]).buffer)]) };

const steps = [];
async function step(what, ixs) {
  const sig = await sendAndConfirm(call, payer, ixs);
  steps.push({ step: what, ok: true, signature: sig, url: txUrl(sig) });
  console.log(`✓ ${what}  ${sig}`);
  return sig;
}
async function simulate(ixs) {
  const { value } = await call("getLatestBlockhash", [{ commitment: "confirmed" }]);
  const tx = transaction(payer, ixs, value.blockhash);
  return (await call("simulateTransaction", [Buffer.from(tx.bytes).toString("base64"), { encoding: "base64", commitment: "confirmed", sigVerify: true }])).value;
}
async function refused(what, ixs, code) {
  const sim = await simulate(ixs);
  const got = sim.err?.InstructionError?.[1]?.Custom;
  if (got !== code) throw new Error(`${what}: expected 0x${code.toString(16)}, got ${JSON.stringify(sim.err)}\n${(sim.logs ?? []).join("\n")}`);
  steps.push({ step: what, ok: false, error: `0x${code.toString(16)}`, note: "rejected when simulated against the program, so never sent" });
  console.log(`✗ ${what}  0x${code.toString(16)} (as intended)`);
}
async function rent(space) {
  return BigInt(await call("getMinimumBalanceForRentExemption", [space]));
}
async function createWithSeed(seed, space, owner, extra = 0n) {
  const to = withSeed(me, seed, owner);
  const data = Buffer.concat([Buffer.from([3, 0, 0, 0]), me, u64(seed.length), Buffer.from(seed), u64((await rent(space)) + extra), u64(space), owner]);
  return { to, ix: { programId: SYSTEM, keys: [meta(me, true, true), meta(to, false, true), meta(me, true, false)], data } };
}
const initMint = (mint, decimals) => ({ programId: TOKEN, keys: [meta(mint, false, true)], data: Buffer.concat([Buffer.from([20, decimals]), me, Buffer.from([0])]) });
const initAccount = (acc, mint, owner) => ({ programId: TOKEN, keys: [meta(acc, false, true), meta(mint, false, false)], data: Buffer.concat([Buffer.from([18]), owner]) });
const mintTo = (mint, dest, amount) => ({ programId: TOKEN, keys: [meta(mint, false, true), meta(dest, false, true), meta(me, true, false)], data: Buffer.concat([Buffer.from([7]), u64(amount)]) });
const lendIx = (tag, amount, keys) => ({ programId: LEND, keys, data: Buffer.concat([Buffer.from([tag]), u64(amount)]) });
const usd = (a) => `$${(Number(a) / 1e6).toLocaleString("en-US", { maximumFractionDigits: 2 })}`;

// USELESS's entry and table today, and its price.
const feed = await (await fetch(`${SITE}/api/feed?mint=${USELESS}`)).json();
if (!feed.exists || feed.verdict !== 0 || !feed.max_ltv_bps_when_exit_is) throw new Error("USELESS's entry has no market or no LTV table right now");
const table = feed.max_ltv_bps_when_exit_is.map((r) => r.max_ltv_bps);
if (feed.max_ltv_bps_when_exit_is.some((r, i) => r.exit_share_bps !== SHARES_BPS[i])) throw new Error("unexpected shares");
const board = await (await fetch(`${SITE}/api/board`)).json();
const row = board.rows.find((r) => r.mint === USELESS);
if (!row?.priceUsd) throw new Error("USELESS is not on the board right now: no price");
const price = BigInt(Math.round(row.priceUsd * 1e6));
// SOL's price from Pyth (devnet), as lend reads it.
const pyth = Buffer.from((await call("getAccountInfo", [b58encode(PYTH_SOL), { encoding: "base64" }])).value.data[0], "base64");
const solUsd = Number(pyth.readBigInt64LE(73)) * 10 ** pyth.readInt32LE(89);
console.log(`USELESS: $${row.priceUsd}; entry LTV ${feed.max_ltv_bps}, table ${table.join(" ")}; SOL $${solUsd}`);

// The pool: 1 SOL against tokens worth that at the posted price. A constant-product sale with fee
// f averages at least 95% of the small-sale price up to dx = x((1 - f)/0.95 - 1)/(1 - f) tokens;
// the entry's exit is set so that is 45% of it.
const f = PUMP_FEE_BPS / 10_000;
const reach = ((1 - f) / 0.95 - 1) / (1 - f);
const poolTokens = BigInt(Math.floor(((Number(POOL_SOL) / 1e9) * solUsd / row.priceUsd) * 1e6));
const exitUsd = (Number(poolTokens) / 1e6) * reach * row.priceUsd / 0.45;
const exitE6 = BigInt(Math.round(exitUsd * 1e6));

// Mints and accounts.
const tag = Date.now().toString(36);
const coll = await createWithSeed(`t${tag}`, 82, TOKEN);
const loan = await createWithSeed(`u${tag}`, 82, TOKEN);
const mine = await createWithSeed(`m${tag}`, 165, TOKEN);
const sol = await createWithSeed(`s${tag}`, 165, TOKEN, POOL_SOL);
await step("test token (6 decimals) and loan mint; the key's token account and 1 SOL wrapped", [
  coll.ix, initMint(coll.to, 6), loan.ix, initMint(loan.to, 6), mine.ix, initAccount(mine.to, coll.to, me), sol.ix, initAccount(sol.to, WSOL, me),
]);
const collateral = (2n * USD * TOK) / price; // $2: its loan stays under what the pool takes
await step("mint the pool's tokens and $2 of collateral to the key", [mintTo(coll.to, mine.to, poolTokens + collateral)]);

// The pump AMM pool (devnet): index 0, this key as creator.
const [globalConfig] = findProgramAddress([Buffer.from("global_config")], PUMP);
const [eventAuthority] = findProgramAddress([Buffer.from("__event_authority")], PUMP);
const [pool] = findProgramAddress([Buffer.from("pool"), u16(0), me, coll.to, WSOL], PUMP);
const [lpMint] = findProgramAddress([Buffer.from("pool_lp_mint"), pool], PUMP);
const poolBase = ata(pool, TOKEN, coll.to);
const poolQuote = ata(pool, TOKEN, WSOL);
const createKeys = [
  meta(pool, false, true), meta(globalConfig, false, false), meta(me, true, true), meta(coll.to, false, false), meta(WSOL, false, false),
  meta(lpMint, false, true), meta(mine.to, false, true), meta(sol.to, false, true), meta(ata(me, TOKEN22, lpMint), false, true),
  meta(poolBase, false, true), meta(poolQuote, false, true), meta(SYSTEM, false, false), meta(TOKEN22, false, false),
  meta(TOKEN, false, false), meta(TOKEN, false, false), meta(ATA, false, false), meta(eventAuthority, false, false), meta(PUMP, false, false),
];
const head = Buffer.concat([Buffer.from("e992d18ecf6840bc", "hex"), u16(0), u64(poolTokens), u64(POOL_SOL), me]);
// The devnet program may be an older build than the public IDL: try the IDL's arguments, then fewer.
const variants = [
  Buffer.concat([head, Buffer.from([0, 0]), u64(0), Buffer.from([0, 0])]),
  Buffer.concat([head, Buffer.from([0])]),
  head,
];
let created = false;
for (const data of variants) {
  const ix = { programId: PUMP, keys: createKeys, data };
  const sim = await simulate([cu, ix]);
  if (sim.err) {
    console.log(`create_pool with ${data.length} bytes: ${JSON.stringify(sim.err)} ${(sim.logs ?? []).filter((l) => /Error|error/.test(l)).slice(-1)}`);
    continue;
  }
  await step(`pump AMM pool on devnet: ${Number(poolTokens) / 1e6} tokens against 1 SOL`, [cu, ix]);
  created = true;
  break;
}
if (!created) throw new Error("create_pool failed in every form");

// The feed entry for the test token, written by this key as its keeper: USELESS's numbers and table.
const [entry] = findProgramAddress([Buffer.from("feed"), me, coll.to], FEED);
const entryBytes = Buffer.concat([
  Buffer.from([0]), u64(BigInt(Math.round(feed.oi_cap_usd * 1e6))), u64(exitE6), u16(feed.max_ltv_bps), u16(feed.initial_margin_bps),
  u16(feed.maintenance_margin_bps), u16(feed.liquidation_fee_bps), u16(feed.max_price_move_bps_per_slot), ...table.map(u16),
]);
await step(`feed entry for the test token (this key as keeper): USELESS's entry and LTV table, exit $${exitUsd.toFixed(2)}`, [{
  programId: FEED, keys: [meta(me, true, true), meta(entry, false, true), meta(SYSTEM, false, false)], data: Buffer.concat([Buffer.from([0]), coll.to, entryBytes]),
}]);

// The market, its vaults, the pool registered.
const [market] = findProgramAddress([Buffer.from("market"), me, coll.to], LEND);
const [position] = findProgramAddress([Buffer.from("position"), market, me], LEND);
const [pools] = findProgramAddress([Buffer.from("pools"), market], LEND);
const cv = await createWithSeed(`cv${tag}`, 165, TOKEN);
const lv = await createWithSeed(`lv${tag}`, 165, TOKEN);
const ml = await createWithSeed(`ml${tag}`, 165, TOKEN);
await step("vaults (owned by the market) and the borrower's loan account; $100K to lend", [
  cv.ix, initAccount(cv.to, coll.to, market), lv.ix, initAccount(lv.to, loan.to, market), ml.ix, initAccount(ml.to, loan.to, me), mintTo(loan.to, lv.to, 100_000n * USD),
]);
await step("init market on the test token's entry; a price lasts 1 h", [{
  programId: LEND,
  keys: [meta(me, true, true), meta(market, false, true), meta(coll.to, false, false), meta(loan.to, false, false), meta(cv.to, false, false), meta(lv.to, false, false), meta(SYSTEM, false, false)],
  data: Buffer.concat([Buffer.from([0]), me, coll.to, u64(3600), u16(2000)]),
}]);
await step(`register the pool (pump fee ${PUMP_FEE_BPS} bps)`, [{
  programId: LEND, keys: [meta(me, true, true), meta(market, false, true), meta(pools, false, true), meta(SYSTEM, false, false)],
  data: Buffer.concat([Buffer.from([8]), u16(PUMP_FEE_BPS), Buffer.from([1]), pool]),
}]);
await step(`post price $${row.priceUsd.toPrecision(3)} (USELESS today)`, [lendIx(1, price, [meta(me, true, false), meta(market, false, true)])]);
await step("deposit $2 of collateral", [lendIx(3, collateral, [meta(me, true, true), meta(market, false, true), meta(position, false, true), meta(mine.to, false, true), meta(cv.to, false, true), meta(TOKEN, false, false), meta(SYSTEM, false, false)])]);

// What the pool takes now, as the program counts it (constant product, the registered fee).
const acct = async (k) => Buffer.from((await call("getAccountInfo", [b58encode(k), { encoding: "base64" }])).value.data[0], "base64");
const x = (await acct(poolBase)).readBigUInt64LE(64);
const y = (await acct(poolQuote)).readBigUInt64LE(64);
const countTokens = Number(x) * reach;
const share = (countTokens / 1e6) * row.priceUsd / exitUsd;
const rowIdx = SHARES_BPS.findIndex((s) => share * 10_000 >= s);
if (rowIdx < 0) throw new Error(`share ${share} is under the last row`);
const ltv = Math.min(feed.max_ltv_bps, table[rowIdx]);
console.log(`pool ${Number(x) / 1e6} tokens / ${Number(y) / 1e9} SOL; counts ~${Math.round(countTokens / 1e6)} tokens = ${(share * 100).toFixed(1)}% of the exit -> the ${SHARES_BPS[rowIdx] / 100}% row, LTV ${ltv}`);

const value = (collateral * price) / TOK;
const tableMax = (value * BigInt(ltv)) / 10_000n;
const feedMax = (value * BigInt(feed.max_ltv_bps)) / 10_000n;
const borrow = (atoms) => [cu, lendIx(4, atoms, [
  meta(me, true, false), meta(market, false, true), meta(position, false, true), meta(entry, false, false), meta(lv.to, false, true), meta(ml.to, false, true), meta(TOKEN, false, false),
  meta(pools, false, false), meta(pool, false, false), meta(poolBase, false, false), meta(poolQuote, false, false), meta(PYTH_SOL, false, false),
])];
const CENT = 10_000n;
await refused(`borrow ${usd(tableMax + CENT)}: under the entry's LTV (${feed.max_ltv_bps / 100}%, ${usd(feedMax)}) but past the table's ${SHARES_BPS[rowIdx] / 100}% row (${ltv / 100}%)`, borrow(tableMax + CENT), 0x5e33);
await step(`borrow ${usd(tableMax - CENT)}: within the table's ${SHARES_BPS[rowIdx] / 100}% row`, borrow(tableMax - CENT));
// The posted price 15% above the pool's (within the market's 20% jump): refused as off the pool.
const postPrice = (p) => lendIx(1, p, [meta(me, true, false), meta(market, false, true)]);
await step("post a price 15% higher", [postPrice((price * 115n) / 100n)]);
await refused("borrow $0.01: the posted price is 15% from the pool's (SOL from Pyth)", borrow(CENT), 0x5e3b);
await step("post today's price again", [postPrice(price)]);

const record = {
  run_utc: new Date().toISOString(),
  program: b58encode(LEND), program_url: ex(LEND),
  market: b58encode(market), market_url: ex(market),
  pool: { address: b58encode(pool), url: ex(pool), tokens: Number(x) / 1e6, sol: Number(y) / 1e9, registered_fee_bps: PUMP_FEE_BPS, counted_tokens_approx: Math.round(countTokens / 1e6) },
  feed_entry: { address: b58encode(entry), url: ex(entry), copied_from: "USELESS", max_ltv_bps: feed.max_ltv_bps, exit_usd: exitUsd, exit_note: "scaled so the pool takes 45% of it", ltv_by_exit_share: feed.max_ltv_bps_when_exit_is },
  price_usd: row.priceUsd, sol_usd: solUsd,
  share_of_exit: share, row_share_bps: SHARES_BPS[rowIdx], ltv_bps: ltv,
  collateral_usd: Number(value) / 1e6, max_at_entry_ltv_usd: Number(feedMax) / 1e6, max_at_table_usd: Number(tableMax) / 1e6,
  steps,
};
mkdirSync(new URL("../lend/devnet/", import.meta.url), { recursive: true });
writeFileSync(new URL("../lend/devnet/live_ltv_record.json", import.meta.url), JSON.stringify(record, null, 2) + "\n");
console.log("lend/devnet/live_ltv_record.json");
