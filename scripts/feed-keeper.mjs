// The feed keeper: writes each token the live board gives a market to Sellable's feed program on
// Solana (feed/), one account per token, and writes a token that has lost its market again with
// its verdict and every setting at zero. Reads only the public screen (GET /api/board and
// GET /api/settings, $50K a side, as the board prices them); signs with a devnet key.
//
// Usage: FEED_KEEPER="$(cat keeper.json)" node scripts/feed-keeper.mjs
// Env: FEED_KEEPER (a Solana CLI key file's contents), FEED_PROGRAM [8FGT4Ae8…], SOLANA_RPC
// [devnet], SELLABLE_SITE [https://sellable-perps.fly.dev], FEED_LTV_TABLE [off]: "1" also writes the
// max LTV at each exit share (the screen's lending.max_ltv_when_exit_is), which a feed program from
// before the table refuses: turn it on once the program is upgraded.

import { b58encode, findProgramAddress, key, keypair, rpc, sendAndConfirm } from "./solana-lite.mjs";
import { ltvTable } from "./feed-table.mjs";

const PROGRAM = key(process.env.FEED_PROGRAM ?? "8FGT4Ae8V1VMjwXYdTpDiGAuqbBJdnxsYZtqC7DU6Yox");
const RPC = process.env.SOLANA_RPC ?? "https://api.devnet.solana.com";
const SITE = process.env.SELLABLE_SITE ?? "https://sellable-perps.fly.dev";
const SYSTEM = new Uint8Array(32);
const OI = 50_000;
const VERDICTS = { "no-pool": 1, thin: 2, "mint-authority": 3, "freeze-authority": 4, holders: 5 };
const LTV_TABLE = process.env.FEED_LTV_TABLE === "1";

if (!process.env.FEED_KEEPER) throw new Error("FEED_KEEPER is not set");
const keeper = keypair(process.env.FEED_KEEPER);
const call = rpc(RPC);

async function json(path) {
  const res = await fetch(SITE + path, { signal: AbortSignal.timeout(60_000) });
  const j = await res.json().catch(() => ({}));
  if (!res.ok) throw new Error(`${path}: HTTP ${res.status} ${j.error ?? ""}`);
  return j;
}

const u16 = (x) => {
  if (!Number.isInteger(x) || x < 0 || x > 0xffff) throw new Error(`not a u16: ${x}`);
  return [x & 0xff, x >> 8];
};
const u64 = (x) => {
  if (typeof x !== "bigint" || x < 0n || x > 0xffffffffffffffffn) throw new Error(`not a u64: ${x}`);
  const b = new Uint8Array(8);
  new DataView(b.buffer).setBigUint64(0, BigInt(x), true);
  return [...b];
};
// Dollars to micro-dollars; the screen's amounts are whole dollars or cents, far below 2^53 / 1e6.
const usdE6 = (usd) => {
  if (usd == null) return 0n;
  if (!Number.isFinite(usd) || usd < 0 || usd > 1e12) throw new Error(`not a dollar amount: ${usd}`);
  return BigInt(Math.round(usd * 100)) * 10_000n;
};

function writeIx(mint, e) {
  const feed = findProgramAddress([Buffer.from("feed"), keeper.publicKey, mint], PROGRAM)[0];
  const data = Uint8Array.from([0, ...mint, ...entryBytes(e)]);
  return {
    programId: PROGRAM,
    keys: [
      { pubkey: keeper.publicKey, isSigner: true, isWritable: true },
      { pubkey: feed, isSigner: false, isWritable: true },
      { pubkey: SYSTEM, isSigner: false, isWritable: false },
    ],
    data,
  };
}

// The write's entry part, and the LTV table after it when there is one.
function entryBytes(e) {
  return [e.verdict, ...u64(e.oiCapUsdE6), ...u64(e.exitUsdE6), ...u16(e.ltvBps), ...u16(e.imBps), ...u16(e.mmBps), ...u16(e.feeBps), ...u16(e.moveBps), ...(e.table ?? []).flatMap(u16)];
}

// What the keeper has written so far: mint -> { verdict, updatedUnix, entry bytes }.
async function existing() {
  const accounts = await call("getProgramAccounts", [b58encode(PROGRAM), { encoding: "base64", filters: [{ memcmp: { offset: 0, bytes: b58encode(Buffer.from("SELLFEED")) } }, { memcmp: { offset: 16, bytes: b58encode(keeper.publicKey) } }] }]);
  const out = new Map();
  for (const a of accounts) {
    const d = Buffer.from(a.account.data[0], "base64");
    if (d.subarray(0, 8).toString() !== "SELLFEED") continue;
    // An entry from before the table is 128 bytes; one with it carries a flag at 122 and the table at 128.
    const table = d.length >= 148 && d[122] === 1 ? d.subarray(128, 148) : Buffer.alloc(0);
    out.set(b58encode(d.subarray(48, 80)), { verdict: d[10], updatedUnix: Number(d.readBigInt64LE(88)), fields: Buffer.concat([d.subarray(10, 11), d.subarray(96, 122), table]).toString("hex") });
  }
  return out;
}

