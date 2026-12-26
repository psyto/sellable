// What the screen shows for one token and open-interest cap: the model's perp settings and the
// crank interval Percolator's envelope allows. Used by app/server.ts, and by engine/export-site.ts
// for the static copy of the screen.

import { perpSettings, lendingLtv, ltvByExitShare, LTV_EXIT_SHARES_BPS, type Inputs, type Perp, type Lending } from "../engine/model.ts";
import type { TokenMeta } from "../engine/live.ts";

export const OI_CAPS = [50_000, 100_000, 250_000, 1_000_000];
export const DEFAULT_OI_CAP = 250_000;
const MAX_DT = 150; // slots a market may go without a crank: about a minute

export type Source = { meta: TokenMeta; inputs: Inputs; at: number; board?: boolean };
export type View = {
  key: string;
  meta: TokenMeta;
  at: number;
  perp: Perp;
  // The same token as collateral in a lending market that accepts up to the cap of it.
  lending: Lending;
  ltvByExit: number[]; // max LTV at each of LTV_EXIT_SHARES_BPS of the exit
  dt: number; // crank interval the envelope allows, capped at MAX_DT
  priceE6: number;
  // Maintenance margin = crash quantile over the liquidation time + fee; initial adds the crash
  // quantile over the oracle delay (engine/model.ts perpSettings).
  why: { crashOverLiquidation: number; crashOverDelay: number };
  initMarket?: ReturnType<typeof initMarketArgs>;
  listing?: ReturnType<typeof listing>;
};

export function makeView(q: string, { meta, inputs, at }: Source, oiCap: number): View {
  const perp = perpSettings(inputs, oiCap);
  const lending = lendingLtv(inputs, oiCap);
  const ltvByExit = ltvByExitShare(inputs, oiCap);
  // Percolator's envelope: cap × dt + liquidation fee must stay inside the maintenance margin.
  const room = perp.maintenanceMarginBps - perp.liquidationFeeBps - 1;
  const dt = perp.stop ? 0 : Math.max(0, Math.min(MAX_DT, Math.floor(room / perp.maxPriceMoveBpsPerSlot)));
  const fee = perp.liquidationFeeBps;
  const v: View = {
    key: `${q}@${oiCap}`,
    meta,
    at,
    perp,
    lending,
    ltvByExit,
    dt,
    priceE6: Math.max(1, Math.round(meta.priceUsd * 1e6)),
    why: {
      crashOverLiquidation: (perp.maintenanceMarginBps - fee) / 10_000,
      crashOverDelay: (perp.initialMarginBps - perp.maintenanceMarginBps) / 10_000,
    },
  };
  v.initMarket = initMarketArgs(v);
  v.listing = listing(v);
  return v;
}

/**
 * The arguments for Percolator's InitMarket (percolator-prog 121d73ae, src/v16_program.rs) that
 * open this market: the fields Sellable sets, and the rest as Sellable's devnet example sets them
 * (percolator/devnet/sellable_devnet.rs). null when the token gets no market. The open-interest cap
 * is not among them: Percolator has no per-market cap, so the maker must keep to it.
 */
export function initMarketArgs(v: View) {
  const p = v.perp;
  if (p.stop || v.dt < 1) return null;
  return {
    set_by_sellable: {
      maintenance_margin_bps: p.maintenanceMarginBps,
      initial_margin_bps: p.initialMarginBps,
      liquidation_fee_bps: p.liquidationFeeBps,
      max_price_move_bps_per_slot: p.maxPriceMoveBpsPerSlot,
      max_accrual_dt_slots: v.dt,
      min_funding_lifetime_slots: Math.max(v.dt, 4),
      initial_price: v.priceE6, // USD per token × 1e6, collateral with 6 decimals
    },
    as_on_devnet: {
      max_portfolio_assets: 1,
      h_min: 0,
      h_max: 10,
      min_nonzero_mm_req: 10,
      min_nonzero_im_req: 20,
      max_trading_fee_bps: 10_000,
      trade_fee_base_bps: 0,
      liquidation_fee_cap: 1_000_000_000_000,
      min_liquidation_abs: 0,
      max_abs_funding_e9_per_slot: 0,
      max_account_b_settlement_chunks: 1,
      max_bankrupt_close_chunks: 1,
      max_bankrupt_close_lifetime_slots: 100,
      maintenance_fee_per_slot: 0,
    },
    assumes: { open_interest_cap_usd_per_side: p.oiCapUsd, keeper_cranks_within_slots: v.dt },
  };
}

/** What GET /api/settings returns. */
export function settingsJson(v: View) {
  return {
    token: { mint: v.meta.address, symbol: v.meta.symbol, price_usd: v.meta.priceUsd },
    as_of_utc: new Date(v.at * 1000).toISOString(),
    no_market_because: v.perp.stop,
    max_leverage: v.perp.stop ? null : Math.round(v.perp.maxLeverage * 100) / 100,
    exit_usd_at_5pct_loss: Math.round(v.perp.exit.width),
    listing: v.listing,
    // The same, as Percolator's InitMarket arguments.
    percolator_init_market: v.initMarket,
    // The same token as collateral in a lending market that accepts up to the cap of it.
    lending: v.lending.stop
      ? null
      : {
          max_ltv: Math.round(v.lending.ltv * 10_000) / 10_000,
          collateral_cap_usd: v.perp.oiCapUsd,
          days_to_sell_the_cap: Math.round(v.lending.days * 100) / 100,
          crash_over_that_time: Math.round(v.lending.crash * 10_000) / 10_000,
          daily_volatility: Math.round(v.lending.sigmaDaily * 10_000) / 10_000,
          // For a lender that measures the exit itself: the LTV if only this share of the exit
          // were there (the largest share at or below the one measured applies; 0 under the last).
          max_ltv_when_exit_is: LTV_EXIT_SHARES_BPS.map((bps, i) => ({ exit_share: bps / 10_000, max_ltv: Math.floor(v.ltvByExit[i] * 10_000) / 10_000 })),
        },
    // How the numbers are estimated, so that nobody reads them as measured guarantees.
    method: {
      exit: v.perp.exit.router != null
        ? "measured on Jupiter's router at <=5% average loss; the cost of selling more is extrapolated from that point as a constant-product pool"
        : "estimated from the token's pools (reserves, and depth rebuilt from trades) at <=5% average loss; the cost of selling more is extrapolated as a constant-product pool",
      crash: "1-in-100 daily fall of 33 listed Solana tokens, scaled by the square root of time to the assumed horizons",
      lending: "max LTV = the smaller of 1 − (1-in-100 fall over the days it takes to sell the cap through the exit) − 5% loss, and a volatility bound (SmartLTV form); the exit is assumed to refill once a day",
      open_interest_cap: "the position size the liquidation fee is priced to unwind; on Percolator, Sellable's matcher holds one maker's net position to it",
    },
  };
}

/** For any venue: what to list the token with, and what the numbers assume. */
export function listing(v: View) {
  return v.perp.stop
      ? null
      : {
          initial_margin: v.perp.initialMarginBps / 10_000,
          maintenance_margin: v.perp.maintenanceMarginBps / 10_000,
          liquidation_fee: v.perp.liquidationFeeBps / 10_000,
          max_open_interest_usd_per_side: v.perp.oiCapUsd,
          max_price_move_per_slot: v.perp.maxPriceMoveBpsPerSlot / 10_000,
          assumes_liquidation_within_hours: v.perp.liquidationHours,
          assumes_oracle_delay_hours: 1,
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
