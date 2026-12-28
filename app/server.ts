// Sellable's screen, run locally: pick a token, see the perp settings the model gives it, and open
// a Percolator market with those settings on devnet.
//
// Usage: node --env-file=.env app/server.ts      then open http://localhost:8787
// Public (no devnet, lookups limited): SELLABLE_PUBLIC=1 PORT=8080 node app/server.ts (Dockerfile)
//
// GET /api/settings?mint=<address>&oi=250000 returns Percolator InitMarket arguments as JSON.
//
// Env (defaults in brackets):
// - COINGECKO_API_KEY: for tokens other than the recorded USELESS case
// - PERCOLATOR_DIR [~/src/percolator-prog-121d]: a percolator-prog checkout at 121d73ae with the
//   example percolator/devnet/sellable_devnet.rs built (cargo build --release --example sellable_devnet)
// - SELLABLE_PROGRAM [6UaTUmG5…]: Percolator on devnet
// - SELLABLE_KEY [~/.config/solana/sellable-devnet.json]: payer and market admin
//
// Opening a market spends devnet SOL from SELLABLE_KEY (about 0.16 SOL: rent for the market and
// two portfolios, and 0.05 SOL each for the trader and the maker).

import { createServer, type ServerResponse } from "node:http";
import { readFileSync, existsSync } from "node:fs";
import { spawn } from "node:child_process";
import { randomBytes } from "node:crypto";
import { homedir } from "node:os";
import { liveInputs } from "../engine/live.ts";
import { trendingSolanaTokens, type Trending } from "../engine/board.ts";
import { b58encode, findProgramAddress, key } from "../scripts/solana-lite.mjs";
import { borrowLimit } from "./lend.ts";
import { makeView, settingsJson, uselessPeak, OI_CAPS, DEFAULT_OI_CAP, type Source, type View } from "./view.ts";

const PORT = Number(process.env.PORT ?? 8787);
const HOME = homedir();
const PERCOLATOR_DIR = process.env.PERCOLATOR_DIR ?? `${HOME}/src/percolator-prog-121d`;
const PROGRAM = process.env.SELLABLE_PROGRAM ?? "6UaTUmG5krhPrBpNDKbkEXQvqAcMmuW9UPQ8pyAHFCbC";
const KEY = process.env.SELLABLE_KEY ?? `${HOME}/.config/solana/sellable-devnet.json`;
const RPC = "https://api.devnet.solana.com";
const BIN = `${PERCOLATOR_DIR}/target/release/examples/sellable_devnet`;
// Sellable's matcher on devnet (percolator/matcher): holds the maker to the open-interest cap.
const MATCHER = process.env.SELLABLE_MATCHER ?? "GVvCvEfKMQ1ioX4thTwAPPgXFNwFMv2ng9ycVEUjCr71";

const views = new Map<string, View>();
// Inputs per token, so that changing the open-interest cap does not fetch again.
const inputsCache = new Map<string, Source>();

function view(q: string, oiCap: number): View {
  const v = makeView(q, inputsCache.get(q)!, oiCap);
  views.set(v.key, v);
  return v;
}

