// Sellable's screen, run locally: pick a token, see the perp settings the model gives it, and open
// a Percolator market with those settings on devnet.
//
// Usage: node --env-file=.env app/server.ts      then open http://localhost:8787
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
import { makeView, uselessPeak, OI_CAPS, DEFAULT_OI_CAP, type Source, type View } from "./view.ts";

const PORT = Number(process.env.PORT ?? 8787);
const HOME = homedir();
const PERCOLATOR_DIR = process.env.PERCOLATOR_DIR ?? `${HOME}/src/percolator-prog-121d`;
const PROGRAM = process.env.SELLABLE_PROGRAM ?? "6UaTUmG5krhPrBpNDKbkEXQvqAcMmuW9UPQ8pyAHFCbC";
const KEY = process.env.SELLABLE_KEY ?? `${HOME}/.config/solana/sellable-devnet.json`;
const RPC = "https://api.devnet.solana.com";
const BIN = `${PERCOLATOR_DIR}/target/release/examples/sellable_devnet`;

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
  const state = `${HOME}/.config/sellable-devnet/app-${v.meta.symbol.toLowerCase()}-${Date.now()}`;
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
      COINGECKO_API_KEY: "",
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

function send(res: ServerResponse, status: number, body: unknown) {
  res.writeHead(status, { "content-type": "application/json" });
  res.end(JSON.stringify(body));
}

const ADDRESS = /^[1-9A-HJ-NP-Za-km-z]{32,44}$/;

// Opening a market spends SOL, so only this server's own page may ask for it: the page carries a
// token made at start-up, and requests must come to and from localhost (no other site, no DNS
// rebinding).
const OPEN_TOKEN = randomBytes(16).toString("hex");
const LOCAL = [`localhost:${PORT}`, `127.0.0.1:${PORT}`];

createServer(async (req, res) => {
  const url = new URL(req.url ?? "/", "http://localhost");
  if (!LOCAL.includes(req.headers.host ?? "")) return send(res, 403, { error: "open the screen at http://localhost" });
  try {
    if (req.method === "GET" && url.pathname === "/") {
      res.writeHead(200, { "content-type": "text/html; charset=utf-8" });
      const page = readFileSync(new URL("./index.html", import.meta.url), "utf8");
      return res.end(page.replace('<meta name="open-token" content="">', `<meta name="open-token" content="${OPEN_TOKEN}">`));
    }
    if (req.method === "GET" && url.pathname === "/replay.json") {
      // The recorded crash replay (node engine/export-replay.ts).
      res.writeHead(200, { "content-type": "application/json" });
      return res.end(readFileSync(new URL("./replay.json", import.meta.url)));
    }
    if (req.method === "GET" && url.pathname === "/api/token") {
      const q = url.searchParams.get("q") ?? "useless-peak";
      const oi = Number(url.searchParams.get("oi") ?? DEFAULT_OI_CAP);
      if (!OI_CAPS.includes(oi)) return send(res, 400, { error: `open-interest cap must be one of ${OI_CAPS.join(", ")}` });
      if (q !== "useless-peak" && !ADDRESS.test(q)) return send(res, 400, { error: "give a Solana mint address" });
      const fresh = url.searchParams.get("fresh") === "1";
      if (!inputsCache.has(q) || (fresh && q !== "useless-peak")) {
        inputsCache.set(q, q === "useless-peak" ? await uselessPeak() : { ...(await liveInputs(q)), at: Math.floor(Date.now() / 1000) });
      }
      return send(res, 200, view(q, oi));
    }
    if (req.method === "GET" && url.pathname === "/api/devnet") return send(res, 200, await devnetStatus());
    if (req.method === "POST" && url.pathname === "/api/open") {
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
    send(res, 500, { error: (e as Error).message });
  }
}).listen(PORT, "127.0.0.1", () => console.log(`Sellable: http://localhost:${PORT}`));
