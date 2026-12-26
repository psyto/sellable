// A run of Sellable lend on devnet with a Token-2022 collateral shaped like pump's mints
// (MetadataPointer and TokenMetadata, no freeze authority), its vault a Token-2022 account with
// ImmutableOwner, and a feed entry for it written by this run's key as its own keeper (USELESS's
// entry today, copied). Deposit, borrow to the entry's LTV and no further, repay, withdraw, all
// through Token-2022; and a mint with a permanent delegate refused at init.
// Writes lend/devnet/t22_lend_record.json.
//
// Usage: SELLABLE_KEY="$(cat ~/.config/solana/sellable-devnet.json)" node scripts/lend-t22-devnet.mjs

import { createHash } from "node:crypto";
import { mkdirSync, writeFileSync } from "node:fs";
import { b58encode, findProgramAddress, key, keypair, rpc, sendAndConfirm, transaction } from "./solana-lite.mjs";

const LEND = key(process.env.LEND_PROGRAM ?? "2pDLPAnEJ8bME2j3hT2KanDyNN75qh2Nw6num1woWk7h");
const FEED = key("8FGT4Ae8V1VMjwXYdTpDiGAuqbBJdnxsYZtqC7DU6Yox");
const USELESS = "Dz9mQ9NzkBcCsuGPFJ3r1bS4wgqKMHBPiVuniW8Mbonk";
const TOKEN = key("TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA");
const T22 = key("TokenzQdBNbLqP5VEhdkAS6EPFLC1PHnBqCXEpPxuEb");
const SYSTEM = new Uint8Array(32);
const RPC = process.env.SOLANA_RPC ?? "https://api.devnet.solana.com";
const SITE = process.env.SELLABLE_SITE ?? "https://sellable-perps.fly.dev";
const USD = 1_000_000n;
const TOK = 1_000_000n;

if (!process.env.SELLABLE_KEY) throw new Error("SELLABLE_KEY is not set");
const payer = keypair(process.env.SELLABLE_KEY);
const call = rpc(RPC);
const me = payer.publicKey;

const u64 = (n) => { const b = Buffer.alloc(8); b.writeBigUInt64LE(BigInt(n)); return b; };
const u16 = (n) => { const b = Buffer.alloc(2); b.writeUInt16LE(n); return b; };
const u32 = (n) => { const b = Buffer.alloc(4); b.writeUInt32LE(n); return b; };
const str = (s) => Buffer.concat([u32(Buffer.byteLength(s)), Buffer.from(s)]);
const meta = (pubkey, isSigner, isWritable) => ({ pubkey, isSigner, isWritable });
const withSeed = (base, seed, owner) => new Uint8Array(createHash("sha256").update(Buffer.concat([base, Buffer.from(seed), owner])).digest());
const ex = (k) => `https://explorer.solana.com/address/${b58encode(k)}?cluster=devnet`;
const txUrl = (s) => `https://explorer.solana.com/tx/${s}?cluster=devnet`;
const usd = (a) => `$${(Number(a) / 1e6).toLocaleString("en-US", { maximumFractionDigits: 2 })}`;

