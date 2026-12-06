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

async function source(q: string, fresh: boolean, ip: string): Promise<void> {
  const have = inputsCache.get(q);
  if (q === "useless-peak") {
    if (!have && !PUBLIC) inputsCache.set(q, await uselessPeak());
    return;
  }
  const stale = !have || (PUBLIC ? Date.now() / 1000 - have.at > CACHE_SECONDS : fresh);
  if (!stale) return;
  // Visitors asking for the same token at the same time share one lookup (and one count).
  const shared = inFlight.get(q);
  if (shared) return shared;
  if (PUBLIC && !allowLookup(ip)) throw new Limited("too many lookups right now; try again in a few minutes");
  const lookup = oneAtATime(() => liveInputs(q))
    .then((inp) => void inputsCache.set(q, { ...inp, at: Math.floor(Date.now() / 1000) }))
    .finally(() => inFlight.delete(q));
  inFlight.set(q, lookup);
  return lookup;
}
const inFlight = new Map<string, Promise<void>>();

// Lookups for different tokens run at most two at a time, so that a burst of visitors does not
// hit CoinGecko's and Jupiter's rate limits all at once; the rest wait their turn.
const LOOKUPS_AT_ONCE = 2;
let lookupsRunning = 0;
const waiting: (() => void)[] = [];
async function oneAtATime<T>(job: () => Promise<T>): Promise<T> {
  // A finishing lookup hands its slot straight to the next one waiting.
  if (lookupsRunning >= LOOKUPS_AT_ONCE) await new Promise<void>((go) => waiting.push(go));
  else lookupsRunning++;
  try {
    return await job();
  } finally {
    const next = waiting.shift();
    if (next) next();
    else lookupsRunning--;
  }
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
    if (req.method === "GET" && url.pathname === "/favicon.ico") {
      res.writeHead(204, { "cache-control": "max-age=86400" });
      return res.end();
    }
    const file = /^\/(replay\.json|og\.png|static\/(peak-\d+|devnet)\.json)$/.exec(url.pathname);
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
      await source(q, url.searchParams.get("fresh") === "1", ip);
      const v = viewOrStatic(q, oi);
      return send(res, 200, settings ? settingsJson(v) : v, settings);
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
    send(res, e instanceof Limited ? 429 : 500, { error: (e as Error).message });
  }
}).listen(PORT, PUBLIC ? "0.0.0.0" : "127.0.0.1", () => console.log(`Sellable${PUBLIC ? " (public)" : ""}: http://localhost:${PORT}`));
