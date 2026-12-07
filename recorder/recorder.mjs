// Sellable's recorder: a small always-on process next to the live screen (its own Fly app), because
// GitHub's scheduled workflows run only every few hours on this account.
//
// - every 10 minutes: reads the public board; a new one is appended to <DATA>/boards/<UTC day>.jsonl
// - every 30 minutes: runs the feed keeper (scripts/feed-keeper.mjs; FEED_KEEPER, a devnet key)
// - every 6 hours: recomputes the track record (scripts/track-record.mjs) into <DATA>/track/latest.json
// - serves GET /track/latest.json, /boards/ (the file list) and /boards/<day>.jsonl, with CORS
//
// Usage: DATA=/data node recorder/recorder.mjs

import { createServer } from "node:http";
import { appendFileSync, existsSync, mkdirSync, readFileSync, readdirSync, writeFileSync } from "node:fs";
import { spawn } from "node:child_process";
import { join } from "node:path";

const DATA = process.env.DATA ?? "data/recorder";
const SITE = process.env.SELLABLE_SITE ?? "https://sellable-perps.fly.dev";
const PORT = Number(process.env.PORT ?? 8080);
const BOARDS = join(DATA, "boards");
const TRACK = join(DATA, "track");
mkdirSync(BOARDS, { recursive: true });
mkdirSync(TRACK, { recursive: true });

const log = (...a) => console.log(new Date().toISOString(), ...a);

// Boards kept before the recorder (the board-log branch), baked into the image at recorder/seed:
// merged in by as_of_utc, so that a restart or a redeploy never duplicates or drops one.
const SEED = new URL("./seed/", import.meta.url).pathname;
if (existsSync(SEED)) {
  for (const f of readdirSync(SEED).filter((f) => f.endsWith(".jsonl"))) {
    const lines = (p) => (existsSync(p) ? readFileSync(p, "utf8").split("\n").filter(Boolean) : []);
    const byAt = new Map();
    for (const l of [...lines(join(SEED, f)), ...lines(join(BOARDS, f))]) byAt.set(JSON.parse(l).as_of_utc, l);
    const merged = [...byAt.entries()].sort(([a], [b]) => Date.parse(a) - Date.parse(b)).map(([, l]) => l);
    writeFileSync(join(BOARDS, f), merged.join("\n") + "\n");
  }
  log(`seed merged: ${readdirSync(SEED).join(", ")}`);
}

async function recordBoard() {
  const res = await fetch(`${SITE}/api/board`, { signal: AbortSignal.timeout(60_000) });
  if (!res.ok) throw new Error(`board: HTTP ${res.status}`);
  const j = await res.json();
  if (!j.as_of_utc || !Array.isArray(j.rows) || !j.rows.length) return log("no complete board yet");
  const file = join(BOARDS, `${j.as_of_utc.slice(0, 10)}.jsonl`);
  const seen = existsSync(file) && readFileSync(file, "utf8").split("\n").some((l) => l && JSON.parse(l).as_of_utc === j.as_of_utc);
  if (seen) return;
  const rows = j.rows.map(({ opens_without_lookup, ...r }) => r);
  appendFileSync(file, JSON.stringify({ as_of_utc: j.as_of_utc, open_interest_cap_usd: j.open_interest_cap_usd, rows }) + "\n");
  log(`board ${j.as_of_utc}: ${rows.length} rows`);
}

// One child at a time per job; a job still running is not started again.
const running = new Set();
function run(name, args, env = {}) {
  if (running.has(name)) return log(`${name}: still running`);
  running.add(name);
  const p = spawn(process.execPath, args, { env: { ...process.env, ...env }, stdio: ["ignore", "pipe", "pipe"] });
  let out = "";
  p.stdout.on("data", (d) => (out += d));
  p.stderr.on("data", (d) => (out += d));
  p.on("close", (code) => {
    running.delete(name);
    const tail = out.trim().split("\n").slice(-3).join(" | ");
    log(`${name}: exit ${code}${tail ? `: ${tail.slice(0, 400)}` : ""}`);
  });
}

const every = (ms, f) => {
  const go = () => Promise.resolve().then(f).catch((e) => log(`error: ${e.message}`));
  go();
  setInterval(go, ms);
};
every(10 * 60_000, recordBoard);
if (process.env.FEED_KEEPER) every(30 * 60_000, () => run("feed keeper", ["scripts/feed-keeper.mjs"]));
// The first track record waits a minute so that the first board is in.
setTimeout(() => every(6 * 3600_000, () => run("track record", ["scripts/track-record.mjs", BOARDS, join(TRACK, "latest.json")])), 60_000);

const send = (res, status, type, body) => {
  res.writeHead(status, { "content-type": type, "access-control-allow-origin": "*", "cache-control": "max-age=60" });
  res.end(body);
};
createServer((req, res) => {
  const url = new URL(req.url, "http://x");
  if (url.pathname === "/track/latest.json" && existsSync(join(TRACK, "latest.json"))) return send(res, 200, "application/json", readFileSync(join(TRACK, "latest.json")));
  if (url.pathname === "/boards/") return send(res, 200, "application/json", JSON.stringify(readdirSync(BOARDS).filter((f) => f.endsWith(".jsonl")).sort()));
  const m = url.pathname.match(/^\/boards\/(\d{4}-\d{2}-\d{2})\.jsonl$/);
  if (m && existsSync(join(BOARDS, `${m[1]}.jsonl`))) return send(res, 200, "application/x-ndjson", readFileSync(join(BOARDS, `${m[1]}.jsonl`)));
  if (url.pathname === "/health") return send(res, 200, "text/plain", "ok");
  send(res, 404, "text/plain", "not found");
}).listen(PORT, "0.0.0.0", () => log(`recorder on :${PORT}, data in ${DATA}`));
