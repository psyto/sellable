// The crash replay the screen plays: USELESS's 5-minute marks and, per market, each long's entry,
// what is left of it after every liquidation, and the costs per bar (engine/percolator-costs.ts).
// Usage: node engine/export-replay.ts   -> app/replay.json

import { readFileSync, writeFileSync } from "node:fs";
import { costs, POS_SCALE, type Result } from "./percolator-costs.ts";
import { DIR } from "./useless-case.ts";

const FROM = Date.parse("2026-09-05T05:00:00Z") / 1000;
const TO = Date.parse("2026-09-06T21:00:00Z") / 1000;
const MARKETS = [
  { file: "percolator/results/useless_20x_backed.json", label: "20x" },
  { file: "percolator/results/useless_sellable_12h_backed.json", label: "Sellable" },
];

const marks: [number, number][] = JSON.parse(readFileSync(`${DIR}/marks_e6.json`, "utf8"));
const price = marks.filter(([t]) => t >= FROM && t <= TO).map(([t, p]) => [t, p / 1e6]);
const round = (x: number) => Math.round(x * 100) / 100;

const markets = MARKETS.map(({ file, label }) => {
  const r: Result = JSON.parse(readFileSync(file, "utf8"));
  const c = costs(r);
  const longs = r.ledgers!.map((l) => {
    const q0 = -Number(l.before.maker_q);
    const events = r.liquidations.filter((e) => e.entry_index === l.entry_index);
    return {
      ts: marks[0][0] + l.entry_index * 300, // the replay indexes bars from the first mark
      price: l.before.price / 1e6,
      // [ts, share of the position left] after each close
      left: events.map((e) => [e.ts, round(Number(e.left_q) / q0)]),
      bankrupt: c.bankrupt.has(l.entry_index),
    };
  });
  return {
    label,
    maxLeverage: round(10_000 / r.im_bps),
    maintenanceMarginBps: r.mm_bps,
    liquidationFeeBps: r.liq_fee_bps,
    longs,
    bars: c.bars.map((b) => ({ ts: b.ts, closed: round(b.closed), impact: round(b.impact), fees: round(b.fees), shortfall: round(b.shortfall) })),
    totals: { liquidated: c.liquidated, shortfall: round(c.shortfall), impact: round(c.impact), fees: round(c.fees), net: round(c.fees - c.impact) },
  };
});
writeFileSync("app/replay.json", JSON.stringify({ from: FROM, to: TO, price, markets }));
for (const m of markets) console.log(m.label, m.totals, m.longs.length, "longs");
