//! Which (MM, IM, liquidation fee, price-move cap) settings does InitMarket accept?

#[allow(dead_code)]
mod support;

use support::v16_svm::{MarketConfig, V16Svm};

fn accepted(mm: u64, im: u64, fee: u64, cap: u64, dt: u64) -> bool {
    accepted_floor(mm, im, fee, cap, dt, 1)
}

fn accepted_floor(mm: u64, im: u64, fee: u64, cap: u64, dt: u64, floor: u128) -> bool {
    let config = MarketConfig {
        initial_price: 306_000,
        initial_margin_bps: im,
        min_nonzero_mm_req: floor,
        min_nonzero_im_req: floor * 2,
        maintenance_margin_bps: mm,
        liquidation_fee_bps: fee,
        liquidation_fee_cap: if fee > 0 { 1_000_000_000_000 } else { 0 },
        max_price_move_bps_per_slot: cap,
        max_accrual_dt_slots: dt,
        min_funding_lifetime_slots: dt.max(4),
        ..MarketConfig::default()
    };
    std::panic::catch_unwind(|| {
        V16Svm::new([92; 32], config);
    })
    .is_ok()
}

#[test]
fn envelope() {
    std::panic::set_hook(Box::new(|_| {}));
    for floor in [1u128, 10, 100, 1_000] {
        for (name, mm, im, fee) in [("20x", 250u64, 500u64, 50u64), ("Sellable", 3026, 3451, 525)] {
            for dt in [1u64, 4] {
                let ok: Vec<u64> = [1u64, 2, 5, 10, 20, 40, 50, 60, 100, 200, 500, 1000]
                    .into_iter()
                    .filter(|&cap| accepted_floor(mm, im, fee, cap, dt, floor))
                    .collect();
                println!("floor {floor:>5} {name:<9} dt {dt}: accepted caps {ok:?}");
            }
        }
    }
}
