// A run of Sellable's lending program (lend/) on devnet against USELESS's entry in Sellable's feed:
// a test collateral mint stands in for USELESS (devnet has no USELESS), priced at USELESS's price
// today, and the market reads the feed's real entry for the mainnet mint. Borrows to the feed's LTV,
// is refused past it, past the feed's collateral cap and with another token's entry; a jumped price
// is refused; repaying and withdrawing; then a 5% dip and a partial liquidation. Refusals are simulated against the program (so they have no
// signature) and recorded with their error code. Writes lend/devnet/useless_lend_record.json.
//
// Usage: SELLABLE_KEY="$(cat ~/.config/solana/sellable-devnet.json)" node scripts/lend-devnet.mjs
// Env: LEND_PROGRAM [2pDLPA…], SOLANA_RPC [devnet], SELLABLE_SITE [https://sellable-perps.fly.dev].

import { createHash } from "node:crypto";
import { mkdirSync, writeFileSync } from "node:fs";
import { b58encode, findProgramAddress, key, keypair, rpc, sendAndConfirm, transaction } from "./solana-lite.mjs";

const LEND = key(process.env.LEND_PROGRAM ?? "2pDLPAnEJ8bME2j3hT2KanDyNN75qh2Nw6num1woWk7h");
const FEED = key("8FGT4Ae8V1VMjwXYdTpDiGAuqbBJdnxsYZtqC7DU6Yox");
const KEEPER = key("BJkRiJD3B6sZ5P3rLNNNLVDJ75wCNXuDpTUc67qs1TVF");
const USELESS = "Dz9mQ9NzkBcCsuGPFJ3r1bS4wgqKMHBPiVuniW8Mbonk";
const TOKEN = key("TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA");
const SYSTEM = new Uint8Array(32);
const RPC = process.env.SOLANA_RPC ?? "https://api.devnet.solana.com";
const SITE = process.env.SELLABLE_SITE ?? "https://sellable-perps.fly.dev";
const USD = 1_000_000n;
const TOK = 1_000_000n; // the test collateral has 6 decimals, like USELESS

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

const steps = [];
async function step(what, ixs) {
  const sig = await sendAndConfirm(call, payer, ixs);
  steps.push({ step: what, ok: true, signature: sig, url: txUrl(sig) });
  console.log(`✓ ${what}  ${sig}`);
  return sig;
}
/** A step that must be refused: simulated, and its custom error code recorded. */
async function refused(what, ixs, code) {
  const { value } = await call("getLatestBlockhash", [{ commitment: "confirmed" }]);
  const tx = transaction(payer, ixs, value.blockhash);
  const sim = await call("simulateTransaction", [Buffer.from(tx.bytes).toString("base64"), { encoding: "base64", commitment: "confirmed", sigVerify: true }]);
  const got = sim.value.err?.InstructionError?.[1]?.Custom;
  if (got !== code) throw new Error(`${what}: expected 0x${code.toString(16)}, got ${JSON.stringify(sim.value.err)}`);
  steps.push({ step: what, ok: false, error: `0x${code.toString(16)}`, note: "rejected when simulated against the program, so never sent" });
  console.log(`✗ ${what}  0x${code.toString(16)} (as intended)`);
}

async function rent(space) {
  return BigInt(await call("getMinimumBalanceForRentExemption", [space]));
}
async function createWithSeed(seed, space, owner) {
  const to = withSeed(me, seed, owner);
  const data = Buffer.concat([Buffer.from([3, 0, 0, 0]), me, u64(seed.length), Buffer.from(seed), u64(await rent(space)), u64(space), owner]);
  return { to, ix: { programId: SYSTEM, keys: [meta(me, true, true), meta(to, false, true), meta(me, true, false)], data } };
}
const initMint = (mint, decimals) => ({ programId: TOKEN, keys: [meta(mint, false, true)], data: Buffer.concat([Buffer.from([20, decimals]), me, Buffer.from([0])]) });
const initAccount = (acc, mint, owner) => ({ programId: TOKEN, keys: [meta(acc, false, true), meta(mint, false, false)], data: Buffer.concat([Buffer.from([18]), owner]) });
const mintTo = (mint, dest, amount) => ({ programId: TOKEN, keys: [meta(mint, false, true), meta(dest, false, true), meta(me, true, false)], data: Buffer.concat([Buffer.from([7]), u64(amount)]) });
const lendIx = (tag, amount, keys) => ({ programId: LEND, keys, data: Buffer.concat([Buffer.from([tag]), u64(amount)]) });

