// The track record end to end: scripts/track-record.mjs run on hand-made boards, with CoinGecko's
// hourly bars served from a fixture (track-record.fetch-mock.mjs), so every figure can be worked
// out by hand. Run: node --test scripts/track-record.test.mjs (part of npm test).
import { test } from "node:test";
import assert from "node:assert/strict";
import { mkdtempSync, mkdirSync, writeFileSync, readFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { spawnSync } from "node:child_process";

const HERE = new URL(".", import.meta.url).pathname;
const H = 3600;
// Board 1 at 10:20 on 1 Nov 2026 (its hour starts 10:00), board 2 an hour later.
const hour0 = Date.parse("2026-11-01T10:00:00Z") / 1000;
const b1 = "2026-11-01T10:20:00.000Z", b2 = "2026-11-01T11:20:00.000Z";
const row = (mint, extra) => ({ mint, symbol: mint.toUpperCase(), pool: `pool-${mint}`, volume24hUsd: 1e6, poolReserveUsd: 5e4, exitUsd: 9000, ...extra });
const boards = [
  { as_of_utc: b1, rows: [
    row("a", { maxLeverage: 4, ltv: 0.8, exitUsd: 120000 }), // a market, LTV 80%
    row("b", { stop: "no-pool" }),
    row("c", { error: "lookup failed" }), // unmeasured: left out
    row("d", { stop: "thin" }), // no trades in its hour
    row("f", { stop: "thin" }),
  ] },
  { as_of_utc: b2, rows: [
    row("a", { stop: "no-pool" }), // seen before: its first verdict stands
    row("e", { maxLeverage: 2, ltv: 0.5 }), // a market with no trades after its hour
  ] },
];
// [ts, open, high, low, close, volume]
const bar = (h, low, close, from = hour0) => [from + h * H, close, close, low, close, 1];
const fixture = {
  "pool-a": [
    bar(-1, 0.01, 1), // before the verdict: never counted
    bar(0, 0.9, 1.0), // entry: the close of the board's hour
    bar(5, 0.85, 0.95), // 24 h low: −15%
    bar(25, 0.8, 0.9), // just past 24 h: in the 72 h window only
    bar(30, 0.7, 0.9), // 72 h low: −30%, past the 20% a loan at 80% LTV stands
    bar(72, 0.75, 1.1), // the last bar in the 72 h window
    bar(73, 0.01, 0.01), // after the window: never counted
  ],
  "pool-b": [bar(0, 1, 1), bar(2, 0.4, 0.5), bar(40, 0.2, 0.3)],
  "pool-d": [bar(1, 0.5, 0.5)], // no bar in the board's hour
  "pool-e": [bar(0, 1, 1, hour0 + H)], // only its own hour
  "pool-f": [bar(0, 2, 2), bar(3, 2.1, 2.4), bar(50, 2.2, 2.6)], // only rose: fall 0
};

function run(dir, extraArgs = [], env = {}) {
  const out = join(dir, `out-${Math.random().toString(36).slice(2)}.json`);
  const r = spawnSync(process.execPath, ["--import", join(HERE, "track-record.fetch-mock.mjs"), join(HERE, "track-record.mjs"), join(dir, "boards"), out, ...extraArgs], {
    env: { ...process.env, COINGECKO_API_KEY: "test", TRACK_FIXTURE: join(dir, "bars.json"), ...env },
    encoding: "utf8",
  });
  assert.equal(r.status, 0, r.stderr);
  return { out, result: JSON.parse(readFileSync(out, "utf8")), log: r.stdout };
}
function setup() {
  const dir = mkdtempSync(join(tmpdir(), "track-"));
  mkdirSync(join(dir, "boards"));
  writeFileSync(join(dir, "boards", "2026-11-01.jsonl"), boards.map((b) => JSON.stringify(b)).join("\n") + "\n");
  writeFileSync(join(dir, "bars.json"), JSON.stringify(fixture));
  return dir;
}
const close = (a, b) => assert.ok(Math.abs(a - b) < 1e-9, `${a} ≠ ${b}`);

test("each token at its first appearance, its window after its own hour, and nothing outside it", () => {
  const { result } = run(setup());
  const t = Object.fromEntries(result.tokens.map((x) => [x.mint, x]));
  assert.deepEqual(Object.keys(t).sort(), ["a", "b", "d", "e", "f"]); // c unmeasured: left out
  assert.equal(result.unmeasured, 1);
  assert.equal(t.a.verdict, "market"); // the second board's no-pool does not replace it
  assert.equal(t.a.t0, b1);
  assert.equal(t.a.entry, 1);
  close(t.a.fall24h, -0.15);
  close(t.a.fall72h, -0.3);
  close(t.a.end24h, -0.05);
  close(t.a.end72h, 0.1);
  close(t.b.fall24h, -0.6);
  close(t.b.fall72h, -0.8);
  assert.equal(t.f.fall72h, 0); // a token that only rose did not fall
  close(t.f.end72h, 0.3);
  assert.equal(t.d.unavailable, "no trades in the board's hour");
  assert.equal(t.e.none24h, "no trades in the window");
  assert.equal(t.e.t0, b2);
  // What the board saw then rides along; the pool address does not.
  assert.equal(t.a.exitUsd, 120000);
  assert.equal(t.a.volume24hUsd, 1e6);
  assert.ok(!("pool" in t.a));
});

test("the groups: medians, half-price counts, the not measurable counted beside them, loans underwater", () => {
  const { result } = run(setup());
  const h24 = result.horizons["24h"], h72 = result.horizons["72h"];
  assert.equal(h72.market.judged, 2);
  assert.equal(h72.market.measured, 1);
  assert.deepEqual(h72.market.unavailable, { "no trades in the window": 1 });
  assert.equal(h72.noMarket.judged, 3);
  assert.equal(h72.noMarket.measured, 2); // b and f; d is counted as not measurable
  assert.deepEqual(h72.noMarket.unavailable, { "no trades in the board's hour": 1 });
  close(h72.noMarket.medianFall, (-0.8 + 0) / 2);
  assert.equal(h72.noMarket.fellHalf, 1);
  assert.equal(h24.noMarket.fellHalf, 1);
  assert.deepEqual(Object.keys(h72.byReason).sort(), ["no-pool", "thin"]);
  assert.equal(h72.byReason["no-pool"].measured, 1);
  assert.equal(h72.byReason.thin.measured, 1);
  // a at 80% LTV: −15% in 24 h stays above water, −30% in 72 h does not.
  assert.equal(h24.loansUnderwater, 0);
  assert.equal(h72.loansUnderwater, 1);
  assert.equal(h72.loansMeasured, 1);
  assert.equal(result.boards, 2);
  assert.equal(result.first_board_utc, b1);
});

test("a token whose windows have closed is taken from the previous result, not fetched again", () => {
  const dir = setup();
  const first = run(dir);
  const again = run(dir, [first.out], { TRACK_FETCH_FAIL: "1" });
  assert.match(again.log, /from the previous result/);
  const t = Object.fromEntries(again.result.tokens.map((x) => [x.mint, x]));
  close(t.a.fall72h, -0.3);
  close(t.b.fall72h, -0.8);
  assert.equal(t.d.unavailable, "no trades in the board's hour");
  assert.deepEqual(again.result.horizons, first.result.horizons);
});
