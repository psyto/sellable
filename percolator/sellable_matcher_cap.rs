//! Sellable's matcher (percolator/matcher) on Percolator's program: the LP's position stays under
//! the open-interest cap the market's settings were priced for. Fills that would pass it are
//! refused on-chain; fills that shrink it go through.
//!
//! Needs percolator/matcher built: (cd <sellable>/percolator/matcher && cargo build-sbf --tools-version v1.52)
//! and SELLABLE_MATCHER_SO pointing at its sellable_matcher.so.
#[allow(dead_code)]
mod support;
use percolator::POS_SCALE;
use solana_sdk::{
    instruction::{AccountMeta, Instruction},
    signature::Signer,
    transaction::Transaction,
};
use support::v16_svm::{MarketConfig, V16Svm, EXIT_MAKER_INDEX};

const PRICE: u64 = 292_880; // USELESS at its peak, as on devnet
const ATOMS_PER_USD: u128 = 1_000;

fn q(usd: u128) -> i128 {
    (usd * ATOMS_PER_USD * POS_SCALE / PRICE as u128) as i128
}

fn short_err(r: &Result<impl std::fmt::Debug, String>) -> String {
    match r {
        Ok(_) => "ok".into(),
        Err(e) => e
            .split("Custom(")
            .nth(1)
            .map(|s| format!("Custom({}", &s[..s.find(')').unwrap_or(0) + 1]))
            .unwrap_or_else(|| e.chars().take(120).collect()),
    }
}

#[test]
fn sellable_matcher_keeps_the_lp_under_its_cap() {
    let config = MarketConfig {
        initial_price: PRICE,
        maintenance_margin_bps: 2270,
        initial_margin_bps: 2691,
        liquidation_fee_bps: 814,
        liquidation_fee_cap: 1_000_000_000_000,
        max_price_move_bps_per_slot: 2,
        max_accrual_dt_slots: 150,
        min_funding_lifetime_slots: 150,
        min_nonzero_mm_req: 10,
        min_nonzero_im_req: 20,
        ..MarketConfig::default()
    };
    let mut env = V16Svm::new([78; 32], config);

    // Load Sellable's matcher in place of the harness's: same context layout and init, so the
    // LP's context set up by the harness is already valid for it.
    let so = std::env::var("SELLABLE_MATCHER_SO").expect("SELLABLE_MATCHER_SO");
    let bytes = std::fs::read(&so).expect("read sellable_matcher.so");
    let matcher = env.matcher_program;
    env.svm.add_program(matcher, &bytes);

    env.set_clock(1, 100);
    env.configure_auth_mark(false, 0, 1, PRICE).unwrap();

    // The LP owner sets the cap: $250K of open interest, in collateral atoms.
    let owner = env.actors[EXIT_MAKER_INDEX].signer.insecure_clone();
    let ctx = env.actors[EXIT_MAKER_INDEX].matcher_context;
    let mut data = vec![7u8];
    data.extend_from_slice(&((250_000 * ATOMS_PER_USD) as u64).to_le_bytes());
    let ix = Instruction {
        program_id: matcher,
        accounts: vec![AccountMeta::new_readonly(owner.pubkey(), true), AccountMeta::new(ctx, false)],
        data,
    };
    let tx = Transaction::new_signed_with_payer(&[ix], Some(&owner.pubkey()), &[&owner], env.svm.latest_blockhash());
    env.svm.send_transaction(tx).expect("set the cap");

    // A trader with plenty of collateral takes longs from the LP through the matcher.
    let margin: u128 = 1_000_000 * ATOMS_PER_USD;
    let t = env.add_primary_actor([78; 32], 0, margin as u64, margin);

    let mut results = vec![];
    for (label, usd, long) in [
        ("long $100K", 100_000u128, true),
        ("long $100K (total $200K)", 100_000, true),
        ("long $100K (would be $300K)", 100_000, true),
        ("long $50K (exactly $250K)", 50_000, true),
        ("long $1K (would be $251K)", 1_000, true),
        ("close $100K (back to $150K)", 100_000, false),
        ("long $100K (total $250K)", 100_000, true),
    ] {
        let size = if long { q(usd) } else { -q(usd) };
        let r = env.trade_cpi(t, EXIT_MAKER_INDEX, 0, size, 0, 0);
        let s = short_err(&r);
        println!("{label}: {s}");
        results.push((label, s));
    }
    let ok = |i: usize| results[i].1 == "ok";
    // 24081 = 0x5e11, the matcher's own error: refused by the cap, not by margin or anything else.
    let over_cap = |i: usize| results[i].1 == "Custom(24081)";
    assert!(ok(0) && ok(1), "fills under the cap go through");
    assert!(over_cap(2), "a fill past the cap is refused by the matcher");
    assert!(ok(3), "a fill up to the cap goes through");
    assert!(over_cap(4), "one dollar past the cap is refused by the matcher");
    assert!(ok(5) && ok(6), "shrinking frees room under the cap");
}
