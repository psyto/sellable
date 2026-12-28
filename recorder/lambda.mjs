// Sellable's recorder on AWS Lambda, run by EventBridge rules, because GitHub's scheduled
// workflows run only every few hours on this account. Event { "job": ... }:
// - "board" (every 10 minutes): a new public board is appended to s3://$BUCKET/boards/<UTC day>.jsonl
// - "keeper" (every 30 minutes): the feed keeper (scripts/feed-keeper.mjs, FEED_KEEPER: a devnet key)
// - "track" (every 6 hours): the track record (scripts/track-record.mjs) to s3://$BUCKET/track/latest.json
// - "prices" (every 5 minutes): each followed token's price from its deepest pool on mainnet
//   (scripts/price-sample.mjs), appended to s3://$BUCKET/prices/<UTC day>.jsonl; the followed
//   tokens and their pools in prices/state.json. For volatility from the chain, not CoinGecko.
// The bucket (s3://sellable-board-log-abd4e6, ap-northeast-1) serves boards/ and track/ publicly, with CORS. Each job
// finishes well within its interval, so runs of one job do not overlap.
//
// Set up (2026-12-08): an IAM role with AWSLambdaBasicExecutionRole and Get/Put/List on the bucket;
// the function (nodejs24.x, 512 MB, 900 s) zipped from this file as index.mjs plus
// scripts/{track-record,feed-keeper,feed-table,solana-lite}.mjs (and since 2026-12-28
// scripts/{price-sample,pools}.mjs), with BUCKET and FEED_KEEPER in its
// environment (and FEED_LTV_TABLE=1 for the keeper to write the LTV table); three EventBridge rules (rate 10 minutes, 30 minutes, 6 hours) with the job as input.

import { S3Client, GetObjectCommand, PutObjectCommand, ListObjectsV2Command } from "@aws-sdk/client-s3";
import { spawn } from "node:child_process";
import { mkdirSync, readFileSync, rmSync, writeFileSync, existsSync } from "node:fs";
import { join } from "node:path";

const BUCKET = process.env.BUCKET;
const SITE = process.env.SELLABLE_SITE ?? "https://sellable-perps.fly.dev";
const s3 = new S3Client({});
const HERE = new URL(".", import.meta.url).pathname;

async function get(key) {
  try {
    const r = await s3.send(new GetObjectCommand({ Bucket: BUCKET, Key: key }));
    return await r.Body.transformToString();
  } catch (e) {
    if (e.name === "NoSuchKey") return null;
    throw e;
  }
}
const put = (key, body, type) => s3.send(new PutObjectCommand({ Bucket: BUCKET, Key: key, Body: body, ContentType: type, CacheControl: "max-age=60" }));

async function board() {
  const res = await fetch(`${SITE}/api/board`, { signal: AbortSignal.timeout(60_000) });
  if (!res.ok) throw new Error(`board: HTTP ${res.status}`);
  const j = await res.json();
  if (!j.as_of_utc || !Array.isArray(j.rows) || !j.rows.length) return "no complete board yet";
  const key = `boards/${j.as_of_utc.slice(0, 10)}.jsonl`;
  const have = (await get(key)) ?? "";
  if (have.split("\n").some((l) => l && JSON.parse(l).as_of_utc === j.as_of_utc)) return `already have ${j.as_of_utc}`;
  const rows = j.rows.map(({ opens_without_lookup, ...r }) => r);
  await put(key, have + JSON.stringify({ as_of_utc: j.as_of_utc, open_interest_cap_usd: j.open_interest_cap_usd, rows }) + "\n", "application/x-ndjson");
  return `added ${j.as_of_utc}: ${rows.length} rows`;
}

function node(args, env = {}) {
  return new Promise((resolve, reject) => {
    const p = spawn(process.execPath, args, { cwd: HERE, env: { ...process.env, ...env }, stdio: ["ignore", "pipe", "pipe"] });
    let out = "";
    p.stdout.on("data", (d) => (out += d));
    p.stderr.on("data", (d) => (out += d));
    p.on("close", (code) => (code === 0 ? resolve(out) : reject(new Error(`exit ${code}: ${out.slice(-600)}`))));
  });
}

async function track() {
  const dir = "/tmp/track";
  rmSync(dir, { recursive: true, force: true });
  mkdirSync(join(dir, "boards"), { recursive: true });
  const listed = await s3.send(new ListObjectsV2Command({ Bucket: BUCKET, Prefix: "boards/" }));
  for (const o of listed.Contents ?? []) {
    if (!o.Key.endsWith(".jsonl")) continue;
    writeFileSync(join(dir, o.Key), await get(o.Key));
  }
  const prev = await get("track/latest.json");
  if (prev) writeFileSync(join(dir, "previous.json"), prev);
  const out = await node(["scripts/track-record.mjs", join(dir, "boards"), join(dir, "latest.json"), join(dir, "previous.json")]);
  await put("track/latest.json", readFileSync(join(dir, "latest.json")), "application/json");
  // The list of kept days, for readers of boards/.
  await put("boards/index.json", JSON.stringify((listed.Contents ?? []).map((o) => o.Key.slice(7)).filter((k) => k.endsWith(".jsonl")).sort()), "application/json");
  return out.split("\n").find((l) => l.includes("tokens,")) ?? "done";
}

async function prices() {
  const { sample } = await import("./scripts/price-sample.mjs");
  const state = JSON.parse((await get("prices/state.json")) ?? "{}");
  const rows = await sample(state);
  await put("prices/state.json", JSON.stringify(state), "application/json");
  if (!rows.length) return `0 priced of ${Object.keys(state).length} followed`;
  const key = `prices/${new Date(rows[0].t * 1000).toISOString().slice(0, 10)}.jsonl`;
  const have = (await get(key)) ?? "";
  await put(key, have + rows.map((r) => JSON.stringify(r)).join("\n") + "\n", "application/x-ndjson");
  return `${rows.length} priced of ${Object.keys(state).length} followed`;
}

export async function handler(event) {
  const job = event?.job;
  let result;
  if (job === "board") result = await board();
  else if (job === "keeper") result = (await node(["scripts/feed-keeper.mjs"])).trim().split("\n").slice(-2).join(" | ");
  else if (job === "track") result = await track();
  else if (job === "prices") result = await prices();
  else throw new Error(`unknown job: ${job}`);
  console.log(job, result);
  return { job, result };
}

// The first deploy: put the boards kept so far (recorder/seed) in, merged by as_of_utc.
export async function seed(dir) {
  for (const f of ["2026-12-06.jsonl", "2026-12-07.jsonl"]) {
    if (!existsSync(join(dir, f))) continue;
    const byAt = new Map();
    for (const l of [...readFileSync(join(dir, f), "utf8").split("\n"), ...((await get(`boards/${f}`)) ?? "").split("\n")].filter(Boolean)) byAt.set(JSON.parse(l).as_of_utc, l);
    const merged = [...byAt.entries()].sort(([a], [b]) => Date.parse(a) - Date.parse(b)).map(([, l]) => l);
    await put(`boards/${f}`, merged.join("\n") + "\n", "application/x-ndjson");
  }
}
