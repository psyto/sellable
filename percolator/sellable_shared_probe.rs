//! Why does a shared market refuse new longs after the first liquidation?

#[allow(dead_code)]
mod support;

use percolator::POS_SCALE;
use percolator_prog::ix::CrankObservationHint;
use support::v16_svm::{MarketConfig, V16Svm, EXIT_MAKER_INDEX};

fn long_q(env: &V16Svm, actor: usize) -> i128 {
    env.primary_portfolio(actor).legs.iter()
        .filter(|leg| leg.active != 0 && leg.asset_index.get() == 0)
        .map(|leg| leg.basis_pos_q.get()).sum()
}

#[test]
fn shared_market_after_liquidation() {
    let marks: Vec<(i64, u64)> = serde_json::from_str(
        &std::fs::read_to_string(std::env::var("SELLABLE_MARKS").unwrap()).unwrap()).unwrap();
    let start = 324usize;
    let marks = &marks[start..start + 60];
    let (mm, im, fee, cap, dt) = (250u64, 500u64, 50u64, 40u64, 4u64);
    let config = MarketConfig {
        initial_price: marks[0].1, maintenance_margin_bps: mm, initial_margin_bps: im,
        liquidation_fee_bps: fee, liquidation_fee_cap: 1_000_000_000_000,
        max_price_move_bps_per_slot: cap, max_accrual_dt_slots: dt, min_funding_lifetime_slots: 4,
        min_nonzero_mm_req: 10, min_nonzero_im_req: 20, ..MarketConfig::default()
    };
    let mut env = V16Svm::new([95; 32], config);
    let maker = EXIT_MAKER_INDEX;
    let mut slot = 1u64;
    env.set_clock(slot, marks[0].0);
    env.configure_auth_mark(false, 0, slot, marks[0].1).unwrap();
    env.top_up_insurance(1_000_000_000).unwrap();
    let margin = 6_000_000u128;
    let a = env.add_primary_actor([95; 32], 0, margin as u64, margin);
    let size = (100_000_000u128 * POS_SCALE / marks[0].1 as u128) as i128;
    env.trade_no_cpi(a, maker, 0, size, marks[0].1, 0).unwrap();
    let b = env.add_primary_actor([95; 32], 1, margin as u64, margin);
    let mut liquidated = false;
    let mut last_ok: Option<String> = None;
    for (bar, &(ts, target)) in marks.iter().enumerate().skip(1) {
        slot += 750;
        env.set_clock(slot, ts);
        env.push_auth_mark(0, slot, target).unwrap();
        let mut s = slot;
        for _ in 0..187 {
            let mut p = env.crank(a, s, vec![CrankObservationHint { asset_index: 0, oracle_accounts: 0 }]).is_ok();
            p |= env.crank(maker, s, vec![]).is_ok();
            if long_q(&env, a) < size { liquidated = true; }
            let st = env.primary_market_state().1.assets[0];
            if st.effective_price == st.raw_oracle_target_price && !p { break; }
            s += dt;
            env.set_clock(s, ts);
        }
        slot = s;
        // Probe: a tiny long by b, then undo it.
        let price = env.primary_market_state().1.assets[0].effective_price;
        let r = env.trade_no_cpi(b, maker, 0, size / 1000, price, 0);
        let st = format!("{:?}", env.primary_market_state().1.assets[0]);
        match &r {
            Ok(_) => {
                env.trade_no_cpi(b, maker, 0, -(size / 1000), price, 0).ok();
                last_ok = Some(st);
            }
            Err(e) if liquidated => {
                println!("bar {bar}: probe failed after liquidation: {}", e.split("err: ").nth(1).unwrap_or("").chars().take(40).collect::<String>());
                println!("a's q {} of {}", long_q(&env, a), size);
                if let Some(ok) = &last_ok {
                    for (x, y) in ok.split(", ").zip(st.split(", ")) {
                        if x != y { println!("  {x}  ->  {y}"); }
                    }
                }
                let p = env.primary_portfolio(a);
                println!("a: liq_lock {} stale {} b_stale {} close_progress {:?}", p.liquidation_lock, p.stale_state, p.b_stale_state, p.close_progress);
                return;
            }
            Err(e) => println!("bar {bar}: probe failed before any liquidation: {}", e.split("err: ").nth(1).unwrap_or("").chars().take(40).collect::<String>()),
        }
    }
    println!("no failure seen (liquidated {liquidated})");
}
