// What the screen shows for one token and open-interest cap: the model's perp settings and the
// crank interval Percolator's envelope allows. Used by app/server.ts, and by engine/export-site.ts
// for the static copy of the screen.

import { perpSettings, type Inputs, type Perp } from "../engine/model.ts";
import type { TokenMeta } from "../engine/live.ts";

export const OI_CAPS = [50_000, 100_000, 250_000, 1_000_000];
export const DEFAULT_OI_CAP = 250_000;
const MAX_DT = 150; // slots a market may go without a crank: about a minute

export type Source = { meta: TokenMeta; inputs: Inputs; at: number };
export type View = {
  key: string;
  meta: TokenMeta;
  at: number;
  perp: Perp;
  dt: number; // crank interval the envelope allows, capped at MAX_DT
  priceE6: number;
  // Maintenance margin = crash quantile over the liquidation time + fee; initial adds the crash
  // quantile over the oracle delay (engine/model.ts perpSettings).
  why: { crashOverLiquidation: number; crashOverDelay: number };
};

export function makeView(q: string, { meta, inputs, at }: Source, oiCap: number): View {
  const perp = perpSettings(inputs, oiCap);
  // Percolator's envelope: cap × dt + liquidation fee must stay inside the maintenance margin.
  const room = perp.maintenanceMarginBps - perp.liquidationFeeBps - 1;
  const dt = perp.stop ? 0 : Math.max(0, Math.min(MAX_DT, Math.floor(room / perp.maxPriceMoveBpsPerSlot)));
  const fee = perp.liquidationFeeBps;
  return {
    key: `${q}@${oiCap}`,
    meta,
    at,
    perp,
    dt,
    priceE6: Math.max(1, Math.round(meta.priceUsd * 1e6)),
    why: {
      crashOverLiquidation: (perp.maintenanceMarginBps - fee) / 10_000,
      crashOverDelay: (perp.initialMarginBps - perp.maintenanceMarginBps) / 10_000,
    },
  };
}

/** USELESS at its peak (5 Sep 2026 17:00 UTC), from the recorded data under data/raw/useless. */
export async function uselessPeak(): Promise<Source> {
  const c = await import("../engine/useless-case.ts");
  const inputs = c.inputsAt(c.PEAK);
  const meta: TokenMeta = {
    address: "Dz9mQ9NzkBcCsuGPFJ3r1bS4wgqKMHBPiVuniW8Mbonk",
    name: "useless coin (recorded: the peak, 5 Sep 2026 17:00 UTC)",
    symbol: "USELESS",
    imageUrl: null,
    priceUsd: inputs.bars5m.at(-1)![4],
    holders: null,
    top10Share: inputs.top10Share,
    mainPool: c.poolsNow[0].address,
  };
  return { meta, inputs, at: c.PEAK };
}
