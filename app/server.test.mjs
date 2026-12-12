// The server's HTTP API, run as the public site runs it (SELLABLE_PUBLIC=1) and as the local screen,
// with its outside calls answered from a fixture (server.fetch-mock.mjs). Part of npm test.
import { test, before, after } from "node:test";
import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { request } from "node:http";
import { mkdtempSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { b58encode, findProgramAddress, key } from "../scripts/solana-lite.mjs";

const HERE = new URL(".", import.meta.url).pathname;
const FEED_PROGRAM = "8FGT4Ae8V1VMjwXYdTpDiGAuqbBJdnxsYZtqC7DU6Yox";
const KEEPER = "BJkRiJD3B6sZ5P3rLNNNLVDJ75wCNXuDpTUc67qs1TVF";
const mintA = b58encode(new Uint8Array(32).fill(7)); // has an entry
const mintB = b58encode(new Uint8Array(32).fill(9)); // an account at its address written for another mint
const mintC = b58encode(new Uint8Array(32).fill(11)); // nothing there
const feedAddress = (mint) => b58encode(findProgramAddress([Buffer.from("feed"), key(KEEPER), key(mint)], key(FEED_PROGRAM))[0]);
function entry(mint) {
  const d = Buffer.alloc(128);
  d.write("SELLFEED", 0);
  d[8] = 1; // version
  d[10] = 0; // a market
  Buffer.from(key(KEEPER)).copy(d, 16);
  Buffer.from(key(mint)).copy(d, 48);
  d.writeBigUInt64LE(123456n, 80);
  d.writeBigInt64LE(1765500000n, 88);
  d.writeBigUInt64LE(50_000_000_000n, 96); // $50K cap
  d.writeBigUInt64LE(153_809_000_000n, 104); // $153,809 exit
  d.writeUInt16LE(8139, 112);
  d.writeUInt16LE(2063, 114);
  d.writeUInt16LE(1650, 116);
  d.writeUInt16LE(217, 118);
  d.writeUInt16LE(2, 120);
  return d;
}
const track = { generated_utc: "2026-12-12T04:48:14.291Z", horizons: { "72h": { market: { measured: 10 } } }, tokens: [] };
const dir = mkdtempSync(join(tmpdir(), "server-"));
writeFileSync(join(dir, "fx.json"), JSON.stringify({
  track,
  accounts: {
    [feedAddress(mintA)]: { owner: FEED_PROGRAM, data: [entry(mintA).toString("base64"), "base64"] },
    [feedAddress(mintB)]: { owner: FEED_PROGRAM, data: [entry(mintA).toString("base64"), "base64"] },
  },
}));

const servers = [];
async function start(env) {
  const port = 20000 + Math.floor(Math.random() * 20000);
  const child = spawn(process.execPath, ["--import", join(HERE, "server.fetch-mock.mjs"), join(HERE, "server.ts")], {
    env: { PATH: process.env.PATH, HOME: dir, PORT: String(port), SERVER_FIXTURE: join(dir, "fx.json"), SELLABLE_BOARD: "0", ...env },
    stdio: ["ignore", "pipe", "pipe"],
  });
  servers.push(child);
  await new Promise((ok, no) => {
    child.stdout.on("data", (b) => String(b).includes("http://localhost") && ok());
    child.on("exit", (c) => no(new Error(`server exited ${c}`)));
  });
  return `http://127.0.0.1:${port}`;
}
let pub, local;
before(async () => { [pub, local] = await Promise.all([start({ SELLABLE_PUBLIC: "1" }), start({})]); });
after(() => servers.forEach((s) => s.kill()));

test("the settings for the recorded USELESS peak: Percolator's InitMarket arguments, open to any origin", async () => {
  const r = await fetch(`${pub}/api/settings?mint=useless-peak&oi=250000`);
  assert.equal(r.status, 200);
  assert.equal(r.headers.get("access-control-allow-origin"), "*");
  const j = await r.json();
  assert.equal(j.token.symbol, "USELESS");
  assert.equal(j.max_leverage, 3.72);
  assert.deepEqual([j.listing.maintenance_margin, j.listing.initial_margin, j.listing.liquidation_fee], [0.227, 0.2691, 0.0814]);
  const s = j.percolator_init_market.set_by_sellable;
  assert.deepEqual([s.maintenance_margin_bps, s.initial_margin_bps, s.liquidation_fee_bps], [2270, 2691, 814]);
  assert.ok(Math.abs(1 / j.listing.initial_margin - j.max_leverage) < 0.01); // max leverage = 1 / initial margin
  assert.ok(j.lending.max_ltv > 0 && j.lending.max_ltv < 1);
  // A smaller cap is a smaller position to unwind: a lower fee.
  const small = await (await fetch(`${pub}/api/settings?mint=useless-peak&oi=50000`)).json();
  assert.ok(small.listing.liquidation_fee < j.listing.liquidation_fee);
});

test("bad requests are refused with the reason, before any lookup", async () => {
  const bad = async (path) => { const r = await fetch(pub + path); return [r.status, (await r.json()).error]; };
  const [s1, e1] = await bad("/api/settings?mint=useless-peak&oi=123");
  assert.equal(s1, 400);
  assert.match(e1, /must be one of/);
  const [s2, e2] = await bad("/api/settings?mint=not-a-mint");
  assert.equal(s2, 400);
  assert.match(e2, /mint/);
  const [s3] = await bad("/api/feed?mint=0OIl");
  assert.equal(s3, 400);
  const [s4] = await bad("/static/../server.ts");
  assert.equal(s4, 404);
  const [s5] = await bad("/nothing");
  assert.equal(s5, 404);
});

test("a feed entry is read from devnet and decoded; one at the address but for another mint, or none, is no entry", async () => {
  const a = await (await fetch(`${pub}/api/feed?mint=${mintA}`)).json();
  assert.equal(a.exists, true);
  assert.equal(a.address, feedAddress(mintA));
  assert.equal(a.verdict, 0);
  assert.equal(a.oi_cap_usd, 50000);
  assert.equal(a.exit_usd, 153809);
  assert.deepEqual([a.max_ltv_bps, a.initial_margin_bps, a.maintenance_margin_bps, a.liquidation_fee_bps, a.max_price_move_bps_per_slot], [8139, 2063, 1650, 217, 2]);
  assert.equal(a.updated_slot, 123456);
  assert.equal((await (await fetch(`${pub}/api/feed?mint=${mintB}`)).json()).exists, false);
  const c = await (await fetch(`${pub}/api/feed?mint=${mintC}`)).json();
  assert.equal(c.exists, false);
  assert.equal(c.keeper, KEEPER);
});

test("the track record is passed through, open to any origin", async () => {
  const r = await fetch(`${pub}/api/track`);
  assert.equal(r.headers.get("access-control-allow-origin"), "*");
  assert.deepEqual(await r.json(), track);
});

test("the public site cannot open devnet markets; the local screen only from itself, with its token", async () => {
  assert.equal((await fetch(`${pub}/api/open?key=x`, { method: "POST" })).status, 404);
  assert.deepEqual(await (await fetch(`${pub}/api/devnet`)).json(), { public: true });
  // Locally: another site's page (another Host) is refused, and so is a POST without the screen's token.
  // (fetch cannot set Host, so this one goes through node:http)
  const other = await new Promise((ok, no) => request(`${local}/api/board`, { headers: { host: "evil.example" } }, (r) => { r.resume(); ok(r.statusCode); }).on("error", no).end());
  assert.equal(other, 403);
  const host = new URL(local).host;
  const r = await fetch(`${local}/api/open?key=x`, { method: "POST", headers: { origin: `http://${host}` } });
  assert.equal(r.status, 403);
  // The screen carries the token in its page, and only the local one.
  const page = await (await fetch(`${local}/`)).text();
  assert.match(page, /<meta name="open-token" content="[0-9a-f]{32}">/);
  assert.doesNotMatch(await (await fetch(`${pub}/`)).text(), /content="[0-9a-f]{32}"/);
});