const board = await json("/api/board");
if (!board.as_of_utc) {
  console.log("no complete board yet");
  process.exit(0);
}
const asOf = Date.parse(board.as_of_utc) / 1000;
const now = Date.now() / 1000;
// A board that has not refreshed for 2 hours must not keep the feed looking fresh: its tokens'
// settings are left to go stale (readers stop growth on a stale entry); lost markets still go out.
const boardFresh = Number.isFinite(asOf) && now - asOf < 2 * 3600;
// An entry is rewritten when it changes, or every 50 minutes so that its slot shows it is current.
const REFRESH = 50 * 60;
const have = await existing();
const balance = (await call("getBalance", [b58encode(keeper.publicKey)])).value / 1e9;
console.log(`board ${board.as_of_utc}, ${board.rows.length} rows; ${have.size} feeds; keeper ${b58encode(keeper.publicKey)} with ${balance.toFixed(4)} SOL`);
if (balance < 0.01) throw new Error("the keeper is out of devnet SOL");
if (!boardFresh) console.log(`the board is ${((now - asOf) / 3600).toFixed(1)} h old: market entries are not refreshed`);
// Tokens that drop off the board are not rewritten: their entries go stale, which readers treat
// as no growth. A row the board could not measure (r.error) is left alone the same way.

let wrote = 0;
let failed = 0;
for (const r of board.rows) {
  if (r.error) continue;
  const prev = have.get(r.mint);
  let e = null;
  if (r.stop == null && r.maxLeverage != null) {
    if (!boardFresh) continue;
    try {
      const s = await json(`/api/settings?mint=${r.mint}&oi=${OI}`);
      if (s.no_market_because) e = { verdict: VERDICTS[s.no_market_because] ?? 2, exitUsdE6: usdE6(s.exit_usd_at_5pct_loss) };
      else {
        const m = s.percolator_init_market.set_by_sellable;
        e = {
          verdict: 0,
          oiCapUsdE6: usdE6(s.listing.max_open_interest_usd_per_side),
          exitUsdE6: usdE6(s.exit_usd_at_5pct_loss),
          ltvBps: s.lending ? Math.floor(s.lending.max_ltv * 10_000 + 1e-6) : 0, // max_ltv has 4 decimals
          imBps: m.initial_margin_bps,
          mmBps: m.maintenance_margin_bps,
          feeBps: m.liquidation_fee_bps,
          moveBps: m.max_price_move_bps_per_slot,
        };
        // In table mode a missing table fails this token (caught below): no write, the stored one stays.
        if (LTV_TABLE && e.ltvBps > 0) e.table = ltvTable(s.lending, e.ltvBps);
      }
    } catch (err) {
      console.error(`${r.symbol}: ${err.message}`);
      failed++;
      continue;
    }
  } else if (prev && prev.verdict === 0) {
    // It had a market and has lost it: say so, rather than leave the old settings standing.
    e = { verdict: VERDICTS[r.stop] ?? 2, exitUsdE6: usdE6(r.exitUsd) };
  }
  if (!e) continue;
  e = { oiCapUsdE6: 0n, ltvBps: 0, imBps: 0, mmBps: 0, feeBps: 0, moveBps: 0, ...e };
  // Unchanged and written recently: nothing to do.
  const fields = Buffer.from(entryBytes(e)).toString("hex");
  if (prev && prev.fields === fields && now - prev.updatedUnix < REFRESH) continue;
  if (prev && prev.verdict !== 0 && e.verdict !== 0 && prev.fields === fields) continue; // no market, still none
  try {
    const sig = await sendAndConfirm(call, keeper, [writeIx(key(r.mint), e)]);
    wrote++;
    console.log(`${r.symbol.padEnd(10)} ${e.verdict === 0 ? `market IM ${e.imBps} MM ${e.mmBps} fee ${e.feeBps} LTV ${e.ltvBps} cap $${Number(e.oiCapUsdE6) / 1e6}` : `no market (${r.stop ?? "settings"})`}  ${sig}`);
  } catch (err) {
    console.error(`${r.symbol}: ${err.message}`);
    failed++;
  }
}
console.log(`wrote ${wrote}, failed ${failed}`);
if (failed) process.exit(1);
