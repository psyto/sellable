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
// The second run: the matcher taking its cap from Sellable's feed (percolator/README.md).
const feedRec = JSON.parse(readFileSync("percolator/devnet/useless_feed_record.json", "utf8"));
writeFileSync("app/static/devnet-feed.json", feedJson(feedRec));
// The third: Sellable's lending program borrowing against USELESS's entry (lend/README.md).
const lendRec = JSON.parse(readFileSync("lend/devnet/useless_lend_record.json", "utf8"));
writeFileSync(
  "app/static/devnet-lend.json",
  JSON.stringify({
    run_utc: lendRec.run_utc,
    program: lendRec.program,
    market: lendRec.market,
    entry: lendRec.feed_entry.address,
    ltv_bps: lendRec.feed_entry.max_ltv_bps,
    cap_usd: lendRec.feed_entry.oi_cap_usd,
    exit_usd: lendRec.feed_entry.exit_usd,
    price_usd: lendRec.price_usd,
    steps: lendRec.steps.map((s: { ok: boolean; step: string; signature?: string; error?: string }) => ({ ok: s.ok, step: s.step.replace(/\$(\d+\.\d{5,})/g, (_, p) => `$${Number(p).toPrecision(3)}`), sig: s.signature ?? null, error: s.error ?? null })),
  })
);
console.log(`app/static: ${OI_CAPS.length} views, devnet runs of ${rec.market}, ${feedRec.market} and ${lendRec.market}`);

function feedJson(r: { market: string; matcher: { program: string; cap_usd: number; feed: { entry: string; program: string; keeper: string; mint: string } }; steps: { ok: boolean; step: string; sig?: string; error?: string }[] }): string {
  return JSON.stringify({
    market: r.market,
    matcher: r.matcher.program,
    cap_usd: r.matcher.cap_usd,
    entry: r.matcher.feed.entry,
    feed: r.matcher.feed,
    steps: r.steps.map((s) => ({ ok: s.ok, step: s.step, sig: s.sig ?? null, error: s.error ?? null })),
  });
}
