//! Sellable: replay a real long-tail crash through Percolator in LiteSVM.
//!
//! Inputs (env):
//! - SELLABLE_MARKS: JSON [[unix, price_e6], ...], 5-minute closes, oldest first
//! - SELLABLE_MARKET: "name,mm_bps,im_bps,liq_fee_bps,max_move_bps_per_slot,max_accrual_dt_slots"
//! - SELLABLE_OUT: path for the JSON result
//! - SELLABLE_FROM / SELLABLE_TO: entry window in unix seconds (default: all marks)
//! - SELLABLE_ENTRY_EVERY: one entry every N bars (default 12 = 1 hour)
//! - SELLABLE_HOLD_BARS: how long each long is followed (default 288 = 24 hours)
//! - SELLABLE_BACKING: atoms of counterparty backing the maker posts on the short side's domain
//!   (domain 1), so that the long's open profit can count as margin (default none)
//!
//! Each entry gets its own market: one $100K long (1 atom = $0.001) opened at the market price
//! with initial margin, against one maker (the LP) who is short. The oracle authority pushes each
//! 5-minute close; a keeper cranks the long and the maker every `max_accrual_dt_slots` slots while
//! the market price is catching up or a close is making progress. Every reduction of the long is
//! recorded with the market price it closed at and the oracle price at that moment: when the
//! market price lags, the maker is paid the lagged move, not the real one.

#[allow(dead_code)]
mod support;

use percolator::POS_SCALE;
use percolator_prog::ix::CrankObservationHint;
use support::v16_svm::{MarketConfig, V16Svm, EXIT_MAKER_INDEX};

const NOTIONAL_ATOMS: u128 = 100_000_000; // $100K at $0.001 per atom
const SLOTS_PER_BAR: u64 = 750; // 5 minutes of 400 ms slots

fn long_q(env: &V16Svm, actor: usize) -> i128 {
    env.primary_portfolio(actor)
        .legs
        .iter()
        .filter(|leg| leg.active != 0 && leg.asset_index.get() == 0)
        .map(|leg| leg.basis_pos_q.get())
        .sum()
}

struct Market {
    mm: u64,
    im: u64,
    fee: u64,
    cap: u64,
    dt: u64,
}

/// One long opened at `marks[0]`, followed through `marks`. Returns its liquidation events, the
/// insurance gained and the largest lag of the market price behind the oracle (bps).
fn run_one(m: &Market, marks: &[(i64, u64)], entry_index: usize, seed: u8) -> (Vec<serde_json::Value>, i128, u64, serde_json::Value) {
    let config = MarketConfig {
        initial_price: marks[0].1,
        maintenance_margin_bps: m.mm,
        initial_margin_bps: m.im,
        liquidation_fee_bps: m.fee,
        liquidation_fee_cap: 1_000_000_000_000,
        max_price_move_bps_per_slot: m.cap,
        max_accrual_dt_slots: m.dt,
        min_funding_lifetime_slots: m.dt.max(4),
        min_nonzero_mm_req: 10,
        min_nonzero_im_req: 20,
        ..MarketConfig::default()
    };
    let mut env = V16Svm::new([seed; 32], config);
    let maker = EXIT_MAKER_INDEX;
    let mut slot = 1u64;
    env.set_clock(slot, marks[0].0);
    env.configure_auth_mark(false, 0, slot, marks[0].1).expect("configure oracle");
    // The provider's token account holds $1M (1e9 atoms): backing comes out of the same funds.
    let backing = std::env::var("SELLABLE_BACKING").ok().and_then(|s| s.parse::<u128>().ok()).unwrap_or(0);
    let insurance0 = 1_000_000_000u128 - backing;
    env.top_up_insurance(insurance0).expect("fund insurance");
    if backing > 0 {
        // A long's profit is paid from the short side's domain: asset 0, short = domain 1.
        env.top_up_backing_bucket(1, backing, u64::MAX / 2).expect("top up backing");
    }
    let insurance_before = env.primary_market_state().1.insurance;

    let price = marks[0].1;
    let margin = NOTIONAL_ATOMS * m.im as u128 / 10_000 + NOTIONAL_ATOMS / 100; // IM plus 1% slack
    let trader = env.add_primary_actor([seed; 32], 0, margin as u64, margin);
    let size_q = (NOTIONAL_ATOMS * POS_SCALE / price as u128) as i128;
    env.trade_no_cpi(trader, maker, 0, size_q, price, 0).expect("open the long");
    let mut q_now = long_q(&env, trader);
    let ledger = |env: &V16Svm| {
        let (_, g) = env.primary_market_state();
        let a = g.assets[0];
        let mk = env.primary_portfolio(maker);
        let tr = env.primary_portfolio(trader);
        serde_json::json!({
            "vault": g.vault.to_string(), "insurance": g.insurance.to_string(), "c_tot": g.c_tot.to_string(),
            "insurance_domain_spent": g.insurance_domain_spent.iter().take(2).map(|x| x.to_string()).collect::<Vec<_>>(),
            "insurance_domain_budget": g.insurance_domain_budget.iter().take(2).map(|x| x.to_string()).collect::<Vec<_>>(),
            "b_long_num": a.b_long_num.to_string(), "b_short_num": a.b_short_num.to_string(),
            "a_short": a.a_short.to_string(), "a_long": a.a_long.to_string(), "price": a.effective_price,
            "maker_capital": mk.capital.get().to_string(), "maker_pnl": mk.pnl.get().to_string(),
            "trader_capital": tr.capital.get().to_string(), "trader_pnl": tr.pnl.get().to_string(),
            "maker_q": long_q(env, maker).to_string(),
        })
    };
    let before = ledger(&env);

    let mut events = Vec::new();
    let mut max_lag_bps = 0u64;
    for (bar, &(ts, target)) in marks.iter().enumerate().skip(1) {
        slot += SLOTS_PER_BAR;
        env.set_clock(slot, ts);
        env.push_auth_mark(0, slot, target).expect("push mark");
        let mut s = slot;
        for _ in 0..(SLOTS_PER_BAR / m.dt) {
            let mut progressed = env
                .crank(trader, s, vec![CrankObservationHint { asset_index: 0, oracle_accounts: 0 }])
                .is_ok();
            progressed |= env.crank(maker, s, vec![]).is_ok();
            let q = long_q(&env, trader);
            let a = env.primary_market_state().1.assets[0];
            if q < q_now {
                let p = env.primary_portfolio(trader);
                events.push(serde_json::json!({
                    "entry_index": entry_index, "entry_ts": marks[0].0, "bar": bar, "ts": ts, "slot": s,
                    "entry_price_e6": price, "closed_q": (q_now - q).to_string(), "left_q": q.to_string(),
                    "market_price_e6": a.effective_price, "oracle_price_e6": a.raw_oracle_target_price,
                    "capital_after": p.capital.get().to_string(),
                }));
                q_now = q;
            }
            let lag = (a.effective_price as i128 - a.raw_oracle_target_price as i128).unsigned_abs() as u64
                * 10_000
                / a.raw_oracle_target_price.max(1);
            max_lag_bps = max_lag_bps.max(lag);
            if a.effective_price == a.raw_oracle_target_price && !progressed {
                break;
            }
            s += m.dt;
            env.set_clock(s, ts);
        }
        slot = s;
        if q_now == 0 {
            break;
        }
    }
    // Signed: fees in minus shortfalls paid out.
    let insurance_gain = env.primary_market_state().1.insurance as i128 - insurance_before as i128;
    let after = ledger(&env);
    (events, insurance_gain, max_lag_bps, serde_json::json!({"entry_index": entry_index, "before": before, "after": after}))
}