const B58 = "123456789ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz";
function base58(bytes: number[]): string {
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

async function devnetStatus() {
  const ready = existsSync(BIN) && existsSync(KEY);
  if (!existsSync(KEY)) return { ready, payer: null, sol: null, program: PROGRAM };
  const payer = base58(JSON.parse(readFileSync(KEY, "utf8")).slice(32, 64));
  const r = await fetch(RPC, {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({ jsonrpc: "2.0", id: 1, method: "getBalance", params: [payer] }),
  }).then((x) => x.json());
  return { ready, payer, sol: (r.result?.value ?? 0) / 1e9, program: PROGRAM, binary: existsSync(BIN) };
}

let running = false;
function openMarket(v: View, res: ServerResponse) {
  if (running) return send(res, 409, { error: "a market is already being opened" });
  if (v.perp.stop || v.dt < 1) return send(res, 400, { error: "this token gets no perp market" });
  if (!existsSync(BIN)) return send(res, 500, { error: `build the example first: ${BIN}` });
  running = true;
  // The symbol comes from CoinGecko: keep letters and digits only in the path.
  const state = `${HOME}/.config/sellable-devnet/app-${v.meta.symbol.toLowerCase().replace(/[^a-z0-9]/g, "") || "token"}-${Date.now()}`;
  const p = v.perp;
  const child = spawn(BIN, [], {
    cwd: PERCOLATOR_DIR,
    env: {
      ...process.env,
      SELLABLE_PROGRAM: PROGRAM,
      SELLABLE_KEY: KEY,
      SELLABLE_STATE: state,
      SELLABLE_MARKET: [p.maintenanceMarginBps, p.initialMarginBps, p.liquidationFeeBps, p.maxPriceMoveBpsPerSlot, v.dt].join(","),
      SELLABLE_PRICE_E6: String(v.priceE6),
      SELLABLE_MATCHER: MATCHER,
      SELLABLE_OI_CAP_USD: String(p.oiCapUsd),
      // Sellable's keeper re-measures this token's exit today and moves the matcher's cap.
      SELLABLE_KEEPER: new URL("..", import.meta.url).pathname, // the checkout the keeper runs from
      SELLABLE_KEEPER_MINT: v.meta.address,
      // No API key in the example's environment: the keeper it runs reads it from .env itself
      // (node --env-file does not override a variable that is already set, even to "").
      COINGECKO_API_KEY: undefined,
    },
  });
  res.writeHead(200, { "content-type": "text/plain; charset=utf-8", "cache-control": "no-store" });
  res.write(`state ${state}\n`);
  child.stdout.on("data", (d) => res.write(d));
  child.stderr.on("data", (d) => res.write(d));
  child.on("close", (code) => {
    running = false;
    res.end(`exit ${code}\n`);
  });
}

function send(res: ServerResponse, status: number, body: unknown, anyOrigin = false) {
  res.writeHead(status, { "content-type": "application/json", ...(anyOrigin ? { "access-control-allow-origin": "*" } : {}) });
  res.end(JSON.stringify(body));
}

const ADDRESS = /^[1-9A-HJ-NP-Za-km-z]{32,44}$/;

// Opening a market spends SOL, so only this server's own page may ask for it: the page carries a
// token made at start-up, and requests must come to and from localhost (no other site, no DNS
// rebinding).
const OPEN_TOKEN = randomBytes(16).toString("hex");
const LOCAL = [`localhost:${PORT}`, `127.0.0.1:${PORT}`];

// Public mode (SELLABLE_PUBLIC=1, see Dockerfile): anyone can look tokens up; nothing is opened
// on devnet, the recorded USELESS case comes from app/static, and lookups are cached and limited
// so that the CoinGecko key is not spent by one visitor.
const PUBLIC = process.env.SELLABLE_PUBLIC === "1";
const CACHE_SECONDS = 15 * 60;
const PER_IP = 6; // new lookups per visitor per 10 minutes
const ALL = 40; // new lookups in total per 10 minutes
const recent: { ip: string; at: number }[] = [];

function allowLookup(ip: string): boolean {
  const now = Date.now();
  while (recent.length && recent[0].at < now - 600_000) recent.shift();
  if (recent.length >= ALL || recent.filter((r) => r.ip === ip).length >= PER_IP) return false;
  recent.push({ ip, at: now });
  return true;
}

class Limited extends Error {}
class Expired extends Error {}

async function source(q: string, fresh: boolean, ip: string, cacheOnly = false): Promise<void> {
  const have = inputsCache.get(q);
  if (q === "useless-peak") {
    if (!have && !PUBLIC) inputsCache.set(q, await uselessPeak());
    return;
  }
  // A token measured for the board stays good for as long as the board shows it.
  const ttl = have?.board ? BOARD_TTL : CACHE_SECONDS;
  const stale = !have || (PUBLIC || cacheOnly ? Date.now() / 1000 - have.at > ttl : fresh);
  if (!stale) return;
  // A click on the board never starts a lookup: the board's measurement or nothing.
  if (cacheOnly) throw new Expired("this board measurement has expired; paste the mint above for a fresh lookup");
  // Visitors asking for the same token at the same time share one lookup (and one count).
  const shared = inFlight.get(q);
  if (shared) return shared;
  if (PUBLIC && !allowLookup(ip)) throw new Limited("too many lookups right now; try again in a few minutes");
  return fetchInputs(q);
}

// One lookup per token at a time, shared by visitors and the board; at most two tokens at once.
const inFlight = new Map<string, Promise<void>>();
const LOOKUP_DEADLINE = 180_000;
function fetchInputs(q: string, forBoard = false): Promise<void> {
  const shared = inFlight.get(q);
  if (shared) return shared;
  // The deadline runs from the moment the lookup is asked for, queue included, and cancels every
  // request still to come, so a slow lookup gives its slot back.
  const stop = new AbortController();
  const timer = setTimeout(() => stop.abort(new Error("the lookup took too long")), LOOKUP_DEADLINE);
  const lookup = oneAtATime(() => {
    stop.signal.throwIfAborted();
    return liveInputs(q, stop.signal);
  }, stop.signal)
    .then((inp) => {
      inputsCache.set(q, { ...inp, at: Math.floor(Date.now() / 1000), board: forBoard });
      evict();
    })
    .finally(() => {
      clearTimeout(timer);
      inFlight.delete(q);
    });
  inFlight.set(q, lookup);
  return lookup;
}

// Keep the caches small: inputs nobody needed for two hours go, and never more than 200 tokens.
function evict(): void {
  const old = Date.now() / 1000 - 2 * 3600;
  const entries = [...inputsCache].filter(([q]) => q !== "useless-peak").sort((a, b) => a[1].at - b[1].at);
  entries.forEach(([q, src], i) => {
    if (src.at < old || entries.length - i > 200) inputsCache.delete(q);
  });
  for (const k of views.keys()) if (!inputsCache.has(k.split("@")[0])) views.delete(k);
}

// Lookups for different tokens run at most two at a time, so that a burst of visitors does not
// hit CoinGecko's and Jupiter's rate limits all at once; the rest wait their turn.
const LOOKUPS_AT_ONCE = 2;
let lookupsRunning = 0;
const waiting: (() => void)[] = [];
async function oneAtATime<T>(job: () => Promise<T>, signal?: AbortSignal): Promise<T> {
  // A finishing lookup hands its slot straight to the next one waiting; a cancelled one leaves the queue.
  if (lookupsRunning >= LOOKUPS_AT_ONCE) {
    await new Promise<void>((go, no) => {
      const entry = () => {
        signal?.removeEventListener("abort", leave);
        go();
      };
      const leave = () => {
        const i = waiting.indexOf(entry);
        if (i >= 0) waiting.splice(i, 1);
        no(signal!.reason);
      };
      if (signal?.aborted) return no(signal.reason);
      signal?.addEventListener("abort", leave, { once: true });
      waiting.push(entry);
    });
  } else lookupsRunning++;
  try {
    return await job();
  } finally {
    const next = waiting.shift();
    if (next) next();
    else lookupsRunning--;
  }
}

// The long-tail board: Solana's trending tokens (CoinGecko), each measured like a lookup, every
// hour. It shares the lookups (and the two slots) with visitors, one token at a time, and fills the
// same cache: a board token opens without a new lookup while the board shows it.
const BOARD_SIZE = 30;
const BOARD_EVERY = 60 * 60_000;
const BOARD_TTL = 75 * 60; // seconds a board-measured token stays good for clicks
// Long-tail tokens: priced for $50K of open interest (or collateral) a side, not the screen's $250K.
const BOARD_OI = 50_000;
type BoardRow = Trending & {
  name: string | null;
  priceUsd: number | null;
  exitUsd: number | null;
  maxLeverage: number | null;
  ltv: number | null;
  stop: string | null;
  error: string | null;
};
// rows: the last complete board; measured: how far the refresh in progress has got.
const board = { at: 0, startedAt: 0, refreshing: false, measured: 0, rows: [] as BoardRow[], error: null as string | null };

// A board token opens from the cache only while its measured inputs are still there and fresh.
function opensWithoutLookup(r: BoardRow): boolean {
  const src = inputsCache.get(r.mint);
  return r.exitUsd != null && !r.error && !!src && Date.now() / 1000 - src.at <= BOARD_TTL;
}

async function refreshBoard(): Promise<void> {
  // A refresh that has run for 45 minutes is given up on, so that the next one can start.
  if (board.refreshing && Date.now() - board.startedAt < 45 * 60_000) return;
  board.refreshing = true;
  board.startedAt = Date.now();
  board.measured = 0;
  const started = board.startedAt;
  try {
    const trending = (await trendingSolanaTokens(2)).slice(0, BOARD_SIZE);
    const rows: BoardRow[] = [];
    for (const t of trending) {
      if (board.startedAt !== started) return; // a newer refresh took over
      const row: BoardRow = { ...t, name: null, priceUsd: null, exitUsd: null, maxLeverage: null, ltv: null, stop: null, error: null };
      try {
        const have = inputsCache.get(t.mint);
        if (!have || Date.now() / 1000 - have.at > CACHE_SECONDS) await fetchInputs(t.mint, true);
        const src = inputsCache.get(t.mint)!;
        src.board = true;
        const v = makeView(t.mint, src, BOARD_OI);
        Object.assign(row, {
          symbol: v.meta.symbol,
          name: v.meta.name,
          priceUsd: v.meta.priceUsd,
          exitUsd: Math.round(v.perp.exit.width),
          maxLeverage: v.perp.stop ? null : v.perp.maxLeverage,
          ltv: v.lending.stop ? null : v.lending.ltv,
          stop: v.perp.stop,
        });
      } catch (e) {
        const m = (e as Error).message;
        // No pool deep enough is a verdict, not a failure.
        if (m.startsWith("no pool over")) row.stop = "no-pool";
        else row.error = m.slice(0, 120);
      }
      rows.push(row);
      board.measured = rows.length;
      if (!board.at) board.rows = [...rows]; // the very first board fills in as it goes
    }
    board.rows = rows;
    board.at = Math.floor(Date.now() / 1000);
    board.error = null;
  } catch (e) {
    board.error = (e as Error).message.slice(0, 200);
  } finally {
    if (board.startedAt === started) board.refreshing = false;
  }
}
// The board's track record (scripts/track-record.mjs, recomputed every 6 hours by the recorder on
// AWS, recorder/lambda.mjs, from the boards it keeps), passed through with a 10-minute cache.
const TRACK_URL = "https://sellable-board-log-abd4e6.s3.ap-northeast-1.amazonaws.com/track/latest.json";

// A token's entry in Sellable's feed on devnet (feed/, written by scripts/feed-keeper.mjs), read
// from the chain itself: the screen shows what a program reading it would see.
const FEED_PROGRAM = key(process.env.FEED_PROGRAM ?? "8FGT4Ae8V1VMjwXYdTpDiGAuqbBJdnxsYZtqC7DU6Yox");
const FEED_KEEPER = key(process.env.FEED_KEEPER_PUBKEY ?? "BJkRiJD3B6sZ5P3rLNNNLVDJ75wCNXuDpTUc67qs1TVF");
const FEED_RPC = process.env.FEED_RPC ?? "https://api.devnet.solana.com";
const feeds = new Map<string, { at: number; body: unknown }>();
const feedsInFlight = new Map<string, Promise<unknown>>();
const feedCalls: number[] = []; // RPC reads in the last minute, for all visitors together
async function feedEntry(mint: string): Promise<unknown> {
  key(mint); // throws on anything but a 32-byte base58 key
  const hit = feeds.get(mint);
  if (hit && Date.now() - hit.at < 60_000) return hit.body;
  const shared = feedsInFlight.get(mint);
  if (shared) return shared;
  const now = Date.now();
  while (feedCalls.length && feedCalls[0] < now - 60_000) feedCalls.shift();
  if (feedCalls.length >= 60) {
    if (hit) return hit.body; // an older copy beats none
    throw new Limited("too many feed reads right now; try again in a minute");
  }
  feedCalls.push(now);
  const p = readFeed(mint).finally(() => feedsInFlight.delete(mint));
  feedsInFlight.set(mint, p);
  return p;
}
async function readFeed(mint: string): Promise<unknown> {
  const m = key(mint);
  const address = b58encode(findProgramAddress([Buffer.from("feed"), FEED_KEEPER, m], FEED_PROGRAM)[0]);
  const r = await fetch(FEED_RPC, {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({ jsonrpc: "2.0", id: 1, method: "getAccountInfo", params: [address, { encoding: "base64", commitment: "confirmed" }] }),
    signal: AbortSignal.timeout(10_000),
  });
  const j = await r.json();
  if (!r.ok || j.error) throw new Error("devnet did not answer");
  const a = j.result?.value;
  let body: Record<string, unknown> = { cluster: "devnet", program: b58encode(FEED_PROGRAM), keeper: b58encode(FEED_KEEPER), address, exists: false };
  if (a && a.owner === b58encode(FEED_PROGRAM)) {
    const d = Buffer.from(a.data[0], "base64");
    // The same checks as feed/src/lib.rs's reader: magic, version 1, the keeper and the mint.
    // 128 bytes before the LTV table, 152 with room for it.
    if ((d.length === 128 || d.length === 152) && d.subarray(0, 8).toString() === "SELLFEED" && d[8] === 1 && Buffer.compare(d.subarray(16, 48), Buffer.from(FEED_KEEPER)) === 0 && Buffer.compare(d.subarray(48, 80), Buffer.from(m)) === 0) {
      body = {
        ...body,
        exists: true,
        verdict: d[10],
        updated_slot: Number(d.readBigUInt64LE(80)),
        updated_unix: Number(d.readBigInt64LE(88)),
        oi_cap_usd: Number(d.readBigUInt64LE(96)) / 1e6,
        exit_usd: Number(d.readBigUInt64LE(104)) / 1e6,
        max_ltv_bps: d.readUInt16LE(112),
        initial_margin_bps: d.readUInt16LE(114),
        maintenance_margin_bps: d.readUInt16LE(116),
        liquidation_fee_bps: d.readUInt16LE(118),
        max_price_move_bps_per_slot: d.readUInt16LE(120),
        // The max LTV at each exit share, for a lender that measures the exit itself (lend/).
        max_ltv_bps_when_exit_is: d.length === 152 && d[122] === 1 ? [9500, 9000, 8500, 8000, 7000, 6000, 5000, 4000, 3000, 2000].map((bps, i) => ({ exit_share_bps: bps, max_ltv_bps: d.readUInt16LE(128 + 2 * i) })) : null,
      };
    }
  }
  feeds.delete(mint);
  feeds.set(mint, { at: Date.now(), body });
  if (feeds.size > 500) feeds.delete(feeds.keys().next().value!); // the oldest
  return body;
}
// The borrow limit (app/lend.ts): about 6 mainnet and 4 devnet RPC calls a lookup, on the public
// RPCs, so cached a minute per token and collateral, and limited for all visitors together.
const lends = new Map<string, { at: number; body: unknown }>();
const lendsInFlight = new Map<string, Promise<unknown>>();
const lendCalls: number[] = [];
const COLLATERALS = [5_000, 20_000, 100_000];
async function lendLimit(mint: string, collateral: number): Promise<unknown> {
  key(mint); // throws on anything but a 32-byte base58 key
  if (!COLLATERALS.includes(collateral)) throw new RangeError(`collateral is one of ${COLLATERALS.join(", ")}`);
  const k = `${mint}:${collateral}`;
  const hit = lends.get(k);
  if (hit && Date.now() - hit.at < 60_000) return hit.body;
  const shared = lendsInFlight.get(k);
  if (shared) return shared;
  const now = Date.now();
  while (lendCalls.length && lendCalls[0] < now - 60_000) lendCalls.shift();
  if (lendCalls.length >= 12) throw new Limited("too many lookups right now; try again in a minute");
  lendCalls.push(now);
  const p = borrowLimit(mint, collateral)
    .then((body) => {
      lends.delete(k);
      lends.set(k, { at: Date.now(), body });
      if (lends.size > 200) lends.delete(lends.keys().next().value!);
      return body;
    })
    .finally(() => lendsInFlight.delete(k));
  lendsInFlight.set(k, p);
  return p;
}

let track: { at: number; body: unknown } = { at: 0, body: null };
async function trackRecord(): Promise<unknown> {
  if (Date.now() - track.at < 10 * 60_000 && track.body) return track.body;
  try {
    const r = await fetch(TRACK_URL, { signal: AbortSignal.timeout(10_000) });
    if (r.ok) track = { at: Date.now(), body: await r.json() };
  } catch {}
  if (!track.body) throw new Error("the track record is not available right now");
  return track.body; // the last good copy if this fetch failed
}

if (process.env.COINGECKO_API_KEY && process.env.SELLABLE_BOARD !== "0") {
  refreshBoard();
  setInterval(refreshBoard, BOARD_EVERY);
}

function viewOrStatic(q: string, oi: number): View {
  if (PUBLIC && q === "useless-peak") return JSON.parse(readFileSync(new URL(`./static/peak-${oi}.json`, import.meta.url), "utf8"));
  return view(q, oi);
}

createServer(async (req, res) => {
  const url = new URL(req.url ?? "/", "http://localhost");
  if (!PUBLIC && !LOCAL.includes(req.headers.host ?? "")) return send(res, 403, { error: "open the screen at http://localhost" });
  const ip = String(req.headers["fly-client-ip"] ?? req.headers["x-forwarded-for"] ?? req.socket.remoteAddress ?? "").split(",")[0].trim();
  try {
    if (req.method === "GET" && url.pathname === "/") {
      res.writeHead(200, { "content-type": "text/html; charset=utf-8" });
      const page = readFileSync(new URL("./index.html", import.meta.url), "utf8");
      return res.end(PUBLIC ? page : page.replace('<meta name="open-token" content="">', `<meta name="open-token" content="${OPEN_TOKEN}">`));
    }
    if (req.method === "GET" && url.pathname === "/lend") {
      res.writeHead(200, { "content-type": "text/html; charset=utf-8" });
      return res.end(readFileSync(new URL("./lend.html", import.meta.url)));
    }
    if (req.method === "GET" && url.pathname === "/api/lend") {
      let body;
      try {
        body = await lendLimit(url.searchParams.get("mint") ?? "", Number(url.searchParams.get("collateral") ?? 20_000));
      } catch (e) {
        const m = (e as Error).message;
        return send(res, e instanceof Limited ? 429 : e instanceof RangeError || /32-byte|base58|no such mint/.test(m) ? 400 : 502, { error: m }, true);
      }
      return send(res, 200, body, true);
    }
    if (req.method === "GET" && url.pathname === "/favicon.ico") {
      res.writeHead(204, { "cache-control": "max-age=86400" });
      return res.end();
    }
    const file = /^\/(replay\.json|og\.png|static\/(peak-\d+|devnet|devnet-feed|devnet-lend|case)\.json)$/.exec(url.pathname);
    if (req.method === "GET" && file) {
      // The recorded crash replay, the static copies (engine/export-replay.ts, export-site.ts) and
      // the link preview image.
      res.writeHead(200, { "content-type": url.pathname.endsWith(".png") ? "image/png" : "application/json" });
      return res.end(readFileSync(new URL(`.${url.pathname}`, import.meta.url)));
    }
    if (req.method === "GET" && (url.pathname === "/api/token" || url.pathname === "/api/settings")) {
      // /api/token is the screen's; /api/settings gives market creators Percolator's InitMarket
      // arguments for a token, as JSON.
      const settings = url.pathname === "/api/settings";
      const q = (settings ? url.searchParams.get("mint") : url.searchParams.get("q") ?? "useless-peak") ?? "";
      const oi = Number(url.searchParams.get("oi") ?? DEFAULT_OI_CAP);
      if (!OI_CAPS.includes(oi)) return send(res, 400, { error: `the open-interest cap (oi) must be one of ${OI_CAPS.join(", ")}` });
      if (q !== "useless-peak" && !ADDRESS.test(q)) return send(res, 400, { error: settings ? "give ?mint=<Solana mint address>" : "give a Solana mint address" });
      await source(q, url.searchParams.get("fresh") === "1", ip, url.searchParams.get("board") === "1");
      const v = viewOrStatic(q, oi);
      return send(res, 200, settings ? settingsJson(v) : v, settings);
    }
    if (req.method === "GET" && url.pathname === "/api/board") {
      return send(res, 200, { as_of_utc: board.at ? new Date(board.at * 1000).toISOString() : null, open_interest_cap_usd: BOARD_OI, refreshing: board.refreshing, measured_so_far: board.measured, error: board.error, rows: board.rows.map((r) => ({ ...r, opens_without_lookup: opensWithoutLookup(r) })) }, true);
    }
    if (req.method === "GET" && url.pathname === "/api/track") {
      return send(res, 200, await trackRecord(), true);
    }
    if (req.method === "GET" && url.pathname === "/api/feed") {
      let body;
      try { body = await feedEntry(url.searchParams.get("mint") ?? ""); } catch (e) { return send(res, e instanceof Limited ? 429 : /32-byte|base58/.test((e as Error).message) ? 400 : 502, { error: (e as Error).message }, true); }
      return send(res, 200, body, true);
    }
    if (req.method === "GET" && url.pathname === "/api/devnet") {
      return send(res, 200, PUBLIC ? { public: true } : await devnetStatus());
    }
    if (!PUBLIC && req.method === "POST" && url.pathname === "/api/open") {
      const origin = req.headers.origin ?? "";
      if (req.headers["x-open-token"] !== OPEN_TOKEN || !LOCAL.some((h) => origin === `http://${h}`)) {
        return send(res, 403, { error: "only this screen can open markets" });
      }
      // Only settings the server computed itself are sent to devnet.
      const v = views.get(url.searchParams.get("key") ?? "");
      if (!v) return send(res, 404, { error: "look the token up first" });
      return openMarket(v, res);
    }
    send(res, 404, { error: "not found" });
  } catch (e) {
    send(res, e instanceof Limited ? 429 : e instanceof Expired ? 409 : 500, { error: (e as Error).message });
  }
}).listen(PORT, PUBLIC ? "0.0.0.0" : "127.0.0.1", () => console.log(`Sellable${PUBLIC ? " (public)" : ""}: http://localhost:${PORT}`));