const steps = [];
async function step(what, ixs) {
  const sig = await sendAndConfirm(call, payer, ixs);
  steps.push({ step: what, ok: true, signature: sig, url: txUrl(sig) });
  console.log(`✓ ${what}  ${sig}`);
  return sig;
}
async function refused(what, ixs, code) {
  const { value } = await call("getLatestBlockhash", [{ commitment: "confirmed" }]);
  const tx = transaction(payer, ixs, value.blockhash);
  const sim = (await call("simulateTransaction", [Buffer.from(tx.bytes).toString("base64"), { encoding: "base64", commitment: "confirmed", sigVerify: true }])).value;
  const got = sim.err?.InstructionError?.[1]?.Custom;
  if (got !== code) throw new Error(`${what}: expected 0x${code.toString(16)}, got ${JSON.stringify(sim.err)}\n${(sim.logs ?? []).join("\n")}`);
  steps.push({ step: what, ok: false, error: `0x${code.toString(16)}`, note: "rejected when simulated against the program, so never sent" });
  console.log(`✗ ${what}  0x${code.toString(16)} (as intended)`);
}
const rent = async (space) => BigInt(await call("getMinimumBalanceForRentExemption", [space]));
async function createWithSeed(seed, space, owner, lamportsFor = space) {
  const to = withSeed(me, seed, owner);
  const data = Buffer.concat([Buffer.from([3, 0, 0, 0]), me, u64(seed.length), Buffer.from(seed), u64(await rent(lamportsFor)), u64(space), owner]);
  return { to, ix: { programId: SYSTEM, keys: [meta(me, true, true), meta(to, false, true), meta(me, true, false)], data } };
}
const initMint = (program, mint) => ({ programId: program, keys: [meta(mint, false, true)], data: Buffer.concat([Buffer.from([20, 6]), me, Buffer.from([0])]) }); // InitializeMint2, no freeze authority
const initAccount = (program, acc, mint, owner) => ({ programId: program, keys: [meta(acc, false, true), meta(mint, false, false)], data: Buffer.concat([Buffer.from([18]), owner]) }); // InitializeAccount3
const mintTo = (program, mint, dest, amount) => ({ programId: program, keys: [meta(mint, false, true), meta(dest, false, true), meta(me, true, false)], data: Buffer.concat([Buffer.from([7]), u64(amount)]) });
const lendIx = (tag, amount, keys) => ({ programId: LEND, keys, data: Buffer.concat([Buffer.from([tag]), u64(amount)]) });
// Token-2022 extensions.
const metadataPointer = (mint) => ({ programId: T22, keys: [meta(mint, false, true)], data: Buffer.concat([Buffer.from([39, 0]), me, mint]) });
const permanentDelegate = (mint) => ({ programId: T22, keys: [meta(mint, false, true)], data: Buffer.concat([Buffer.from([35]), me]) });
const immutableOwner = (acc) => ({ programId: T22, keys: [meta(acc, false, true)], data: Buffer.from([22]) });
const tokenMetadata = (mint, name, symbol, uri) => ({
  programId: T22,
  keys: [meta(mint, false, true), meta(me, false, false), meta(mint, false, false), meta(me, true, false)],
  data: Buffer.concat([createHash("sha256").update("spl_token_metadata_interface:initialize_account").digest().subarray(0, 8), str(name), str(symbol), str(uri)]),
});

const feed = await (await fetch(`${SITE}/api/feed?mint=${USELESS}`)).json();
if (!feed.exists || feed.verdict !== 0) throw new Error("USELESS's entry has no market right now");
const board = await (await fetch(`${SITE}/api/board`)).json();
const row = board.rows.find((r) => r.mint === USELESS);
if (!row?.priceUsd) throw new Error("USELESS is not on the board right now: no price");
const price = BigInt(Math.round(row.priceUsd * 1e6));
console.log(`USELESS: $${row.priceUsd}; entry LTV ${feed.max_ltv_bps}`);

const tag = Date.now().toString(36);
// A pump-shaped mint: 82 + padding to 165 + type byte + MetadataPointer (4 + 64) before InitializeMint;
// TokenMetadata grows it after, so it is funded for 600 bytes.
const coll = await createWithSeed(`p${tag}`, 234, T22, 600);
const loan = await createWithSeed(`u${tag}`, 82, TOKEN);
await step("Token-2022 collateral mint (MetadataPointer, TokenMetadata, no freeze authority) and a classic loan mint", [
  coll.ix, metadataPointer(coll.to), initMint(T22, coll.to), tokenMetadata(coll.to, "Sellable test", "STEST", "https://sellable-perps.fly.dev"),
  loan.ix, initMint(TOKEN, loan.to),
]);
const [market] = findProgramAddress([Buffer.from("market"), me, coll.to], LEND);
const [position] = findProgramAddress([Buffer.from("position"), market, me], LEND);
const cv = await createWithSeed(`cv${tag}`, 170, T22);
const mc = await createWithSeed(`mc${tag}`, 170, T22);
const lv = await createWithSeed(`lv${tag}`, 165, TOKEN);
const ml = await createWithSeed(`ml${tag}`, 165, TOKEN);
await step("collateral vault (Token-2022, ImmutableOwner, owned by the market), the key's accounts, $100K to lend", [
  cv.ix, immutableOwner(cv.to), initAccount(T22, cv.to, coll.to, market), mc.ix, immutableOwner(mc.to), initAccount(T22, mc.to, coll.to, me),
  lv.ix, initAccount(TOKEN, lv.to, loan.to, market), ml.ix, initAccount(TOKEN, ml.to, loan.to, me), mintTo(TOKEN, loan.to, lv.to, 100_000n * USD),
]);
const collateral = (10_000n * USD * TOK) / price; // $10K
await step("mint $10K of collateral to the key (through Token-2022)", [mintTo(T22, coll.to, mc.to, collateral)]);