#[test]
fn sellable_replay() {
    let Ok(marks_path) = std::env::var("SELLABLE_MARKS") else {
        eprintln!("SELLABLE_MARKS not set; skipping");
        return;
    };
    let env_num = |k: &str, d: i64| std::env::var(k).ok().and_then(|s| s.parse().ok()).unwrap_or(d);
    let market = std::env::var("SELLABLE_MARKET").expect("SELLABLE_MARKET");
    let out_path = std::env::var("SELLABLE_OUT").expect("SELLABLE_OUT");
    let every = env_num("SELLABLE_ENTRY_EVERY", 12) as usize;
    let hold = env_num("SELLABLE_HOLD_BARS", 288) as usize;
    let from = env_num("SELLABLE_FROM", i64::MIN);
    let to = env_num("SELLABLE_TO", i64::MAX);
    let marks: Vec<(i64, u64)> =
        serde_json::from_str(&std::fs::read_to_string(marks_path).unwrap()).unwrap();
    let f: Vec<&str> = market.split(',').collect();
    let name = f[0].to_string();
    let p = |i: usize| f[i].parse::<u64>().unwrap();
    let m = Market { mm: p(1), im: p(2), fee: p(3), cap: p(4), dt: p(5) };

    let mut all = Vec::new();
    let mut insurance = 0i128;
    let mut max_lag = 0u64;
    let mut entries = 0usize;
    let mut ledgers = Vec::new();
    for (i, mark) in marks.iter().enumerate() {
        if mark.0 < from || mark.0 > to || i % every != 0 || i + 1 >= marks.len() {
            continue;
        }
        let end = (i + hold + 1).min(marks.len());
        if let Ok(only) = std::env::var("SELLABLE_ONLY") {
            if only.parse::<usize>().ok() != Some(i) {
                continue;
            }
        }
        let (events, ins, lag, ledger) = run_one(&m, &marks[i..end], i, 93);
        ledgers.push(ledger);
        all.extend(events);
        insurance += ins;
        max_lag = max_lag.max(lag);
        entries += 1;
    }
    let liquidated = all
        .iter()
        .map(|e| e["entry_index"].as_u64().unwrap())
        .collect::<std::collections::BTreeSet<_>>()
        .len();
    let result = serde_json::json!({
        "market": name, "mm_bps": m.mm, "im_bps": m.im, "liq_fee_bps": m.fee,
        "max_move_bps_per_slot": m.cap, "max_accrual_dt_slots": m.dt,
        "longs_opened": entries, "longs_liquidated": liquidated,
        "insurance_start": "0", "insurance_end": insurance.to_string(),
        "max_lag_bps": max_lag,
        "ledgers": ledgers,
        "liquidations": all,
    });
    std::fs::write(&out_path, serde_json::to_string_pretty(&result).unwrap()).unwrap();
    println!("{name}: {entries} longs, {liquidated} liquidated, insurance +{insurance}, max lag {max_lag} bps");
}
