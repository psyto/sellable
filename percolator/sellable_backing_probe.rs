//! Sellable: why TopUpBackingBucket failed with InvalidTokenAccount in the replay.
//! The harness funds the provider's token account with $1M (1e9 atoms); the replay spent it all
//! on insurance first. A long's profit is backed by the short side's domain (asset 0: domain 1,
//! spec §"source_domain"); the harness has one ledger account, and a ledger serves one domain.
#[allow(dead_code)]
mod support;

use support::v16_svm::{MarketConfig, V16Svm};

fn env() -> V16Svm {
    let config = MarketConfig {
        initial_price: 305_591,
        maintenance_margin_bps: 2270,
        initial_margin_bps: 2691,
        liquidation_fee_bps: 814,
        liquidation_fee_cap: 1_000_000_000_000,
        max_price_move_bps_per_slot: 2,
        max_accrual_dt_slots: 4,
        min_funding_lifetime_slots: 4,
        min_nonzero_mm_req: 10,
        min_nonzero_im_req: 20,
        ..MarketConfig::default()
    };
    let mut env = V16Svm::new([93; 32], config);
    env.set_clock(1, 1_788_627_600);
    env.configure_auth_mark(false, 0, 1, 305_591).expect("configure oracle");
    env
}

#[test]
fn backing_after_full_insurance_fails() {
    let mut e = env();
    e.top_up_insurance(1_000_000_000).expect("insurance");
    let r = e.top_up_backing_bucket(1, 100_000_000, u64::MAX / 2);
    println!("backing after $1M insurance: {r:?}");
    assert!(r.is_err());
}

#[test]
fn backing_with_funds_left_passes() {
    let mut e = env();
    e.top_up_insurance(500_000_000).expect("insurance");
    e.top_up_backing_bucket(1, 200_000_000, u64::MAX / 2).expect("backing domain 1");
    let r = e.top_up_backing_bucket(0, 1_000_000, u64::MAX / 2);
    println!("second domain on the same ledger: {r:?}");
    assert!(format!("{r:?}").contains("Custom(8)"));
}