const [entry] = findProgramAddress([Buffer.from("feed"), me, coll.to], FEED);
await step("feed entry for the test mint (this key as keeper): USELESS's entry", [{
  programId: FEED, keys: [meta(me, true, true), meta(entry, false, true), meta(SYSTEM, false, false)],
  data: Buffer.concat([Buffer.from([0]), coll.to, Buffer.from([0]), u64(BigInt(Math.round(feed.oi_cap_usd * 1e6))), u64(BigInt(Math.round(feed.exit_usd * 1e6))),
    u16(feed.max_ltv_bps), u16(feed.initial_margin_bps), u16(feed.maintenance_margin_bps), u16(feed.liquidation_fee_bps), u16(feed.max_price_move_bps_per_slot)]),
}]);
const init = (mint, vault, mkt) => ({
  programId: LEND,
  keys: [meta(me, true, true), meta(mkt, false, true), meta(mint, false, false), meta(loan.to, false, false), meta(vault, false, false), meta(lv.to, false, false), meta(SYSTEM, false, false)],
  data: Buffer.concat([Buffer.from([0]), me, mint, u64(3600), u16(2000)]),
});

// A mint with a permanent delegate (it could take the vault's tokens): refused at init.
const bad = await createWithSeed(`d${tag}`, 202, T22);
const [badMarket] = findProgramAddress([Buffer.from("market"), me, bad.to], LEND);
const bv = await createWithSeed(`bv${tag}`, 170, T22);
await step("a Token-2022 mint with a permanent delegate, and a vault for it", [bad.ix, permanentDelegate(bad.to), initMint(T22, bad.to), bv.ix, immutableOwner(bv.to), initAccount(T22, bv.to, bad.to, badMarket)]);
await refused("init a market on the mint with a permanent delegate", [init(bad.to, bv.to, badMarket)], 0x5e37);

await step("init market on the pump-shaped Token-2022 mint", [init(coll.to, cv.to, market)]);
await step(`post price $${row.priceUsd.toPrecision(3)} (USELESS today)`, [lendIx(1, price, [meta(me, true, false), meta(market, false, true)])]);
const deposit = (a) => lendIx(3, a, [meta(me, true, true), meta(market, false, true), meta(position, false, true), meta(mc.to, false, true), meta(cv.to, false, true), meta(T22, false, false), meta(SYSTEM, false, false)]);
const borrow = (a) => lendIx(4, a, [meta(me, true, false), meta(market, false, true), meta(position, false, true), meta(entry, false, false), meta(lv.to, false, true), meta(ml.to, false, true), meta(TOKEN, false, false)]);
const repay = (a) => lendIx(5, a, [meta(me, true, false), meta(market, false, false), meta(position, false, true), meta(ml.to, false, true), meta(lv.to, false, true), meta(TOKEN, false, false)]);
const withdraw = (a) => lendIx(6, a, [meta(me, true, false), meta(market, false, true), meta(position, false, true), meta(entry, false, false), meta(cv.to, false, true), meta(mc.to, false, true), meta(T22, false, false)]);
await step("deposit $10,000 of collateral (Token-2022 transfer)", [deposit(collateral)]);
const value = (collateral * price) / TOK;
const max = (value * BigInt(feed.max_ltv_bps)) / 10_000n;
await refused(`borrow ${usd(max + USD)}: past the entry's LTV`, [borrow(max + USD)], 0x5e33);
await step(`borrow ${usd(max - USD)}`, [borrow(max - USD)]);
await step(`repay ${usd(max - USD)}`, [repay(max - USD)]);
await step("withdraw all the collateral (Token-2022 transfer from the vault)", [withdraw(collateral)]);
const bal = async (k) => Buffer.from((await call("getAccountInfo", [b58encode(k), { encoding: "base64" }])).value.data[0], "base64").readBigUInt64LE(64);
const [back, left] = [await bal(mc.to), await bal(cv.to)];
if (back !== collateral || left !== 0n) throw new Error(`balances: key ${back}, vault ${left}`);
console.log(`back to the key: ${back} atoms, vault ${left}`);

const record = {
  run_utc: new Date().toISOString(),
  program: b58encode(LEND), program_url: ex(LEND),
  market: b58encode(market), market_url: ex(market),
  collateral_mint: { address: b58encode(coll.to), url: ex(coll.to), program: "Token-2022", extensions: ["MetadataPointer", "TokenMetadata"] },
  refused_mint: { address: b58encode(bad.to), url: ex(bad.to), extensions: ["PermanentDelegate"] },
  feed_entry: { address: b58encode(entry), url: ex(entry), copied_from: "USELESS", max_ltv_bps: feed.max_ltv_bps },
  price_usd: row.priceUsd, collateral_usd: Number(value) / 1e6, max_usd: Number(max) / 1e6,
  steps,
};
mkdirSync(new URL("../lend/devnet/", import.meta.url), { recursive: true });
writeFileSync(new URL("../lend/devnet/t22_lend_record.json", import.meta.url), JSON.stringify(record, null, 2) + "\n");
console.log("lend/devnet/t22_lend_record.json");
