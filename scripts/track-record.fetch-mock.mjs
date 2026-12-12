// Test helper for track-record.test.mjs: replaces fetch with hourly bars from a fixture file,
// keyed by pool address (TRACK_FIXTURE), or makes every fetch fail (TRACK_FETCH_FAIL=1).
import { readFileSync } from "node:fs";

const bars = JSON.parse(readFileSync(process.env.TRACK_FIXTURE, "utf8"));
globalThis.fetch = async (url) => {
  if (process.env.TRACK_FETCH_FAIL) throw new Error("offline");
  const pool = new URL(url).pathname.split("/pools/")[1].split("/")[0];
  const before = Number(new URL(url).searchParams.get("before_timestamp"));
  const list = (bars[pool] ?? []).filter((b) => b[0] < before);
  return new Response(JSON.stringify({ data: { attributes: { ohlcv_list: list } } }), { status: 200 });
};