// Today's inputs: USELESS's feed entry on devnet (through the screen's reader) and its price.
const feed = await (await fetch(`${SITE}/api/feed?mint=${USELESS}`)).json();
if (!feed.exists || feed.verdict !== 0) throw new Error("USELESS has no market in the feed right now");
const board = await (await fetch(`${SITE}/api/board`)).json();
const row = board.rows.find((r) => r.mint === USELESS);
if (!row?.priceUsd) throw new Error("USELESS is not on the board right now: no price");
const price = BigInt(Math.round(row.priceUsd * 1e6));
const feedAddr = key(feed.address);
console.log(`USELESS: $${row.priceUsd}, feed entry ${feed.address}: LTV ${feed.max_ltv_bps / 100}%, cap $${feed.oi_cap_usd}, exit $${feed.exit_usd}`);

// Mints and accounts, each at an address derived from the payer and a seed (one signer).
const tag = Date.now().toString(36);
const coll = await createWithSeed(`c${tag}`, 82, TOKEN);
const loan = await createWithSeed(`l${tag}`, 82, TOKEN);
await step("collateral mint (stands in for USELESS) and loan mint (test USD)", [coll.ix, initMint(coll.to, 6), loan.ix, initMint(loan.to, 6)]);
const [market] = findProgramAddress([Buffer.from("market"), me, coll.to], LEND);
const [position] = findProgramAddress([Buffer.from("position"), market, me], LEND);
const cv = await createWithSeed(`cv${tag}`, 165, TOKEN);
const lv = await createWithSeed(`lv${tag}`, 165, TOKEN);
const mc = await createWithSeed(`mc${tag}`, 165, TOKEN);
const ml = await createWithSeed(`ml${tag}`, 165, TOKEN);
await step("vaults (owned by the market) and the borrower's accounts", [
  cv.ix, initAccount(cv.to, coll.to, market), lv.ix, initAccount(lv.to, loan.to, market),
  mc.ix, initAccount(mc.to, coll.to, me), ml.ix, initAccount(ml.to, loan.to, me),
]);
// Collateral worth about $60K, so a deposit can pass the feed's $50K cap; $100K to lend.
const tokens = (60_000n * USD * TOK) / price;
await step("mint collateral to the borrower, $100K to the loan vault", [mintTo(coll.to, mc.to, tokens), mintTo(loan.to, lv.to, 100_000n * USD)]);

await step("init market: reads USELESS's feed entry; a price lasts 1 h; a 20% jump is refused", [{
  programId: LEND,
  keys: [meta(me, true, true), meta(market, false, true), meta(coll.to, false, false), meta(loan.to, false, false), meta(cv.to, false, false), meta(lv.to, false, false), meta(SYSTEM, false, false)],
  data: Buffer.concat([Buffer.from([0]), KEEPER, key(USELESS), u64(3600), u16(2000)]),
}]);
const postPrice = (p, rearm = false) => lendIx(rearm ? 2 : 1, p, [meta(me, true, false), meta(market, false, true)]);
await step(`post price $${row.priceUsd.toPrecision(3)} (USELESS today)`, [postPrice(price)]);

const deposit = (atoms) => lendIx(3, atoms, [meta(me, true, true), meta(market, false, true), meta(position, false, true), meta(mc.to, false, true), meta(cv.to, false, true), meta(TOKEN, false, false), meta(SYSTEM, false, false)]);
const borrow = (atoms, f = feedAddr) => lendIx(4, atoms, [meta(me, true, false), meta(market, false, true), meta(position, false, true), meta(f, false, false), meta(lv.to, false, true), meta(ml.to, false, true), meta(TOKEN, false, false)]);
const repay = (atoms) => lendIx(5, atoms, [meta(me, true, false), meta(market, false, false), meta(position, false, true), meta(ml.to, false, true), meta(lv.to, false, true), meta(TOKEN, false, false)]);
const withdraw = (atoms) => lendIx(6, atoms, [meta(me, true, false), meta(market, false, true), meta(position, false, true), meta(feedAddr, false, false), meta(cv.to, false, true), meta(mc.to, false, true), meta(TOKEN, false, false)]);

