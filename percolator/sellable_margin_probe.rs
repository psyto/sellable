//! Which error does Percolator return for a trade beyond initial margin? (Sellable devnet check)
#[allow(dead_code)]
mod support;
use percolator::POS_SCALE;
use support::v16_svm::{MarketConfig, V16Svm, EXIT_MAKER_INDEX};

#[test]
fn sellable_margin_probe() {
    let price = 305_591u64;
    let config = MarketConfig {
        initial_price: price, maintenance_margin_bps: 2283, initial_margin_bps: 2707,
        liquidation_fee_bps: 812, liquidation_fee_cap: 1_000_000_000_000,
        max_price_move_bps_per_slot: 2, max_accrual_dt_slots: 150, min_funding_lifetime_slots: 150,
        min_nonzero_mm_req: 10, min_nonzero_im_req: 20, ..MarketConfig::default()
    };
    let mut env = V16Svm::new([77; 32], config);
    env.set_clock(1, 100);
    env.configure_auth_mark(false, 0, 1, price).unwrap();
    let margin: u128 = 2_807_000; // $2,807, as on devnet
    let t = env.add_primary_actor([77; 32], 0, margin as u64, margin);
    let q = |usd: u128| ((usd * 1_000) * POS_SCALE / price as u128) as i128;
    for usd in [56_140u128, 10_500, 10_369, 10_000] {
        let r = env.trade_no_cpi(t, EXIT_MAKER_INDEX, 0, q(usd), price, 0);
        let e = match &r { Ok(_) => "ok".to_string(), Err(e) => e.split("Custom(").nth(1).map(|s| format!("Custom({}", &s[..s.find(')').unwrap_or(0)+1])).unwrap_or(e.chars().take(80).collect()) };
        println!("long ${usd}: {e}");
        if r.is_ok() { break; }
    }
}
