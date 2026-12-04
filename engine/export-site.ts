// The static copy of the screen (GitHub Pages): the recorded USELESS case at every open-interest
// cap, and the devnet run that opened a market with its settings. Looking up today's tokens and
// opening new markets need the local server (app/server.ts).
// Usage: node engine/export-site.ts   -> app/static/*.json

import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { makeView, uselessPeak, OI_CAPS } from "../app/view.ts";

mkdirSync("app/static", { recursive: true });
const src = await uselessPeak();
for (const oi of OI_CAPS) writeFileSync(`app/static/peak-${oi}.json`, JSON.stringify(makeView("useless-peak", src, oi)));

const rec = JSON.parse(readFileSync("percolator/devnet/useless_peak_record.json", "utf8"));
writeFileSync(
  "app/static/devnet.json",
  JSON.stringify({
    program: rec.program,
    market: rec.market,
    settings: { mm: rec.mm_bps, im: rec.im_bps, fee: rec.liq_fee_bps, cap: rec.max_move_bps_per_slot, dt: rec.max_accrual_dt_slots },
    steps: rec.steps.map((s: { ok: boolean; step: string; sig?: string; error?: string }) => ({ ok: s.ok, step: s.step, sig: s.sig ?? null, error: s.error ?? null })),
  })
);
console.log(`app/static: ${OI_CAPS.length} views, devnet run of ${rec.market}`);