// $10K of collateral: at the feed's LTV, max debt = $10K x LTV.
const first = (10_000n * USD * TOK) / price;
await step("deposit $10,000 of collateral", [deposit(first)]);
const value = (first * price) / TOK;
const max = (value * BigInt(feed.max_ltv_bps)) / 10_000n;
const usd = (a) => `$${(Number(a) / 1e6).toLocaleString("en-US", { maximumFractionDigits: 2 })}`;
await refused(`borrow ${usd(max + USD)}: past the feed's LTV (${feed.max_ltv_bps / 100}% of ${usd(value)})`, [borrow(max + USD)], 0x5e33);
await refused("borrow $100 with another account in place of USELESS's feed entry", [borrow(100n * USD, coll.to)], 0x5e31);
await step(`borrow ${usd(max - USD)}: within the feed's LTV`, [borrow(max - USD)]);
await refused(`borrow $2 more: past the LTV`, [borrow(2n * USD)], 0x5e33);
await refused("post a price 50% higher: a jump", [postPrice((price * 3n) / 2n)], 0x5e36);
await step("deposit $50,000 more: the market now holds more than the feed's $50K cap", [deposit(tokens - first)]);
await refused("borrow $100: the market holds more than the feed's cap", [borrow(100n * USD)], 0x5e34);
await step("withdraw the $50,000", [withdraw(tokens - first)]);
await refused("withdraw $1,000 more: what stays would not carry the debt", [withdraw((1_000n * USD * TOK) / price)], 0x5e33);
await step(`repay ${usd(max - USD)}`, [repay(max - USD)]);
await step("withdraw the rest: no debt", [withdraw(first)]);

// Liquidation: the threshold is the higher of the LTV and 1 - the maintenance margin; the bonus is
// the feed's liquidation fee. This run has one signer, so the position's own key liquidates it;
// any signer may (lend/tests/svm.rs has a stranger do it).
const liquidate = (atoms) => ({ programId: LEND, data: Buffer.concat([Buffer.from([7]), u64(atoms), me]), keys: [
  meta(me, true, false), meta(market, false, true), meta(position, false, true), meta(feedAddr, false, false),
  meta(ml.to, false, true), meta(lv.to, false, true), meta(cv.to, false, true), meta(mc.to, false, true), meta(TOKEN, false, false),
] });
const thr = Math.max(feed.max_ltv_bps, 10_000 - feed.maintenance_margin_bps);
await step(`deposit $10,000 again and borrow ${usd(max - USD)}`, [deposit(first), borrow(max - USD)]);
await refused(`liquidate $1,000: owed ${(Number(max - USD) / Number(value) * 100).toFixed(1)}% of the collateral, within the ${thr / 100}% threshold`, [liquidate(1_000n * USD)], 0x5e39);
const dipped = (price * 95n) / 100n;
const owedPct = (Number(max - USD) / Number((first * dipped) / TOK)) * 100;
if (owedPct * 100 <= thr) throw new Error(`a 5% dip leaves ${owedPct}% owed, within the ${thr / 100}% threshold`);
await step(`post a price 5% lower: owed ${owedPct.toFixed(1)}% of the collateral, past the ${thr / 100}% threshold`, [postPrice(dipped)]);
const half = (max - USD) / 2n;
await step(`liquidate ${usd(half)}: collateral worth ${usd((half * BigInt(10_000 + feed.liquidation_fee_bps)) / 10_000n)} (the feed's ${feed.liquidation_fee_bps / 100}% fee on top) goes to the liquidator`, [liquidate(half)]);

const record = {
  run_utc: new Date().toISOString(),
  program: b58encode(LEND),
  program_url: ex(LEND),
  market: b58encode(market),
  market_url: ex(market),
  feed_entry: { token: "USELESS", mint: USELESS, address: feed.address, url: ex(feedAddr), max_ltv_bps: feed.max_ltv_bps, maintenance_margin_bps: feed.maintenance_margin_bps, liquidation_fee_bps: feed.liquidation_fee_bps, oi_cap_usd: feed.oi_cap_usd, exit_usd: feed.exit_usd, updated_unix: feed.updated_unix },
  price_usd: row.priceUsd,
  collateral_mint: b58encode(coll.to),
  loan_mint: b58encode(loan.to),
  steps,
};
mkdirSync(new URL("../lend/devnet/", import.meta.url), { recursive: true });
writeFileSync(new URL("../lend/devnet/useless_lend_record.json", import.meta.url), JSON.stringify(record, null, 2) + "\n");
console.log("lend/devnet/useless_lend_record.json");
